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
//!   * `/api/admin/visitors/kiosks` -- the kiosks (part 2). Each handler checks
//!     `visitor_kiosks.manage`. A kiosk's display is bound to it through the
//!     ordinary device bindings, in the `kiosk` role.
//!   * `/api/visitors/kiosk` -- what a kiosk's display reads and sends, on its
//!     own device token: the kiosk and its documents, and a visit.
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

use crate::auth::{AuthUser, DeviceAuth};
use crate::database::VisitorDocumentText;
use crate::models::{
    AuditEventType, NewAuditLog, NewVisit, NewVisitAgreement, NewVisitMedia, NewVisitorDocument,
    UpdateVisitorDocument, UpdateVisitorKiosk, VisitorDocument, VisitorDocumentVersion,
    VisitorKiosk,
};
use crate::visitor_documents::{self as docs, Kind};
use crate::visits::{self, media_kind, Current, Minors, Submitted, VisitError};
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
        .route("/kiosks", get(list_kiosks).post(create_kiosk))
        .route("/kiosks/{id}", patch(update_kiosk))
        .route("/visits", get(list_visits))
        .route("/visits/{id}", get(visit_record))
        .route("/visits/{id}/media/{kind}", get(visit_media))
        .route("/visits/{id}/hold", post(hold_visit).delete(release_visit))
        .route("/removed", get(list_removed))
        .route("/sweep", post(run_sweep))
}

/// Mounted at `/api/visitors`: a kiosk's display, on its device token.
pub fn display_routes() -> Router<AppState> {
    Router::new()
        .route("/kiosk", get(kiosk_view))
        .route("/kiosk/visits", post(record_visit))
        .route("/kiosk/tap", get(take_tap))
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

// ---------------------------------------------------------------------------
// Kiosks (#256, part 2)
// ---------------------------------------------------------------------------

const MANAGE_KIOSKS: &str = "visitor_kiosks.manage";

async fn kiosk_manager(state: &AppState, user: &AuthUser) -> Result<(), ApiError> {
    enabled(state)?;
    if !state.db.user_has_permission(user.0.id, MANAGE_KIOSKS)? {
        return Err(ApiError::Forbidden(format!(
            "Setting up the visitor kiosks needs {MANAGE_KIOSKS}"
        )));
    }
    Ok(())
}

fn kiosk_name(name: &str) -> Result<String, ApiError> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 120 {
        return Err(ApiError::BadRequest(
            "A kiosk needs a name of at most 120 characters".to_string(),
        ));
    }
    Ok(n.to_string())
}

#[derive(Debug, Deserialize)]
pub struct KioskRequest {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub place_id: Option<Option<Uuid>>,
    /// Take a security photo when a visitor signs in (part 3).
    pub take_photo: Option<bool>,
    /// Ask the member being visited to tap their card (part 4a).
    pub host_tap: Option<String>,
}

/// Whether the document telling visitors a photo is taken
/// (`[visitors] photo_notice`) is current. A kiosk takes no photo while it
/// is not, whatever it is set to.
fn photo_notice_current(state: &AppState) -> Result<bool, ApiError> {
    let notice = state
        .config_manager
        .get_config()
        .visitors
        .photo_notice
        .clone();
    Ok(state
        .db
        .list_visitor_documents(false)?
        .iter()
        .any(|(d, _)| d.slug == notice))
}

