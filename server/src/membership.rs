//! Membership dues ledger: entitlement, accrual, and the renewal cycle.
//!
//! Membership is driven by a **non-negative credit balance**. Payments (Stripe
//! recurring, Stripe one-shot, admin-logged cash) post credits; a period's dues
//! post a debit, but **only when the balance can cover them**, so the balance
//! never goes negative. Entitlement (holding an active, dues-covered membership)
//! drives the user's role between `member_role` and `lapsed_role` -- it never
//! touches `is_active`, so a lapsed member can still log in and pay.
//!
//! The load-bearing decisions are pure and unit-tested:
//! * [`plan_role_transition`] -- the role state machine, including the
//!   last-admin guard and the never-restore-elevated rule.
//! * [`advance_period`] -- calendar-aware anniversary advance, rolling a
//!   non-existent day (a 31st, a leap-day) to the first of the next month.
//! * [`dues_due`] -- the anniversary + grace boundary.
//!
//! Two mechanisms keep the ledger correct:
//! * the **webhook path** posts a credit as soon as Stripe reports a payment;
//! * the **renewal cycle** ([`MembershipService::run_cycle`], the daily ticker
//!   and the admin "reconcile now") is the guaranteed backbone: it re-credits
//!   any paid Stripe invoice missing from the ledger (so correctness never
//!   depends on webhook delivery), then deducts due periods or lapses members
//!   who cannot cover them.

use std::sync::Arc;

use bigdecimal::BigDecimal;
use chrono::{DateTime, Datelike, Duration, Months, Utc};
use serde::Serialize;
use std::str::FromStr;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::config::{ConfigManager, MembershipPeriod};
use crate::database::{DatabaseError, DatabaseManager};
use crate::doors::DoorService;
use crate::membership_automation::{
    mode_for, plan_role_key, shadow_step, tier_kind, Change, ChangeKind, Mode, Recorded,
    ShadowStep, TIER_KEY,
};
pub use crate::membership_plans::{plan_fields_error, plan_terms, PlanTerms};
use crate::models::{
    AuditEventType, LedgerEntryType, NewAuditLog, NewMembershipLedgerEntry, NewMembershipSyncRun,
    User,
};
use crate::stripe::StripeClient;

/// Who a role change comes from (cutover todo 4). The module's own changes,
/// made because of money or time, are put to the automation rule for their
/// kind; an administrator's are theirs, and are made at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Automation,
    Admin,
}

/// Why a proposal could not be applied.
#[derive(Debug)]
pub enum ApplyError {
    NotFound,
    /// It was already applied, dismissed or superseded.
    Closed(String),
    /// Things have moved since it was proposed; it is now superseded.
    Stale(String),
    /// It would grant what dues never grant.
    Refused(String),
    Db(DatabaseError),
}

impl From<DatabaseError> for ApplyError {
    fn from(e: DatabaseError) -> Self {
        ApplyError::Db(e)
    }
}

/// The role change (if any) a membership event implies.
///
/// Ranks are effective RBAC levels (from the `RoleGraph`), not the retired
/// `users.role` enum: on the dev taxonomy `member_role` is `active` (level 3)
/// and `lapsed_role` is `historical` (level 2).
///
/// * `current_level` -- the user's effective level now.
/// * `entitled` -- true iff, after this event, the user holds an active,
///   dues-covered membership.
/// * `is_last_admin` -- true iff the user is an admin and the only active one.
///
/// Returns the role name to write, or `None` for no change. Rules, first match
/// wins:
/// 1. entitled and below `member_role` -> grant `member_role`.
/// 2. not entitled, last admin -> no change (guard).
/// 3. not entitled, above `lapsed_role` -> revoke to `lapsed_role`.
/// 4. otherwise -> no change.
///
/// Grants only ever yield `member_role`, so an elevated role is never restored
/// automatically: a staff/admin who lapsed to `historical` and pays again
/// returns as `active`, not their old role.
#[allow(clippy::too_many_arguments)]
pub fn plan_role_transition(
    current_level: i16,
    entitled: bool,
    is_last_admin: bool,
    member_role: &str,
    member_level: i16,
    lapsed_role: &str,
    lapsed_level: i16,
) -> Option<String> {
    if entitled {
        if current_level < member_level {
            return Some(member_role.to_string());
        }
        return None;
    }
    if is_last_admin {
        return None;
    }
    if current_level > lapsed_level {
        return Some(lapsed_role.to_string());
    }
    None
}

/// The onboarding role a paid-up member is held at until they finish the
/// space's course (#297), with its level. `None` when nobody is held: the gate
/// is off, or this member has finished.
pub type OnboardingHold<'a> = Option<(&'a str, i16)>;

/// What the onboarding launch did, or would do (#299). Counts only.
#[derive(Debug, Clone, Serialize)]
pub struct OnboardingLaunch {
    pub dry_run: bool,
    /// Enrolled members at their plan's member role now.
    pub members: usize,
    /// Of those, who have finished the course already: given nothing.
    pub already_finished: usize,
    /// Of those, who were given grace by an earlier launch: not extended.
    pub already_in_grace: usize,
    /// Who this launch gives grace.
    pub to_be_given_grace: usize,
    /// Who it did give grace: 0 for a dry run.
    pub given_grace: usize,
    /// Their deadline.
    pub deadline: DateTime<Utc>,
    /// Whether the gate is on yet, and whether emails go out.
    pub gate_on: bool,
    pub emails_on: bool,
}

/// Decide a member's tier again after their onboarding may have changed
/// (#297): `Some(uid)` for one member, `None` for every enrolled member (a
/// document everyone must sign again). Called by the handlers where it
/// changes; does nothing without the membership module, or with the gate off.
///
/// A failure is logged, not returned: the signature, the completion or the
/// publication has already happened, and its caller must not be told it
/// failed. The daily cycle decides everyone again in any case.
pub fn after_onboarding_change(membership: Option<&Arc<MembershipService>>, who: Option<Uuid>) {
    let Some(membership) = membership else {
        return;
    };
    let result = match who {
        Some(uid) => membership.reassess_onboarding(uid).map(|()| 0),
        None => membership.reassess_onboarding_all(),
    };
    match result {
        Ok(0) => {}
        Ok(errors) => warn!("membership: onboarding failed for {errors} member(s)"),
        Err(e) => warn!("membership: onboarding could not be decided again: {e}"),
    }
}

/// Whether the onboarding gate holds `user` now (#298): the gate on, an
/// onboarding role named, `user` enrolled and at it. Read from their tier,
/// so a member an administrator set there is waiting from that moment. What
/// the home page's prompt and the kiosk ask.
pub fn onboarding_waiting(
    db: &DatabaseManager,
    cfg: &crate::config::MembershipConfig,
    user: &User,
) -> Result<bool, DatabaseError> {
    let onboarding_role = cfg.onboarding_role.trim();
    if !cfg.onboarding_required || onboarding_role.is_empty() {
        return Ok(false);
    }
    if user.membership_next_due_at.is_none() {
        return Ok(false);
    }
    if db.user_primary_role(user.id)? == onboarding_role {
        return Ok(true);
    }
    // In the launch's grace (#299) and not finished: their access stands,
    // but they are asked to finish all the same.
    Ok(onboarding_deadline_of(db, user)?.is_some())
}

/// The grace deadline `user` is working to (#299): set by the launch, still
/// ahead, and the course not finished. `None` otherwise.
fn onboarding_deadline_of(
    db: &DatabaseManager,
    user: &User,
) -> Result<Option<DateTime<Utc>>, DatabaseError> {
    let deadline = db.onboarding_grace_deadline(user.id)?;
    if !crate::onboarding::in_grace(deadline, Utc::now()) {
        return Ok(None);
    }
    if db.onboarding_state(user.id)? != crate::models::OnboardingState::Incomplete {
        return Ok(None);
    }
    Ok(deadline)
}

/// The grace deadline to show `user` (#299), when the onboarding gate is on
/// and they are working to one.
pub fn onboarding_deadline(
    db: &DatabaseManager,
    cfg: &crate::config::MembershipConfig,
    user: &User,
) -> Result<Option<DateTime<Utc>>, DatabaseError> {
    if !cfg.onboarding_required || user.membership_next_due_at.is_none() {
        return Ok(None);
    }
    onboarding_deadline_of(db, user)
}

/// Whether a paid-up member is one the onboarding gate held (#297): their
/// tier is the configured onboarding role. Billing itself never puts anyone
/// there, so once the gate is off they are released. Matched by name, not by
/// rank: a member an administrator put at another tier between the lapsed and
/// member roles is not the gate's to release. An onboarding role left empty
/// matches nobody, so the documented way to switch the gate off is to set
/// `onboarding_required = false` and leave `onboarding_role` named.
pub fn held_by_onboarding(primary_role: &str, onboarding_role: &str) -> bool {
    let onboarding_role = onboarding_role.trim();
    !onboarding_role.is_empty() && primary_role == onboarding_role
}

