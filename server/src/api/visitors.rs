//! The visitor kiosk (#256): the documents visitors read and agree to.
//!
//! Two surfaces:
//!   * `/api/admin/visitors/documents` -- writing them. Each handler checks
//!     `visitor_documents.manage`. Every change of wording is a new, immutable
//!     version; a document is retired, never deleted.
//!   * `/api/public/visitor-documents` -- the current version of each document
//!     that is not retired, as the kiosk shows them. Public on purpose: they
//!     are what a guest agrees to on arrival, and may as well be read first.
//!
//! Everything answers 404 while `[visitors] enabled` is off.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, patch, post},
    Json, Router,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::database::VisitorDocumentText;
use crate::models::{
    AuditEventType, NewAuditLog, NewVisitorDocument, UpdateVisitorDocument, VisitorDocument,
    VisitorDocumentVersion,
};
use crate::visitor_documents::{self as docs, Kind};
use crate::AppState;

use super::errors::ApiError;
use super::responses::ApiResponse;

/// Mounted at `/api/admin/visitors`.
pub fn admin_routes() -> Router<AppState> {
    Router::new()
        .route("/documents", get(list_documents).post(create_document))
        .route("/documents/preview", post(preview_document))
        .route("/documents/{id}", patch(update_document))
        .route(
            "/documents/{id}/versions",
            get(list_versions).post(publish_version),
        )
}

/// Mounted at `/api/public`.
pub fn public_routes() -> Router<AppState> {
    Router::new().route("/visitor-documents", get(current_documents))
}

const MANAGE: &str = "visitor_documents.manage";

fn disabled() -> ApiError {
    ApiError::NotFound("The visitor kiosk is not enabled".to_string())
}

fn enabled(state: &AppState) -> Result<(), ApiError> {
    if state.config_manager.get_config().visitors.enabled {
        Ok(())
    } else {
        Err(disabled())
    }
}

async fn manager(state: &AppState, user: &AuthUser) -> Result<(), ApiError> {
    enabled(state)?;
    if !state.db.user_has_permission(user.0.id, MANAGE)? {
        return Err(ApiError::Forbidden(format!(
            "Writing the visitor documents needs {MANAGE}"
        )));
    }
    Ok(())
}

fn audit(state: &AppState, event: AuditEventType, actor: Uuid, data: serde_json::Value) {
    if let Err(e) = state.db.create_audit_log(&NewAuditLog {
        event_type: event.as_str().to_string(),
        user_id: Some(actor),
        actor_id: Some(actor),
        event_data: data,
        ip_address: None,
        user_agent: None,
    }) {
        tracing::error!("Failed to write {} audit log: {}", event.as_str(), e);
    }
}

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------

/// A version, as admins see it: the Markdown they wrote too.
#[derive(Debug, Serialize)]
pub struct VersionResponse {
    pub id: Uuid,
    pub version: i64,
    pub title: String,
    pub kind: String,
    pub body_markdown: String,
    pub html: String,
    pub sha256: String,
    pub created_by: Option<Uuid>,
    pub created_at: chrono::DateTime<Utc>,
}

