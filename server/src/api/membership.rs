//! Membership HTTP surface.
//!
//! Member self-service (read your own membership state) and admin operations
//! (status, manual reconcile, log a cash payment, view/adjust a member's
//! ledger). Every handler refuses when the module is disabled, mirroring the
//! doors `require_enabled` guard, so the routes exist unconditionally (the
//! structural checks expect a stable router shape) but do nothing when off.
//!
//! No card data is handled here: online payment goes through Stripe-hosted
//! Checkout/Portal (see `api::stripe`); this module deals only in ledger amounts
//! and the derived membership state.

use std::str::FromStr;

use axum::{
    extract::{Path, State},
    response::Json,
    routing::{get, post, put},
    Router,
};
use bigdecimal::BigDecimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    api::{errors::ApiError, responses::ApiResponse},
    auth::{AdminUser, AuthUser},
    membership::{plan_fields_error, plan_terms, MembershipCycleOutcome, MembershipService},
    models::{
        AuditEventType, LedgerEntryType, MembershipDuesOverride, MembershipLedgerEntry,
        MembershipPlan, MembershipSyncRun, NewAuditLog, NewMembershipDuesOverride,
        NewMembershipPlan, UpdateMembershipPlan,
    },
    AppState,
};

/// Refuse when the membership module is switched off in server config.
fn require_enabled(state: &AppState) -> Result<(), ApiError> {
    if !state.config_manager.get_config().membership.enabled {
        return Err(ApiError::Forbidden(
            "Membership module is disabled in server configuration".to_string(),
        ));
    }
    Ok(())
}

/// Enabled implies the service was wired at boot; a `None` here is a server
/// inconsistency the caller cannot fix -- hence 500, not 403.
fn service(state: &AppState) -> Result<std::sync::Arc<MembershipService>, ApiError> {
    state.membership.clone().ok_or_else(|| {
        ApiError::InternalServerError("Membership service is not running".to_string())
    })
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(get_membership))
        .route("/plans", get(list_member_plans))
}

/// Admin-only routes, nested under `/api/admin/membership`.
pub fn admin_routes() -> Router<AppState> {
    Router::new()
        .route("/status", get(admin_status))
        .route("/reconcile", post(admin_reconcile))
        .route("/payments", post(admin_log_payment))
        .route("/users/{id}/ledger", get(admin_user_ledger))
        .route("/users/{id}/next-due", post(admin_set_next_due))
        .route("/users/{id}/plan", put(admin_set_user_plan))
        .route(
            "/users/{id}/dues-override",
            get(admin_get_dues_override)
                .put(admin_set_dues_override)
                .delete(admin_remove_dues_override),
        )
        .route("/plans", get(admin_list_plans).post(admin_create_plan))
        .route(
            "/plans/{id}",
            put(admin_update_plan).delete(admin_delete_plan),
        )
        .route("/plans/{id}/archive", post(admin_archive_plan))
        .route("/plans/{id}/prices", put(admin_set_plan_prices))
        .route("/plans/{id}/roles", put(admin_set_plan_roles))
        .route(
            "/users/{id}/automation",
            get(admin_get_user_automation).put(admin_set_user_automation),
        )
        .route("/onboarding", get(admin_onboarding))
        .route("/onboarding/preview", get(admin_onboarding_preview))
        .route("/onboarding/launch", post(admin_onboarding_launch))
        .route("/proposals", get(admin_list_proposals))
        .route("/proposals/{id}/apply", post(admin_apply_proposal))
        .route("/proposals/{id}/dismiss", post(admin_dismiss_proposal))
        .route(
            "/automation",
            get(admin_get_automation).put(admin_set_automation),
        )
}

