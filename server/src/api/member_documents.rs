//! Signing the membership documents on the page (#296).
//!
//! A training step of kind `signature` lists documents from the pool the
//! visitor kiosk keeps. A member reads each and signs it by typing their full
//! name or drawing a signature; the signature is recorded against the exact
//! version and digest they were shown, and never changed. The step completes
//! once every document has a signature that still counts
//! (`member_signing::step_complete_until`), and that progress is what the
//! space's course (#295) reads.

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::errors::ApiError;
use super::responses::ApiResponse;
use crate::auth::{AuthUser, StaffUser};
use crate::member_signing::{self as signing, Method, Methods};
use crate::models::{
    AuditEventType, MemberSignature, NewAuditLog, NewMemberSignature, TrainingStep,
    VisitorDocumentVersion, AUDIENCE_VISITORS, STEP_SIGNATURE,
};
use crate::AppState;

/// Who may read any member's signatures.
pub const VIEW_SIGNATURES: &str = "member_documents.view_signatures";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/steps/{step_id}", get(step_view))
        .route("/steps/{step_id}/sign", post(sign))
        .route("/steps/{step_id}/documents", put(set_documents))
        .route("/signatures/me", get(my_signatures))
        .route("/signatures/{id}", get(signed_copy))
        .route("/signatures/{id}/drawing", get(drawing))
        .route("/users/{user_id}/signatures", get(member_signatures))
}

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------

/// A signature without the drawing itself, which is fetched on its own.
#[derive(Debug, Serialize)]
pub struct SignatureSummary {
    pub id: Uuid,
    pub document_id: Uuid,
    pub version_id: Uuid,
    pub version: i64,
    pub title: String,
    pub sha256: String,
    pub method: String,
    pub typed_name: Option<String>,
    pub signed_at: DateTime<Utc>,
}

impl SignatureSummary {
    fn new(s: &MemberSignature, v: &VisitorDocumentVersion) -> Self {
        Self {
            id: s.id,
            document_id: s.document_id,
            version_id: s.version_id,
            version: v.version,
            title: v.title.clone(),
            sha256: s.sha256.clone(),
            method: s.method.clone(),
            typed_name: s.typed_name.clone(),
            signed_at: s.signed_at,
        }
    }
}

/// One document on a step as the member is asked to sign it.
#[derive(Debug, Serialize)]
pub struct StepDocumentView {
    pub document_id: Uuid,
    pub version_id: Uuid,
    pub version: i64,
    pub title: String,
    pub html: String,
    pub sha256: String,
    /// Their signature that counts now, if any.
    pub signed: Option<SignatureSummary>,
}

#[derive(Debug, Serialize)]
pub struct StepView {
    pub step_id: Uuid,
    pub step_name: String,
    pub signature_methods: String,
    pub documents: Vec<StepDocumentView>,
    pub complete: bool,
}

/// The signed copy: what they signed, exactly as it was, and how.
#[derive(Debug, Serialize)]
pub struct SignedCopy {
    pub signature: SignatureSummary,
    pub user_id: Uuid,
    pub html: String,
    pub has_drawing: bool,
    pub current: bool,
}