impl From<VisitorDocumentVersion> for VersionResponse {
    fn from(v: VisitorDocumentVersion) -> Self {
        Self {
            id: v.id,
            version: v.version,
            title: v.title,
            kind: v.kind,
            body_markdown: v.body_markdown,
            html: v.body_html,
            sha256: v.sha256,
            created_by: v.created_by,
            created_at: v.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct DocumentResponse {
    pub id: Uuid,
    pub slug: String,
    pub position: i32,
    pub agreement_days: Option<i32>,
    pub retired_at: Option<chrono::DateTime<Utc>>,
    pub created_at: chrono::DateTime<Utc>,
    pub updated_at: chrono::DateTime<Utc>,
    pub current: VersionResponse,
}

impl DocumentResponse {
    fn new(d: VisitorDocument, current: VisitorDocumentVersion) -> Self {
        Self {
            id: d.id,
            slug: d.slug,
            position: d.position,
            agreement_days: d.agreement_days,
            retired_at: d.retired_at,
            created_at: d.created_at,
            updated_at: d.updated_at,
            current: current.into(),
        }
    }
}

/// A document as the kiosk shows it: its current version, and nothing an
/// admin wrote that a visitor is not shown.
#[derive(Debug, Serialize)]
pub struct PublicDocument {
    pub slug: String,
    pub agreement_days: Option<i32>,
    pub version_id: Uuid,
    pub version: i64,
    pub title: String,
    pub kind: String,
    pub html: String,
    pub sha256: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateDocumentRequest {
    pub slug: String,
    pub title: String,
    pub kind: String,
    pub body: String,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub agreement_days: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct PublishRequest {
    pub title: String,
    pub kind: String,
    pub body: String,
}

#[derive(Debug, Deserialize, Default)]
pub struct UpdateDocumentRequest {
    pub position: Option<i32>,
    /// Present and null: an agreement lasts until the wording changes.
    #[serde(default, deserialize_with = "present")]
    pub agreement_days: Option<Option<i32>>,
    pub retired: Option<bool>,
}

/// A field that is present, even as null, is `Some`; one left out is `None`.
fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize)]
pub struct PreviewRequest {
    pub body: String,
}

/// Check, render and digest a version's text.
fn prepare(title: &str, kind: &str, body: &str) -> Result<VisitorDocumentText, ApiError> {
    let title = docs::check_title(title).map_err(ApiError::BadRequest)?;
    let kind = Kind::parse(kind).ok_or_else(|| {
        ApiError::BadRequest(r#"kind must be "required", "choice" or "notice""#.to_string())
    })?;
    docs::check_body(body).map_err(ApiError::BadRequest)?;
    let html = docs::render(body);
    let sha256 = docs::digest(&title, &html);
    Ok(VisitorDocumentText {
        title,
        kind: kind.as_str().to_string(),
        body_markdown: body.to_string(),
        body_html: html,
        sha256,
    })
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

async fn list_documents(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<impl IntoResponse, ApiError> {
    manager(&state, &user).await?;
    let rows = state.db.list_visitor_documents(true)?;
    let resp: Vec<DocumentResponse> = rows
        .into_iter()
        .map(|(d, v)| DocumentResponse::new(d, v))
        .collect();
    Ok(Json(ApiResponse::success(resp)))
}

async fn create_document(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<CreateDocumentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    manager(&state, &user).await?;
    docs::check_slug(&req.slug).map_err(ApiError::BadRequest)?;
    docs::check_agreement_days(req.agreement_days).map_err(ApiError::BadRequest)?;
    let text = prepare(&req.title, &req.kind, &req.body)?;
    let (doc, first) = state
        .db
        .create_visitor_document(
            &NewVisitorDocument {
                slug: req.slug.clone(),
                position: req.position,
                agreement_days: req.agreement_days,
                created_by: Some(user.0.id),
            },
            text,
        )
        .map_err(|e| match ApiError::from(e) {
            ApiError::Conflict(_) => {
                ApiError::Conflict(format!("There is already a document named {}", req.slug))
            }
            other => other,
        })?;
    audit(
        &state,
        AuditEventType::VisitorDocumentCreated,
        user.0.id,
        serde_json::json!({ "document_id": doc.id, "slug": doc.slug, "version": first.version, "sha256": first.sha256 }),
    );
    Ok((
        StatusCode::CREATED,
        Json(ApiResponse::success(DocumentResponse::new(doc, first))),
    ))
}

async fn update_document(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateDocumentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    manager(&state, &user).await?;
    if let Some(days) = req.agreement_days {
        docs::check_agreement_days(days).map_err(ApiError::BadRequest)?;
    }
    let doc = state.db.update_visitor_document(
        id,
        &UpdateVisitorDocument {
            position: req.position,
            agreement_days: req.agreement_days,
            retired_at: req.retired.map(|r| r.then(Utc::now)),
            updated_at: Some(Utc::now()),
        },
    )?;
    audit(
        &state,
        AuditEventType::VisitorDocumentUpdated,
        user.0.id,
        serde_json::json!({
            "document_id": doc.id,
            "slug": doc.slug,
            "position": req.position,
            "agreement_days": req.agreement_days,
            "retired": req.retired,
        }),
    );
    let current = state.db.current_visitor_document_version(id)?;
    Ok(Json(ApiResponse::success(DocumentResponse::new(
        doc, current,
    ))))
}

async fn list_versions(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    manager(&state, &user).await?;
    state.db.get_visitor_document(id)?;
    let versions: Vec<VersionResponse> = state
        .db
        .list_visitor_document_versions(id)?
        .into_iter()
        .map(VersionResponse::from)
        .collect();
    Ok(Json(ApiResponse::success(versions)))
}

async fn publish_version(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<PublishRequest>,
) -> Result<impl IntoResponse, ApiError> {
    manager(&state, &user).await?;
    let doc = state.db.get_visitor_document(id)?;
    let text = prepare(&req.title, &req.kind, &req.body)?;
    // A version that changes nothing would only make every visitor agree
    // again to the same words.
    let current = state.db.current_visitor_document_version(id)?;
    if current.sha256 == text.sha256 && current.kind == text.kind {
        return Err(ApiError::BadRequest(format!(
            "That is the wording already published, as version {}",
            current.version
        )));
    }
    let published = state
        .db
        .publish_visitor_document_version(id, text, Some(user.0.id))?;
    audit(
        &state,
        AuditEventType::VisitorDocumentPublished,
        user.0.id,
        serde_json::json!({
            "document_id": id,
            "slug": doc.slug,
            "version": published.version,
            "sha256": published.sha256,
        }),
    );
    Ok((
        StatusCode::CREATED,
        Json(ApiResponse::success(VersionResponse::from(published))),
    ))
}

/// The HTML a body renders to, exactly as the kiosk will show it, for the
/// editor's preview. Changes nothing.
async fn preview_document(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<PreviewRequest>,
) -> Result<impl IntoResponse, ApiError> {
    manager(&state, &user).await?;
    if req.body.len() > docs::MAX_BODY_BYTES {
        return Err(ApiError::BadRequest(format!(
            "A document may be at most {} KB of text",
            docs::MAX_BODY_BYTES / 1024
        )));
    }
    Ok(Json(ApiResponse::success(
        serde_json::json!({ "html": docs::render(&req.body) }),
    )))
}

async fn current_documents(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    enabled(&state)?;
    let resp: Vec<PublicDocument> = state
        .db
        .list_visitor_documents(false)?
        .into_iter()
        .map(|(d, v)| PublicDocument {
            slug: d.slug,
            agreement_days: d.agreement_days,
            version_id: v.id,
            version: v.version,
            title: v.title,
            kind: v.kind,
            html: v.body_html,
            sha256: v.sha256,
        })
        .collect();
    Ok(Json(ApiResponse::success(resp)))
}