/// [`plan_role_transition`], with the onboarding gate (#297) in front of it.
///
/// An entitled member who has not finished onboarding (`hold` is `Some`) is
/// given the onboarding role rather than the member role: granted it from
/// below, and moved down to it from anywhere up to and including the member
/// role -- a member whose waiver needs signing again loses the doors until
/// they sign. Above the member role (staff, admin) billing never touches a
/// tier, gate or no gate.
///
/// A hold that does not sit strictly between the lapsed role and the member
/// role is ignored, so a plan whose member role ranks at or below the
/// onboarding role is billed as if the gate were off; config validation
/// refuses that shape for `[membership]` itself.
///
/// Everything else -- not entitled, or no hold -- is [`plan_role_transition`].
#[allow(clippy::too_many_arguments)]
pub fn onboarding_role_transition(
    current_level: i16,
    entitled: bool,
    is_last_admin: bool,
    member_role: &str,
    member_level: i16,
    lapsed_role: &str,
    lapsed_level: i16,
    hold: OnboardingHold<'_>,
) -> Option<String> {
    if let (true, Some((onboarding_role, onboarding_level))) = (entitled, hold) {
        if lapsed_level < onboarding_level && onboarding_level < member_level {
            let below = current_level < onboarding_level;
            let above_up_to_member =
                current_level > onboarding_level && current_level <= member_level;
            return (below || above_up_to_member).then(|| onboarding_role.to_string());
        }
    }
    plan_role_transition(
        current_level,
        entitled,
        is_last_admin,
        member_role,
        member_level,
        lapsed_role,
        lapsed_level,
    )
}

/// Every Stripe price the deployment knows and the plan each means (#273):
/// the configured `stripe.price_id`, which is the default plan's, and the
/// recorded rows.
pub fn price_map(
    db: &DatabaseManager,
    config_price: &str,
) -> Result<crate::membership_prices::PriceMap, DatabaseError> {
    Ok(crate::membership_prices::PriceMap {
        default_plan: db.default_membership_plan()?.id,
        config_price: config_price.trim().to_string(),
        rows: db.membership_plan_price_rows()?,
    })
}

/// Advance an anniversary by one dues period, calendar-aware.
///
/// Adding months clamps a too-large day to the target month's last day (chrono's
/// behavior). When that happens -- a 29th/30th/31st anniversary, or a leap-day --
/// we roll to the **first day of the following month** (the "weird day" rule):
/// the clamped date is always a month's last day, so one more day lands on the
/// first of the next. Days 1-28 exist in every month and are never rolled.
pub fn advance_period(date: DateTime<Utc>, period: MembershipPeriod) -> DateTime<Utc> {
    let months = match period {
        MembershipPeriod::Monthly => 1,
        MembershipPeriod::Quarterly => 3,
        MembershipPeriod::Yearly => 12,
    };
    let orig_day = date.day();
    let advanced = date.checked_add_months(Months::new(months)).unwrap_or(date);
    if advanced.day() != orig_day {
        advanced + Duration::days(1)
    } else {
        advanced
    }
}

/// Whether a period's dues are due for evaluation: the anniversary has passed by
/// at least `grace_days` (so a renewal payment has had time to land).
pub fn dues_due(next_due: DateTime<Utc>, now: DateTime<Utc>, grace_days: i64) -> bool {
    now >= next_due + Duration::days(grace_days)
}

/// The result of one renewal-cycle pass, for the run log and admin view.
#[derive(Debug, Default, Clone, Serialize)]
pub struct MembershipCycleOutcome {
    pub users_checked: usize,
    pub dues_charged: usize,
    pub lapsed: usize,
    /// Paid Stripe invoices re-credited by the poll backbone this pass.
    pub credited: usize,
    pub errors: usize,
    pub ok: bool,
    pub error: Option<String>,
}

/// The membership-billing service: ledger writes, entitlement, and the cycle.
#[derive(Clone)]
pub struct MembershipService {
    db: Arc<DatabaseManager>,
    config: Arc<ConfigManager>,
    door_service: Arc<DoorService>,
    /// `None` when Stripe is disabled (cash-only operation).
    stripe: Option<StripeClient>,
    /// For onboarding's emails (#298); nothing is sent unless they are on.
    mail: Arc<crate::mail::MailService>,
}