#[derive(Debug, Deserialize)]
pub struct SignRequest {
    pub version_id: Uuid,
    /// The digest of what the page showed; refused unless it is the version's.
    pub sha256: String,
    pub method: String,
    #[serde(default)]
    pub typed_name: Option<String>,
    /// Base64 PNG, with or without a `data:image/png;base64,` prefix.
    #[serde(default)]
    pub drawing: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SetDocumentsRequest {
    pub document_ids: Vec<Uuid>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn signing_step(state: &AppState, step_id: Uuid) -> Result<TrainingStep, ApiError> {
    let step = state
        .db
        .get_training_step_by_id(step_id)?
        .ok_or_else(|| ApiError::NotFound("Training step not found".to_string()))?;
    if step.kind != STEP_SIGNATURE {
        return Err(ApiError::BadRequest(
            "That step is not completed by signing".to_string(),
        ));
    }
    Ok(step)
}

/// Whether the caller may see this member's signatures: their own, or anyone's
/// with the permission.
fn may_view(state: &AppState, caller: Uuid, owner: Uuid) -> Result<bool, ApiError> {
    Ok(caller == owner || state.db.user_has_permission(caller, VIEW_SIGNATURES)?)
}

fn view(state: &AppState, step: &TrainingStep, user: Uuid) -> Result<StepView, ApiError> {
    let docs = state.db.step_documents(step.id)?;
    let ids: Vec<Uuid> = docs.iter().map(|(d, _)| d.id).collect();
    let sigs = state.db.signatures_for(user, &ids)?;
    let now = Utc::now();
    let mut complete = !docs.is_empty();
    let documents = docs
        .iter()
        .map(|(d, v)| {
            let terms = signing::DocTerms {
                document_id: d.id,
                current_version: v.id,
                members_sign_again: d.members_sign_again,
                agreement_days: d.agreement_days,
            };
            // Newest first, so the first that counts is the latest made.
            let counting = sigs.iter().find(|s| {
                signing::counts_until(
                    &terms,
                    &signing::SignedFact {
                        document_id: s.document_id,
                        version_id: s.version_id,
                        signed_at: s.signed_at,
                    },
                    now,
                )
                .is_some()
            });
            if counting.is_none() {
                complete = false;
            }
            let signed = counting.map(|s| {
                // The version it was made to may be older than the current one.
                let mut summary = SignatureSummary::new(s, v);
                if s.version_id != v.id {
                    if let Ok(Some((_, old))) = state.db.signature(s.id) {
                        summary = SignatureSummary::new(s, &old);
                    }
                }
                summary
            });
            StepDocumentView {
                document_id: d.id,
                version_id: v.id,
                version: v.version,
                title: v.title.clone(),
                html: v.body_html.clone(),
                sha256: v.sha256.clone(),
                signed,
            }
        })
        .collect();
    Ok(StepView {
        step_id: step.id,
        step_name: step.step_name.clone(),
        signature_methods: step.signature_methods.clone(),
        documents,
        complete,
    })
}

fn client_ip(headers: &HeaderMap) -> Option<String> {
    // The same rule as the door check-in log: the right-most forwarded entry,
    // the one the trusted proxy appended, else X-Real-IP.
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
        })
}

