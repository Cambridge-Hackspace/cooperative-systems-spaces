use axum::{
    extract::{Path, Query, State},
    response::Json,
    routing::{delete, get, post, put},
    Router,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    api::{errors::ApiError, responses::ApiResponse},
    auth::{AuthUser, StaffUser},
    models::{
        AssessmentType, CompleteTrainingRequest, NewTrainingInstructor, NewTrainingPrerequisite,
        NewTrainingStep, StartTrainingRequest, ToolTrainingOverview, TrainingInstructor,
        TrainingPrerequisite, TrainingStatus, TrainingStep, TrainingStepWithProgress,
        UpdateTrainingStep, UpdateUserTrainingProgress, User, UserTrainingProgress,
    },
    AppState,
};

// ==================== REQUEST/RESPONSE TYPES ====================

#[derive(Debug, Serialize, Deserialize)]
pub struct CreateTrainingStepRequest {
    /// The tool whose course the step joins. Omitted for the space's course.
    #[serde(default)]
    pub tool_id: Option<Uuid>,
    /// `"tool"` (the default) or `"space"` (#295).
    #[serde(default)]
    pub course: Option<String>,
    /// `"standard"` (the default) or `"signature"` (#296).
    #[serde(default)]
    pub kind: Option<String>,
    /// For a signing step: `"typed"`, `"drawn"` or `"either"` (the default).
    #[serde(default)]
    pub signature_methods: Option<String>,
    pub step_number: i32,
    pub step_name: String,
    pub description: Option<String>,
    pub training_materials_url: Option<String>,
    pub requires_assessment: Option<bool>,
    pub assessment_type: Option<AssessmentType>,
    pub duration_minutes: Option<i32>,
    pub expires_after_days: Option<i32>,
    pub self_attestable: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateTrainingStepRequest {
    #[serde(default)]
    pub signature_methods: Option<String>,
    pub step_name: Option<String>,
    pub description: Option<String>,
    pub training_materials_url: Option<String>,
    pub requires_assessment: Option<bool>,
    pub assessment_type: Option<AssessmentType>,
    pub duration_minutes: Option<i32>,
    pub expires_after_days: Option<i32>,
    pub self_attestable: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TrainingQuery {
    pub tool_id: Option<Uuid>,
    /// `"tool"` or `"space"`: only steps of that kind of course.
    #[serde(default)]
    pub course: Option<String>,
    pub status: Option<TrainingStatus>,
    pub user_id: Option<Uuid>,
    pub instructor_id: Option<Uuid>,
    pub page: Option<i64>,
    pub per_page: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CertifyInstructorRequest {
    pub user_id: Uuid,
    pub training_step_id: Uuid,
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
    pub notes: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateProgressRequest {
    pub status: TrainingStatus,
    pub assessment_score: Option<i32>,
    pub notes: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TrainingHistoryQuery {
    pub trainee_id: Option<Uuid>,
    pub trainer_id: Option<Uuid>,
    pub step_id: Option<Uuid>,
    pub completion_status: Option<String>,
    pub start_date: Option<chrono::NaiveDate>,
    pub end_date: Option<chrono::NaiveDate>,
    pub page: Option<i64>,
    pub per_page: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TrainingHistoryRecord {
    pub id: Uuid,
    pub tool_id: Uuid,
    pub tool_name: String,
    pub training_step_id: Uuid,
    pub step_name: String,
    pub step_number: i32,
    pub trainee_user_id: Uuid,
    pub trainee_name: String,
    pub trainee_email: String,
    pub trainer_user_id: Uuid,
    pub trainer_name: String,
    pub trainer_email: String,
    pub training_date: chrono::NaiveDate,
    pub completion_status: String,
    pub minutes_trained: Option<i32>,
    pub notes: Option<String>,
    pub created_at: chrono::NaiveDateTime,
    pub updated_at: chrono::NaiveDateTime,
}

/// Refuse a step that is both self-attestable and assessed.
///
/// Self-attestation is a member recording that they read something. An
/// assessment is somebody else judging whether they can do something. A step
/// claiming both would let a member certify themselves as having passed a
/// practical -- which is precisely the case the completion gate exists to
/// prevent, arriving through the step editor instead of the API.
///
/// Both arguments are the *effective* values for the step, not necessarily the
/// ones a given request carried; see `update_training_step` for why that
/// distinction matters.
fn reject_self_attestable_assessment(
    self_attestable: Option<bool>,
    requires_assessment: Option<bool>,
) -> Result<(), ApiError> {
    if self_attestable == Some(true) && requires_assessment == Some(true) {
        return Err(ApiError::BadRequest(
            "A training step cannot be self-service and require an assessment. \
             Self-service records that the trainee read something; an assessment \
             records that somebody else judged them competent."
                .to_string(),
        ));
    }
    Ok(())
}

/// Which course a new step joins: a tool's (`tool_id`, course omitted or
/// `"tool"`) or the space's (`course: "space"`, no `tool_id`). Anything else is
/// refused by name rather than left for the database CHECK to answer with a
/// 500 or a conflict.
pub fn step_course(
    tool_id: Option<Uuid>,
    course: Option<&str>,
) -> Result<(Option<Uuid>, &'static str), ApiError> {
    use crate::models::{COURSE_SPACE, COURSE_TOOL};
    match (course.unwrap_or(COURSE_TOOL), tool_id) {
        (c, Some(tool)) if c == COURSE_TOOL => Ok((Some(tool), COURSE_TOOL)),
        (c, None) if c == COURSE_TOOL => Err(ApiError::BadRequest(
            "A tool's training step needs the tool it belongs to".to_string(),
        )),
        (c, None) if c == COURSE_SPACE => Ok((None, COURSE_SPACE)),
        (c, Some(_)) if c == COURSE_SPACE => Err(ApiError::BadRequest(
            "A step in the space's course belongs to no tool; leave the tool out".to_string(),
        )),
        _ => Err(ApiError::BadRequest(
            "A training step's course is \"tool\" or \"space\"".to_string(),
        )),
    }
}

/// A step's kind and signing methods (#296), refused by name: a signing step
/// is completed only by signing, so it is never self-service or assessed.
pub fn step_kind(
    kind: Option<&str>,
    methods: Option<&str>,
    self_attestable: bool,
    requires_assessment: bool,
) -> Result<(&'static str, &'static str), ApiError> {
    use crate::member_signing::Methods;
    use crate::models::{STEP_SIGNATURE, STEP_STANDARD};
    let kind = match kind.unwrap_or(STEP_STANDARD) {
        k if k == STEP_STANDARD => STEP_STANDARD,
        k if k == STEP_SIGNATURE => STEP_SIGNATURE,
        _ => {
            return Err(ApiError::BadRequest(
                "A training step's kind is \"standard\" or \"signature\"".to_string(),
            ))
        }
    };
    let methods = match methods {
        None => Methods::Either,
        Some(m) => Methods::parse(m).ok_or_else(|| {
            ApiError::BadRequest(
                "A signing step is signed \"typed\", \"drawn\" or \"either\"".to_string(),
            )
        })?,
    };
    if kind == STEP_SIGNATURE && (self_attestable || requires_assessment) {
        return Err(ApiError::BadRequest(
            "A signing step is completed by signing its documents, so it cannot also be \
             self-service or assessed"
                .to_string(),
        ));
    }
    Ok((kind, methods.as_str()))
}

/// The audit target of a step: its tool, or the space's course.
fn step_target(tool_id: Option<Uuid>) -> String {
    tool_id.map_or_else(
        || crate::models::COURSE_SPACE.to_string(),
        |t| t.to_string(),
    )
}

// ==================== ROUTER ====================

pub fn training_router() -> Router<AppState> {
    Router::new()
        // Training Roster - Users available for training (Trainers and Staff)
        .route("/roster", get(get_training_roster))
        .route("/roster/{tool_id}", get(get_training_roster_for_tool))
        // Training History - Records of completed training (Trainers and Staff)
        .route("/history/{tool_id}", get(get_training_history_for_tool))
        // Training Steps Management (Staff only)
        .route("/steps", post(create_training_step).get(get_training_steps))
        .route(
            "/steps/{step_id}",
            get(get_training_step)
                .put(update_training_step)
                .delete(delete_training_step),
        )
        .route(
            "/steps/{step_id}/position",
            put(update_training_step_position),
        )
        // Prerequisites Management (Staff only)
        .route(
            "/steps/{step_id}/prerequisites",
            post(add_prerequisite).get(get_prerequisites),
        )
        .route("/prerequisites/{prereq_id}", delete(remove_prerequisite))
        // Tool Training Overview (All authenticated users)
        .route("/tools/{tool_id}/overview", get(get_tool_training_overview))
        .route(
            "/tools/{tool_id}/overview/me",
            get(get_my_tool_training_overview),
        )
        .route(
            "/tools/{tool_id}/overview/{user_id}",
            get(get_user_tool_training_overview),
        )
        .route("/tools/{tool_id}/steps", get(get_tool_training_steps))
        // The space's own course (#295): onboarding.
        .route("/space/overview/me", get(get_my_space_course_overview))
        .route(
            "/space/overview/{user_id}",
            get(get_user_space_course_overview),
        )
        // User Training Progress (All authenticated users for self, staff for others)
        .route("/progress", get(get_user_training_progress))
        .route(
            "/progress/{user_id}",
            get(get_user_training_progress_by_user),
        )
        .route(
            "/progress/{user_id}/{step_id}",
            get(get_specific_progress).put(update_training_progress),
        )
        // Training Session Management
        .route("/progress/{user_id}/start", post(start_training_session))
        .route(
            "/progress/{user_id}/complete",
            post(complete_training_session),
        )
        // Instructor Certification (Staff only)
        .route(
            "/instructors",
            post(certify_instructor).get(get_instructors),
        )
        .route(
            "/instructors/{instructor_id}",
            delete(revoke_instructor_certification),
        )
        // Tool Access Validation
        .route("/access/{tool_id}/{user_id}", get(check_tool_access))
        .route("/access/{tool_id}", get(check_my_tool_access))
}

// ==================== TRAINING ROSTER ====================

/// Get all active users available for training (Trainers and Staff)
async fn get_training_roster(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<ApiResponse<Vec<User>>>, ApiError> {
    // Signing off training is a staff capability (training.certify), granted
    // through RBAC. (Previously this also admitted per-tool "trainers", a
    // parallel authorization that has been retired in favour of the structured
    // instructor/step model.)
    if !state
        .db
        .user_has_permission(user.0.id, "training.certify")
        .map_err(ApiError::from)?
    {
        return Err(ApiError::Forbidden(
            "Must have training.certify to access the training roster".to_string(),
        ));
    }

    // Get all active users
    let users = state
        .db
        .get_all_active_users()
        .map_err(|e| ApiError::from_db("Failed to get training roster", e))?;

    Ok(Json(ApiResponse::success(users)))
}

/// Get users available for training on a specific tool (Trainers for that tool and Staff)
async fn get_training_roster_for_tool(
    State(state): State<AppState>,
    user: AuthUser,
    Path(tool_id): Path<Uuid>,
) -> Result<Json<ApiResponse<Vec<User>>>, ApiError> {
    // Signing off training is a staff capability (training.certify).
    if !state
        .db
        .user_has_permission(user.0.id, "training.certify")
        .map_err(ApiError::from)?
    {
        return Err(ApiError::Forbidden(
            "Must have training.certify to access the tool training roster".to_string(),
        ));
    }
    let _ = tool_id;

    // Get all active users - for now, all trainers can see all users
    // In the future, this could be filtered based on:
    // - User class requirements for the tool
    // - Training prerequisites
    // - Age restrictions
    // - Certification requirements, etc.
    let users = state
        .db
        .get_all_active_users()
        .map_err(|e| ApiError::from_db("Failed to get tool training roster", e))?;

    Ok(Json(ApiResponse::success(users)))
}

// ==================== TRAINING HISTORY ====================

/// Get training history for a specific tool (Trainers for that tool and Staff)
async fn get_training_history_for_tool(
    State(state): State<AppState>,
    user: AuthUser,
    Path(tool_id): Path<Uuid>,
    Query(query): Query<TrainingHistoryQuery>,
) -> Result<Json<ApiResponse<Vec<TrainingHistoryRecord>>>, ApiError> {
    // Signing off / viewing training is a staff capability (training.certify).
    if !state
        .db
        .user_has_permission(user.0.id, "training.certify")
        .map_err(ApiError::from)?
    {
        return Err(ApiError::Forbidden(
            "Must have training.certify to access training history".to_string(),
        ));
    }

    // Get training history for this tool
    let history = state
        .db
        .get_training_history_for_tool(tool_id, &query)
        .map_err(|e| ApiError::from_db("Failed to get training history", e))?;

    Ok(Json(ApiResponse::success(history)))
}

// ==================== TRAINING STEPS MANAGEMENT ====================

/// Create a new training step (Staff only)
async fn create_training_step(
    State(state): State<AppState>,
    _staff: StaffUser,
    Json(payload): Json<CreateTrainingStepRequest>,
) -> Result<Json<ApiResponse<TrainingStep>>, ApiError> {
    reject_self_attestable_assessment(payload.self_attestable, payload.requires_assessment)?;
    let (tool_id, course) = step_course(payload.tool_id, payload.course.as_deref())?;
    let (kind, methods) = step_kind(
        payload.kind.as_deref(),
        payload.signature_methods.as_deref(),
        payload.self_attestable.unwrap_or(false),
        payload.requires_assessment.unwrap_or(false),
    )?;

    let new_step = NewTrainingStep {
        tool_id,
        course: course.to_string(),
        kind: kind.to_string(),
        signature_methods: methods.to_string(),
        step_number: payload.step_number,
        step_name: payload.step_name.clone(),
        description: payload.description.clone(),
        training_materials_url: payload.training_materials_url,
        requires_assessment: payload.requires_assessment,
        assessment_type: payload.assessment_type,
        duration_minutes: payload.duration_minutes,
        expires_after_days: payload.expires_after_days,
        created_by: _staff.0.id,
        self_attestable: payload.self_attestable,
    };

    let step_name = payload.step_name.clone();
    let description = payload.description.clone();

    let step = state
        .db
        .create_training_step(&new_step)
        .map_err(|e| ApiError::from_db("Failed to create training step", e))?;

    // Log the training step creation to audit logs
    if let Err(e) = state
        .audit_logger
        .log_event(
            crate::models::AuditEventType::TrainingStepCreated,
            None,
            Some(_staff.0.id),
            serde_json::json!({
                "tool_id": tool_id,
                "course": course,
                "step_id": step.id,
                "step_number": payload.step_number,
                "step_name": step_name,
                "description": description,
                "requires_assessment": payload.requires_assessment
            }),
            Some(step_target(tool_id)),
            Some(format!("Training step '{}' created", step_name)),
        )
        .await
    {
        tracing::warn!("Failed to log training step creation to audit: {}", e);
    }

    Ok(Json(ApiResponse::success(step)))
}

/// Get all training steps with optional filtering
async fn get_training_steps(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(query): Query<TrainingQuery>,
) -> Result<Json<ApiResponse<Vec<TrainingStep>>>, ApiError> {
    let steps = state
        .db
        .get_training_steps(&query)
        .map_err(|e| ApiError::from_db("Failed to get training steps", e))?;

    Ok(Json(ApiResponse::success(steps)))
}

/// Get a specific training step
async fn get_training_step(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(step_id): Path<Uuid>,
) -> Result<Json<ApiResponse<TrainingStep>>, ApiError> {
    let step = state
        .db
        .get_training_step_by_id(step_id)
        .map_err(|e| ApiError::from_db("Failed to get training step", e))?
        .ok_or_else(|| ApiError::NotFound("Training step not found".to_string()))?;

    Ok(Json(ApiResponse::success(step)))
}

/// Update a training step (Staff only)
async fn update_training_step(
    State(state): State<AppState>,
    _staff: StaffUser,
    Path(step_id): Path<Uuid>,
    Json(payload): Json<UpdateTrainingStepRequest>,
) -> Result<Json<ApiResponse<TrainingStep>>, ApiError> {
    // Against the row as it will be, not as this request describes it. Both
    // fields are Option, and None means "leave alone" -- so a request carrying
    // only `self_attestable: true` says nothing about assessment, and checking
    // the payload alone would let it land on a step that already requires one.
    let existing = state
        .db
        .get_training_step_by_id(step_id)
        .map_err(|e| ApiError::from_db("Failed to load training step", e))?
        .ok_or_else(|| ApiError::NotFound("Training step not found".to_string()))?;
    reject_self_attestable_assessment(
        Some(payload.self_attestable.unwrap_or(existing.self_attestable)),
        Some(
            payload
                .requires_assessment
                .unwrap_or(existing.requires_assessment),
        ),
    )?;
    // The kind is fixed when the step is made; the rest is checked against it.
    let (_, methods) = step_kind(
        Some(existing.kind.as_str()),
        Some(
            payload
                .signature_methods
                .as_deref()
                .unwrap_or(existing.signature_methods.as_str()),
        ),
        payload.self_attestable.unwrap_or(existing.self_attestable),
        payload
            .requires_assessment
            .unwrap_or(existing.requires_assessment),
    )?;

    let update_step = UpdateTrainingStep {
        signature_methods: payload
            .signature_methods
            .as_ref()
            .map(|_| methods.to_string()),
        step_name: payload.step_name,
        description: payload.description,
        training_materials_url: payload.training_materials_url,
        requires_assessment: payload.requires_assessment,
        assessment_type: payload.assessment_type,
        duration_minutes: payload.duration_minutes,
        expires_after_days: payload.expires_after_days,
        self_attestable: payload.self_attestable,
    };

    let updated_step = state
        .db
        .update_training_step(step_id, &update_step)
        .map_err(|e| {
            // Logged, then converted. See update_tool: a blanket 500 tells the
            // caller the server broke when the row they named does not exist.
            tracing::warn!("update_training_step({step_id}) failed: {e}");
            ApiError::from(e)
        })?;

    Ok(Json(ApiResponse::success(updated_step)))
}

/// Delete a training step (Staff only)
async fn delete_training_step(
    State(state): State<AppState>,
    _staff: StaffUser,
    Path(step_id): Path<Uuid>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    // Check if any users have progress on this step
    let has_progress = state
        .db
        .has_user_progress_for_step(step_id)
        .map_err(|e| ApiError::from_db("Failed to check training step usage", e))?;

    if has_progress {
        return Err(ApiError::BadRequest(
            "Cannot delete training step with existing user progress".to_string(),
        ));
    }

    // Get step info for audit log before deletion
    let step = state
        .db
        .get_training_step_by_id(step_id)
        .map_err(|e| ApiError::from_db("Failed to get training step", e))?
        .ok_or_else(|| ApiError::NotFound("Training step not found".to_string()))?;

    state
        .db
        .delete_training_step(step_id)
        .map_err(|e| ApiError::from_db("Failed to delete training step", e))?;

    // Log the training step deletion to audit logs
    if let Err(e) = state
        .audit_logger
        .log_event(
            crate::models::AuditEventType::TrainingStepDeleted,
            None,
            Some(_staff.0.id),
            serde_json::json!({
                "tool_id": step.tool_id,
                "course": step.course,
                "step_id": step_id,
                "step_number": step.step_number,
                "step_name": step.step_name,
                "description": step.description
            }),
            Some(step_target(step.tool_id)),
            Some(format!("Training step '{}' deleted", step.step_name)),
        )
        .await
    {
        tracing::warn!("Failed to log training step deletion to audit: {}", e);
    }

    Ok(Json(ApiResponse::success(())))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateStepPositionRequest {
    pub step_number: i32,
}

/// Update a training step's position/order (Staff only)
async fn update_training_step_position(
    State(state): State<AppState>,
    _staff: StaffUser,
    Path(step_id): Path<Uuid>,
    Json(payload): Json<UpdateStepPositionRequest>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    state
        .db
        .update_training_step_position(step_id, payload.step_number)
        .map_err(|e| {
            // Logged, then converted. See update_tool: a blanket 500 tells the
            // caller the server broke when the row they named does not exist.
            tracing::warn!("update_training_step_position({step_id}) failed: {e}");
            ApiError::from(e)
        })?;

    Ok(Json(ApiResponse::success(())))
}

// ==================== PREREQUISITES MANAGEMENT ====================

/// Add a prerequisite to a training step (Staff only)
async fn add_prerequisite(
    State(state): State<AppState>,
    _staff: StaffUser,
    Path(step_id): Path<Uuid>,
    Json(prerequisite_step_id): Json<Uuid>,
) -> Result<Json<ApiResponse<TrainingPrerequisite>>, ApiError> {
    let new_prereq = NewTrainingPrerequisite {
        training_step_id: step_id,
        prerequisite_step_id,
    };

    let prerequisite = state
        .db
        .add_training_prerequisite(&new_prereq)
        .map_err(|e| {
            // Was a blanket 500. Naming a training step that does not exist is
            // the caller's mistake: Postgres rejects it on
            // training_prerequisites_training_step_id_fkey, and answering 500
            // told the caller the server had broken. `From` classifies a
            // foreign-key violation as a conflict, which is the truth.
            tracing::warn!("add_training_prerequisite({step_id}) failed: {e}");
            ApiError::from(e)
        })?;

    Ok(Json(ApiResponse::success(prerequisite)))
}

/// Get prerequisites for a training step
async fn get_prerequisites(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(step_id): Path<Uuid>,
) -> Result<Json<ApiResponse<Vec<TrainingStep>>>, ApiError> {
    let prerequisites = state
        .db
        .get_training_prerequisites(step_id)
        .map_err(|e| ApiError::from_db("Failed to get prerequisites", e))?;

    Ok(Json(ApiResponse::success(prerequisites)))
}

/// Remove a prerequisite (Staff only)
async fn remove_prerequisite(
    State(state): State<AppState>,
    _staff: StaffUser,
    Path(prereq_id): Path<Uuid>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    state
        .db
        .remove_training_prerequisite(prereq_id)
        .map_err(|e| ApiError::from_db("Failed to remove prerequisite", e))?;

    Ok(Json(ApiResponse::success(())))
}

// ==================== TOOL TRAINING OVERVIEW ====================

/// Get comprehensive training overview for a tool (current user)
async fn get_tool_training_overview(
    State(state): State<AppState>,
    user: AuthUser,
    Path(tool_id): Path<Uuid>,
) -> Result<Json<ApiResponse<ToolTrainingOverview>>, ApiError> {
    let overview = state
        .db
        .get_tool_training_overview(tool_id, user.0.id)
        .map_err(|e| {
            // Logged, then converted. A blanket 500 here told the caller the
            // server broke when the row they named simply does not exist.
            tracing::warn!("get_tool_training_overview({tool_id}) failed: {e}");
            ApiError::from(e)
        })?;

    Ok(Json(ApiResponse::success(overview)))
}

/// Get comprehensive training overview for a tool for the current user (explicit /me route)
async fn get_my_tool_training_overview(
    State(state): State<AppState>,
    user: AuthUser,
    Path(tool_id): Path<Uuid>,
) -> Result<Json<ApiResponse<ToolTrainingOverview>>, ApiError> {
    let overview = state
        .db
        .get_tool_training_overview(tool_id, user.0.id)
        .map_err(|e| {
            // Logged, then converted. A blanket 500 here told the caller the
            // server broke when the row they named simply does not exist.
            tracing::warn!("get_tool_training_overview({tool_id}) failed: {e}");
            ApiError::from(e)
        })?;

    Ok(Json(ApiResponse::success(overview)))
}

/// Get comprehensive training overview for a tool for a specific user
async fn get_user_tool_training_overview(
    State(state): State<AppState>,
    user: AuthUser,
    Path((tool_id, target_user_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<ApiResponse<ToolTrainingOverview>>, ApiError> {
    // Users can view their own overview, staff can view anyone's
    if user.0.id != target_user_id
        && !state
            .db
            .user_has_permission(user.0.id, "training.certify")
            .map_err(ApiError::from)?
    {
        return Err(ApiError::Forbidden(
            "Cannot view other users' training overview".to_string(),
        ));
    }

    let overview = state
        .db
        .get_tool_training_overview(tool_id, target_user_id)
        .map_err(|e| {
            // Logged, then converted. A blanket 500 here told the caller the
            // server broke when the row they named simply does not exist.
            tracing::warn!("get_tool_training_overview({tool_id}) failed: {e}");
            ApiError::from(e)
        })?;

    Ok(Json(ApiResponse::success(overview)))
}

/// The caller's own progress on the space's course (#295).
async fn get_my_space_course_overview(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<ApiResponse<crate::models::SpaceCourseOverview>>, ApiError> {
    let overview = state
        .db
        .space_course_overview(user.0.id)
        .map_err(|e| ApiError::from_db("Failed to load the space's course", e))?;
    Ok(Json(ApiResponse::success(overview)))
}

/// A member's progress on the space's course: their own, or anyone's for a
/// caller who may certify training -- the same rule as a tool's overview.
async fn get_user_space_course_overview(
    State(state): State<AppState>,
    user: AuthUser,
    Path(target_user_id): Path<Uuid>,
) -> Result<Json<ApiResponse<crate::models::SpaceCourseOverview>>, ApiError> {
    if user.0.id != target_user_id
        && !state
            .db
            .user_has_permission(user.0.id, "training.certify")
            .map_err(ApiError::from)?
    {
        return Err(ApiError::Forbidden(
            "Cannot view other users' training overview".to_string(),
        ));
    }
    if state
        .db
        .find_user_by_id(target_user_id)
        .map_err(ApiError::from)?
        .is_none()
    {
        return Err(ApiError::NotFound("User not found".to_string()));
    }
    let overview = state
        .db
        .space_course_overview(target_user_id)
        .map_err(|e| ApiError::from_db("Failed to load the space's course", e))?;
    Ok(Json(ApiResponse::success(overview)))
}

/// Get training steps for a tool with user progress
async fn get_tool_training_steps(
    State(state): State<AppState>,
    user: AuthUser,
    Path(tool_id): Path<Uuid>,
) -> Result<Json<ApiResponse<Vec<TrainingStepWithProgress>>>, ApiError> {
    let steps = state
        .db
        .get_tool_training_steps_with_progress(tool_id, user.0.id)
        .map_err(|e| ApiError::from_db("Failed to get training steps", e))?;

    Ok(Json(ApiResponse::success(steps)))
}

// ==================== TRAINING PROGRESS ====================

/// Get user's training progress across all tools
async fn get_user_training_progress(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<TrainingQuery>,
) -> Result<Json<ApiResponse<Vec<UserTrainingProgress>>>, ApiError> {
    let progress = state
        .db
        .get_user_training_progress(user.0.id, &query)
        .map_err(|e| ApiError::from_db("Failed to get training progress", e))?;

    Ok(Json(ApiResponse::success(progress)))
}

/// Get training progress for a specific user (Staff only, or own progress)
async fn get_user_training_progress_by_user(
    State(state): State<AppState>,
    user: AuthUser,
    Path(target_user_id): Path<Uuid>,
    Query(query): Query<TrainingQuery>,
) -> Result<Json<ApiResponse<Vec<UserTrainingProgress>>>, ApiError> {
    // Users can view their own progress, staff can view anyone's
    if user.0.id != target_user_id
        && !state
            .db
            .user_has_permission(user.0.id, "training.certify")
            .map_err(ApiError::from)?
    {
        return Err(ApiError::Forbidden(
            "Cannot view other users' training progress".to_string(),
        ));
    }

    let progress = state
        .db
        .get_user_training_progress(target_user_id, &query)
        .map_err(|e| ApiError::from_db("Failed to get training progress", e))?;

    Ok(Json(ApiResponse::success(progress)))
}

/// Get specific training progress record
async fn get_specific_progress(
    State(state): State<AppState>,
    user: AuthUser,
    Path((target_user_id, step_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<ApiResponse<Option<UserTrainingProgress>>>, ApiError> {
    // Users can view their own progress, staff can view anyone's
    if user.0.id != target_user_id
        && !state
            .db
            .user_has_permission(user.0.id, "training.certify")
            .map_err(ApiError::from)?
    {
        return Err(ApiError::Forbidden(
            "Cannot view other users' training progress".to_string(),
        ));
    }

    let progress = state
        .db
        .get_user_training_progress_for_step(target_user_id, step_id)
        .map_err(|e| ApiError::from_db("Failed to get training progress", e))?;

    Ok(Json(ApiResponse::success(progress)))
}

/// Update training progress (Staff only, or instructors for their sessions)
async fn update_training_progress(
    State(state): State<AppState>,
    user: AuthUser,
    Path((target_user_id, step_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<UpdateProgressRequest>,
) -> Result<Json<ApiResponse<UserTrainingProgress>>, ApiError> {
    // Check if user can update this progress
    let can_update = state
        .db
        .user_has_permission(user.0.id, "training.certify")
        .map_err(ApiError::from)?
        || state
            .db
            .is_certified_instructor(user.0.id, step_id)
            .map_err(|e| ApiError::from_db("Failed to check instructor status", e))?;

    if !can_update {
        return Err(ApiError::Forbidden(
            "Cannot update training progress".to_string(),
        ));
    }

    // #296: as in complete_training_session -- a signing step's progress is
    // the signatures' to set, and setting it by hand would record a signature
    // that was never made.
    let step = state
        .db
        .get_training_step_by_id(step_id)
        .map_err(|e| ApiError::from_db("Failed to load training step", e))?
        .ok_or_else(|| ApiError::NotFound("Training step not found".to_string()))?;
    if step.kind == crate::models::STEP_SIGNATURE {
        return Err(ApiError::BadRequest(
            "This step is completed by signing its documents".to_string(),
        ));
    }

    let update_progress = UpdateUserTrainingProgress {
        status: Some(payload.status),
        assessment_score: payload.assessment_score,
        notes: payload.notes,
        ..Default::default()
    };

    let updated_progress = state
        .db
        .update_user_training_progress(target_user_id, step_id, &update_progress)
        .map_err(|e| ApiError::from_db("Failed to update training progress", e))?;

    // A step completed, or taken back, may finish or undo onboarding (#297).
    crate::membership::after_onboarding_change(state.membership.as_ref(), Some(target_user_id));

    Ok(Json(ApiResponse::success(updated_progress)))
}

// ==================== TRAINING SESSIONS ====================

/// Start a training session
async fn start_training_session(
    State(state): State<AppState>,
    user: AuthUser,
    Path(target_user_id): Path<Uuid>,
    Json(payload): Json<StartTrainingRequest>,
) -> Result<Json<ApiResponse<UserTrainingProgress>>, ApiError> {
    // Users can start their own training; staff can start it for someone
    // else (instructor-led sessions).
    if user.0.id != target_user_id
        && !state
            .db
            .user_has_permission(user.0.id, "training.certify")
            .map_err(ApiError::from)?
    {
        return Err(ApiError::Forbidden(
            "Cannot start training for another user".to_string(),
        ));
    }

    // Prerequisites removed - all training steps are available by default
    // Users can start any training step without prerequisite validation

    let progress = state
        .db
        .start_training_session(target_user_id, &payload)
        .map_err(|e| ApiError::from_db("Failed to start training session", e))?;

    // Log the training session start to audit logs
    if let Err(e) = state
        .audit_logger
        .log_event(
            crate::models::AuditEventType::TrainingSessionStarted,
            // Subject is whose training it is; actor is who started it. They
            // differ for an instructor-led session, which is the whole reason
            // this endpoint takes a target user.
            Some(target_user_id),
            Some(user.0.id),
            serde_json::json!({
                "training_step_id": payload.training_step_id,
                "progress_id": progress.id,
                "started_by_user": user.0.id
            }),
            None,
            Some("Training session started".to_string()),
        )
        .await
    {
        tracing::warn!("Failed to log training session start to audit: {}", e);
    }

    Ok(Json(ApiResponse::success(progress)))
}

/// Complete a training session
async fn complete_training_session(
    State(state): State<AppState>,
    user: AuthUser,
    Path(target_user_id): Path<Uuid>,
    Json(payload): Json<CompleteTrainingRequest>,
) -> Result<Json<ApiResponse<UserTrainingProgress>>, ApiError> {
    // Loaded because the gate below turns on a property of the step, and
    // because a completion for a step that does not exist should say so rather
    // than surfacing as a failed UPDATE.
    //
    // `database::complete_training_session` loads the same row again for the
    // expiry and the acknowledged URL, so this is two reads of one row per
    // completion. Left as it is: threading the step down would put an argument
    // on that method purely to save a primary-key lookup on a path that runs
    // once per person per training step.
    let step = state
        .db
        .get_training_step_by_id(payload.training_step_id)
        .map_err(|e| ApiError::from_db("Failed to load training step", e))?
        .ok_or_else(|| ApiError::NotFound("Training step not found".to_string()))?;

    // Three gates, and deliberately not the same rule as start_training_session:
    //
    //   staff             -- may complete anyone's anything.
    //   instructor        -- certified for *this step*, so may sign off a trainee.
    //   self-attestation  -- the subject themselves, on a self-attestable step.
    //
    // The third is narrow on purpose, and every clause of it is load-bearing.
    // It applies only to the caller's own training, so it is not a route to
    // completing somebody else's. It applies only to a step that somebody with
    // staff rights marked self-attestable, so it is not available by default.
    // And a self-attestable step can never require an assessment
    // (reject_self_attestable_assessment), so this cannot become a member
    // certifying themselves as competent at a machine.
    //
    // Which authority a caller used does not change what the act *is*: a person
    // completing their own self-attestable step is attesting, whatever their
    // role, and is held to the attestation rules below.
    // #296: a signing step is completed by signing its documents and in no
    // other way -- not by staff, not by an instructor. Recording it here would
    // say someone signed who did not.
    if step.kind == crate::models::STEP_SIGNATURE {
        return Err(ApiError::BadRequest(
            "This step is completed by signing its documents".to_string(),
        ));
    }

    let is_self_attestation = step.self_attestable && user.0.id == target_user_id;
    let can_complete = state
        .db
        .user_has_permission(user.0.id, "training.certify")
        .map_err(ApiError::from)?
        || state
            .db
            .is_certified_instructor(user.0.id, payload.training_step_id)
            .map_err(|e| ApiError::from_db("Failed to check instructor status", e))?
        || is_self_attestation;

    if !can_complete {
        return Err(ApiError::Forbidden(
            "Cannot complete training session".to_string(),
        ));
    }

    if is_self_attestation {
        // Reading a document is not graded. Accepting a score here would let a
        // member post themselves a 100 on their own record.
        if payload.assessment_score.is_some() {
            return Err(ApiError::BadRequest(
                "A self-service confirmation cannot carry an assessment score".to_string(),
            ));
        }
        // Refused rather than silently overridden. `passed: false` on an
        // attestation has no meaning -- you either confirm you read it or you
        // do not send anything -- and quietly rewriting a caller's field is how
        // a record ends up saying something nobody submitted.
        if !payload.passed {
            return Err(ApiError::BadRequest(
                "A self-service confirmation cannot be recorded as not passed".to_string(),
            ));
        }
    }

    let progress = state
        .db
        .complete_training_session(target_user_id, &payload)
        .map_err(|e| ApiError::from_db("Failed to complete training session", e))?;

    // Two event types, because they are two different facts and a report that
    // cannot tell them apart is not worth producing. Subject and actor are
    // already separate fields on every audit row; an acknowledgment is the case
    // where they are the same person, and the URL is what makes the row mean
    // anything a year later.
    let (event, detail) = if is_self_attestation {
        (
            crate::models::AuditEventType::TrainingDocumentationAcknowledged,
            serde_json::json!({
                "summary": format!(
                    "Confirmed having read the documentation for: {}",
                    step.step_name
                ),
                "training_step_id": payload.training_step_id,
                "step_name": step.step_name.clone(),
                "acknowledged_materials_url": step.training_materials_url.clone(),
                "notes": payload.notes.clone(),
            }),
        )
    } else {
        (
            crate::models::AuditEventType::TrainingSessionCompleted,
            serde_json::json!({
                "summary": format!(
                    "Training session completed with status: {:?}",
                    payload.passed
                ),
                "training_step_id": payload.training_step_id,
                "instructor_id": user.0.id,
                "assessment_score": payload.assessment_score,
                "passed": payload.passed,
                "notes": payload.notes.clone()
            }),
        )
    };

    // The sentence goes in `event_data`, not in the last argument. That
    // argument is `user_agent`, and six other call sites in this file pass a
    // human summary to it -- so audit rows in this system carry
    // "Training step 'X' created" in the column that is supposed to say which
    // client made the request. A record kept in order to be produced later
    // should not have a field that says something untrue about the request, so
    // this call site does not join them. The other six are pinned by
    // checks/tests/audit_user_agent.rs rather than changed here.
    if let Err(e) = state
        .audit_logger
        .log_event(
            event,
            Some(target_user_id),
            Some(user.0.id),
            detail,
            None,
            None,
        )
        .await
    {
        tracing::warn!("Failed to log training session completion to audit: {}", e);
    }

    // A completed step may finish onboarding (#297), before the tools are told.
    crate::membership::after_onboarding_change(state.membership.as_ref(), Some(target_user_id));

    // Broadcast updated toolguard state to all devices
    crate::api::toolguard::broadcast_toolguard_state(&state).await;

    Ok(Json(ApiResponse::success(progress)))
}

// ==================== INSTRUCTOR CERTIFICATION ====================

/// Certify a user as instructor for a training step (Staff only)
async fn certify_instructor(
    State(state): State<AppState>,
    staff: StaffUser,
    Json(payload): Json<CertifyInstructorRequest>,
) -> Result<Json<ApiResponse<TrainingInstructor>>, ApiError> {
    let notes = payload.notes.clone();

    let new_instructor = NewTrainingInstructor {
        user_id: payload.user_id,
        training_step_id: payload.training_step_id,
        certified_by: staff.0.id,
        expires_at: payload.expires_at,
        notes: payload.notes,
    };

    let instructor = state
        .db
        .certify_instructor(&new_instructor)
        .map_err(|e| ApiError::from_db("Failed to certify instructor", e))?;

    // Log the instructor certification to audit logs
    if let Err(e) = state
        .audit_logger
        .log_event(
            crate::models::AuditEventType::InstructorCertified,
            Some(payload.user_id),
            Some(staff.0.id),
            serde_json::json!({
                "training_step_id": payload.training_step_id,
                "certified_user_id": payload.user_id,
                "expires_at": payload.expires_at,
                "notes": notes
            }),
            None,
            Some(format!("User certified as instructor")),
        )
        .await
    {
        tracing::warn!("Failed to log instructor certification to audit: {}", e);
    }

    Ok(Json(ApiResponse::success(instructor)))
}

/// Get all instructors with optional filtering
async fn get_instructors(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(query): Query<TrainingQuery>,
) -> Result<Json<ApiResponse<Vec<TrainingInstructor>>>, ApiError> {
    let instructors = state
        .db
        .get_training_instructors(&query)
        .map_err(|e| ApiError::from_db("Failed to get instructors", e))?;

    Ok(Json(ApiResponse::success(instructors)))
}

/// Revoke instructor certification (Staff only)
async fn revoke_instructor_certification(
    State(state): State<AppState>,
    _staff: StaffUser,
    Path(instructor_id): Path<Uuid>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    // Get instructor info for audit log before revocation
    state
        .db
        .revoke_instructor_certification(instructor_id)
        .map_err(|e| ApiError::from_db("Failed to revoke instructor certification", e))?;

    // Log the instructor revocation to audit logs
    if let Err(e) = state
        .audit_logger
        .log_event(
            crate::models::AuditEventType::InstructorRevoked,
            None,
            Some(_staff.0.id),
            serde_json::json!({
                "instructor_id": instructor_id,
            }),
            None,
            Some(format!("Instructor certification revoked")),
        )
        .await
    {
        tracing::warn!("Failed to log instructor revocation to audit: {}", e);
    }

    Ok(Json(ApiResponse::success(())))
}

// ==================== TOOL ACCESS VALIDATION ====================

/// Check if a specific user can access a tool (Staff only)
async fn check_tool_access(
    State(state): State<AppState>,
    _staff: StaffUser,
    Path((tool_id, user_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    // Billing-aware: when tool billing is on, the answer reflects affordability
    // + membership too, so it agrees with what the machine will do.
    let gate = state.tool_billing.as_ref().map(|s| s.gate());
    let can_access = state
        .db
        .can_access_tool(user_id, tool_id, gate.as_ref())
        .map_err(|e| {
            // See the note in update_tool. A tool or user that does not exist is
            // a 404, not a server fault.
            tracing::warn!("can_access_tool({user_id}, {tool_id}) failed: {e}");
            ApiError::from(e)
        })?;

    Ok(Json(ApiResponse::success(can_access)))
}

/// Check if the current user can access a tool
async fn check_my_tool_access(
    State(state): State<AppState>,
    user: AuthUser,
    Path(tool_id): Path<Uuid>,
) -> Result<Json<ApiResponse<bool>>, ApiError> {
    let gate = state.tool_billing.as_ref().map(|s| s.gate());
    let can_access = state
        .db
        .can_access_tool(user.0.id, tool_id, gate.as_ref())
        .map_err(|e| {
            // The sibling of check_tool_access, and it had the same blanket 500.
            // Converting one and not the other is how "the same request answers
            // differently depending on which endpoint you used" happens.
            tracing::warn!("can_access_tool({}, {tool_id}) failed: {e}", user.0.id);
            ApiError::from(e)
        })?;

    Ok(Json(ApiResponse::success(can_access)))
}

#[cfg(test)]
mod step_course_tests {
    use super::*;

    #[test]
    fn a_tool_step_needs_its_tool() {
        let tool = Uuid::new_v4();
        assert_eq!(step_course(Some(tool), None).unwrap(), (Some(tool), "tool"));
        assert_eq!(
            step_course(Some(tool), Some("tool")).unwrap(),
            (Some(tool), "tool")
        );
        assert!(step_course(None, None).is_err());
        assert!(step_course(None, Some("tool")).is_err());
    }

    #[test]
    fn a_space_step_has_no_tool() {
        assert_eq!(step_course(None, Some("space")).unwrap(), (None, "space"));
        assert!(step_course(Some(Uuid::new_v4()), Some("space")).is_err());
    }

    #[test]
    fn a_signing_step_is_never_self_service_or_assessed() {
        assert_eq!(
            step_kind(None, None, false, false).unwrap(),
            ("standard", "either")
        );
        assert_eq!(
            step_kind(Some("signature"), Some("typed"), false, false).unwrap(),
            ("signature", "typed")
        );
        assert!(step_kind(Some("signature"), None, true, false).is_err());
        assert!(step_kind(Some("signature"), None, false, true).is_err());
        assert!(step_kind(Some("standard"), None, true, false).is_ok());
        assert!(step_kind(Some("waiver"), None, false, false).is_err());
        assert!(step_kind(Some("signature"), Some("stamped"), false, false).is_err());
    }

    #[test]
    fn any_other_course_is_refused() {
        assert!(step_course(None, Some("door")).is_err());
        assert!(step_course(Some(Uuid::new_v4()), Some("Space")).is_err());
    }
}