async fn list_kiosks(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<impl IntoResponse, ApiError> {
    kiosk_manager(&state, &user).await?;
    Ok(Json(ApiResponse::success(state.db.list_visitor_kiosks()?)))
}

async fn create_kiosk(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<KioskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    kiosk_manager(&state, &user).await?;
    let name = kiosk_name(req.name.as_deref().unwrap_or(""))?;
    let kiosk = state
        .db
        .create_visitor_kiosk(name, req.place_id.flatten())?;
    audit(
        &state,
        AuditEventType::VisitorKioskCreated,
        user.0.id,
        serde_json::json!({ "kiosk_id": kiosk.id, "name": kiosk.name }),
    );
    Ok((StatusCode::CREATED, Json(ApiResponse::success(kiosk))))
}

async fn update_kiosk(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<KioskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    kiosk_manager(&state, &user).await?;
    let name = req.name.as_deref().map(kiosk_name).transpose()?;
    if let Some(h) = req.host_tap.as_deref() {
        if !visits::host_tap::ALL.contains(&h) {
            return Err(ApiError::BadRequest(
                r#"host_tap must be "off", "optional" or "required""#.to_string(),
            ));
        }
    }
    if req.take_photo == Some(true) && !photo_notice_current(&state)? {
        let notice = state
            .config_manager
            .get_config()
            .visitors
            .photo_notice
            .clone();
        return Err(ApiError::BadRequest(format!(
            "A kiosk takes photos only while visitors are told so: add the visitor document \
             named {notice} first"
        )));
    }
    let kiosk = state.db.update_visitor_kiosk(
        id,
        &UpdateVisitorKiosk {
            name,
            place_id: req.place_id,
            take_photo: req.take_photo,
            host_tap: req.host_tap.clone(),
            updated_at: Some(Utc::now()),
        },
    )?;
    audit(
        &state,
        AuditEventType::VisitorKioskUpdated,
        user.0.id,
        serde_json::json!({ "kiosk_id": kiosk.id, "name": kiosk.name }),
    );
    Ok(Json(ApiResponse::success(kiosk)))
}

// ---------------------------------------------------------------------------
// The display (#256, part 2)
// ---------------------------------------------------------------------------

/// The kiosk this device is the display of.
fn displayed(state: &AppState, device: &DeviceAuth) -> Result<VisitorKiosk, ApiError> {
    enabled(state)?;
    let mut kiosks = state.db.kiosks_displayed_by(device.device_id)?;
    match kiosks.len() {
        1 => Ok(kiosks.remove(0)),
        0 => Err(ApiError::Forbidden(
            "This device is not the display of a visitor kiosk. Bind it to one in the kiosk role."
                .to_string(),
        )),
        _ => Err(ApiError::Conflict(
            "This device is the display of more than one kiosk; bind it to one".to_string(),
        )),
    }
}

/// What the display shows: the kiosk, its documents as visitors see them,
/// and what it asks.
async fn kiosk_view(
    State(state): State<AppState>,
    device: DeviceAuth,
) -> Result<impl IntoResponse, ApiError> {
    let kiosk = displayed(&state, &device)?;
    let cfg = state.config_manager.get_config().visitors.clone();
    let documents: Vec<serde_json::Value> = state
        .db
        .list_visitor_documents(false)?
        .into_iter()
        .map(|(d, v)| {
            serde_json::json!({
                "slug": d.slug,
                "version_id": v.id,
                "title": v.title,
                "kind": v.kind,
                "html": v.body_html,
                "sha256": v.sha256,
            })
        })
        .collect();
    Ok(Json(ApiResponse::success(serde_json::json!({
        "kiosk": { "id": kiosk.id, "name": kiosk.name },
        "take_photo": kiosk.take_photo && photo_notice_current(&state)?,
        "host_tap": kiosk.host_tap,
        "documents": documents,
        "ask_email": cfg.ask_email,
        "ask_phone": cfg.ask_phone,
        "minors": cfg.minors,
        "minor_question": cfg.minor_question,
        "minor_refusal": cfg.minor_refusal,
    }))))
}

#[derive(Debug, Deserialize)]
pub struct AnswerRequest {
    pub version_id: Uuid,
    pub sha256: String,
    pub answer: String,
}

#[derive(Debug, Deserialize)]
pub struct VisitRequest {
    pub name: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub minor: bool,
    #[serde(default)]
    pub guardian_name: Option<String>,
    pub answers: Vec<AnswerRequest>,
    /// The drawn signature: a PNG, base64-encoded.
    pub signature: String,
    #[serde(default)]
    pub client_time: Option<chrono::DateTime<Utc>>,
    /// How the security photo went, at a kiosk that takes one (part 3).
    #[serde(default)]
    pub photo_status: Option<String>,
    /// The photo, a JPEG, base64-encoded, when it was taken.
    #[serde(default)]
    pub photo: Option<String>,
    /// The tap that recognized the visitor as a member (part 4a).
    #[serde(default)]
    pub tap_id: Option<Uuid>,
    /// The tap of the member being visited, at a kiosk that asks for one.
    #[serde(default)]
    pub host_tap_id: Option<Uuid>,
}

fn visit_error(e: VisitError) -> ApiError {
    match e {
        VisitError::Stale => ApiError::Conflict(
            "The documents changed since this kiosk loaded them; it will show the new ones"
                .to_string(),
        ),
        VisitError::Invalid(m) => ApiError::BadRequest(m),
    }
}

/// A contact field, as the kiosk is set to ask for it: dropped when off,
/// refused when required and missing.
fn contact(
    how: &str,
    given: Option<&str>,
    what: &str,
    ok: impl Fn(&str) -> bool,
) -> Result<Option<String>, ApiError> {
    let given = given.map(str::trim).filter(|s| !s.is_empty());
    match (how, given) {
        (crate::config::ask::OFF, _) => Ok(None),
        (crate::config::ask::REQUIRED, None) => {
            Err(ApiError::BadRequest(format!("Please give your {what}")))
        }
        (_, None) => Ok(None),
        (_, Some(v)) if ok(v) => Ok(Some(v.to_string())),
        (_, Some(_)) => Err(ApiError::BadRequest(format!(
            "That does not look like a {what}"
        ))),
    }
}

fn looks_like_email(v: &str) -> bool {
    v.len() <= 254
        && !v.chars().any(char::is_whitespace)
        && v.split_once('@')
            .is_some_and(|(a, b)| !a.is_empty() && b.contains('.'))
}

fn looks_like_phone(v: &str) -> bool {
    v.len() <= 40
        && v.chars().filter(char::is_ascii_digit).count() >= 6
        && v.chars()
            .all(|c| c.is_ascii_digit() || " +-().".contains(c))
}

async fn record_visit(
    State(state): State<AppState>,
    device: DeviceAuth,
    Json(req): Json<VisitRequest>,
) -> Result<impl IntoResponse, ApiError> {
    use base64::Engine as _;

    let kiosk = displayed(&state, &device)?;
    let cfg = state.config_manager.get_config().visitors.clone();
    // Checked at boot; a key changed since by a reload that broke it is ours.
    let key = cfg
        .require_key()
        .map_err(ApiError::InternalServerError)?
        .ok_or_else(disabled)?;

    let member = req
        .tap_id
        .map(|t| tapped_member(&state, &kiosk, t, "your card"))
        .transpose()?;
    let host = match (kiosk.host_tap.as_str(), req.host_tap_id) {
        (visits::host_tap::OFF, Some(_)) => {
            return Err(ApiError::BadRequest(
                "This kiosk does not ask who is being visited".to_string(),
            ))
        }
        (visits::host_tap::REQUIRED, None) => {
            return Err(ApiError::BadRequest(
                "The member you are visiting needs to tap their card".to_string(),
            ))
        }
        (_, Some(t)) => Some(tapped_member(&state, &kiosk, t, "the host's card")?),
        (_, None) => None,
    };
    // A recognized member is who their account says; nothing is typed.
    let typed = member.is_none();
    let name = match &member {
        Some(m) => member_name(m),
        None => visits::check_name(&req.name, "your").map_err(visit_error)?,
    };
    let email = contact(
        if typed {
            cfg.ask_email.as_str()
        } else {
            crate::config::ask::OFF
        },
        req.email.as_deref(),
        "email address",
        looks_like_email,
    )?;
    let phone = contact(
        if typed {
            cfg.ask_phone.as_str()
        } else {
            crate::config::ask::OFF
        },
        req.phone.as_deref(),
        "phone number",
        looks_like_phone,
    )?;
    let policy = Minors::parse(&cfg.minors).unwrap_or(Minors::Refuse);
    let minor = typed && req.minor;
    let guardian = visits::check_minor(
        policy,
        minor,
        req.guardian_name.as_deref(),
        &cfg.minor_refusal,
    )
    .map_err(visit_error)?;

    let documents = state.db.list_visitor_documents(false)?;
    let takes_photos =
        kiosk.take_photo && documents.iter().any(|(d, _)| d.slug == cfg.photo_notice);
    let photo = req
        .photo
        .as_deref()
        .map(|p| base64::engine::general_purpose::STANDARD.decode(p.trim()))
        .transpose()
        .map_err(|_| ApiError::BadRequest("The photo is not a JPEG".to_string()))?;
    let photo_status =
        visits::check_photo(takes_photos, req.photo_status.as_deref(), photo.as_deref())
            .map_err(visit_error)?;
    let priors = match &member {
        Some(m) => priors_for(&state, m.id, &documents)?,
        None => Vec::new(),
    };
    let current: Vec<Current> = documents
        .into_iter()
        .map(|(d, v)| Current {
            document_id: d.id,
            version_id: v.id,
            sha256: v.sha256,
            kind: v.kind,
            title: v.title,
        })
        .collect();
    let submitted: Vec<Submitted> = req
        .answers
        .into_iter()
        .map(|a| Submitted {
            version_id: a.version_id,
            sha256: a.sha256,
            answer: a.answer,
        })
        .collect();
    let agreed =
        visits::check_answers_carrying(&current, &submitted, &priors).map_err(visit_error)?;

    let signature = base64::engine::general_purpose::STANDARD
        .decode(req.signature.trim())
        .map_err(|_| ApiError::BadRequest("Please sign in the box".to_string()))?;
    visits::check_signature(&signature).map_err(visit_error)?;

    let id = Uuid::new_v4();
    let mut media = vec![NewVisitMedia {
        visit_id: id,
        kind: media_kind::SIGNATURE.to_string(),
        sealed: visits::seal(&key, id, media_kind::SIGNATURE, &signature),
    }];
    if let Some(jpeg) = photo
        .as_deref()
        .filter(|_| photo_status == Some(visits::photo_status::TAKEN))
    {
        media.push(NewVisitMedia {
            visit_id: id,
            kind: media_kind::PHOTO.to_string(),
            sealed: visits::seal(&key, id, media_kind::PHOTO, jpeg),
        });
    }
    let visit = state.db.record_visit(
        &NewVisit {
            id,
            kiosk_id: kiosk.id,
            place_id: kiosk.place_id,
            visitor_name: name,
            email,
            phone,
            minor,
            guardian_name: guardian,
            client_time: req.client_time,
            photo_status: photo_status.map(str::to_string),
            user_id: member.as_ref().map(|m| m.id),
            host_user_id: host.as_ref().map(|h| h.id),
        },
        &agreed
            .into_iter()
            .map(|a| NewVisitAgreement {
                visit_id: id,
                document_id: a.document_id,
                version_id: a.version_id,
                sha256: a.sha256,
                answer: a.answer.to_string(),
                carried_from: a.carried_from,
            })
            .collect::<Vec<_>>(),
        &media,
    )?;
    let label = print_label(&state, &cfg, &visit, &kiosk).await;
    // No name: the audit trail and the webhooks it feeds say that a visitor
    // signed in, and where, not who.
    if let Err(e) = state.db.create_audit_log(&NewAuditLog {
        event_type: AuditEventType::VisitRecorded.as_str().to_string(),
        user_id: None,
        actor_id: None,
        event_data: serde_json::json!({ "visit_id": visit.id, "kiosk_id": kiosk.id, "kiosk": kiosk.name, "minor": visit.minor }),
        ip_address: None,
        user_agent: None,
    }) {
        tracing::error!("Failed to write visit_recorded audit log: {}", e);
    }
    Ok((
        StatusCode::CREATED,
        Json(ApiResponse::success(serde_json::json!({
            "visit_id": visit.id,
            "created_at": visit.created_at,
            "label": label,
        }))),
    ))
}

// ---------------------------------------------------------------------------
// Reading visits (#256, part 6)
// ---------------------------------------------------------------------------

async fn needs(
    state: &AppState,
    user: &AuthUser,
    permission: &str,
    what: &str,
) -> Result<(), ApiError> {
    enabled(state)?;
    if !state.db.user_has_permission(user.0.id, permission)? {
        return Err(ApiError::Forbidden(format!("{what} needs {permission}")));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct VisitsQuery {
    pub limit: Option<i64>,
    /// Visits made before this time: the `created_at` of the last one seen.
    pub before: Option<chrono::DateTime<Utc>>,
}

fn visit_summary(row: &crate::database::VisitRow) -> serde_json::Value {
    let v = &row.visit;
    serde_json::json!({
        "id": v.id,
        "created_at": v.created_at,
        "kiosk_id": v.kiosk_id,
        "kiosk": row.kiosk_name,
        "visitor_name": v.visitor_name,
        "email": v.email,
        "phone": v.phone,
        "minor": v.minor,
        "guardian_name": v.guardian_name,
        "photo_status": v.photo_status,
        "held_at": v.held_at,
        "hold_reason": v.hold_reason,
        "media_removed_at": v.media_removed_at,
        "user_id": v.user_id,
        "host_user_id": v.host_user_id,
    })
}

/// GET /api/admin/visitors/visits -- newest first, a page at a time.
async fn list_visits(
    State(state): State<AppState>,
    user: AuthUser,
    axum::extract::Query(q): axum::extract::Query<VisitsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    needs(&state, &user, "visitors.read", "Seeing the visits").await?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let rows = state.db.list_visits(limit, q.before)?;
    Ok(Json(ApiResponse::success(
        rows.iter().map(visit_summary).collect::<Vec<_>>(),
    )))
}

/// GET /api/admin/visitors/visits/{id} -- the record of a visit: what it
/// agreed to, word for word, each agreement's digest checked again against
/// the version it names, and which media it has (not the media).
async fn visit_record(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    needs(&state, &user, "visitors.read", "Seeing the visits").await?;
    let row = state.db.get_visit(id)?;
    let agreements: Vec<serde_json::Value> = state
        .db
        .visit_agreements(id)?
        .into_iter()
        .map(|a| {
            // Both halves: the version still digests to what it was
            // published with, and the visit recorded that same digest.
            let verified = docs::digest(&a.version.title, &a.version.body_html) == a.version.sha256
                && a.sha256 == a.version.sha256;
            serde_json::json!({
                "slug": a.slug,
                "version_id": a.version.id,
                "version": a.version.version,
                "title": a.version.title,
                "kind": a.version.kind,
                "html": a.version.body_html,
                "answer": a.answer,
                "sha256": a.sha256,
                "carried_from": a.carried_from,
                "verified": verified,
            })
        })
        .collect();
    let mut out = visit_summary(&row);
    out["client_time"] = serde_json::json!(row.visit.client_time);
    out["agreements"] = serde_json::json!(agreements);
    out["media"] = serde_json::json!(state.db.visit_media_kinds(id)?);
    Ok(Json(ApiResponse::success(out)))
}

/// GET /api/admin/visitors/visits/{id}/media/{kind} -- a visit's signature
/// or photo, opened. Needs visitors.media, and every view is audited.
async fn visit_media(
    State(state): State<AppState>,
    user: AuthUser,
    Path((id, kind)): Path<(Uuid, String)>,
) -> Result<axum::response::Response, ApiError> {
    needs(
        &state,
        &user,
        "visitors.media",
        "Seeing a visitor's signature or photo",
    )
    .await?;
    let kind = crate::visits::media_kind::ALL
        .into_iter()
        .find(|k| *k == kind)
        .ok_or_else(|| ApiError::NotFound("No such media".to_string()))?;
    let sealed = state.db.visit_media(id, kind)?;
    let key = state
        .config_manager
        .get_config()
        .visitors
        .require_key()
        .map_err(ApiError::InternalServerError)?
        .ok_or_else(disabled)?;
    let Some(bytes) = visits::open(&key, id, kind, &sealed) else {
        return Err(ApiError::InternalServerError(
            "This was sealed with another media_key, and cannot be opened with the current one"
                .to_string(),
        ));
    };
    audit(
        &state,
        AuditEventType::VisitMediaViewed,
        user.0.id,
        serde_json::json!({ "visit_id": id, "kind": kind }),
    );
    let content_type = if kind == media_kind::PHOTO {
        "image/jpeg"
    } else {
        "image/png"
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response())
}

// ---------------------------------------------------------------------------
// Retention and holds (#256, part 5)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct HoldRequest {
    pub reason: String,
}

/// POST /api/admin/visitors/visits/{id}/hold -- keep a visit whole, whatever
/// retention says, until released. A reason is required: a hold is for an
/// incident, and says which.
async fn hold_visit(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<HoldRequest>,
) -> Result<impl IntoResponse, ApiError> {
    needs(&state, &user, "visitors.hold", "Holding a visit").await?;
    let reason = req.reason.trim();
    if reason.is_empty() || reason.chars().count() > 500 {
        return Err(ApiError::BadRequest(
            "A hold needs a reason of at most 500 characters".to_string(),
        ));
    }
    let visit = state
        .db
        .set_visit_hold(id, Some((user.0.id, reason.to_string())))?;
    audit(
        &state,
        AuditEventType::VisitHeld,
        user.0.id,
        serde_json::json!({ "visit_id": id, "reason": reason }),
    );
    Ok(Json(ApiResponse::success(serde_json::json!({
        "id": visit.id, "held_at": visit.held_at, "hold_reason": visit.hold_reason,
    }))))
}

/// DELETE /api/admin/visitors/visits/{id}/hold -- let retention apply again.
async fn release_visit(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    needs(&state, &user, "visitors.hold", "Releasing a visit").await?;
    let visit = state.db.set_visit_hold(id, None)?;
    audit(
        &state,
        AuditEventType::VisitReleased,
        user.0.id,
        serde_json::json!({ "visit_id": id }),
    );
    Ok(Json(ApiResponse::success(serde_json::json!({
        "id": visit.id, "held_at": visit.held_at,
    }))))
}

/// GET /api/admin/visitors/removed -- the visits retention removed: that
/// there was one, when, where, and when it went. Nothing about who.
async fn list_removed(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<impl IntoResponse, ApiError> {
    needs(&state, &user, "visitors.read", "Seeing the visits").await?;
    let rows: Vec<serde_json::Value> = state
        .db
        .list_visit_tombstones(200)?
        .into_iter()
        .map(|(visit_id, kiosk_id, visited_at, removed_at, reason)| {
            serde_json::json!({
                "visit_id": visit_id, "kiosk_id": kiosk_id, "visited_at": visited_at,
                "removed_at": removed_at, "reason": reason,
            })
        })
        .collect();
    Ok(Json(ApiResponse::success(rows)))
}

/// POST /api/admin/visitors/sweep -- run the retention sweep now, as the
/// daily run would, and say what it removed.
async fn run_sweep(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<impl IntoResponse, ApiError> {
    needs(
        &state,
        &user,
        "visitors.hold",
        "Running the retention sweep",
    )
    .await?;
    let counts =
        crate::visit_sweep::VisitSweep::new(state.db.clone(), state.config_manager.clone())
            .sweep_once(Some(user.0.id))?;
    Ok(Json(ApiResponse::success(counts)))
}

// ---------------------------------------------------------------------------
// Name labels through BAM! (#256, part 7)
// ---------------------------------------------------------------------------

/// Print the visitor's name label, if labels are on: "printed", "failed" or
/// "off". A label that does not print never undoes the visit; it is audited,
/// without the visitor's name, so a failing printer is noticed.
async fn print_label(
    state: &AppState,
    cfg: &crate::config::VisitorsConfig,
    visit: &crate::models::Visit,
    kiosk: &VisitorKiosk,
) -> &'static str {
    let l = &cfg.label;
    if !l.enabled {
        return "off";
    }
    let tz = crate::schedules::resolve_tz(&state.config_manager.get_config().site.timezone);
    let at = visit.created_at.with_timezone(&tz).naive_local();
    let values = visits::label_values(&l.values, &visit.visitor_name, &kiosk.name, at);
    let url = format!(
        "{}/api/v1/printers/{}/print",
        l.bam_url.trim_end_matches('/'),
        l.printer_id
    );
    let sent = async {
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(l.timeout_secs))
            .build()?
            .post(&url)
            .bearer_auth(&l.bam_token)
            .json(&serde_json::json!({ "template_id": l.template_id, "values": values }))
            .send()
            .await
    }
    .await;
    let problem = match sent {
        Ok(r) if r.status().is_success() => return "printed",
        Ok(r) => format!("BAM! answered {}", r.status()),
        Err(e) if e.is_timeout() => "BAM! did not answer in time".to_string(),
        Err(_) => "BAM! could not be reached".to_string(),
    };
    tracing::warn!("A visitor's name label did not print: {problem}");
    if let Err(e) = state.db.create_audit_log(&NewAuditLog {
        event_type: AuditEventType::VisitLabelFailed.as_str().to_string(),
        user_id: None,
        actor_id: None,
        event_data: serde_json::json!({ "visit_id": visit.id, "kiosk": kiosk.name, "problem": problem }),
        ip_address: None,
        user_agent: None,
    }) {
        tracing::error!("Failed to write visit_label_failed audit log: {e}");
    }
    "failed"
}

// ---------------------------------------------------------------------------
// A card at the kiosk (#256, part 4a)
// ---------------------------------------------------------------------------

/// A tap at a kiosk's reader: who it was, for the display to pick up. Only a
/// device bound to the kiosk as its `reader` reports one; the display, bound
/// as `kiosk`, cannot tap for itself. The card is deliberately absent from
/// every line written here, as at a door.
pub(crate) async fn kiosk_scan(
    state: &AppState,
    device: Uuid,
    kiosk: &VisitorKiosk,
    card: &str,
) -> Result<crate::api::toolguard::ToolGuardResponse, ApiError> {
    use crate::api::toolguard::{self, ToolGuardResponse};
    enabled(state)?;
    if !state
        .db
        .device_bound_as(device, kiosk.id, crate::models::binding_role::READER)?
    {
        return Err(ApiError::Unauthorized(
            "This device is not bound to that resource".to_string(),
        ));
    }
    let user = match toolguard::resolve_card(state, card).await? {
        crate::models::CardResolution::Active { user, card } => {
            if let Some(c) = card {
                let _ = state.db.touch_card_last_used(c.id);
            }
            Some(user)
        }
        _ => None,
    };
    let tap = state
        .db
        .record_kiosk_tap(kiosk.id, user.as_ref().map(|u| u.id))?;
    if let Err(e) = state.db.create_audit_log(&NewAuditLog {
        event_type: AuditEventType::VisitorKioskTap.as_str().to_string(),
        user_id: user.as_ref().map(|u| u.id),
        actor_id: user.as_ref().map(|u| u.id),
        event_data: serde_json::json!({ "kiosk_id": kiosk.id, "tap_id": tap.id, "known": user.is_some() }),
        ip_address: None,
        user_agent: None,
    }) {
        tracing::error!("Failed to write visitor_kiosk_tap audit log: {e}");
    }
    Ok(match user {
        Some(_) => ToolGuardResponse {
            authorized: Some(true),
            ..ToolGuardResponse::ok_with_message("Read at the kiosk")
        },
        None => ToolGuardResponse {
            authorized: Some(false),
            ..ToolGuardResponse::ok_with_message("Card not known here")
        },
    })
}

/// A member's name as the visit records it.
fn member_name(user: &crate::models::User) -> String {
    let n = user.full_name.trim();
    if n.is_empty() {
        user.username.clone()
    } else {
        n.chars().take(visits::MAX_NAME_CHARS).collect()
    }
}

/// The member a tap this kiosk took names; a refusal saying whose card, for
/// a tap that is not usable or names nobody.
fn tapped_member(
    state: &AppState,
    kiosk: &VisitorKiosk,
    tap: Uuid,
    whose: &str,
) -> Result<crate::models::User, ApiError> {
    let unknown = || ApiError::BadRequest(format!("CS:S does not know {whose}; please try again"));
    let tap = match state.db.usable_kiosk_tap(kiosk.id, tap) {
        Ok(t) => t,
        Err(crate::database::DatabaseError::Diesel(diesel::result::Error::NotFound)) => {
            return Err(unknown())
        }
        Err(e) => return Err(e.into()),
    };
    let user = tap.user_id.ok_or_else(unknown)?;
    state.db.find_user_by_id(user)?.ok_or_else(unknown)
}

/// What a member agreed to before that still holds: to the version current
/// now, within its document's agreement period.
fn priors_for(
    state: &AppState,
    user: Uuid,
    documents: &[(VisitorDocument, VisitorDocumentVersion)],
) -> Result<Vec<visits::Prior>, ApiError> {
    let versions: Vec<Uuid> = documents.iter().map(|(_, v)| v.id).collect();
    let rows = state.db.prior_agreements(user, &versions)?;
    let now = Utc::now();
    Ok(documents
        .iter()
        .filter_map(|(d, v)| {
            rows.iter()
                .find(|(version, _, _, at)| {
                    *version == v.id
                        && d.agreement_days
                            .map(|days| *at >= now - chrono::Duration::days(days.into()))
                            .unwrap_or(true)
                })
                .map(|(version, answer, visit, _)| visits::Prior {
                    version_id: *version,
                    answer: answer.clone(),
                    visit_id: *visit,
                })
        })
        .collect())
}

/// GET /api/visitors/kiosk/tap -- the newest card tapped at this kiosk's
/// reader in the last minute, taken: a member's first name and which of the
/// current documents they need not answer again; or that the card is not
/// known. `null` when there is none.
async fn take_tap(
    State(state): State<AppState>,
    device: DeviceAuth,
) -> Result<impl IntoResponse, ApiError> {
    let kiosk = displayed(&state, &device)?;
    let Some(tap) = state.db.take_kiosk_tap(kiosk.id)? else {
        return Ok(Json(ApiResponse::success(serde_json::Value::Null)));
    };
    let member = match tap.user_id {
        Some(u) => state.db.find_user_by_id(u)?,
        None => None,
    };
    let Some(member) = member else {
        return Ok(Json(ApiResponse::success(
            serde_json::json!({ "id": tap.id, "known": false }),
        )));
    };
    let documents = state.db.list_visitor_documents(false)?;
    let carried: Vec<Uuid> = priors_for(&state, member.id, &documents)?
        .into_iter()
        .map(|p| p.version_id)
        .collect();
    let name = member_name(&member);
    let first = name.split_whitespace().next().unwrap_or(&name).to_string();
    Ok(Json(ApiResponse::success(serde_json::json!({
        "id": tap.id,
        "known": true,
        "first_name": first,
        "carried": carried,
    }))))
}