/// A member's own view of their membership.
#[derive(Debug, Serialize)]
pub struct MembershipView {
    /// Whether the member has an active membership clock (enrolled in dues).
    pub enrolled: bool,
    /// Whether their role is currently at or above the member role.
    pub is_member: bool,
    /// Current ledger balance, formatted to two places.
    pub balance: String,
    pub currency: String,
    /// Next dues anniversary, if enrolled.
    pub next_due_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Whether they have a live Stripe subscription (so the SPA can offer
    /// "manage" via the Billing Portal).
    pub has_subscription: bool,
    /// Display label for the member's plan (#270).
    pub plan_name: String,
    /// The plan they are on, and how often its dues fall due (#275).
    pub plan_id: Uuid,
    pub due_period: String,
    /// What this member owes per period now, to two places (#272): their
    /// plan's dues, or their own override's. "0.00" when exempt.
    pub due_amount: String,
    /// Whether they are exempt from dues now (#272).
    pub dues_exempt: bool,
    /// Whether the onboarding gate holds them (#297, #298): paid up, at the
    /// onboarding tier, with their door access waiting on the space's course.
    /// What the home page's prompt asks.
    pub onboarding_waiting: bool,
    /// The deadline they are working to, when the onboarding launch gave
    /// them grace (#299): their access stands until then.
    pub onboarding_deadline: Option<chrono::DateTime<chrono::Utc>>,
}

/// GET /api/membership -- the authenticated member's own state.
async fn get_membership(
    user: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<MembershipView>>, ApiError> {
    require_enabled(&state)?;
    let cfg = state.config_manager.get_config();
    let u = &user.0;
    let balance = state.db.user_balance(u.id).map_err(ApiError::from)?;
    let is_member = state
        .db
        .user_has_permission(u.id, "member.access")
        .map_err(ApiError::from)?;
    let terms = plan_terms(
        &state
            .db
            .membership_plan_of(u.membership_plan_id)
            .map_err(ApiError::from)?,
        &cfg.membership,
    );
    let live = state
        .db
        .live_dues_override(u.id)
        .map_err(ApiError::from)?
        .map(|o| o.live());
    let now = chrono::Utc::now();
    let due = crate::membership_dues::dues_for_period(&terms.due, live.as_ref(), now);
    let dues_exempt = live
        .as_ref()
        .is_some_and(|o| o.applies_at(now) && o.amount.is_none());
    let onboarding_waiting = crate::membership::onboarding_waiting(&state.db, &cfg.membership, u)
        .map_err(ApiError::from)?;
    let onboarding_deadline = crate::membership::onboarding_deadline(&state.db, &cfg.membership, u)
        .map_err(ApiError::from)?;
    Ok(Json(ApiResponse::success(MembershipView {
        onboarding_waiting,
        onboarding_deadline,
        enrolled: u.membership_next_due_at.is_some(),
        is_member,
        balance: balance.with_scale(2).to_string(),
        currency: cfg.membership.currency.clone(),
        next_due_at: u.membership_next_due_at,
        has_subscription: state
            .db
            .user_has_stripe_subscription(u.id)
            .map_err(ApiError::from)?,
        plan_id: terms.plan_id,
        due_period: crate::membership_plans::period_as_str(terms.period).to_string(),
        plan_name: terms.name,
        due_amount: crate::membership_dues::money(&due),
        dues_exempt,
    })))
}

/// The admin's view of the module.
#[derive(Debug, Serialize)]
pub struct MembershipAdminStatus {
    pub enabled: bool,
    pub stripe_enabled: bool,
    pub enrolled_count: usize,
    pub recent_runs: Vec<MembershipSyncRun>,
}

/// GET /api/admin/membership/status
async fn admin_status(
    _admin: AdminUser,
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<MembershipAdminStatus>>, ApiError> {
    require_enabled(&state)?;
    let enrolled_count = state.db.enrolled_users().map_err(ApiError::from)?.len();
    let recent_runs = state
        .db
        .latest_membership_sync_runs(20)
        .map_err(ApiError::from)?;
    Ok(Json(ApiResponse::success(MembershipAdminStatus {
        enabled: true,
        stripe_enabled: state.config_manager.get_config().stripe.enabled,
        enrolled_count,
        recent_runs,
    })))
}

/// One member the onboarding gate holds, as the admin list shows them (#298).
#[derive(Debug, Serialize)]
pub struct OnboardingWaiting {
    pub user_id: Uuid,
    pub full_name: String,
    pub email: String,
    /// When the gate first held them: when they paid, or were set to the
    /// onboarding tier.
    pub held_since: chrono::DateTime<chrono::Utc>,
    pub last_reminded_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Emails sent so far, the first included.
    pub emails_sent: i32,
    /// Whole days since `held_since`.
    pub days_waiting: i64,
    /// The launch's grace deadline, for an existing member given one (#299).
    pub deadline: Option<chrono::DateTime<chrono::Utc>>,
}

/// The onboarding settings an admin needs beside the list (#298).
#[derive(Debug, Serialize)]
pub struct OnboardingStatus {
    pub required: bool,
    pub emails: bool,
    pub reminder_days: u32,
    pub reminder_max: u32,
    pub waiting: Vec<OnboardingWaiting>,
}

/// GET /api/admin/membership/onboarding -- who the onboarding gate holds,
/// longest-waiting first, and whether it is on and emailing (#298).
async fn admin_onboarding(
    _admin: AdminUser,
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<OnboardingStatus>>, ApiError> {
    require_enabled(&state)?;
    let cfg = state.config_manager.get_config().membership;
    let now = chrono::Utc::now();
    let mut waiting = Vec::new();
    for (user, held_since, last, sent) in state.db.onboarding_waiting().map_err(ApiError::from)? {
        let deadline = state
            .db
            .onboarding_grace_deadline(user.id)
            .map_err(ApiError::from)?;
        waiting.push(OnboardingWaiting {
            user_id: user.id,
            full_name: user.full_name,
            email: user.email,
            held_since,
            last_reminded_at: last,
            emails_sent: sent,
            days_waiting: (now - held_since).num_days(),
            deadline,
        });
    }
    Ok(Json(ApiResponse::success(OnboardingStatus {
        required: cfg.onboarding_required,
        emails: cfg.onboarding_emails,
        reminder_days: cfg.onboarding_reminder_days,
        reminder_max: cfg.onboarding_reminder_max,
        waiting,
    })))
}

#[derive(Debug, Deserialize)]
pub struct OnboardingLaunchRequest {
    /// Count and change nothing. Defaults to true, so a request that forgets
    /// to say is a dry run, not a launch.
    #[serde(default = "default_true")]
    pub dry_run: bool,
}

fn default_true() -> bool {
    true
}

/// POST /api/admin/membership/onboarding/launch -- give the members there are
/// now their grace period (#299), or, as a dry run, say how many it would.
/// Refused while the space has no course, which nobody could finish.
async fn admin_onboarding_launch(
    admin: AdminUser,
    State(state): State<AppState>,
    Json(req): Json<OnboardingLaunchRequest>,
) -> Result<Json<ApiResponse<crate::membership::OnboardingLaunch>>, ApiError> {
    require_enabled(&state)?;
    if !state.db.space_course_has_steps().map_err(ApiError::from)? {
        return Err(ApiError::BadRequest(
            "The space has no onboarding course yet: add its steps (the waiver) first".to_string(),
        ));
    }
    let report = service(&state)?
        .launch_onboarding(req.dry_run, admin.0.id)
        .map_err(ApiError::from)?;
    Ok(Json(ApiResponse::success(report)))
}

/// GET /api/admin/membership/onboarding/preview -- the first email and the
/// first reminder exactly as they would be sent (#298), so they can be read
/// before onboarding mail is turned on.
async fn admin_onboarding_preview(
    _admin: AdminUser,
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<Vec<crate::onboarding::MailPreview>>>, ApiError> {
    require_enabled(&state)?;
    Ok(Json(ApiResponse::success(crate::onboarding::previews(
        &state.config_manager.get_config(),
    ))))
}

/// POST /api/admin/membership/reconcile -- run a renewal cycle now.
async fn admin_reconcile(
    _admin: AdminUser,
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<MembershipCycleOutcome>>, ApiError> {
    require_enabled(&state)?;
    let svc = service(&state)?;
    let outcome = svc.run_cycle().await;
    Ok(Json(ApiResponse::success(outcome)))
}

/// Request to log an off-Stripe payment (or a correction) as a ledger entry.
#[derive(Debug, Deserialize)]
pub struct LogPaymentRequest {
    pub user_id: Uuid,
    /// Decimal amount, e.g. "25.00". Signed: an adjustment may be negative.
    pub amount: String,
    /// "cash_payment" (default) or "adjustment".
    #[serde(default)]
    pub entry_type: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct LogPaymentResponse {
    /// Whether a new ledger entry was posted (false only on a no-op).
    pub posted: bool,
    /// The member's balance after the entry.
    pub balance: String,
}

/// POST /api/admin/membership/payments -- record a cash payment or adjustment.
///
/// Modeled on the `create_link` admin-insert pattern: validate, write, audit
/// with the admin as actor. This is the accountability record for money taken
/// outside Stripe; the amount is stored, card data never is (there is none).
async fn admin_log_payment(
    admin: AdminUser,
    State(state): State<AppState>,
    Json(req): Json<LogPaymentRequest>,
) -> Result<Json<ApiResponse<LogPaymentResponse>>, ApiError> {
    require_enabled(&state)?;
    let svc = service(&state)?;

    let amount = BigDecimal::from_str(req.amount.trim())
        .map_err(|_| ApiError::BadRequest(format!("amount {:?} is not a decimal", req.amount)))?;
    if amount == BigDecimal::from(0) {
        return Err(ApiError::BadRequest("amount must not be zero".to_string()));
    }
    let entry_type = match req.entry_type.as_deref() {
        None | Some("cash_payment") => LedgerEntryType::CashPayment,
        Some("adjustment") => LedgerEntryType::Adjustment,
        Some(other) => {
            return Err(ApiError::BadRequest(format!(
                "entry_type {other:?} must be cash_payment or adjustment"
            )))
        }
    };

    let user = state
        .db
        .find_user_by_id(req.user_id)
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::NotFound("User not found".to_string()))?;

    let posted = svc
        .record_credit(
            &user,
            entry_type.clone(),
            amount.clone(),
            None,
            req.description.clone(),
            Some(admin.0.id),
        )
        .map_err(ApiError::from)?;

    let log = NewAuditLog {
        event_type: AuditEventType::MembershipPaymentRecorded
            .as_str()
            .to_string(),
        user_id: Some(user.id),
        actor_id: Some(admin.0.id),
        event_data: serde_json::json!({
            "amount": amount.with_scale(2).to_string(),
            "entry_type": entry_type.as_str(),
            "description": req.description,
        }),
        ip_address: None,
        user_agent: None,
    };
    if let Err(e) = state.db.create_audit_log(&log) {
        tracing::error!("Failed to write membership payment audit: {e}");
    }

    let balance = state.db.user_balance(user.id).map_err(ApiError::from)?;
    Ok(Json(ApiResponse::success(LogPaymentResponse {
        posted,
        balance: balance.with_scale(2).to_string(),
    })))
}

/// GET /api/admin/membership/users/{id}/ledger -- a member's ledger, newest first.
async fn admin_user_ledger(
    _admin: AdminUser,
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
) -> Result<Json<ApiResponse<Vec<MembershipLedgerEntry>>>, ApiError> {
    require_enabled(&state)?;
    let entries = state
        .db
        .list_user_ledger(user_id, 200)
        .map_err(ApiError::from)?;
    Ok(Json(ApiResponse::success(entries)))
}

/// Request to set (or clear) a member's next-due anniversary.
#[derive(Debug, Deserialize)]
pub struct SetNextDueRequest {
    /// `null` un-enrolls the member (ends their membership clock).
    pub next_due_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// POST /api/admin/membership/users/{id}/next-due -- correct a renewal date.
///
/// A real admin capability (fix a member's renewal anchor, or un-enroll them)
/// that also lets the e2e battery drive a deterministic past-due state.
async fn admin_set_next_due(
    _admin: AdminUser,
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
    Json(req): Json<SetNextDueRequest>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    require_enabled(&state)?;
    state
        .db
        .set_membership_next_due(user_id, req.next_due_at)
        .map_err(ApiError::from)?;
    Ok(Json(ApiResponse::success(())))
}

// ── Plans as a member sees them (#275) ──────────────────────────────────────

/// A plan a member may look at: theirs, or one they could subscribe to.
#[derive(Debug, Serialize)]
pub struct MemberPlanView {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    /// The plan's dues per period, to two places. Not the member's own
    /// override: that is on `GET /api/membership`.
    pub due_amount: String,
    pub due_period: String,
    /// The plan this member is on.
    pub mine: bool,
    /// Whether a checkout for it can be started: it has a Stripe price.
    pub can_subscribe: bool,
}

/// GET /api/membership/plans -- the member's own plan and the plans they
/// could take up, the default first.
///
/// A plan that is not offered is listed only to a member who is on it, so a
/// grandfathered or hardship rate is not advertised to anyone else.
async fn list_member_plans(
    user: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<Vec<MemberPlanView>>>, ApiError> {
    require_enabled(&state)?;
    let cfg = state.config_manager.get_config().membership;
    let own = state
        .db
        .membership_plan_of(user.0.membership_plan_id)
        .map_err(ApiError::from)?;
    let prices = price_map(&state)?;
    let plans = state.db.list_membership_plans().map_err(ApiError::from)?;
    Ok(Json(ApiResponse::success(
        plans
            .iter()
            .filter_map(|p| {
                let mine = p.id == own.id;
                let can_subscribe = prices.checkout_price(p.id).is_some();
                if !crate::membership_plans::member_may_see(
                    mine,
                    p.offered,
                    p.archived_at.is_some(),
                    can_subscribe,
                ) {
                    return None;
                }
                let terms = plan_terms(p, &cfg);
                Some(MemberPlanView {
                    id: p.id,
                    name: terms.name,
                    description: p.description.clone(),
                    due_amount: crate::membership_dues::money(&terms.due),
                    due_period: crate::membership_plans::period_as_str(terms.period).to_string(),
                    mine,
                    can_subscribe,
                })
            })
            .collect(),
    )))
}

// ── Per-member dues overrides (#272) ────────────────────────────────────────

/// One override as an admin sees it.
#[derive(Debug, Serialize)]
pub struct DuesOverrideView {
    pub id: Uuid,
    /// "amount" or "exempt".
    pub kind: String,
    /// Dues per period, to two places; `null` for an exemption.
    pub amount: Option<String>,
    pub reason: String,
    pub set_by: Option<Uuid>,
    pub ends_at: Option<chrono::DateTime<chrono::Utc>>,
    pub revoked_at: Option<chrono::DateTime<chrono::Utc>>,
    pub revoked_by: Option<Uuid>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

impl From<&MembershipDuesOverride> for DuesOverrideView {
    fn from(o: &MembershipDuesOverride) -> Self {
        DuesOverrideView {
            id: o.id,
            kind: o.kind.clone(),
            amount: o.amount.as_ref().map(|a| a.with_scale(2).to_string()),
            reason: o.reason.clone(),
            set_by: o.set_by,
            ends_at: o.ends_at,
            revoked_at: o.revoked_at,
            revoked_by: o.revoked_by,
            created_at: o.created_at,
        }
    }
}

/// A member's dues as they stand: the override in force, what they owe, and
/// every override they have had.
#[derive(Debug, Serialize)]
pub struct UserDuesView {
    /// The plan they are on, for the admin user page (#274).
    pub plan_id: Uuid,
    pub plan_name: String,
    /// Whether a dues clock is running, and when it next falls due.
    pub enrolled: bool,
    pub next_due_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Ledger balance, to two places.
    pub balance: String,
    /// The override that applies now. `null` when there is none, or when the
    /// one on record has ended.
    pub in_force: Option<DuesOverrideView>,
    /// What their plan charges per period, to two places.
    pub plan_due_amount: String,
    /// What they owe per period now, to two places. "0.00" when exempt.
    pub due_amount: String,
    pub exempt: bool,
    /// Newest first, the revoked and the ended included.
    pub history: Vec<DuesOverrideView>,
}

fn user_dues_view(state: &AppState, user: &crate::models::User) -> Result<UserDuesView, ApiError> {
    let cfg = state.config_manager.get_config().membership;
    let terms = plan_terms(
        &state
            .db
            .membership_plan_of(user.membership_plan_id)
            .map_err(ApiError::from)?,
        &cfg,
    );
    // Re-read: a set or a removal may just have enrolled them.
    let user = &find_member(state, user.id)?;
    let balance = state.db.user_balance(user.id).map_err(ApiError::from)?;
    let now = chrono::Utc::now();
    let history = state
        .db
        .list_dues_overrides(user.id)
        .map_err(ApiError::from)?;
    let in_force = history
        .iter()
        .find(|o| o.revoked_at.is_none() && o.live().applies_at(now));
    let live = in_force.map(|o| o.live());
    let due = crate::membership_dues::dues_for_period(&terms.due, live.as_ref(), now);
    Ok(UserDuesView {
        plan_id: terms.plan_id,
        plan_name: terms.name.clone(),
        enrolled: user.membership_next_due_at.is_some(),
        next_due_at: user.membership_next_due_at,
        balance: crate::membership_dues::money(&balance),
        in_force: in_force.map(DuesOverrideView::from),
        plan_due_amount: crate::membership_dues::money(&terms.due),
        due_amount: crate::membership_dues::money(&due),
        exempt: live.as_ref().is_some_and(|o| o.amount.is_none()),
        history: history.iter().map(DuesOverrideView::from).collect(),
    })
}

fn find_member(state: &AppState, user_id: Uuid) -> Result<crate::models::User, ApiError> {
    state
        .db
        .find_user_by_id(user_id)
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::NotFound("User not found".to_string()))
}

/// GET /api/admin/membership/users/{id}/dues-override -- a member's dues.
async fn admin_get_dues_override(
    _admin: AdminUser,
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
) -> Result<Json<ApiResponse<UserDuesView>>, ApiError> {
    require_enabled(&state)?;
    let user = find_member(&state, user_id)?;
    Ok(Json(ApiResponse::success(user_dues_view(&state, &user)?)))
}

#[derive(Debug, Deserialize)]
pub struct SetDuesOverrideRequest {
    /// "amount" or "exempt".
    pub kind: String,
    /// Decimal dues per period, for kind "amount". Greater than zero.
    pub amount: Option<String>,
    /// Why. Required: this is a decision about one person.
    pub reason: String,
    /// When it stops applying; left out, until someone removes it.
    pub ends_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// PUT /api/admin/membership/users/{id}/dues-override -- set a member's
/// override, replacing any they have.
///
/// Nothing is charged or refunded now, and the renewal date does not move:
/// the override decides what each period from here costs. Someone not
/// enrolled whose balance already covers what they now owe -- always, for an
/// exemption -- is enrolled at once.
async fn admin_set_dues_override(
    admin: AdminUser,
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
    Json(req): Json<SetDuesOverrideRequest>,
) -> Result<Json<ApiResponse<UserDuesView>>, ApiError> {
    require_enabled(&state)?;
    let user = find_member(&state, user_id)?;
    if let Some(why) = crate::membership_dues::override_fields_error(
        &req.kind,
        req.amount.as_deref(),
        &req.reason,
        req.ends_at,
        chrono::Utc::now(),
    ) {
        return Err(ApiError::BadRequest(why));
    }
    let amount = match req.amount.as_deref() {
        Some(raw) => Some(
            BigDecimal::from_str(raw.trim())
                .map_err(|_| ApiError::BadRequest("amount is not a decimal amount".to_string()))?,
        ),
        None => None,
    };
    let svc = service(&state)?;
    let before = state
        .db
        .live_dues_override(user.id)
        .map_err(ApiError::from)?;
    let set = state
        .db
        .set_dues_override(&NewMembershipDuesOverride {
            user_id: user.id,
            kind: req.kind,
            amount,
            reason: req.reason.trim().to_string(),
            set_by: Some(admin.0.id),
            ends_at: req.ends_at,
        })
        .map_err(ApiError::from)?;
    svc.start_if_covered(user.id).map_err(ApiError::from)?;

    dues_override_audit(
        &state,
        AuditEventType::MembershipDuesOverrideSet,
        user.id,
        admin.0.id,
        serde_json::json!({
            "override": DuesOverrideView::from(&set),
            "replaced": before.as_ref().map(DuesOverrideView::from),
        }),
    );
    Ok(Json(ApiResponse::success(user_dues_view(&state, &user)?)))
}

/// DELETE /api/admin/membership/users/{id}/dues-override -- remove a member's
/// override. They owe their plan's dues from their next renewal; nothing is
/// charged now.
async fn admin_remove_dues_override(
    admin: AdminUser,
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
) -> Result<Json<ApiResponse<UserDuesView>>, ApiError> {
    require_enabled(&state)?;
    let user = find_member(&state, user_id)?;
    let removed = state
        .db
        .revoke_dues_override(user.id, Some(admin.0.id))
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::NotFound("This member has no dues override".to_string()))?;
    dues_override_audit(
        &state,
        AuditEventType::MembershipDuesOverrideRemoved,
        user.id,
        admin.0.id,
        serde_json::json!({ "override": DuesOverrideView::from(&removed) }),
    );
    Ok(Json(ApiResponse::success(user_dues_view(&state, &user)?)))
}

fn dues_override_audit(
    state: &AppState,
    event: AuditEventType,
    user_id: Uuid,
    admin: Uuid,
    data: serde_json::Value,
) {
    let log = NewAuditLog {
        event_type: event.as_str().to_string(),
        user_id: Some(user_id),
        actor_id: Some(admin),
        event_data: data,
        ip_address: None,
        user_agent: None,
    };
    if let Err(e) = state.db.create_audit_log(&log) {
        tracing::error!("Failed to write dues override audit: {e}");
    }
}

// ── Membership plans (#270) ─────────────────────────────────────────────────

/// A plan as an admin sees it: its terms as they apply (the default plan's are
/// the configuration's), and who is on it.
#[derive(Debug, Serialize)]
pub struct PlanView {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    /// Dues per period, to two places.
    pub due_amount: String,
    /// "monthly", "quarterly" or "yearly".
    pub due_period: String,
    /// The tier a paid-up member on this plan holds (#271).
    pub member_role: String,
    pub lapsed_role: String,
    pub offered: bool,
    /// The plan `[membership]` describes. Its terms are edited there.
    pub is_default: bool,
    pub archived: bool,
    /// Members on this plan with a running dues clock.
    pub enrolled: usize,
    /// Accounts put on this plan by name, enrolled or not. Always 0 for the
    /// default, which is where an account with no plan is.
    pub assigned: usize,
    /// Members not enrolled whom the ledger once charged dues (#274): a
    /// membership that ended. `enrolled` is the count in good standing.
    pub lapsed: usize,
    /// Members with an exemption in force (#274).
    pub exempt: usize,
    /// Members with an amount override in force (#274).
    pub overridden: usize,
    /// The Stripe prices that mean this plan (#273).
    pub prices: Vec<PlanPriceView>,
    /// The price a new checkout for this plan sells; `null` when it has none
    /// and so cannot be subscribed to.
    pub checkout_price: Option<String>,
    /// The roles an enrolled member on this plan holds besides the tier
    /// (#271), by name.
    pub extra_roles: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct PlanPriceView {
    pub price_id: String,
    pub is_checkout: bool,
    /// `stripe.price_id` in the server configuration: the default plan's
    /// checkout price, edited there.
    pub from_config: bool,
}

fn plan_view(
    state: &AppState,
    plan: &MembershipPlan,
    population: &[(Option<Uuid>, bool)],
    prices: &crate::membership_prices::PriceMap,
    standing: &std::collections::HashMap<Uuid, crate::membership_plans::Standing>,
    roles: &std::collections::HashMap<Uuid, Vec<(Uuid, String)>>,
) -> PlanView {
    let stand = standing.get(&plan.id).copied().unwrap_or_default();
    let terms = plan_terms(plan, &state.config_manager.get_config().membership);
    let on_plan = |p: &Option<Uuid>| match p {
        Some(id) => *id == plan.id,
        None => plan.is_default,
    };
    PlanView {
        id: plan.id,
        name: terms.name,
        description: plan.description.clone(),
        due_amount: terms.due.with_scale(2).to_string(),
        due_period: crate::membership_plans::period_as_str(terms.period).to_string(),
        member_role: terms.member_role,
        lapsed_role: terms.lapsed_role,
        offered: plan.offered,
        is_default: plan.is_default,
        archived: plan.archived_at.is_some(),
        enrolled: population
            .iter()
            .filter(|(p, enrolled)| *enrolled && on_plan(p))
            .count(),
        assigned: population
            .iter()
            .filter(|(p, _)| *p == Some(plan.id))
            .count(),
        lapsed: stand.lapsed,
        exempt: stand.exempt,
        overridden: stand.overridden,
        prices: prices
            .prices_of(plan.id)
            .into_iter()
            .map(|(price_id, is_checkout)| PlanPriceView {
                from_config: plan.is_default && price_id == prices.config_price,
                price_id,
                is_checkout,
            })
            .collect(),
        checkout_price: prices.checkout_price(plan.id),
        extra_roles: roles
            .get(&plan.id)
            .map(|r| r.iter().map(|(_, name)| name.clone()).collect())
            .unwrap_or_default(),
    }
}

fn price_map(state: &AppState) -> Result<crate::membership_prices::PriceMap, ApiError> {
    crate::membership::price_map(
        &state.db,
        &state.config_manager.get_config().stripe.price_id,
    )
    .map_err(ApiError::from)
}

fn one_plan_view(state: &AppState, plan: &MembershipPlan) -> Result<PlanView, ApiError> {
    let population = state
        .db
        .membership_plan_population()
        .map_err(ApiError::from)?;
    Ok(plan_view(
        state,
        plan,
        &population,
        &price_map(state)?,
        &standing_by_plan(state)?,
        &state.db.membership_plan_roles().map_err(ApiError::from)?,
    ))
}

/// Every plan's members by standing (#274): lapsed, exempt, on an override.
fn standing_by_plan(
    state: &AppState,
) -> Result<std::collections::HashMap<Uuid, crate::membership_plans::Standing>, ApiError> {
    let now = chrono::Utc::now();
    let mut exempt = std::collections::HashSet::new();
    let mut overridden = std::collections::HashSet::new();
    for o in state.db.all_live_dues_overrides().map_err(ApiError::from)? {
        if o.live().applies_at(now) {
            if o.amount.is_some() {
                overridden.insert(o.user_id);
            } else {
                exempt.insert(o.user_id);
            }
        }
    }
    Ok(crate::membership_plans::plan_standing(
        &state.db.membership_members().map_err(ApiError::from)?,
        state
            .db
            .default_membership_plan()
            .map_err(ApiError::from)?
            .id,
        &state.db.users_ever_charged_dues().map_err(ApiError::from)?,
        &exempt,
        &overridden,
    ))
}

fn plan_audit(
    state: &AppState,
    admin: Uuid,
    action: &str,
    plan: &PlanView,
    before: Option<&PlanView>,
) {
    plan_audit_with(state, admin, action, plan, before, &[]);
}

/// As `plan_audit`, naming the members whose tier the edit moved (#271).
fn plan_audit_with(
    state: &AppState,
    admin: Uuid,
    action: &str,
    plan: &PlanView,
    before: Option<&PlanView>,
    retiered: &[Uuid],
) {
    let log = NewAuditLog {
        event_type: AuditEventType::MembershipPlanChanged.as_str().to_string(),
        user_id: None,
        actor_id: Some(admin),
        event_data: serde_json::json!({
            "action": action,
            "plan_id": plan.id,
            "plan": plan,
            "before": before,
            "members_retiered": retiered,
        }),
        ip_address: None,
        user_agent: None,
    };
    if let Err(e) = state.db.create_audit_log(&log) {
        tracing::error!("Failed to write membership plan audit: {e}");
    }
}

fn find_plan(state: &AppState, plan_id: Uuid) -> Result<MembershipPlan, ApiError> {
    state
        .db
        .membership_plan(plan_id)
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::NotFound("No such membership plan".to_string()))
}

/// A plan's name must not collide with another's -- including the default's,
/// whose name is the configuration's and so is not in the unique index.
fn refuse_taken_name(state: &AppState, name: &str, except: Option<Uuid>) -> Result<(), ApiError> {
    let cfg = state.config_manager.get_config().membership;
    for other in state.db.list_membership_plans().map_err(ApiError::from)? {
        if Some(other.id) == except {
            continue;
        }
        if plan_terms(&other, &cfg).name.trim().to_lowercase() == name.trim().to_lowercase() {
            return Err(ApiError::Conflict(format!(
                "There is already a membership plan called {:?}",
                name.trim()
            )));
        }
    }
    Ok(())
}

/// GET /api/admin/membership/plans -- every plan, the default first.
async fn admin_list_plans(
    _admin: AdminUser,
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<Vec<PlanView>>>, ApiError> {
    require_enabled(&state)?;
    let plans = state.db.list_membership_plans().map_err(ApiError::from)?;
    let population = state
        .db
        .membership_plan_population()
        .map_err(ApiError::from)?;
    let prices = price_map(&state)?;
    let standing = standing_by_plan(&state)?;
    let roles = state.db.membership_plan_roles().map_err(ApiError::from)?;
    Ok(Json(ApiResponse::success(
        plans
            .iter()
            .map(|p| plan_view(&state, p, &population, &prices, &standing, &roles))
            .collect(),
    )))
}

#[derive(Debug, Deserialize)]
pub struct CreatePlanRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Decimal amount per period, e.g. "20.00". Greater than zero.
    pub due_amount: String,
    /// "monthly", "quarterly" or "yearly".
    pub due_period: String,
    /// Tier role a paid-up member holds: historical or active, never higher.
    /// Left out, it is the configured `membership.member_role`.
    pub member_role: Option<String>,
    /// Tier role a member drops to on lapse; below the plan's member role.
    pub lapsed_role: String,
    #[serde(default)]
    pub offered: bool,
}

/// POST /api/admin/membership/plans -- create a plan.
async fn admin_create_plan(
    admin: AdminUser,
    State(state): State<AppState>,
    Json(req): Json<CreatePlanRequest>,
) -> Result<Json<ApiResponse<PlanView>>, ApiError> {
    require_enabled(&state)?;
    let member_role = req
        .member_role
        .clone()
        .unwrap_or_else(|| state.config_manager.get_config().membership.member_role);
    if let Some(why) = plan_fields_error(
        &state.db.rbac(),
        &req.name,
        &req.due_amount,
        &req.due_period,
        &member_role,
        &req.lapsed_role,
    ) {
        return Err(ApiError::BadRequest(why));
    }
    refuse_taken_name(&state, &req.name, None)?;
    let due = BigDecimal::from_str(req.due_amount.trim())
        .map_err(|_| ApiError::BadRequest("due_amount is not a decimal amount".to_string()))?;
    let plan = state
        .db
        .create_membership_plan(&NewMembershipPlan {
            name: req.name.trim().to_string(),
            description: req.description.trim().to_string(),
            due_amount: due,
            due_period: req.due_period,
            lapsed_role: req.lapsed_role,
            offered: req.offered,
            member_role,
        })
        .map_err(ApiError::from)?;
    let view = one_plan_view(&state, &plan)?;
    plan_audit(&state, admin.0.id, "created", &view, None);
    Ok(Json(ApiResponse::success(view)))
}

#[derive(Debug, Deserialize)]
pub struct SetPlanPricesRequest {
    /// Every Stripe price that means this plan. Replaces the recorded set.
    pub prices: Vec<String>,
    /// The one of them a new checkout sells; left out, the plan cannot be
    /// subscribed to. Not for the default plan, whose checkout price is
    /// `stripe.price_id`.
    pub checkout_price: Option<String>,
}

/// PUT /api/admin/membership/plans/{id}/prices -- say which Stripe prices
/// mean this plan (#273).
///
/// A price belongs to at most one plan. Members already subscribed on a price
/// are not moved by this: their plan follows at their next invoice or
/// subscription change.
async fn admin_set_plan_prices(
    admin: AdminUser,
    State(state): State<AppState>,
    Path(plan_id): Path<Uuid>,
    Json(req): Json<SetPlanPricesRequest>,
) -> Result<Json<ApiResponse<PlanView>>, ApiError> {
    require_enabled(&state)?;
    let plan = find_plan(&state, plan_id)?;
    let before = one_plan_view(&state, &plan)?;
    let map = price_map(&state)?;
    use crate::membership_prices::PricesError;
    match crate::membership_prices::prices_error(
        &map,
        plan.id,
        &req.prices,
        req.checkout_price.as_deref(),
    ) {
        Some(PricesError::Taken(why)) => return Err(ApiError::Conflict(why)),
        Some(PricesError::Invalid(why)) => return Err(ApiError::BadRequest(why)),
        None => {}
    }
    let prices: Vec<String> = req.prices.iter().map(|p| p.trim().to_string()).collect();
    state
        .db
        .replace_membership_plan_prices(
            plan.id,
            &prices,
            req.checkout_price.as_deref().map(str::trim),
        )
        .map_err(ApiError::from)?;
    let view = one_plan_view(&state, &plan)?;
    plan_audit(&state, admin.0.id, "prices", &view, Some(&before));
    Ok(Json(ApiResponse::success(view)))
}

#[derive(Debug, Deserialize)]
pub struct SetPlanRolesRequest {
    /// Every extra role the plan grants, by name. Replaces the recorded set.
    pub roles: Vec<String>,
}

/// PUT /api/admin/membership/plans/{id}/roles -- say which roles a plan
/// grants besides its tier (#271).
///
/// Each is refused if it is a tier or carries, directly or through
/// inheritance, a permission or level above `active`. The default plan may
/// name roles too: they are not part of `[membership]`. Members gain or lose
/// them at the next cycle, which also records each change on the member.
async fn admin_set_plan_roles(
    admin: AdminUser,
    State(state): State<AppState>,
    Path(plan_id): Path<Uuid>,
    Json(req): Json<SetPlanRolesRequest>,
) -> Result<Json<ApiResponse<PlanView>>, ApiError> {
    require_enabled(&state)?;
    let plan = find_plan(&state, plan_id)?;
    let before = one_plan_view(&state, &plan)?;
    let graph = state.db.rbac();
    let mut ids = Vec::new();
    for name in &req.roles {
        let name = name.trim();
        if let Some(why) = crate::membership_plans::extra_role_error(&graph, name) {
            return Err(ApiError::BadRequest(why));
        }
        if let Some(id) = graph.role_id(name) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    state
        .db
        .replace_membership_plan_roles(plan.id, &ids)
        .map_err(ApiError::from)?;
    let view = one_plan_view(&state, &plan)?;
    plan_audit(&state, admin.0.id, "roles", &view, Some(&before));
    Ok(Json(ApiResponse::success(view)))
}

/// An edit to a plan; a field left out is left as it is.
#[derive(Debug, Deserialize)]
pub struct UpdatePlanRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub due_amount: Option<String>,
    pub due_period: Option<String>,
    pub lapsed_role: Option<String>,
    pub offered: Option<bool>,
    pub member_role: Option<String>,
}

/// PUT /api/admin/membership/plans/{id} -- edit a plan.
///
/// New dues and a new period apply from each member's next renewal: nobody is
/// charged again for a period they have paid for. The default plan's terms are
/// the configuration's, so only whether it is offered can be changed here.
async fn admin_update_plan(
    admin: AdminUser,
    State(state): State<AppState>,
    Path(plan_id): Path<Uuid>,
    Json(req): Json<UpdatePlanRequest>,
) -> Result<Json<ApiResponse<PlanView>>, ApiError> {
    require_enabled(&state)?;
    let plan = find_plan(&state, plan_id)?;
    let before = one_plan_view(&state, &plan)?;

    if plan.is_default
        && (req.name.is_some()
            || req.description.is_some()
            || req.due_amount.is_some()
            || req.due_period.is_some()
            || req.member_role.is_some()
            || req.lapsed_role.is_some())
    {
        return Err(ApiError::BadRequest(
            "The default plan's name, dues, period and roles are set in the server \
             configuration ([membership]); only whether it is offered can be changed here"
                .to_string(),
        ));
    }

    if !plan.is_default {
        // Validate the plan as it would be after the edit, not the fields alone.
        let name = req.name.clone().unwrap_or_else(|| plan.name.clone());
        let due = req
            .due_amount
            .clone()
            .unwrap_or_else(|| plan.due_amount.with_scale(2).to_string());
        let period = req
            .due_period
            .clone()
            .unwrap_or_else(|| plan.due_period.clone());
        let lapsed = req
            .lapsed_role
            .clone()
            .unwrap_or_else(|| plan.lapsed_role.clone());
        let member = req
            .member_role
            .clone()
            .unwrap_or_else(|| plan.member_role.clone());
        if let Some(why) =
            plan_fields_error(&state.db.rbac(), &name, &due, &period, &member, &lapsed)
        {
            return Err(ApiError::BadRequest(why));
        }
        if req.name.is_some() {
            refuse_taken_name(&state, &name, Some(plan.id))?;
        }
    }

    let due_amount =
        match req.due_amount.as_deref() {
            Some(raw) => Some(BigDecimal::from_str(raw.trim()).map_err(|_| {
                ApiError::BadRequest("due_amount is not a decimal amount".to_string())
            })?),
            None => None,
        };
    let changes = UpdateMembershipPlan {
        name: req.name.map(|n| n.trim().to_string()),
        description: req.description.map(|d| d.trim().to_string()),
        due_amount,
        due_period: req.due_period,
        lapsed_role: req.lapsed_role,
        offered: req.offered,
        member_role: req.member_role,
    };
    let updated = state
        .db
        .update_membership_plan(plan_id, &changes)
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::NotFound("No such membership plan".to_string()))?;

    // A plan's tier is what its enrolled members hold, so an edit to it moves
    // them now (#271): waiting for a renewal would never lower anyone, since a
    // renewal only raises.
    let cfg = state.config_manager.get_config().membership;
    let (old_terms, new_terms) = (plan_terms(&plan, &cfg), plan_terms(&updated, &cfg));
    let mut retiered = Vec::new();
    if old_terms.member_role != new_terms.member_role {
        let svc = service(&state)?;
        let enrolled = state.db.enrolled_users().map_err(ApiError::from)?;
        for user in enrolled
            .iter()
            .filter(|u| u.membership_plan_id == Some(plan.id))
        {
            if svc
                .retier_for_plan(
                    user,
                    &old_terms,
                    &new_terms,
                    crate::membership::Origin::Admin,
                )
                .map_err(ApiError::from)?
                .is_some()
            {
                retiered.push(user.id);
            }
        }
    }

    let view = one_plan_view(&state, &updated)?;
    plan_audit_with(
        &state,
        admin.0.id,
        "updated",
        &view,
        Some(&before),
        &retiered,
    );
    Ok(Json(ApiResponse::success(view)))
}

#[derive(Debug, Deserialize)]
pub struct ArchivePlanRequest {
    /// `true` archives the plan, `false` restores it.
    pub archived: bool,
}

/// POST /api/admin/membership/plans/{id}/archive -- archive or restore a plan.
///
/// An archived plan takes no new members. The members it has stay on it and
/// keep being charged its dues: archiving ends a plan's future, not anyone's
/// membership.
async fn admin_archive_plan(
    admin: AdminUser,
    State(state): State<AppState>,
    Path(plan_id): Path<Uuid>,
    Json(req): Json<ArchivePlanRequest>,
) -> Result<Json<ApiResponse<PlanView>>, ApiError> {
    require_enabled(&state)?;
    let plan = find_plan(&state, plan_id)?;
    if plan.is_default {
        return Err(ApiError::BadRequest(
            "The default plan cannot be archived: it is the plan an account with no plan is on"
                .to_string(),
        ));
    }
    let when = req.archived.then(chrono::Utc::now);
    let updated = state
        .db
        .set_membership_plan_archived(plan_id, when)
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::NotFound("No such membership plan".to_string()))?;
    let view = one_plan_view(&state, &updated)?;
    let action = if req.archived { "archived" } else { "restored" };
    plan_audit(&state, admin.0.id, action, &view, None);
    Ok(Json(ApiResponse::success(view)))
}

/// DELETE /api/admin/membership/plans/{id} -- delete a plan nobody is on.
///
/// A plan with anyone on it is archived, not deleted: deleting it would leave
/// its members on no plan the record can name.
async fn admin_delete_plan(
    admin: AdminUser,
    State(state): State<AppState>,
    Path(plan_id): Path<Uuid>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    require_enabled(&state)?;
    let plan = find_plan(&state, plan_id)?;
    if plan.is_default {
        return Err(ApiError::BadRequest(
            "The default plan cannot be deleted".to_string(),
        ));
    }
    let on_it = state
        .db
        .count_users_on_membership_plan(plan_id)
        .map_err(ApiError::from)?;
    if on_it > 0 {
        return Err(ApiError::Conflict(format!(
            "{on_it} account(s) are on this plan; archive it instead, or move them first"
        )));
    }
    let view = one_plan_view(&state, &plan)?;
    // A member assigned between the count and the delete is caught by the
    // foreign key, which refuses the delete.
    let deleted = state
        .db
        .delete_membership_plan(plan_id)
        .map_err(ApiError::from)?;
    if deleted == 0 {
        return Err(ApiError::NotFound("No such membership plan".to_string()));
    }
    plan_audit(&state, admin.0.id, "deleted", &view, None);
    Ok(Json(ApiResponse::success(())))
}

#[derive(Debug, Deserialize)]
pub struct SetUserPlanRequest {
    /// The plan to put the member on; `null` is the default plan.
    pub plan_id: Option<Uuid>,
}

/// PUT /api/admin/membership/users/{id}/plan -- put a member on a plan.
///
/// The renewal date does not move and nothing is charged now: the new plan's
/// dues and period apply from the member's next renewal (or from their first
/// payment, if they are not enrolled).
async fn admin_set_user_plan(
    admin: AdminUser,
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
    Json(req): Json<SetUserPlanRequest>,
) -> Result<Json<ApiResponse<PlanView>>, ApiError> {
    require_enabled(&state)?;
    let user = state
        .db
        .find_user_by_id(user_id)
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::NotFound("User not found".to_string()))?;
    let target = match req.plan_id {
        Some(pid) => find_plan(&state, pid)?,
        None => state.db.default_membership_plan().map_err(ApiError::from)?,
    };
    let current = state
        .db
        .membership_plan_of(user.membership_plan_id)
        .map_err(ApiError::from)?;
    if target.archived_at.is_some() && target.id != current.id {
        return Err(ApiError::BadRequest(
            "This plan is archived and takes no new members".to_string(),
        ));
    }
    // The default is stored as no plan, so there is one way to be on it.
    let stored = (!target.is_default).then_some(target.id);
    state
        .db
        .set_user_membership_plan(user_id, stored)
        .map_err(ApiError::from)?;

    // An enrolled member's tier follows them to the new plan (#271).
    let cfg = state.config_manager.get_config().membership;
    let (from_terms, to_terms) = (plan_terms(&current, &cfg), plan_terms(&target, &cfg));
    let role_change = service(&state)?
        .retier_for_plan(
            &user,
            &from_terms,
            &to_terms,
            crate::membership::Origin::Admin,
        )
        .map_err(ApiError::from)?;
    let log = NewAuditLog {
        event_type: AuditEventType::MembershipPlanAssigned.as_str().to_string(),
        user_id: Some(user.id),
        actor_id: Some(admin.0.id),
        event_data: serde_json::json!({
            "from": { "plan_id": current.id, "name": from_terms.name },
            "to": { "plan_id": target.id, "name": to_terms.name },
            "role": role_change.map(|(from, to)| serde_json::json!({ "from": from, "to": to })),
        }),
        ip_address: None,
        user_agent: None,
    };
    if let Err(e) = state.db.create_audit_log(&log) {
        tracing::error!("Failed to write membership plan assignment audit: {e}");
    }
    Ok(Json(ApiResponse::success(one_plan_view(&state, &target)?)))
}

// --- Proposed role changes (cutover todo 4) ---------------------------------

#[derive(Debug, Deserialize)]
pub struct ProposalsQuery {
    /// `open` (the default), `applied`, `dismissed` or `superseded`.
    pub status: Option<String>,
}

/// One proposed role change, with who it is for.
#[derive(Debug, Serialize)]
pub struct ProposalView {
    pub id: Uuid,
    pub user_id: Uuid,
    pub user_name: String,
    pub user_email: String,
    /// `tier` or `plan_role`.
    pub change: String,
    /// `grant` or `removal`.
    pub kind: String,
    pub from_role: Option<String>,
    pub to_role: Option<String>,
    pub reason: String,
    pub status: String,
    pub first_seen_at: chrono::DateTime<chrono::Utc>,
    pub last_seen_at: chrono::DateTime<chrono::Utc>,
    pub resolved_at: Option<chrono::DateTime<chrono::Utc>>,
}

const PROPOSAL_STATUSES: [&str; 4] = ["open", "applied", "dismissed", "superseded"];

/// GET /api/admin/membership/proposals -- the role changes held for an
/// administrator: open ones oldest first, closed ones the latest 200.
async fn admin_list_proposals(
    _admin: AdminUser,
    State(state): State<AppState>,
    axum::extract::Query(q): axum::extract::Query<ProposalsQuery>,
) -> Result<Json<ApiResponse<Vec<ProposalView>>>, ApiError> {
    require_enabled(&state)?;
    let status = q.status.as_deref().unwrap_or("open");
    if !PROPOSAL_STATUSES.contains(&status) {
        return Err(ApiError::BadRequest(format!(
            "status must be one of {}",
            PROPOSAL_STATUSES.join(", ")
        )));
    }
    let rows = state
        .db
        .role_proposals(status, 200)
        .map_err(ApiError::from)?;
    Ok(Json(ApiResponse::success(
        rows.into_iter()
            .map(|(p, name, email)| ProposalView {
                id: p.id,
                user_id: p.user_id,
                user_name: name,
                user_email: email,
                change: if p.change_key == crate::membership_automation::TIER_KEY {
                    "tier".to_string()
                } else {
                    "plan_role".to_string()
                },
                kind: p.kind,
                from_role: p.from_role,
                to_role: p.to_role,
                reason: p.reason,
                status: p.status,
                first_seen_at: p.first_seen_at,
                last_seen_at: p.last_seen_at,
                resolved_at: p.resolved_at,
            })
            .collect(),
    )))
}

fn proposal_error(e: crate::membership::ApplyError) -> ApiError {
    use crate::membership::ApplyError;
    match e {
        ApplyError::NotFound => ApiError::NotFound("Proposal not found".to_string()),
        ApplyError::Closed(status) => {
            ApiError::Conflict(format!("This proposal is already {status}"))
        }
        ApplyError::Stale(why) => ApiError::Conflict(format!(
            "This change no longer fits ({why}); it has been closed"
        )),
        ApplyError::Refused(why) => ApiError::BadRequest(why),
        ApplyError::Db(e) => ApiError::from(e),
    }
}

/// POST /api/admin/membership/proposals/{id}/apply -- make the change.
async fn admin_apply_proposal(
    admin: AdminUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    require_enabled(&state)?;
    service(&state)?
        .apply_proposal(id, admin.0.id)
        .map_err(proposal_error)?;
    Ok(Json(ApiResponse::success(())))
}

/// POST /api/admin/membership/proposals/{id}/dismiss -- leave it unmade.
async fn admin_dismiss_proposal(
    admin: AdminUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    require_enabled(&state)?;
    service(&state)?
        .dismiss_proposal(id, admin.0.id)
        .map_err(proposal_error)?;
    Ok(Json(ApiResponse::success(())))
}

/// The rules for one scope, per kind of change: `automatic`, `shadow`, `off`,
/// or `inherit` -- no rule here, so the next scope out decides (for
/// everyone, the default: automatic). Both kinds are always named, so a
/// request says the whole of a scope's policy.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScopeModes {
    pub grant: String,
    pub removal: String,
}

/// A person with a rule of their own.
#[derive(Debug, Serialize)]
pub struct PersonModes {
    pub user_id: Uuid,
    pub full_name: String,
    pub email: String,
    #[serde(flatten)]
    pub modes: ScopeModes,
}

/// What the membership module may do on its own (cutover todo 5): the rules
/// for everyone, for members who signed up through checkout, for members
/// brought over by the stripe-link import, and for each person who has one.
#[derive(Debug, Serialize)]
pub struct AutomationView {
    pub everyone: ScopeModes,
    pub checkout: ScopeModes,
    pub import: ScopeModes,
    pub people: Vec<PersonModes>,
}

/// The stored rule for a scope and kind, as `ScopeModes` spells it.
fn stored_mode(
    rules: &[crate::membership_automation::Rule],
    scope: &str,
    id: Option<Uuid>,
    kind: crate::membership_automation::ChangeKind,
) -> String {
    rules
        .iter()
        .find(|r| r.scope_kind == scope && r.scope_id == id && r.kind == kind)
        .map(|r| r.mode.as_str())
        .unwrap_or(INHERIT)
        .to_string()
}

const INHERIT: &str = "inherit";

fn scope_modes(
    rules: &[crate::membership_automation::Rule],
    scope: &str,
    id: Option<Uuid>,
) -> ScopeModes {
    use crate::membership_automation::ChangeKind;
    ScopeModes {
        grant: stored_mode(rules, scope, id, ChangeKind::Grant),
        removal: stored_mode(rules, scope, id, ChangeKind::Removal),
    }
}

fn automation_view(state: &AppState) -> Result<AutomationView, ApiError> {
    use crate::membership_automation::{Mode, CHECKOUT, EVERYONE, IMPORT, PERSON};
    let rules = state
        .db
        .membership_automation_rules()
        .map_err(ApiError::from)?;
    let people = state
        .db
        .people_with_automation_rules()
        .map_err(ApiError::from)?
        .into_iter()
        .map(|(user_id, full_name, email)| PersonModes {
            user_id,
            full_name,
            email,
            modes: scope_modes(&rules, PERSON, Some(user_id)),
        })
        .collect();
    // Everyone's is the last scope: with no rule, the module is automatic.
    let everyone = scope_modes(&rules, EVERYONE, None);
    let or_default = |m: String| {
        if m == INHERIT {
            Mode::Automatic.as_str().to_string()
        } else {
            m
        }
    };
    Ok(AutomationView {
        everyone: ScopeModes {
            grant: or_default(everyone.grant),
            removal: or_default(everyone.removal),
        },
        checkout: scope_modes(&rules, CHECKOUT, None),
        import: scope_modes(&rules, IMPORT, None),
        people,
    })
}

/// A mode as a request names it: a rule, or `inherit` for none.
fn requested_mode(s: &str) -> Result<Option<crate::membership_automation::Mode>, ApiError> {
    if s == INHERIT {
        return Ok(None);
    }
    crate::membership_automation::Mode::parse(s)
        .map(Some)
        .ok_or_else(|| {
            ApiError::BadRequest(format!(
                "{s:?} is not a mode: automatic, shadow, off or inherit"
            ))
        })
}

/// Write a scope's two rules and audit the change from what it was.
fn set_scope(
    state: &AppState,
    actor: Uuid,
    scope: &str,
    id: Option<Uuid>,
    req: &ScopeModes,
) -> Result<ScopeModes, ApiError> {
    use crate::membership_automation::ChangeKind;
    let (grant, removal) = (requested_mode(&req.grant)?, requested_mode(&req.removal)?);
    let rules = state
        .db
        .membership_automation_rules()
        .map_err(ApiError::from)?;
    let before = scope_modes(&rules, scope, id);
    for (kind, mode) in [(ChangeKind::Grant, grant), (ChangeKind::Removal, removal)] {
        state
            .db
            .set_membership_automation(scope, id, kind, mode, actor)
            .map_err(ApiError::from)?;
    }
    let rules = state
        .db
        .membership_automation_rules()
        .map_err(ApiError::from)?;
    let after = scope_modes(&rules, scope, id);
    let log = NewAuditLog {
        event_type: AuditEventType::MembershipAutomationChanged
            .as_str()
            .to_string(),
        user_id: id,
        actor_id: Some(actor),
        event_data: serde_json::json!({
            "scope": scope,
            "from": before,
            "to": after,
        }),
        ip_address: None,
        user_agent: None,
    };
    if let Err(e) = state.db.create_audit_log(&log) {
        tracing::error!("Failed to write membership automation audit: {e}");
    }
    Ok(after)
}

/// GET /api/admin/membership/automation
async fn admin_get_automation(
    _admin: AdminUser,
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<AutomationView>>, ApiError> {
    require_enabled(&state)?;
    Ok(Json(ApiResponse::success(automation_view(&state)?)))
}

/// A scope's rules as PUT names them.
#[derive(Debug, Deserialize)]
pub struct SetScopeRequest {
    /// `everyone`, `checkout` or `import`. A person's rules are set on the
    /// person: PUT /users/{id}/automation.
    pub scope: String,
    #[serde(flatten)]
    pub modes: ScopeModes,
}

/// PUT /api/admin/membership/automation -- set one group's rules.
async fn admin_set_automation(
    admin: AdminUser,
    State(state): State<AppState>,
    Json(req): Json<SetScopeRequest>,
) -> Result<Json<ApiResponse<AutomationView>>, ApiError> {
    require_enabled(&state)?;
    let Some(scope) = crate::membership_automation::GROUPS
        .into_iter()
        .find(|g| *g == req.scope)
    else {
        return Err(ApiError::BadRequest(format!(
            "{:?} is not a scope: everyone, checkout or import",
            req.scope
        )));
    };
    // Nothing is further out than everyone, so it has nothing to inherit.
    if scope == crate::membership_automation::EVERYONE
        && (req.modes.grant == INHERIT || req.modes.removal == INHERIT)
    {
        return Err(ApiError::BadRequest(
            "everyone's rule cannot inherit: it is automatic, shadow or off".to_string(),
        ));
    }
    set_scope(&state, admin.0.id, scope, None, &req.modes)?;
    Ok(Json(ApiResponse::success(automation_view(&state)?)))
}

/// One person's rules, how they arrived, and what applies to them.
#[derive(Debug, Serialize)]
pub struct PersonAutomationView {
    /// `checkout`, `import`, or null for a member with no Stripe link.
    pub arrival: Option<&'static str>,
    /// Their own rules (`inherit` where they have none).
    #[serde(flatten)]
    pub modes: ScopeModes,
    /// What the module does with each kind of change to them, all scopes
    /// considered: `automatic`, `shadow` or `off`.
    pub effective: ScopeModes,
}

fn person_automation(state: &AppState, id: Uuid) -> Result<PersonAutomationView, ApiError> {
    use crate::membership_automation::{mode_for, ChangeKind, PERSON};
    if state
        .db
        .find_user_by_id(id)
        .map_err(ApiError::from)?
        .is_none()
    {
        return Err(ApiError::NotFound("User not found".to_string()));
    }
    let rules = state
        .db
        .membership_automation_rules()
        .map_err(ApiError::from)?;
    let arrival = state.db.member_arrival(id).map_err(ApiError::from)?;
    let effective = |k| mode_for(&rules, id, arrival, k).as_str().to_string();
    Ok(PersonAutomationView {
        arrival,
        modes: scope_modes(&rules, PERSON, Some(id)),
        effective: ScopeModes {
            grant: effective(ChangeKind::Grant),
            removal: effective(ChangeKind::Removal),
        },
    })
}

/// GET /api/admin/membership/users/{id}/automation
async fn admin_get_user_automation(
    _admin: AdminUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<PersonAutomationView>>, ApiError> {
    require_enabled(&state)?;
    Ok(Json(ApiResponse::success(person_automation(&state, id)?)))
}

/// PUT /api/admin/membership/users/{id}/automation -- set or clear one
/// person's rules. They beat every group's.
async fn admin_set_user_automation(
    admin: AdminUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<ScopeModes>,
) -> Result<Json<ApiResponse<PersonAutomationView>>, ApiError> {
    require_enabled(&state)?;
    person_automation(&state, id)?;
    set_scope(
        &state,
        admin.0.id,
        crate::membership_automation::PERSON,
        Some(id),
        &req,
    )?;
    Ok(Json(ApiResponse::success(person_automation(&state, id)?)))
}