fn user_agent(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(512).collect())
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// A signing step as the caller is asked to sign it.
async fn step_view(
    State(state): State<AppState>,
    user: AuthUser,
    Path(step_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let step = signing_step(&state, step_id)?;
    Ok(Json(ApiResponse::success(view(&state, &step, user.0.id)?)))
}

/// Sign one document on a step.
async fn sign(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    Path(step_id): Path<Uuid>,
    Json(req): Json<SignRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let step = signing_step(&state, step_id)?;
    let docs = state.db.step_documents(step.id)?;
    // The version must be the current one of a document on this step.
    let (doc, current) = docs
        .iter()
        .find(|(_, v)| v.id == req.version_id)
        .ok_or_else(|| {
            // Either not on this step, or an older version than the one asked
            // for now: either way, what the member read is not what is asked.
            ApiError::Conflict(
                "That document has changed, or is not on this step; read it again".to_string(),
            )
        })?;
    if current.sha256 != req.sha256 {
        return Err(ApiError::Conflict(
            "That document has changed since the page loaded; read it again".to_string(),
        ));
    }
    if current.kind != crate::visitor_documents::Kind::Required.as_str() {
        return Err(ApiError::BadRequest(
            "Only a document that must be agreed to can be signed".to_string(),
        ));
    }
    let method = Method::parse(&req.method)
        .ok_or_else(|| ApiError::BadRequest(r#"method must be "typed" or "drawn""#.to_string()))?;
    let allowed = Methods::parse(&step.signature_methods).unwrap_or(Methods::Either);
    if !allowed.allows(method) {
        return Err(ApiError::BadRequest(format!(
            "This step is signed {} only",
            allowed.as_str()
        )));
    }
    let (typed_name, drawing_png) = match method {
        Method::Typed => (
            Some(
                signing::check_typed_name(req.typed_name.as_deref().unwrap_or(""))
                    .map_err(ApiError::BadRequest)?,
            ),
            None,
        ),
        Method::Drawn => (
            None,
            Some(
                signing::decode_drawing(req.drawing.as_deref().unwrap_or(""))
                    .map_err(ApiError::BadRequest)?,
            ),
        ),
    };
    let (sig, complete) = state.db.record_signature(
        &NewMemberSignature {
            user_id: user.0.id,
            training_step_id: Some(step.id),
            document_id: doc.id,
            version_id: current.id,
            sha256: current.sha256.clone(),
            method: method.as_str().to_string(),
            typed_name,
            drawing_png,
            ip: client_ip(&headers),
            user_agent: user_agent(&headers),
        },
        step.id,
    )?;
    if let Err(e) = state.db.create_audit_log(&NewAuditLog {
        event_type: AuditEventType::MemberDocumentSigned.as_str().to_string(),
        user_id: Some(user.0.id),
        actor_id: Some(user.0.id),
        event_data: serde_json::json!({
            "summary": format!("Signed {} (version {})", current.title, current.version),
            "signature_id": sig.id,
            "training_step_id": step.id,
            "document_id": doc.id,
            "version_id": current.id,
            "version": current.version,
            "sha256": current.sha256,
            "method": sig.method,
            "step_complete": complete,
        }),
        ip_address: sig.ip.clone(),
        user_agent: sig.user_agent.clone(),
    }) {
        tracing::error!("Failed to write member_document_signed audit log: {}", e);
    }
    // A completed step can finish onboarding, and so open doors and tools
    // (#297): the member's tier is decided again before the tools are told.
    if complete {
        crate::membership::after_onboarding_change(state.membership.as_ref(), Some(user.0.id));
    }
    crate::api::toolguard::broadcast_toolguard_state(&state).await;
    Ok((
        StatusCode::CREATED,
        Json(ApiResponse::success(view(&state, &step, user.0.id)?)),
    ))
}

/// Set the documents a signing step asks for, in order (staff).
async fn set_documents(
    State(state): State<AppState>,
    staff: StaffUser,
    Path(step_id): Path<Uuid>,
    Json(req): Json<SetDocumentsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let step = signing_step(&state, step_id)?;
    let mut seen = std::collections::HashSet::new();
    for id in &req.document_ids {
        if !seen.insert(*id) {
            return Err(ApiError::BadRequest(
                "A document can be on a step only once".to_string(),
            ));
        }
        let doc = state.db.get_visitor_document(*id)?;
        if doc.audience == AUDIENCE_VISITORS {
            return Err(ApiError::BadRequest(format!(
                "{} is for visitors only; make it for members or both first",
                doc.slug
            )));
        }
        if doc.retired_at.is_some() {
            return Err(ApiError::BadRequest(format!("{} is retired", doc.slug)));
        }
    }
    state.db.set_step_documents(step.id, &req.document_ids)?;
    if let Err(e) = state
        .audit_logger
        .log_event(
            AuditEventType::TrainingStepUpdated,
            None,
            Some(staff.0.id),
            serde_json::json!({
                "summary": format!("Documents to sign set for '{}'", step.step_name),
                "step_id": step.id,
                "document_ids": req.document_ids,
            }),
            None,
            None,
        )
        .await
    {
        tracing::warn!("Failed to log a signing step's documents to audit: {}", e);
    }
    Ok(Json(ApiResponse::success(view(&state, &step, staff.0.id)?)))
}

/// The caller's own signatures, newest first.
async fn my_signatures(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<impl IntoResponse, ApiError> {
    let rows = state.db.signatures_of(user.0.id)?;
    let out: Vec<SignatureSummary> = rows
        .iter()
        .map(|(s, v)| SignatureSummary::new(s, v))
        .collect();
    Ok(Json(ApiResponse::success(out)))
}

/// A member's signatures, for someone who may see them.
async fn member_signatures(
    State(state): State<AppState>,
    user: AuthUser,
    Path(user_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    if !may_view(&state, user.0.id, user_id)? {
        return Err(ApiError::Forbidden(format!(
            "Seeing another member's signatures needs {VIEW_SIGNATURES}"
        )));
    }
    if state.db.find_user_by_id(user_id)?.is_none() {
        return Err(ApiError::NotFound("User not found".to_string()));
    }
    let rows = state.db.signatures_of(user_id)?;
    let out: Vec<SignatureSummary> = rows
        .iter()
        .map(|(s, v)| SignatureSummary::new(s, v))
        .collect();
    Ok(Json(ApiResponse::success(out)))
}

/// The signed copy: the document as it was signed, and the signature.
async fn signed_copy(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let (sig, version) = state
        .db
        .signature(id)?
        .ok_or_else(|| ApiError::NotFound("Signature not found".to_string()))?;
    // Not found rather than forbidden: whether a signature exists is itself
    // the member's business.
    if !may_view(&state, user.0.id, sig.user_id)? {
        return Err(ApiError::NotFound("Signature not found".to_string()));
    }
    let current = state.db.current_visitor_document_version(sig.document_id)?;
    Ok(Json(ApiResponse::success(SignedCopy {
        signature: SignatureSummary::new(&sig, &version),
        user_id: sig.user_id,
        html: version.body_html.clone(),
        has_drawing: sig.drawing_png.is_some(),
        current: current.id == sig.version_id,
    })))
}

/// A drawn signature, as the PNG it was drawn.
async fn drawing(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let (sig, _) = state
        .db
        .signature(id)?
        .ok_or_else(|| ApiError::NotFound("Signature not found".to_string()))?;
    if !may_view(&state, user.0.id, sig.user_id)? {
        return Err(ApiError::NotFound("Signature not found".to_string()));
    }
    let png = sig
        .drawing_png
        .ok_or_else(|| ApiError::NotFound("That signature was typed, not drawn".to_string()))?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        png,
    )
        .into_response())
}