impl MembershipService {
    pub fn new(
        db: Arc<DatabaseManager>,
        config: Arc<ConfigManager>,
        door_service: Arc<DoorService>,
        stripe: Option<StripeClient>,
        mail: Arc<crate::mail::MailService>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            config,
            door_service,
            stripe,
            mail,
        })
    }

    fn enabled(&self) -> bool {
        self.config.get_config().membership.enabled
    }

    /// The terms of the plan this user is on (#270): their own plan's, or the
    /// default plan's when they have none.
    pub fn terms_for(&self, user: &User) -> Result<PlanTerms, DatabaseError> {
        let plan = self.db.membership_plan_of(user.membership_plan_id)?;
        Ok(plan_terms(&plan, &self.config.get_config().membership))
    }

    fn grace_days(&self) -> i64 {
        self.config.get_config().membership.grace_days
    }

    fn currency(&self) -> String {
        self.config.get_config().membership.currency
    }

    /// Post a credit and, if it starts a membership, deduct the first period and
    /// grant the role. Idempotent on `reference`: a redelivered Stripe event
    /// posts nothing a second time (checked here and enforced by the ledger's
    /// partial unique index, which this also tolerates on a race). Returns
    /// whether a new entry was posted.
    pub fn record_credit(
        &self,
        user: &User,
        entry_type: LedgerEntryType,
        amount: BigDecimal,
        reference: Option<String>,
        description: Option<String>,
        actor: Option<Uuid>,
    ) -> Result<bool, DatabaseError> {
        if let Some(r) = reference.as_deref() {
            if self.db.ledger_entry_exists_for_reference(r)? {
                return Ok(false);
            }
        }
        let entry = NewMembershipLedgerEntry {
            user_id: user.id,
            entry_type,
            amount,
            currency: self.currency(),
            occurred_at: Utc::now(),
            description,
            external_reference: reference,
            created_by: actor,
        };
        match self.db.insert_ledger_entry(&entry) {
            Ok(_) => {}
            // Lost the race with a concurrent redelivery: the unique index
            // rejected the duplicate. That is the intended outcome, not an error.
            Err(DatabaseError::Diesel(diesel::result::Error::DatabaseError(
                diesel::result::DatabaseErrorKind::UniqueViolation,
                _,
            ))) => return Ok(false),
            Err(e) => return Err(e),
        }
        self.settle_after_credit(user.id)?;
        Ok(true)
    }

    /// A member's dues override that has not been revoked (#272), as the
    /// dues logic reads it.
    fn live_override(
        &self,
        uid: Uuid,
    ) -> Result<Option<crate::membership_dues::LiveOverride>, DatabaseError> {
        Ok(self.db.live_dues_override(uid)?.map(|o| o.live()))
    }

    /// What this member owes for a period beginning at `at` (#272): their
    /// plan's dues, or their override's while it applies. Zero is exempt.
    pub fn dues_at(
        &self,
        user: &User,
        terms: &PlanTerms,
        at: DateTime<Utc>,
    ) -> Result<BigDecimal, DatabaseError> {
        let live = self.live_override(user.id)?;
        Ok(crate::membership_dues::dues_for_period(
            &terms.due,
            live.as_ref(),
            at,
        ))
    }

    /// After a credit, start a membership if the user is not enrolled and now has
    /// enough to cover a period. An already-enrolled member just keeps the credit
    /// toward their next renewal (no immediate deduction, no role change).
    fn settle_after_credit(&self, uid: Uuid) -> Result<(), DatabaseError> {
        self.start_if_covered(uid)
    }

    /// Start a membership for someone not enrolled whose balance covers a
    /// period of what they owe. Called after a credit, and after an override
    /// is set (#272): an exemption owes nothing, so it is covered at once, and
    /// a reduced amount may already be covered by money on account.
    pub fn start_if_covered(&self, uid: Uuid) -> Result<(), DatabaseError> {
        let Some(user) = self.db.find_user_by_id(uid)? else {
            return Ok(());
        };
        if user.membership_next_due_at.is_some() {
            return Ok(()); // already enrolled; credit accumulates
        }
        let terms = self.terms_for(&user)?;
        let due = self.dues_at(&user, &terms, Utc::now())?;
        if self.db.user_balance(uid)? >= due {
            // Start membership: consume the first period, anchor the anniversary
            // to now, grant the role. An exempt member is charged nothing, and
            // nothing is posted: a zero entry would be a record of no event.
            if due > BigDecimal::from(0) {
                self.post_dues(uid, &due)?;
            }
            let next = advance_period(Utc::now(), terms.period);
            self.db.set_membership_next_due(uid, Some(next))?;
            self.apply_role(&user, true, &terms)?;
        }
        Ok(())
    }

    /// Post a dues debit of `-amount`.
    fn post_dues(&self, uid: Uuid, amount: &BigDecimal) -> Result<(), DatabaseError> {
        let entry = NewMembershipLedgerEntry {
            user_id: uid,
            entry_type: LedgerEntryType::DuesCharge,
            amount: -amount.clone(),
            currency: self.currency(),
            occurred_at: Utc::now(),
            description: Some("Membership dues".to_string()),
            external_reference: None,
            created_by: None,
        };
        self.db.insert_ledger_entry(&entry)?;
        Ok(())
    }

    /// Apply the role state machine for one user at a known entitlement. Both
    /// the role a payment grants and the role a lapse drops to are the plan's
    /// (#271).
    fn apply_role(
        &self,
        user: &User,
        entitled: bool,
        terms: &PlanTerms,
    ) -> Result<(), DatabaseError> {
        let member_role = terms.member_role.clone();
        let lapsed_role = terms.lapsed_role.clone();
        // Ranks come from the effective role graph, not the retired enum. The
        // current role is the user's highest tier; levels resolve the config
        // role names to the same scale as `user_effective_level`.
        let graph = self.db.rbac();
        let member_level = graph.level_of_name(&member_role).unwrap_or(0);
        let lapsed_level = graph.level_of_name(&lapsed_role).unwrap_or(0);
        let current_role = self.db.user_primary_role(user.id)?;
        let current_level = self.db.user_effective_level(user.id)?;
        // "Is this user an admin" is now effective admin.access, not an enum
        // value (count_active_admins is already permission-based).
        let user_is_admin = self.db.user_has_permission(user.id, "admin.access")?;
        let is_last_admin = user_is_admin && self.db.count_active_admins()? <= 1;

        if !entitled && user_is_admin && is_last_admin {
            // The guard fired: the demotion is refused. Recorded so the owner
            // sees an admin who owes dues but was protected.
            self.audit(
                AuditEventType::MembershipLastAdminProtected,
                Some(user.id),
                serde_json::json!({ "role": current_role }),
            );
        }

        // The onboarding gate (#297): off unless `[membership]
        // onboarding_required`, and then only for a member who has not
        // finished the space's course.
        let onboarding_role = self.onboarding_hold_role(user.id)?;
        let hold = onboarding_role
            .as_deref()
            .map(|role| (role, graph.level_of_name(role).unwrap_or(0)));
        match onboarding_role_transition(
            current_level,
            entitled,
            is_last_admin,
            &member_role,
            member_level,
            &lapsed_role,
            lapsed_level,
            hold,
        ) {
            Some(new_role) => {
                let held = onboarding_role.as_deref() == Some(new_role.as_str());
                let new_level = graph.level_of_name(&new_role).unwrap_or(0);
                let change = Change {
                    key: TIER_KEY.to_string(),
                    // Up is a grant and anything else a removal, as for every
                    // tier change: a member held back for onboarding moves
                    // down, though their dues are paid.
                    kind: tier_kind(current_level, new_level),
                    from_role: Some(current_role.clone()),
                    to_role: Some(new_role.clone()),
                    role_id: None,
                    reason: if held {
                        "dues are paid; onboarding is not finished".to_string()
                    } else if entitled {
                        "dues are paid".to_string()
                    } else {
                        "dues are not covered".to_string()
                    },
                };
                if self.gate(user.id, &change, Origin::Automation)? {
                    self.write_tier(user.id, &change, None)?;
                }
            }
            // Nothing to change: a tier change proposed before is no longer
            // wanted.
            None => {
                self.db.settle_role_change(user.id, TIER_KEY)?;
            }
        }
        // The plan's extra roles follow the same event: granted on a start or
        // renewal, taken back on a lapse (#271).
        let grants = self.plan_grants(false)?;
        self.sync_plan_roles(user.id, &grants, Origin::Automation)?;
        Ok(())
    }

    /// After a tier is written: if it is the onboarding role, the gate now
    /// holds `uid` -- recorded, and their first email sent if onboarding mail
    /// is on (#298), without waiting for the daily pass; any other tier ends
    /// a hold, and with it the reminders.
    fn track_onboarding(&self, uid: Uuid, to: &str) -> Result<(), DatabaseError> {
        let cfg = self.config.get_config();
        let onboarding_role = cfg.membership.onboarding_role.trim();
        if onboarding_role.is_empty() || to != onboarding_role {
            return self.db.release_onboarding(uid);
        }
        self.db.hold_onboarding(uid)?;
        // Sent from a task: a tier is written inside a request or the cycle,
        // and neither should wait on SMTP. Outside a runtime (a unit test)
        // the daily pass sends it instead.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let (db, mail) = (self.db.clone(), self.mail.clone());
            runtime.spawn(async move {
                if let Ok(Some(user)) = db.find_user_by_id(uid) {
                    if let Err(e) = crate::onboarding::send_due(&db, &mail, &cfg, &user).await {
                        warn!("membership: {e}");
                    }
                }
            });
        }
        Ok(())
    }

    /// The onboarding pass of the daily cycle (#298): the reminder table made
    /// to say exactly who the gate holds -- enrolled members at the onboarding
    /// role -- and, with onboarding mail on, each of them sent what they are
    /// owed. Returns how many failed. Nothing at all with no role named.
    pub async fn onboarding_mail_pass(&self) -> Result<usize, DatabaseError> {
        let cfg = self.config.get_config();
        let onboarding_role = cfg.membership.onboarding_role.trim().to_string();
        if !self.enabled() || onboarding_role.is_empty() {
            return Ok(0);
        }
        // Waiting: held at the onboarding role, or in the launch's grace and
        // not finished (#299) -- both are asked, reminded and listed.
        let mut held = Vec::new();
        for user in self.db.enrolled_users()? {
            if self.db.user_primary_role(user.id)? == onboarding_role
                || onboarding_deadline_of(&self.db, &user)?.is_some()
            {
                held.push(user);
            }
        }
        let ids: Vec<Uuid> = held.iter().map(|u| u.id).collect();
        self.db.track_onboarding_holds(&ids)?;
        let mut errors = 0;
        for user in &held {
            if let Err(e) = crate::onboarding::send_due(&self.db, &self.mail, &cfg, user).await {
                errors += 1;
                warn!("membership: {e}");
            }
        }
        Ok(errors)
    }

    /// Launch onboarding for the members there are now (#299): each enrolled
    /// member at their plan's member role who has not finished the space's
    /// course, and was not given grace before, is given grace until
    /// `onboarding_grace_days` from now. Their access stands until then.
    /// Nothing about the gate or the emails changes here: the gate is turned
    /// on in config, and emails go out only if they are on. A dry run counts
    /// and writes nothing. The caller has checked the space has a course.
    pub fn launch_onboarding(
        &self,
        dry_run: bool,
        actor: Uuid,
    ) -> Result<OnboardingLaunch, DatabaseError> {
        let cfg = self.config.get_config().membership;
        let now = Utc::now();
        let deadline = now + Duration::days(i64::from(cfg.onboarding_grace_days));
        let mut members = Vec::new();
        for user in self.db.enrolled_users()? {
            let terms = self.terms_for(&user)?;
            if self.db.user_primary_role(user.id)? != terms.member_role {
                continue;
            }
            let finished =
                self.db.onboarding_state(user.id)? == crate::models::OnboardingState::Complete;
            let graced = self.db.onboarding_grace_deadline(user.id)?.is_some();
            members.push((user.id, finished, graced));
        }
        let targets = crate::onboarding::launch_targets(&members);
        let given = if dry_run {
            0
        } else {
            self.db.grant_onboarding_grace(&targets, now, deadline)?
        };
        let report = OnboardingLaunch {
            dry_run,
            members: members.len(),
            already_finished: members.iter().filter(|(_, f, _)| *f).count(),
            already_in_grace: members.iter().filter(|(_, f, g)| !*f && *g).count(),
            to_be_given_grace: targets.len(),
            given_grace: given,
            deadline,
            gate_on: cfg.onboarding_required,
            emails_on: cfg.onboarding_emails,
        };
        if !dry_run {
            self.audit_by(
                AuditEventType::MembershipOnboardingLaunched,
                None,
                Some(actor),
                serde_json::json!({
                    "members": report.members,
                    "already_finished": report.already_finished,
                    "already_in_grace": report.already_in_grace,
                    "given_grace": report.given_grace,
                    "deadline": report.deadline,
                }),
            );
        }
        Ok(report)
    }

    /// The role to hold `uid` at for onboarding (#297), or `None` when the
    /// gate is off or they have finished the space's course.
    ///
    /// A space with no course holds nobody. The gate refuses to switch on
    /// without one (boot and reload, `membership_config_error`); if the
    /// course is emptied afterwards, holding every member back would shut
    /// every door at once, so this fails open and says so.
    fn onboarding_hold_role(&self, uid: Uuid) -> Result<Option<String>, DatabaseError> {
        let cfg = self.config.get_config().membership;
        if !cfg.onboarding_required || cfg.onboarding_role.trim().is_empty() {
            return Ok(None);
        }
        Ok(match self.db.onboarding_state(uid)? {
            crate::models::OnboardingState::Complete => None,
            // Within the launch's grace (#299) their access stands.
            crate::models::OnboardingState::Incomplete => {
                let deadline = self.db.onboarding_grace_deadline(uid)?;
                (!crate::onboarding::in_grace(deadline, Utc::now())).then_some(cfg.onboarding_role)
            }
            crate::models::OnboardingState::NoCourse => {
                warn!(
                    "membership: onboarding is required but the space has no course; \
                     nobody is held back"
                );
                None
            }
        })
    }

    /// Decide one member's tier again after their onboarding may have changed
    /// (#297): a step signed or completed, its completion edited, or a
    /// document published that everyone must sign again. Does nothing unless
    /// the gate is on, so a deploy with it off changes nobody; and nothing
    /// for someone not enrolled, whom dues do not cover.
    pub fn reassess_onboarding(&self, uid: Uuid) -> Result<(), DatabaseError> {
        if !self.enabled() || !self.config.get_config().membership.onboarding_required {
            return Ok(());
        }
        let Some(user) = self.db.find_user_by_id(uid)? else {
            return Ok(());
        };
        if user.membership_next_due_at.is_none() {
            return Ok(());
        }
        let terms = self.terms_for(&user)?;
        self.apply_role(&user, true, &terms)
    }

    /// [`Self::reassess_onboarding`] for every enrolled member: after a
    /// document everyone must sign again, and daily, since a completion that
    /// expires with time raises no event. Returns how many failed.
    ///
    /// With the gate off it releases whoever the gate held -- an enrolled
    /// member [`held_by_onboarding`] -- and touches nobody else, so switching
    /// the gate off undoes it without waiting for each member's renewal. With
    /// no onboarding role named, as shipped, it does nothing at all.
    pub fn reassess_onboarding_all(&self) -> Result<usize, DatabaseError> {
        if !self.enabled() {
            return Ok(0);
        }
        let cfg = self.config.get_config().membership;
        if !cfg.onboarding_required && cfg.onboarding_role.trim().is_empty() {
            return Ok(0); // never switched on, or nothing named to release
        }
        let mut errors = 0;
        for user in self.db.enrolled_users()? {
            let result = if cfg.onboarding_required {
                self.reassess_onboarding(user.id)
            } else {
                self.release_if_held(&user, &cfg.onboarding_role)
            };
            if let Err(e) = result {
                errors += 1;
                warn!("membership: onboarding for {} failed: {e}", user.email);
            }
        }
        Ok(errors)
    }

    /// With the gate off: decide again a paid member the gate held, which
    /// grants their plan's member role.
    fn release_if_held(&self, user: &User, onboarding_role: &str) -> Result<(), DatabaseError> {
        if held_by_onboarding(&self.db.user_primary_role(user.id)?, onboarding_role) {
            let terms = self.terms_for(user)?;
            self.apply_role(user, true, &terms)?;
        }
        Ok(())
    }

    /// Write a tier change and record it: the module's own, or a proposal an
    /// administrator applied (`applied` is the proposal and who applied it).
    fn write_tier(
        &self,
        uid: Uuid,
        change: &Change,
        applied: Option<(Uuid, Uuid)>,
    ) -> Result<(), DatabaseError> {
        let Some(to) = change.to_role.as_deref() else {
            return Ok(());
        };
        self.db.set_user_primary_role(uid, to)?;
        // A role change moves the user in/out of role-based door allow-lists.
        self.door_service.republish_all();
        self.track_onboarding(uid, to)?;
        let event = match change.kind {
            ChangeKind::Grant => AuditEventType::MembershipGranted,
            ChangeKind::Removal => AuditEventType::MembershipRevoked,
        };
        let mut data = serde_json::json!({ "from": change.from_role, "to": to });
        if let Some((proposal, _)) = applied {
            data["proposal_id"] = serde_json::json!(proposal);
        }
        self.audit_by(event, Some(uid), applied.map(|(_, a)| a), data);
        Ok(())
    }

    /// Put one change the module wants to make to its rule (cutover todo 4).
    /// Returns whether to make it now. Shadow mode records a proposal; off
    /// and automatic close any proposal of it still open, since neither will
    /// leave it waiting for an administrator.
    fn gate(&self, uid: Uuid, change: &Change, origin: Origin) -> Result<bool, DatabaseError> {
        if origin == Origin::Admin {
            return Ok(true);
        }
        let mode = mode_for(
            &self.db.membership_automation_rules()?,
            uid,
            self.db.member_arrival(uid)?,
            change.kind,
        );
        match mode {
            Mode::Automatic => {
                self.db.settle_role_change(uid, &change.key)?;
                Ok(true)
            }
            Mode::Off => {
                self.db.settle_role_change(uid, &change.key)?;
                Ok(false)
            }
            Mode::Shadow => {
                let open = self.db.open_role_proposal(uid, &change.key)?;
                let recorded = open.as_ref().and_then(|p| {
                    Some(Recorded {
                        id: p.id,
                        kind: ChangeKind::parse(&p.kind)?,
                        from_role: p.from_role.clone(),
                        to_role: p.to_role.clone(),
                    })
                });
                let dismissed = self.db.role_dismissal_holds(uid, change)?;
                match shadow_step(recorded.as_ref(), dismissed, change) {
                    ShadowStep::Insert => self.propose(uid, change)?,
                    ShadowStep::Touch(id) => {
                        // Not open any more: an administrator applied or
                        // dismissed it a moment ago. Their decision stands,
                        // and the next pass judges the change afresh.
                        if !self.db.touch_role_proposal(id)? {
                            info!("membership: proposal {id} was closed while it was being seen again");
                        }
                    }
                    ShadowStep::Replace(id) => {
                        self.db.resolve_role_proposal(id, "superseded", None)?;
                        self.propose(uid, change)?;
                    }
                    ShadowStep::SupersedeOnly(id) => {
                        self.db.resolve_role_proposal(id, "superseded", None)?;
                    }
                    ShadowStep::Suppressed => {}
                }
                Ok(false)
            }
        }
    }

    /// Record a proposal, and audit it at info: a name never reaches the
    /// alert feed or a webhook from here; the daily digest carries counts.
    fn propose(&self, uid: Uuid, change: &Change) -> Result<(), DatabaseError> {
        let new = crate::models::NewMembershipRoleProposal {
            user_id: uid,
            change_key: change.key.clone(),
            kind: change.kind.as_str().to_string(),
            from_role: change.from_role.clone(),
            to_role: change.to_role.clone(),
            role_id: change.role_id,
            reason: change.reason.clone(),
        };
        if let Some(p) = self.db.insert_role_proposal(&new)? {
            self.audit(
                AuditEventType::MembershipRoleChangeProposed,
                Some(uid),
                serde_json::json!({
                    "proposal_id": p.id,
                    "change": p.change_key,
                    "kind": p.kind,
                    "from": p.from_role,
                    "to": p.to_role,
                    "reason": p.reason,
                }),
            );
        }
        Ok(())
    }

    /// Apply a proposal for `actor` (cutover todo 4): exactly the change it
    /// records, provided the person is still as they were when it was
    /// proposed, through the same writes and audit records as the module's
    /// own changes. A proposal that no longer fits is superseded instead.
    pub fn apply_proposal(&self, id: Uuid, actor: Uuid) -> Result<(), ApplyError> {
        let p = self.db.role_proposal(id)?.ok_or(ApplyError::NotFound)?;
        if p.status != "open" {
            return Err(ApplyError::Closed(p.status));
        }
        let kind = ChangeKind::parse(&p.kind).ok_or(ApplyError::NotFound)?;
        let change = Change {
            key: p.change_key.clone(),
            kind,
            from_role: p.from_role.clone(),
            to_role: p.to_role.clone(),
            role_id: p.role_id,
            reason: p.reason.clone(),
        };
        let graph = self.db.rbac();
        if p.change_key == TIER_KEY {
            let now = self.db.user_primary_role(p.user_id)?;
            if p.from_role.as_deref() != Some(now.as_str()) {
                return self.stale(id, format!("their tier is now {now}"));
            }
            let to = p.to_role.as_deref().unwrap_or_default();
            // A tier billing may give (#301): never staff or admin, never
            // above the member tier, whatever either is called.
            if let Some(why) = crate::membership_plans::billing_tier_error(&graph, to) {
                return Err(ApplyError::Refused(why));
            }
            self.claim(id, actor)?;
            if let Err(e) = self.write_tier(p.user_id, &change, Some((id, actor))) {
                self.unclaim(id);
                return Err(e.into());
            }
            return Ok(());
        }
        let Some(role) = p.role_id else {
            return Err(ApplyError::NotFound);
        };
        let name = graph.name_of(role).unwrap_or_else(|| role.to_string());
        let held = self.db.plan_granted_roles(p.user_id)?.contains(&role);
        match kind {
            ChangeKind::Grant if held => {
                return self.stale(id, format!("they hold {name} already"))
            }
            ChangeKind::Removal if !held => {
                return self.stale(id, format!("their plan no longer gives them {name}"))
            }
            _ => {}
        }
        if kind == ChangeKind::Grant {
            if let Some(why) = crate::membership_plans::extra_role_error(&graph, &name) {
                return Err(ApplyError::Refused(why));
            }
        }
        self.claim(id, actor)?;
        let written = match kind {
            ChangeKind::Grant => self.db.grant_plan_role(p.user_id, role),
            ChangeKind::Removal => self.db.revoke_plan_role(p.user_id, role),
        };
        if let Err(e) = written {
            self.unclaim(id);
            return Err(e.into());
        }
        self.door_service.republish_all();
        let plan = self
            .db
            .find_user_by_id(p.user_id)?
            .and_then(|u| u.membership_plan_id);
        let event = match kind {
            ChangeKind::Grant => AuditEventType::MembershipPlanRolesGranted,
            ChangeKind::Removal => AuditEventType::MembershipPlanRolesRemoved,
        };
        self.audit_by(
            event,
            Some(p.user_id),
            Some(actor),
            serde_json::json!({ "roles": [name], "plan_id": plan, "proposal_id": id }),
        );
        Ok(())
    }

    /// Dismiss a proposal for `actor`. The same change is not proposed again
    /// until the module has once found it unwanted.
    pub fn dismiss_proposal(&self, id: Uuid, actor: Uuid) -> Result<(), ApplyError> {
        let p = self.db.role_proposal(id)?.ok_or(ApplyError::NotFound)?;
        if !self
            .db
            .resolve_role_proposal(id, "dismissed", Some(actor))?
        {
            let now = self
                .db
                .role_proposal(id)?
                .map(|p| p.status)
                .unwrap_or_default();
            return Err(ApplyError::Closed(now));
        }
        self.audit_by(
            AuditEventType::MembershipRoleChangeDismissed,
            Some(p.user_id),
            Some(actor),
            serde_json::json!({
                "proposal_id": id,
                "change": p.change_key,
                "kind": p.kind,
                "from": p.from_role,
                "to": p.to_role,
            }),
        );
        Ok(())
    }

    fn stale(&self, id: Uuid, why: String) -> Result<(), ApplyError> {
        self.db.resolve_role_proposal(id, "superseded", None)?;
        Err(ApplyError::Stale(why))
    }

    /// Claim an open proposal for applying; one claim wins.
    fn claim(&self, id: Uuid, actor: Uuid) -> Result<(), ApplyError> {
        if self.db.resolve_role_proposal(id, "applied", Some(actor))? {
            return Ok(());
        }
        let now = self
            .db
            .role_proposal(id)?
            .map(|p| p.status)
            .unwrap_or_default();
        Err(ApplyError::Closed(now))
    }

    fn unclaim(&self, id: Uuid) {
        match self.db.reopen_role_proposal(id) {
            Ok(true) => {}
            Ok(false) => error!(
                "membership: proposal {id} was claimed and not applied, and was no longer \
                 marked applied, so it was not reopened"
            ),
            Err(e) => {
                error!("membership: proposal {id} was claimed, not applied, and not reopened: {e}")
            }
        }
    }

    /// The extra roles each plan may grant now (#271): plan id to role ids,
    /// every role past [`extra_role_error`]. A role a plan names that fails it
    /// is left out, so it is never granted and is taken back where it was.
    /// With `report`, each one is logged and audited as a warning; the cycle
    /// and boot report, the per-member paths do not, so one bad plan raises
    /// one alert a day rather than one per member.
    pub fn plan_grants(
        &self,
        report: bool,
    ) -> Result<std::collections::HashMap<Uuid, Vec<Uuid>>, DatabaseError> {
        let graph = self.db.rbac();
        let mut out = std::collections::HashMap::new();
        for (plan, roles) in self.db.membership_plan_roles()? {
            let mut ok = Vec::new();
            for (role_id, name) in roles {
                match crate::membership_plans::extra_role_error(&graph, &name) {
                    None => ok.push(role_id),
                    Some(why) if report => {
                        warn!("membership: plan {plan} names role {name:?}, refused: {why}");
                        self.audit(
                            AuditEventType::MembershipPlanRoleRefused,
                            None,
                            serde_json::json!({ "plan_id": plan, "role": name, "reason": why }),
                        );
                    }
                    Some(_) => {}
                }
            }
            out.insert(plan, ok);
        }
        Ok(out)
    }

    /// Make the roles a member's plan has granted them what it grants now
    /// (#271): the plan's extra roles while they are enrolled, none while
    /// they are not. Only what the plan granted is taken back; a role also
    /// given by hand stays. Returns whether anything changed.
    pub fn sync_plan_roles(
        &self,
        uid: Uuid,
        grants: &std::collections::HashMap<Uuid, Vec<Uuid>>,
        origin: Origin,
    ) -> Result<bool, DatabaseError> {
        let Some(user) = self.db.find_user_by_id(uid)? else {
            return Ok(false);
        };
        let desired: Vec<Uuid> = if user.membership_next_due_at.is_some() {
            let plan = self.db.membership_plan_of(user.membership_plan_id)?;
            grants.get(&plan.id).cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        let held = self.db.plan_granted_roles(uid)?;
        let (grant, remove) = crate::membership_plans::plan_role_changes(&desired, &held);
        // A plan role change proposed before and no longer wanted is closed.
        let wanted: Vec<String> = grant
            .iter()
            .chain(&remove)
            .map(|r| plan_role_key(*r))
            .collect();
        self.db.settle_plan_roles_except(uid, &wanted)?;
        let graph = self.db.rbac();
        let name = |id: Uuid| graph.name_of(id).unwrap_or_else(|| id.to_string());
        let enrolled = user.membership_next_due_at.is_some();
        let mut granting = Vec::new();
        for role in grant {
            let change = Change {
                key: plan_role_key(role),
                kind: ChangeKind::Grant,
                from_role: None,
                to_role: Some(name(role)),
                role_id: Some(role),
                reason: "their plan gives it".to_string(),
            };
            if self.gate(uid, &change, origin)? {
                granting.push(role);
            }
        }
        let mut removing = Vec::new();
        for role in remove {
            let change = Change {
                key: plan_role_key(role),
                kind: ChangeKind::Removal,
                from_role: Some(name(role)),
                to_role: None,
                role_id: Some(role),
                reason: if enrolled {
                    "their plan no longer gives it".to_string()
                } else {
                    "they are not enrolled".to_string()
                },
            };
            if self.gate(uid, &change, origin)? {
                removing.push(role);
            }
        }
        let (grant, remove) = (granting, removing);
        if grant.is_empty() && remove.is_empty() {
            return Ok(false);
        }
        for role in &grant {
            self.db.grant_plan_role(uid, *role)?;
        }
        for role in &remove {
            self.db.revoke_plan_role(uid, *role)?;
        }
        // A role change moves the member in or out of has_role rules.
        self.door_service.republish_all();
        let names = |ids: &[Uuid]| -> Vec<String> {
            let graph = self.db.rbac();
            ids.iter()
                .map(|id| graph.name_of(*id).unwrap_or_else(|| id.to_string()))
                .collect()
        };
        if !grant.is_empty() {
            self.audit(
                AuditEventType::MembershipPlanRolesGranted,
                Some(uid),
                serde_json::json!({ "roles": names(&grant), "plan_id": user.membership_plan_id }),
            );
        }
        if !remove.is_empty() {
            self.audit(
                AuditEventType::MembershipPlanRolesRemoved,
                Some(uid),
                serde_json::json!({
                    "roles": names(&remove),
                    "plan_id": user.membership_plan_id,
                    "enrolled": user.membership_next_due_at.is_some(),
                }),
            );
        }
        Ok(true)
    }

    /// Bring every member's plan-granted roles in line (#271): the enrolled,
    /// and anyone still holding a role a plan granted. This is how an edit to
    /// a plan's roles reaches its members, and how a role that has become too
    /// powerful is taken back. Returns `(members changed, errors)`.
    pub fn reconcile_plan_roles(&self, origin: Origin) -> Result<(usize, usize), DatabaseError> {
        let grants = self.plan_grants(true)?;
        let mut users: std::collections::BTreeSet<Uuid> = self
            .db
            .enrolled_users()?
            .into_iter()
            .map(|u| u.id)
            .collect();
        users.extend(self.db.users_with_plan_roles()?);
        let (mut changed, mut errors) = (0, 0);
        for uid in users {
            match self.sync_plan_roles(uid, &grants, origin) {
                Ok(true) => changed += 1,
                Ok(false) => {}
                Err(e) => {
                    errors += 1;
                    warn!("membership: plan roles for {uid} failed: {e}");
                }
            }
        }
        Ok((changed, errors))
    }

    /// Move an enrolled member's tier from what `old` granted to what `new`
    /// grants (#271): a change of plan, or an edit to their plan's member role.
    ///
    /// Returns the `(from, to)` role names when a role was written, for the
    /// caller's audit record. Someone not enrolled holds nothing a plan gave,
    /// so nothing moves; someone above the old plan's tier was raised by hand
    /// and is left alone (`plan_change_tier`). An admin is always above it, so
    /// the last-admin guard has nothing to do here.
    pub fn retier_for_plan(
        &self,
        user: &User,
        old: &PlanTerms,
        new: &PlanTerms,
        origin: Origin,
    ) -> Result<Option<(String, String)>, DatabaseError> {
        // The old plan's extra roles go and the new plan's come (#271), now,
        // as the tier does. Every change of plan comes through here, after
        // the new plan is stored, which is what the sync reads.
        let grants = self.plan_grants(false)?;
        self.sync_plan_roles(user.id, &grants, origin)?;
        if user.membership_next_due_at.is_none() {
            return Ok(None);
        }
        let graph = self.db.rbac();
        let old_level = graph.level_of_name(&old.member_role).unwrap_or(0);
        let new_level = graph.level_of_name(&new.member_role).unwrap_or(0);
        let current_level = self.db.user_effective_level(user.id)?;
        let Some(to) = crate::membership_plans::plan_change_tier(
            current_level,
            old_level,
            &new.member_role,
            new_level,
        ) else {
            return Ok(None);
        };
        let from = self.db.user_primary_role(user.id)?;
        let change = Change {
            key: TIER_KEY.to_string(),
            kind: tier_kind(current_level, new_level),
            from_role: Some(from.clone()),
            to_role: Some(to.clone()),
            role_id: None,
            reason: format!("their plan changed to {}", new.name),
        };
        if !self.gate(user.id, &change, origin)? {
            return Ok(None);
        }
        self.db.set_user_primary_role(user.id, &to)?;
        // A tier change moves the member in or out of role-based allow-lists.
        self.door_service.republish_all();
        Ok(Some((from, to)))
    }

    /// Every Stripe price the deployment knows and the plan each means (#273).
    pub fn price_map(&self) -> Result<crate::membership_prices::PriceMap, DatabaseError> {
        price_map(&self.db, &self.config.get_config().stripe.price_id)
    }

    /// Put a member on `target` because Stripe says so (#273): a checkout for
    /// that plan completed, or their subscription is on one of its prices.
    /// Their tier follows as for any change of plan, and the move is on the
    /// record with where it came from. Returns whether anything changed.
    pub fn move_to_plan(
        &self,
        user: &User,
        target: &crate::models::MembershipPlan,
        source: &str,
        detail: serde_json::Value,
    ) -> Result<bool, DatabaseError> {
        let current = self.db.membership_plan_of(user.membership_plan_id)?;
        if current.id == target.id {
            return Ok(false);
        }
        // The default is stored as no plan, so there is one way to be on it.
        let stored = (!target.is_default).then_some(target.id);
        self.db.set_user_membership_plan(user.id, stored)?;
        let cfg = self.config.get_config().membership;
        let (from, to) = (plan_terms(&current, &cfg), plan_terms(target, &cfg));
        let role = self.retier_for_plan(user, &from, &to, Origin::Automation)?;
        self.audit(
            AuditEventType::MembershipPlanAssigned,
            Some(user.id),
            serde_json::json!({
                "from": { "plan_id": current.id, "name": from.name },
                "to": { "plan_id": target.id, "name": to.name },
                "role": role.map(|(from, to)| serde_json::json!({ "from": from, "to": to })),
                "source": source,
                "detail": detail,
            }),
        );
        Ok(true)
    }

    /// Act on the price a member's subscription or paid invoice is for (#273):
    /// move them to the plan that claims it, or, where it cannot be resolved,
    /// leave their plan alone and raise an alert naming the customer and the
    /// price. Never a guess. The caller has already credited the money.
    ///
    /// `paid` is what the payment came to, in minor units, where it is known:
    /// a member brought over by the import who paid at least the default
    /// plan's dues is on it whatever their legacy price
    /// (`membership_prices::standard_for_import`).
    pub fn apply_stripe_price(
        &self,
        uid: Uuid,
        customer: &str,
        price: &str,
        quantity: i64,
        paid: Option<i64>,
        source: &str,
    ) -> Result<(), DatabaseError> {
        use crate::membership_prices::{price_decision, standard_for_import, PriceDecision};
        let Some(user) = self.db.find_user_by_id(uid)? else {
            return Ok(());
        };
        let map = self.price_map()?;
        let current = self.db.membership_plan_of(user.membership_plan_id)?;
        let now = Utc::now();
        let has_amount_override = self
            .live_override(uid)?
            .is_some_and(|o| o.applies_at(now) && o.amount.is_some());
        let detail = serde_json::json!({
            "customer": customer,
            "price": price,
            "quantity": quantity,
        });
        let imported = self.db.member_arrival(uid)? == Some(crate::membership_automation::IMPORT);
        let asked = price_decision(&map, current.id, price, quantity, has_amount_override);
        let decision = standard_for_import(
            asked.clone(),
            imported,
            current.is_default,
            paid,
            // The plan's terms, not its row: the default plan's dues are
            // `[membership]`'s, and its own columns are ignored.
            decimal_to_minor_units(&plan_terms(&current, &self.config.get_config().membership).due),
        );
        if decision != asked {
            info!(
                "membership: {source}: imported member {uid} paid {paid:?} at legacy price \
                 {price} x{quantity}; taken as the standard dues"
            );
        }
        match decision {
            PriceDecision::Keep => {}
            PriceDecision::Move(plan_id) => match self.db.membership_plan(plan_id)? {
                Some(target) => {
                    self.move_to_plan(&user, &target, source, detail)?;
                }
                // The plan went between the lookup and here: nothing to move to.
                None => warn!("membership: price {price} names a plan that no longer exists"),
            },
            PriceDecision::Unresolved(reason) => {
                warn!(
                    "membership: {source}: price {price} x{quantity} for customer {customer} \
                     is unresolved ({reason}); plan left as it is"
                );
                self.audit(
                    AuditEventType::MembershipPriceUnresolved,
                    Some(uid),
                    serde_json::json!({
                        "customer": customer,
                        "price": price,
                        "quantity": quantity,
                        "reason": reason,
                        "source": source,
                    }),
                );
            }
        }
        Ok(())
    }

    /// Run one renewal cycle: the Stripe poll backbone, then the dues pass.
    /// Safe to call from the ticker or the admin "reconcile now" endpoint.
    pub async fn run_cycle(&self) -> MembershipCycleOutcome {
        let started_at = Utc::now();
        let mut outcome = MembershipCycleOutcome::default();
        if !self.enabled() {
            outcome.error = Some("membership module is disabled".to_string());
            self.record_run(started_at, &outcome);
            return outcome;
        }

        // 1. Backbone: re-credit any paid Stripe invoice missing from the ledger,
        //    so a dropped webhook cannot wrongly lapse a paying member. Runs
        //    before the dues pass so a caught-up credit prevents a spurious lapse.
        if let Some(stripe) = &self.stripe {
            match self.db.users_with_stripe_customer() {
                Ok(pairs) => {
                    for (user, link) in pairs {
                        let customer = link.customer_id.clone();
                        match stripe.list_paid_invoices(&customer).await {
                            Ok(invoices) => {
                                // Oldest first (Stripe lists newest first), so
                                // where several are new the latest price is the
                                // one the member ends on (#273).
                                for inv in invoices.into_iter().rev() {
                                    match self.record_credit(
                                        &user,
                                        LedgerEntryType::StripePayment,
                                        minor_units_to_decimal(inv.amount_paid),
                                        Some(inv.id.clone()),
                                        Some("Stripe invoice (reconciled)".to_string()),
                                        None,
                                    ) {
                                        Ok(true) => {
                                            outcome.credited += 1;
                                            info!(
                                                "membership: reconcile credited invoice {} for {}",
                                                inv.id, user.email
                                            );
                                            // Only for an invoice new to the
                                            // ledger: the poll re-lists old ones
                                            // every cycle, and an old price must
                                            // not move anyone back (#273).
                                            if let Some((price, qty)) = &inv.price {
                                                if let Err(e) = self.apply_stripe_price(
                                                    user.id,
                                                    &customer,
                                                    price,
                                                    *qty,
                                                    Some(inv.amount_paid),
                                                    "reconcile",
                                                ) {
                                                    outcome.errors += 1;
                                                    warn!(
                                                        "membership: reconcile price failed: {e}"
                                                    );
                                                }
                                            }
                                        }
                                        Ok(false) => {}
                                        Err(e) => {
                                            outcome.errors += 1;
                                            warn!("membership: reconcile credit failed: {e}");
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                outcome.errors += 1;
                                warn!(
                                    "membership: list_paid_invoices for {} failed: {e}",
                                    user.email
                                );
                            }
                        }
                    }
                }
                Err(e) => {
                    outcome.error = Some(format!("load stripe-linked users: {e}"));
                    self.record_run(started_at, &outcome);
                    return outcome;
                }
            }
        }

        // 2. Dues pass, over users enrolled after the poll (so a membership the
        //    poll just started is included).
        let enrolled = match self.db.enrolled_users() {
            Ok(v) => v,
            Err(e) => {
                outcome.error = Some(format!("load enrolled users: {e}"));
                self.record_run(started_at, &outcome);
                return outcome;
            }
        };
        for user in enrolled {
            outcome.users_checked += 1;
            if let Err(e) = self.settle_renewal(&user, &mut outcome) {
                outcome.errors += 1;
                warn!("membership: renewal for {} failed: {e}", user.email);
            }
        }

        // 3. Plan roles (#271): after the dues pass, so a lapse this cycle has
        //    already happened; this is also where an edit to a plan's roles
        //    reaches its members.
        match self.reconcile_plan_roles(Origin::Automation) {
            Ok((_, errors)) => outcome.errors += errors,
            Err(e) => {
                outcome.errors += 1;
                warn!("membership: plan roles pass failed: {e}");
            }
        }

        // 4. Onboarding (#297): a course completion that has expired since
        //    yesterday raised no event, so each enrolled member is decided
        //    again. With the gate off, only whoever it held is released.
        match self.reassess_onboarding_all() {
            Ok(errors) => outcome.errors += errors,
            Err(e) => {
                outcome.errors += 1;
                warn!("membership: onboarding pass failed: {e}");
            }
        }

        // 5. Onboarding's emails (#298): after the pass above, so the table
        //    says who is held now, and a member it just released is not
        //    reminded.
        match self.onboarding_mail_pass().await {
            Ok(errors) => outcome.errors += errors,
            Err(e) => {
                outcome.errors += 1;
                warn!("membership: onboarding mail pass failed: {e}");
            }
        }

        // 6. The daily digest of proposed role changes: counts only.
        if let Err(e) = self.send_digest_if_due() {
            outcome.errors += 1;
            warn!("membership: proposals digest failed: {e}");
        }

        outcome.ok = outcome.error.is_none();
        self.record_run(started_at, &outcome);
        outcome
    }

    /// Audit the day's counts of proposed role changes, at most once a day
    /// and only when there is something to count (cutover todo 4). The event
    /// is a notice in the membership category, so a class webhook for that
    /// category carries it to Discord; it holds no names.
    fn send_digest_if_due(&self) -> Result<(), DatabaseError> {
        let last = self
            .db
            .last_audit_at(AuditEventType::MembershipProposalsDigest)?;
        if !crate::membership_automation::digest_due(last, Utc::now()) {
            return Ok(());
        }
        let mut counts = self.db.role_proposal_counts(last)?;
        // Members the onboarding gate holds (#298): waiting, like a proposal.
        counts.onboarding_waiting = self.db.onboarding_waiting_count()?;
        if !counts.worth_sending() {
            return Ok(());
        }
        self.audit(
            AuditEventType::MembershipProposalsDigest,
            None,
            serde_json::json!({
                "open": counts.open,
                "proposed": counts.proposed,
                "applied": counts.applied,
                "dismissed": counts.dismissed,
                "onboarding_waiting": counts.onboarding_waiting,
                "since": last,
            }),
        );
        Ok(())
    }

    /// Deduct every period now due for one enrolled user, or lapse them the
    /// moment the balance cannot cover the next period. The loop catches a member
    /// up across a gap (server was down) or spends a large prepaid balance; it is
    /// bounded because each deduction advances the anniversary into the future.
    fn settle_renewal(
        &self,
        user: &User,
        outcome: &mut MembershipCycleOutcome,
    ) -> Result<(), DatabaseError> {
        let grace = self.grace_days();
        let now = Utc::now();
        // Re-read the user so `next_due` reflects the poll's writes this pass.
        let Some(mut user) = self.db.find_user_by_id(user.id)? else {
            return Ok(());
        };
        // The member's own plan: its dues, its period, its lapsed role. And
        // their own override (#272), judged period by period: a catch-up
        // across the end of an override charges the plan's dues from there.
        let terms = self.terms_for(&user)?;
        let live = self.live_override(user.id)?;

        let mut guard = 0;
        while let Some(next_due) = user.membership_next_due_at {
            guard += 1;
            if guard > 1200 {
                // ~100 years of monthly periods: a runaway, not a real gap.
                warn!("membership: renewal loop cap hit for {}", user.email);
                break;
            }
            if !dues_due(next_due, now, grace) {
                break;
            }
            let due = crate::membership_dues::dues_for_period(&terms.due, live.as_ref(), next_due);
            if self.db.user_balance(user.id)? >= due {
                // An exempt period is covered with nothing charged or posted.
                if due > BigDecimal::from(0) {
                    self.post_dues(user.id, &due)?;
                    outcome.dues_charged += 1;
                }
                let next = advance_period(next_due, terms.period);
                self.db.set_membership_next_due(user.id, Some(next))?;
                self.apply_role(&user, true, &terms)?;
                user.membership_next_due_at = Some(next);
            } else {
                // Cannot cover: end the membership (no debt), downgrade.
                self.db.set_membership_next_due(user.id, None)?;
                self.apply_role(&user, false, &terms)?;
                outcome.lapsed += 1;
                user.membership_next_due_at = None;
            }
        }
        Ok(())
    }

    fn record_run(&self, started_at: DateTime<Utc>, outcome: &MembershipCycleOutcome) {
        let run = NewMembershipSyncRun {
            started_at,
            finished_at: Utc::now(),
            users_checked: outcome.users_checked as i32,
            dues_charged: outcome.dues_charged as i32,
            lapsed: outcome.lapsed as i32,
            errors: outcome.errors as i32,
            ok: outcome.ok,
            error: outcome.error.clone(),
        };
        if let Err(e) = self.db.record_membership_sync_run(&run) {
            warn!("membership: failed to record sync run: {e}");
        }
    }

    /// Best-effort audit write; a failure never fails the operation.
    fn audit(&self, event: AuditEventType, user_id: Option<Uuid>, data: serde_json::Value) {
        self.audit_by(event, user_id, None, data)
    }

    /// As [`Self::audit`], naming the administrator who acted.
    fn audit_by(
        &self,
        event: AuditEventType,
        user_id: Option<Uuid>,
        actor_id: Option<Uuid>,
        data: serde_json::Value,
    ) {
        let log = NewAuditLog {
            event_type: event.as_str().to_string(),
            user_id,
            actor_id,
            event_data: data,
            ip_address: None,
            user_agent: None,
        };
        if let Err(e) = self.db.create_audit_log(&log) {
            error!("membership: failed to write audit {}: {e}", event.as_str());
        }
    }
}

/// Convert an integer count of minor currency units (Stripe amounts, e.g. cents)
/// to a `BigDecimal` with two-place scale, exactly (no float, no division).
///
/// Built from a formatted decimal literal so it depends only on `BigDecimal`'s
/// `FromStr`, not on an optional `num-bigint` re-export.
pub fn minor_units_to_decimal(minor: i64) -> BigDecimal {
    let sign = if minor < 0 { "-" } else { "" };
    let abs = minor.unsigned_abs();
    BigDecimal::from_str(&format!("{sign}{}.{:02}", abs / 100, abs % 100))
        .expect("a formatted decimal literal always parses")
}

/// Convert a decimal amount to integer minor units (e.g. cents), rounding to the
/// nearest unit. Used to price a one-shot Stripe checkout inline. Reads the
/// rounded integer back through its string, so it depends only on `BigDecimal`'s
/// `Mul`/`round`/`Display`, not on an optional `num-traits` re-export.
pub fn decimal_to_minor_units(amount: &BigDecimal) -> i64 {
    let scaled = (amount.clone() * BigDecimal::from(100)).round(0);
    scaled.to_string().parse::<i64>().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn dt(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, 12, 0, 0).unwrap()
    }

    // --- plan_role_transition: the full worked-cases table -------------------
    //
    // Levels are the dev taxonomy: guest 1, historical 2, active 3, staff 4,
    // admin 5. member_role = active (3), lapsed_role = historical (2).
    const GUEST: i16 = 1;
    const HISTORICAL: i16 = 2;
    const ACTIVE: i16 = 3;
    const STAFF: i16 = 4;
    const ADMIN: i16 = 5;

    fn plan(current_level: i16, entitled: bool, last_admin: bool) -> Option<String> {
        plan_role_transition(
            current_level,
            entitled,
            last_admin,
            "active",
            ACTIVE,
            "historical",
            HISTORICAL,
        )
    }

    // --- onboarding_role_transition (#297) -----------------------------------
    //
    // The ladder on the seeded 10-step scale, with an onboarding tier in the
    // gap #301 left for it: guest 10, historical 20, waiting 25, active 30,
    // staff 40, admin 50. `held` is a member who has not finished onboarding.
    mod onboarding {
        use super::super::onboarding_role_transition;

        const GUEST: i16 = 10;
        const HISTORICAL: i16 = 20;
        const WAITING: i16 = 25;
        const ACTIVE: i16 = 30;
        const STAFF: i16 = 40;
        const ADMIN: i16 = 50;

        fn decide(current: i16, entitled: bool, held: bool) -> Option<String> {
            decide_with(current, entitled, held.then_some(("waiting", WAITING)))
        }

        fn decide_with(current: i16, entitled: bool, hold: Option<(&str, i16)>) -> Option<String> {
            onboarding_role_transition(
                current,
                entitled,
                false,
                "active",
                ACTIVE,
                "historical",
                HISTORICAL,
                hold,
            )
        }

        fn some(role: &str) -> Option<String> {
            Some(role.to_string())
        }

        #[test]
        fn a_paid_member_who_has_not_finished_is_held_at_the_onboarding_role() {
            assert_eq!(decide(GUEST, true, true), some("waiting"));
            assert_eq!(decide(HISTORICAL, true, true), some("waiting"));
            // Already waiting: nothing to write.
            assert_eq!(decide(WAITING, true, true), None);
        }

        #[test]
        fn a_member_whose_onboarding_goes_stale_drops_back_to_waiting() {
            // A waiver everyone must sign again: an active member who has not
            // signed it loses the member role, though their dues are paid.
            assert_eq!(decide(ACTIVE, true, true), some("waiting"));
        }

        #[test]
        fn staff_and_admins_are_never_moved_by_the_gate() {
            assert_eq!(decide(STAFF, true, true), None);
            assert_eq!(decide(ADMIN, true, true), None);
        }

        #[test]
        fn finishing_onboarding_grants_the_member_role() {
            assert_eq!(decide(WAITING, true, false), some("active"));
            assert_eq!(decide(GUEST, true, false), some("active"));
            assert_eq!(decide(ACTIVE, true, false), None);
        }

        #[test]
        fn a_lapse_is_a_lapse_whether_or_not_onboarding_is_finished() {
            for held in [true, false] {
                assert_eq!(decide(WAITING, false, held), some("historical"));
                assert_eq!(decide(ACTIVE, false, held), some("historical"));
                assert_eq!(decide(HISTORICAL, false, held), None);
            }
        }

        #[test]
        fn with_the_gate_off_it_is_exactly_the_plan_transition() {
            // No hold for anyone: the deploy-is-a-no-op guarantee, case by case.
            for current in [GUEST, HISTORICAL, WAITING, ACTIVE, STAFF, ADMIN] {
                for entitled in [true, false] {
                    assert_eq!(
                        decide_with(current, entitled, None),
                        super::super::plan_role_transition(
                            current,
                            entitled,
                            false,
                            "active",
                            ACTIVE,
                            "historical",
                            HISTORICAL,
                        ),
                        "current {current}, entitled {entitled}"
                    );
                }
            }
        }

        #[test]
        fn only_a_member_at_the_onboarding_role_is_one_the_gate_held() {
            use super::super::held_by_onboarding;
            assert!(held_by_onboarding("waiting", "waiting"));
            assert!(held_by_onboarding("waiting", " waiting "));
            // Anyone at another tier, however ranked, is not the gate's.
            for role in ["guest", "historical", "probation", "active", "staff"] {
                assert!(!held_by_onboarding(role, "waiting"), "{role}");
            }
            // No onboarding role named: nobody, not even an empty name.
            assert!(!held_by_onboarding("waiting", ""));
            assert!(!held_by_onboarding("", " "));
        }

        #[test]
        fn a_hold_out_of_place_for_this_plan_is_ignored() {
            // A plan whose member role ranks at or below the onboarding role,
            // or an onboarding role at or below the lapsed role: billed as if
            // the gate were off, never granting more than the plan does.
            let at_member = Some(("waiting", ACTIVE));
            assert_eq!(decide_with(GUEST, true, at_member), some("active"));
            assert_eq!(decide_with(ACTIVE, true, at_member), None);
            let at_lapsed = Some(("waiting", HISTORICAL));
            assert_eq!(decide_with(GUEST, true, at_lapsed), some("active"));
        }
    }

    #[test]
    fn entitled_guest_is_granted_active() {
        assert_eq!(plan(GUEST, true, false), Some("active".to_string()));
    }

    #[test]
    fn entitled_active_and_above_are_left_alone() {
        assert_eq!(plan(ACTIVE, true, false), None);
        assert_eq!(plan(STAFF, true, false), None);
        assert_eq!(plan(ADMIN, true, false), None);
    }

    #[test]
    fn lapsed_active_staff_admin_are_downgraded() {
        assert_eq!(plan(ACTIVE, false, false), Some("historical".to_string()));
        // Staff and a non-last admin are downgraded on lapse too.
        assert_eq!(plan(STAFF, false, false), Some("historical".to_string()));
        assert_eq!(plan(ADMIN, false, false), Some("historical".to_string()));
    }

    #[test]
    fn the_last_admin_is_never_downgraded() {
        assert_eq!(plan(ADMIN, false, true), None);
    }

    #[test]
    fn lapsed_historical_and_guest_have_nothing_to_strip() {
        assert_eq!(plan(HISTORICAL, false, false), None);
        assert_eq!(plan(GUEST, false, false), None);
    }

    #[test]
    fn elevated_roles_are_never_restored_by_a_grant() {
        // A staff who lapsed to historical and pays again comes back as active
        // only, whatever the configured member_role -- a grant never yields staff.
        let granted = plan_role_transition(
            HISTORICAL,
            true,
            false,
            "active",
            ACTIVE,
            "historical",
            HISTORICAL,
        );
        assert_eq!(granted, Some("active".to_string()));
        assert_ne!(granted, Some("staff".to_string()));
    }

    // --- advance_period: calendar rollover ----------------------------------

    #[test]
    fn monthly_keeps_a_safe_day() {
        assert_eq!(
            advance_period(dt(2026, 1, 15), MembershipPeriod::Monthly).date_naive(),
            dt(2026, 2, 15).date_naive()
        );
        // Day 28 exists in every month, so it is never rolled.
        assert_eq!(
            advance_period(dt(2026, 1, 28), MembershipPeriod::Monthly).date_naive(),
            dt(2026, 2, 28).date_naive()
        );
    }

    #[test]
    fn monthly_rolls_a_nonexistent_day_to_the_first_of_next_month() {
        // Jan 31 -> (Feb has no 31st) -> Mar 1.
        assert_eq!(
            advance_period(dt(2026, 1, 31), MembershipPeriod::Monthly).date_naive(),
            dt(2026, 3, 1).date_naive()
        );
        // Jan 30 -> Mar 1 for the same reason (Feb 2026 is not a leap year).
        assert_eq!(
            advance_period(dt(2026, 1, 30), MembershipPeriod::Monthly).date_naive(),
            dt(2026, 3, 1).date_naive()
        );
    }

    #[test]
    fn yearly_leap_day_rolls_to_march_first() {
        // Feb 29 2028 (leap) + 1 year -> Feb 2029 has no 29th -> Mar 1.
        assert_eq!(
            advance_period(dt(2028, 2, 29), MembershipPeriod::Yearly).date_naive(),
            dt(2029, 3, 1).date_naive()
        );
    }

    #[test]
    fn quarterly_advances_three_months() {
        assert_eq!(
            advance_period(dt(2026, 1, 15), MembershipPeriod::Quarterly).date_naive(),
            dt(2026, 4, 15).date_naive()
        );
    }

    // --- dues_due: the grace boundary ---------------------------------------

    #[test]
    fn dues_are_not_due_before_the_grace_elapses() {
        let anniversary = dt(2026, 2, 15);
        // Exactly at the anniversary with a 1-day grace: not yet due.
        assert!(!dues_due(anniversary, dt(2026, 2, 15), 1));
        // The next day: due.
        assert!(dues_due(anniversary, dt(2026, 2, 16), 1));
        // With zero grace, due exactly at the anniversary.
        assert!(dues_due(anniversary, dt(2026, 2, 15), 0));
    }

    // --- minor-units conversion ---------------------------------------------

    #[test]
    fn minor_units_convert_without_float_error() {
        assert_eq!(
            minor_units_to_decimal(1050),
            BigDecimal::from_str("10.50").unwrap()
        );
        assert_eq!(
            minor_units_to_decimal(0),
            BigDecimal::from_str("0.00").unwrap()
        );
        assert_eq!(
            minor_units_to_decimal(7),
            BigDecimal::from_str("0.07").unwrap()
        );
    }

    #[test]
    fn decimal_to_minor_units_rounds_to_the_nearest_unit() {
        assert_eq!(
            decimal_to_minor_units(&BigDecimal::from_str("10.50").unwrap()),
            1050
        );
        assert_eq!(
            decimal_to_minor_units(&BigDecimal::from_str("25").unwrap()),
            2500
        );
        assert_eq!(
            decimal_to_minor_units(&BigDecimal::from_str("0.07").unwrap()),
            7
        );
        // Round-trips with the inverse.
        assert_eq!(
            minor_units_to_decimal(decimal_to_minor_units(
                &BigDecimal::from_str("30.00").unwrap()
            )),
            BigDecimal::from_str("30.00").unwrap()
        );
    }
}
