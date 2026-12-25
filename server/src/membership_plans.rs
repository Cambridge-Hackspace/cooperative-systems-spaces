//! Membership plans (#270, #271): what a plan's terms are, what makes one
//! valid, and what a change of plan does to a member's tier.
//!
//! Pure on purpose. Everything here takes the plan row and the configuration
//! as arguments and touches no database, so the rules -- above all "the
//! default plan is the configuration's" -- are unit-tested where they are
//! written. `membership` applies the terms; `api::membership` applies the
//! validation.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use bigdecimal::BigDecimal;
use tracing::warn;
use uuid::Uuid;

use crate::config::{MembershipConfig, MembershipPeriod};
use crate::models::MembershipPlan;

/// How often a plan's dues fall due, as the `membership_plans.due_period`
/// CHECK spells it. Duplicated in the migration on purpose: the structural
/// check `text_check_vocabularies_match` compares the two.
pub mod plan_period {
    pub const MONTHLY: &str = "monthly";
    pub const QUARTERLY: &str = "quarterly";
    pub const YEARLY: &str = "yearly";
}

/// The stored spelling of a period.
pub fn period_as_str(period: MembershipPeriod) -> &'static str {
    use MembershipPeriod::*;
    match period {
        Monthly => plan_period::MONTHLY,
        Quarterly => plan_period::QUARTERLY,
        Yearly => plan_period::YEARLY,
    }
}

/// A period from its stored spelling; `None` for anything else.
pub fn period_from_str(s: &str) -> Option<MembershipPeriod> {
    use MembershipPeriod::*;
    match s {
        plan_period::MONTHLY => Some(Monthly),
        plan_period::QUARTERLY => Some(Quarterly),
        plan_period::YEARLY => Some(Yearly),
        _ => None,
    }
}

/// What a plan charges and what it does on a lapse (#270): the terms the
/// ledger logic works from, resolved in one place.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanTerms {
    pub plan_id: Uuid,
    pub name: String,
    pub due: BigDecimal,
    pub period: MembershipPeriod,
    /// The tier a paid-up member on this plan is raised to (#271).
    pub member_role: String,
    pub lapsed_role: String,
    pub is_default: bool,
}

/// Resolve a plan row to its terms.
///
/// The default plan is the one `[membership]` describes, so its terms come
/// from the configuration and its own columns are ignored: a deployment that
/// upgrades and changes nothing charges exactly what it charged before, and an
/// edit to the configuration still takes effect on the next cycle. Every other
/// plan's terms are its row.
///
/// An amount or period that does not parse yields zero dues / monthly with a
/// warning. Neither is reachable for a stored plan (a CHECK constrains both);
/// for the default they are the configuration's, which boot validation has
/// already required to be a positive decimal when the module is enabled.
pub fn plan_terms(plan: &MembershipPlan, cfg: &MembershipConfig) -> PlanTerms {
    if plan.is_default {
        let due = BigDecimal::from_str(cfg.due_amount.trim()).unwrap_or_else(|_| {
            warn!(
                "membership.due_amount ({:?}) did not parse; treating as 0",
                cfg.due_amount
            );
            BigDecimal::from(0)
        });
        return PlanTerms {
            plan_id: plan.id,
            name: cfg.plan_name.clone(),
            due,
            period: cfg.due_period,
            member_role: cfg.member_role.clone(),
            lapsed_role: cfg.lapsed_role.clone(),
            is_default: true,
        };
    }
    let period = period_from_str(&plan.due_period).unwrap_or_else(|| {
        warn!(
            "membership plan {} has period {:?}; treating as monthly",
            plan.id, plan.due_period
        );
        MembershipPeriod::Monthly
    });
    PlanTerms {
        plan_id: plan.id,
        name: plan.name.clone(),
        due: plan.due_amount.clone(),
        period,
        member_role: plan.member_role.clone(),
        lapsed_role: plan.lapsed_role.clone(),
        is_default: false,
    }
}

/// Why a plan's fields are not acceptable, or `None` when they are (#270).
///
/// The rules are the ones boot validation applies to `[membership]`, applied
/// to a plan: dues are a positive amount of at most two decimal places (zero
/// is an exemption, which is a per-member decision, not a plan), the period is
/// one of the three, and the lapsed role is a tier strictly below the plan's
/// member role, so a lapse always takes something away.
///
/// The member role (#271) is a tier no higher than the member tier: paying
/// dues never makes anyone staff or an admin, whatever a plan is edited to
/// say. See [`membership_roles_error`].
pub fn plan_fields_error(
    graph: &crate::rbac::RoleGraph,
    name: &str,
    due_amount: &str,
    due_period: &str,
    member_role: &str,
    lapsed_role: &str,
) -> Option<String> {
    if name.trim().is_empty() {
        return Some("a plan needs a name".to_string());
    }
    if name.trim().chars().count() > 80 {
        return Some("a plan's name is at most 80 characters".to_string());
    }
    let due = match BigDecimal::from_str(due_amount.trim()) {
        Ok(d) => d,
        Err(_) => return Some(format!("due_amount {due_amount:?} is not a decimal amount")),
    };
    if due <= BigDecimal::from(0) {
        return Some(
            "due_amount must be greater than zero; a member who owes nothing is exempt, \
             not on a free plan"
                .to_string(),
        );
    }
    if due.with_scale(2) != due {
        return Some(format!(
            "due_amount {due_amount:?} has more than two decimal places"
        ));
    }
    if due >= BigDecimal::from(10_000_000_000i64) {
        return Some(format!("due_amount {due_amount:?} is too large"));
    }
    if period_from_str(due_period).is_none() {
        return Some(format!(
            "due_period {due_period:?} must be monthly, quarterly or yearly"
        ));
    }
    membership_roles_error(graph, member_role, lapsed_role)
}

/// The member tier (#301): the lowest tier carrying "member.access", found by
/// what it carries rather than what it is called. It is billing's ceiling.
pub fn member_tier(graph: &crate::rbac::RoleGraph) -> Option<String> {
    graph.lowest_tier_with("member.access")
}

/// Why billing may not make `role` someone's tier, or `None` (#301).
///
/// Paying dues never makes anyone staff or an admin: the role is a tier,
/// carries neither "staff.access" nor "admin.access", and ranks no higher
/// than the member tier. Applied to a plan when it is saved, to
/// `[membership]` at boot and on reload, and to a proposed tier change when
/// it is applied.
pub fn billing_tier_error(graph: &crate::rbac::RoleGraph, role: &str) -> Option<String> {
    let Some(level) = graph.level_of_name(role) else {
        return Some(format!("no role named {role:?}"));
    };
    if !graph.is_tier(role) {
        return Some(format!("{role:?} is not a tier role"));
    }
    if graph.carries_any(role, &["staff.access", "admin.access"]) {
        return Some(format!(
            "{role:?} carries staff or admin access; dues never grant staff or admin"
        ));
    }
    let Some(ceiling) = member_tier(graph) else {
        return Some(
            "there is no member tier (a tier carrying member.access) to measure against"
                .to_string(),
        );
    };
    if level > graph.level_of_name(&ceiling).unwrap_or(i16::MIN) {
        return Some(format!(
            "{role:?} ranks above the member tier {ceiling:?}; dues never grant staff or admin"
        ));
    }
    None
}

/// Why a member role and a lapsed role cannot be billing's pair, or `None`:
/// the member role passes [`billing_tier_error`], and the lapsed role is a
/// tier strictly below it, so a lapse always takes something away.
pub fn membership_roles_error(
    graph: &crate::rbac::RoleGraph,
    member_role: &str,
    lapsed_role: &str,
) -> Option<String> {
    if let Some(why) = billing_tier_error(graph, member_role) {
        return Some(format!("member_role: {why}"));
    }
    let member_level = graph.level_of_name(member_role).unwrap_or(i16::MIN);
    match graph.level_of_name(lapsed_role) {
        None => Some(format!("lapsed_role: no role named {lapsed_role:?}")),
        Some(_) if !graph.is_tier(lapsed_role) => {
            Some(format!("lapsed_role {lapsed_role:?} is not a tier role"))
        }
        Some(level) if level >= member_level => Some(format!(
            "lapsed_role {lapsed_role:?} must rank below the member role, so a lapse \
             takes something away"
        )),
        Some(_) => None,
    }
}

/// Why `onboarding_role` cannot be where a paid-up member waits for
/// onboarding (#297), or `None`: it passes [`billing_tier_error`] (dues never
/// grant staff or admin, onboarding or not) and ranks strictly between the
/// lapsed role and the member role. Below the member role, so a door whose
/// rule asks for the member role stays shut to it; above the lapsed role, so
/// a lapse still takes something away from someone waiting.
///
/// It must not carry "member.access" either: the member tier is the lowest
/// tier that does, and billing's ceiling, so an onboarding tier carrying it
/// would become the member tier and push the real member role over the
/// ceiling. [`billing_tier_error`] on the member role reports that one.
pub fn onboarding_role_error(
    graph: &crate::rbac::RoleGraph,
    onboarding_role: &str,
    member_role: &str,
    lapsed_role: &str,
) -> Option<String> {
    if let Some(why) = billing_tier_error(graph, onboarding_role) {
        return Some(format!("onboarding_role: {why}"));
    }
    let level = graph.level_of_name(onboarding_role).unwrap_or(i16::MIN);
    let member_level = graph.level_of_name(member_role).unwrap_or(i16::MIN);
    let lapsed_level = graph.level_of_name(lapsed_role).unwrap_or(i16::MAX);
    if level >= member_level {
        return Some(format!(
            "onboarding_role {onboarding_role:?} must rank below the member role \
             {member_role:?}, so a door that asks for the member role stays shut until \
             onboarding is finished"
        ));
    }
    if level <= lapsed_level {
        return Some(format!(
            "onboarding_role {onboarding_role:?} must rank above the lapsed role \
             {lapsed_role:?}, so a lapse still takes something away"
        ));
    }
    None
}

/// Why `[membership]` cannot run against this roles table and this space,
/// or `None` (#301, #297). Checked at boot and before a reload takes effect.
///
/// - The member and lapsed roles: [`membership_roles_error`].
/// - With onboarding required: its role, [`onboarding_role_error`], and a
///   space course to finish. With no course nobody could ever finish, so
///   switching the gate on would hold every paying member back; it is
///   refused instead.
pub fn membership_config_error(
    graph: &crate::rbac::RoleGraph,
    cfg: &crate::config::MembershipConfig,
    space_course_has_steps: bool,
) -> Option<String> {
    if let Some(why) = membership_roles_error(graph, &cfg.member_role, &cfg.lapsed_role) {
        return Some(why);
    }
    if !cfg.onboarding_required {
        return None;
    }
    if let Some(why) = onboarding_role_error(
        graph,
        &cfg.onboarding_role,
        &cfg.member_role,
        &cfg.lapsed_role,
    ) {
        return Some(why);
    }
    if !space_course_has_steps {
        return Some(
            "onboarding_required is on but the space has no course to finish (#295): \
             add its steps before switching the gate on"
                .to_string(),
        );
    }
    None
}

/// The tier to write when an enrolled member moves between plans, or when
/// their plan's member role is edited (#271); `None` for no change.
///
/// Levels are effective RBAC levels. `old_member_level` is what the member's
/// plan granted until now.
///
/// * Above what the old plan granted: someone raised them by hand (staff, an
///   admin). The module did not give that and does not take it.
/// * Otherwise their tier is the module's doing, and becomes the new plan's,
///   up or down.
pub fn plan_change_tier(
    current_level: i16,
    old_member_level: i16,
    new_member_role: &str,
    new_member_level: i16,
) -> Option<String> {
    if current_level > old_member_level || current_level == new_member_level {
        return None;
    }
    Some(new_member_role.to_string())
}

/// Why a plan may not grant `role` as an extra role (#271), or `None`.
///
/// One rule, applied when a plan is saved, at boot, and at every grant: an
/// extra role carries nothing, directly or through inheritance, that the
/// member tier ([`member_tier`]) does not -- no permission it lacks and no
/// higher level.
/// Billing never grants staff or admin, by tier or by the side door. A tier
/// role is refused too: a plan's tier is its member role, managed by level.
///
/// With no member tier in the graph there is nothing to measure against, so
/// every role is refused.
pub fn extra_role_error(graph: &crate::rbac::RoleGraph, role: &str) -> Option<String> {
    if graph.is_tier(role) {
        return Some(format!(
            "{role:?} is a tier; a plan's tier is its member role, not an extra role"
        ));
    }
    let Some(id) = graph.role_id(role) else {
        return Some(format!("no role named {role:?}"));
    };
    let Some(tier) = member_tier(graph) else {
        return Some(
            "there is no member tier (a tier carrying member.access) to measure an extra \
             role against"
                .to_string(),
        );
    };
    let Some(ceiling) = graph.role_id(&tier) else {
        return Some(format!("no role named {tier:?}"));
    };
    let allowed = graph.effective_permissions(&[ceiling]);
    let mut above: Vec<String> = graph
        .effective_permissions(&[id])
        .into_iter()
        .filter(|p| !allowed.contains(p))
        .collect();
    if !above.is_empty() {
        above.sort();
        return Some(format!(
            "{role:?} carries {} which {tier} does not; dues never grant staff or admin",
            above.join(", ")
        ));
    }
    if graph.effective_level(&[id]) > graph.effective_level(&[ceiling]) {
        return Some(format!(
            "{role:?} ranks above {tier}; dues never grant staff or admin"
        ));
    }
    None
}

/// What to grant and take back so a member's plan-granted roles become
/// `desired` (#271): `(grant, remove)`, each sorted. `held_by_plan` is what
/// the plan has granted them so far; a role they hold only by hand is not in
/// it, so it is never taken.
pub fn plan_role_changes(desired: &[Uuid], held_by_plan: &[Uuid]) -> (Vec<Uuid>, Vec<Uuid>) {
    let want: HashSet<Uuid> = desired.iter().copied().collect();
    let have: HashSet<Uuid> = held_by_plan.iter().copied().collect();
    let mut grant: Vec<Uuid> = want.difference(&have).copied().collect();
    let mut remove: Vec<Uuid> = have.difference(&want).copied().collect();
    grant.sort();
    remove.sort();
    (grant, remove)
}

/// Whether a member is shown a plan (#275).
///
/// Their own plan, always: an admin may have put them on one that is not
/// offered, and it is still theirs to see. Any other plan only if a member
/// could actually take it up: offered, not archived, and with a Stripe price
/// to subscribe at. A plan that is not offered is never listed to anyone
/// else, so a grandfathered or hardship rate stays private.
pub fn member_may_see(
    is_own: bool,
    offered: bool,
    archived: bool,
    has_checkout_price: bool,
) -> bool {
    is_own || (offered && !archived && has_checkout_price)
}

/// How the members of one plan stand (#274).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Standing {
    /// Enrolled: a dues clock is running. Exempt and overridden members are
    /// in good standing too, and are counted here as well as below.
    pub good: usize,
    /// Not enrolled, but charged dues at some time: a membership that ended.
    /// Someone who never joined is not lapsed.
    pub lapsed: usize,
    /// With an exemption in force.
    pub exempt: usize,
    /// With an amount override in force.
    pub overridden: usize,
}

/// Count every plan's members by standing.
///
/// `members` is every account as `(user, plan, enrolled)`, where no plan means
/// the default. `once_charged` are the users the ledger has ever charged dues;
/// `exempt` and `overridden` those with such an override in force now.
pub fn plan_standing(
    members: &[(Uuid, Option<Uuid>, bool)],
    default_plan: Uuid,
    once_charged: &HashSet<Uuid>,
    exempt: &HashSet<Uuid>,
    overridden: &HashSet<Uuid>,
) -> HashMap<Uuid, Standing> {
    let mut out: HashMap<Uuid, Standing> = HashMap::new();
    for (user, plan, enrolled) in members {
        let s = out.entry(plan.unwrap_or(default_plan)).or_default();
        if *enrolled {
            s.good += 1;
        } else if once_charged.contains(user) {
            s.lapsed += 1;
        }
        if exempt.contains(user) {
            s.exempt += 1;
        }
        if overridden.contains(user) {
            s.overridden += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Utc};

    fn plan(is_default: bool) -> MembershipPlan {
        MembershipPlan {
            id: Uuid::from_u128(7),
            name: "Student".to_string(),
            description: String::new(),
            due_amount: BigDecimal::from_str("20.00").unwrap(),
            due_period: "quarterly".to_string(),
            lapsed_role: "guest".to_string(),
            offered: false,
            is_default,
            archived_at: None,
            created_at: DateTime::<Utc>::UNIX_EPOCH,
            updated_at: DateTime::<Utc>::UNIX_EPOCH,
            member_role: "historical".to_string(),
        }
    }

    fn config() -> MembershipConfig {
        MembershipConfig {
            due_amount: "75.00".to_string(),
            due_period: MembershipPeriod::Monthly,
            lapsed_role: "historical".to_string(),
            plan_name: "Full membership".to_string(),
            member_role: "active".to_string(),
            ..MembershipConfig::default()
        }
    }

    // #270. The default plan is the configuration's: this is what makes an
    // upgrade charge what it charged before. The row deliberately disagrees
    // with the configuration on every term, so reading the row would show.
    #[test]
    fn the_default_plan_takes_its_terms_from_the_configuration() {
        let t = plan_terms(&plan(true), &config());
        assert_eq!(t.due, BigDecimal::from_str("75.00").unwrap());
        assert_eq!(t.period, MembershipPeriod::Monthly);
        assert_eq!(t.lapsed_role, "historical");
        assert_eq!(t.member_role, "active");
        assert_eq!(t.name, "Full membership");
        assert!(t.is_default);
    }

    // And every other plan is its row, whatever the configuration says.
    #[test]
    fn any_other_plan_takes_its_terms_from_its_row() {
        let t = plan_terms(&plan(false), &config());
        assert_eq!(t.due, BigDecimal::from_str("20.00").unwrap());
        assert_eq!(t.period, MembershipPeriod::Quarterly);
        assert_eq!(t.lapsed_role, "guest");
        assert_eq!(t.member_role, "historical");
        assert_eq!(t.name, "Student");
        assert!(!t.is_default);
        assert_eq!(t.plan_id, Uuid::from_u128(7));
    }

    #[test]
    fn a_well_formed_plan_is_accepted() {
        let g = graph();
        assert_eq!(
            plan_fields_error(&g, "Student", "20.00", "yearly", "active", "historical"),
            None
        );
        assert_eq!(
            plan_fields_error(&g, "Student", "5", "monthly", "active", "guest"),
            None
        );
        // A supporter plan: less than a full membership, still above a lapse.
        assert_eq!(
            plan_fields_error(&g, "Supporter", "0.01", "quarterly", "historical", "guest"),
            None
        );
    }

    // #271. Dues never make anyone staff or an admin, and a plan's tier is a
    // tier. The lapsed role is judged against the plan's own member role, not
    // the configuration's.
    #[test]
    fn a_plan_never_grants_above_the_member_tier() {
        let g = graph();
        let why = |member: &str, lapsed: &str| {
            plan_fields_error(&g, "S", "20.00", "monthly", member, lapsed)
                .unwrap_or_else(|| panic!("accepted member {member:?} lapsed {lapsed:?}"))
        };
        assert!(why("staff", "historical").contains("staff or admin access"));
        assert!(why("admin", "historical").contains("staff or admin access"));
        assert!(why("member", "guest").contains("no role named"));
        assert!(why("wood-shop", "guest").contains("not a tier"));
        assert!(why("historical", "historical").contains("rank below"));
        assert!(why("active", "wood-shop").contains("not a tier"));
        // Nothing ranks below guest, so no plan can grant it.
        assert!(why("guest", "guest").contains("rank below"));
        // A tier above the member tier that carries no staff permission is
        // still above the ceiling.
        assert!(why("tall-tier", "historical").contains("ranks above the member tier"));
    }

    // #301. The ceiling is whatever tier carries member.access, not a name:
    // the same ladder with every tier renamed gives the same answers.
    #[test]
    fn the_billing_ceiling_follows_member_access_not_a_name() {
        let id = |n: u128| Uuid::from_u128(n);
        let g = crate::rbac::RoleGraph::from_rows(
            &[
                (id(1), "newcomer".to_string(), 10),
                (id(2), "lapsed".to_string(), 20),
                (id(3), "full-member".to_string(), 30),
                (id(4), "crew".to_string(), 40),
            ],
            &[
                (id(3), "member.access".to_string()),
                (id(4), "staff.access".to_string()),
            ],
            &[(id(4), id(3)), (id(3), id(2))],
        )
        .with_tiers(&[id(1), id(2), id(3), id(4)]);
        assert_eq!(member_tier(&g).as_deref(), Some("full-member"));
        assert_eq!(membership_roles_error(&g, "full-member", "lapsed"), None);
        assert!(billing_tier_error(&g, "crew").is_some_and(|w| w.contains("staff or admin")));
        // No tier carries member.access: nothing to measure against, refused.
        let none = crate::rbac::RoleGraph::from_rows(&[(id(1), "x".to_string(), 10)], &[], &[])
            .with_tiers(&[id(1)]);
        assert!(billing_tier_error(&none, "x").is_some_and(|w| w.contains("no member tier")));
    }

    // #297. A ladder with an onboarding tier, every name chosen here rather
    // than seeded: what is checked is the shape, not the names.
    fn onboarding_ladder(onboarding_carries_member_access: bool) -> crate::rbac::RoleGraph {
        let id = |n: u128| Uuid::from_u128(n);
        let mut perms = vec![
            (id(3), "member.access".to_string()),
            (id(4), "staff.access".to_string()),
        ];
        if onboarding_carries_member_access {
            perms.push((id(5), "member.access".to_string()));
        }
        crate::rbac::RoleGraph::from_rows(
            &[
                (id(1), "newcomer".to_string(), 10),
                (id(2), "lapsed".to_string(), 20),
                (id(5), "waiting".to_string(), 25),
                (id(3), "full-member".to_string(), 30),
                (id(4), "crew".to_string(), 40),
                (id(6), "wood-shop".to_string(), 0),
            ],
            &perms,
            &[(id(4), id(3)), (id(3), id(2))],
        )
        .with_tiers(&[id(1), id(2), id(5), id(3), id(4)])
    }

    #[test]
    fn an_onboarding_tier_between_lapsed_and_member_is_accepted() {
        let g = onboarding_ladder(false);
        assert_eq!(
            onboarding_role_error(&g, "waiting", "full-member", "lapsed"),
            None
        );
    }

    #[test]
    fn an_onboarding_role_out_of_place_is_refused_and_says_why() {
        let g = onboarding_ladder(false);
        let why =
            |role: &str| onboarding_role_error(&g, role, "full-member", "lapsed").expect("refused");
        // At or above the member role a door asking for it would open.
        assert!(why("full-member").contains("rank below the member role"));
        // At or below the lapsed role a lapse would take nothing away.
        assert!(why("lapsed").contains("rank above the lapsed role"));
        assert!(why("newcomer").contains("rank above the lapsed role"));
        // Dues never grant staff, onboarding or not.
        assert!(why("crew").contains("staff or admin"));
        assert!(why("wood-shop").contains("not a tier"));
        assert!(why("nobody").contains("no role named"));
    }

    #[test]
    fn an_onboarding_tier_carrying_member_access_is_refused_through_the_member_role() {
        // It would become the member tier -- billing's ceiling -- and the real
        // member role would rank above it.
        let g = onboarding_ladder(true);
        let cfg = crate::config::MembershipConfig {
            member_role: "full-member".to_string(),
            lapsed_role: "lapsed".to_string(),
            onboarding_required: true,
            onboarding_role: "waiting".to_string(),
            ..Default::default()
        };
        let why = membership_config_error(&g, &cfg, true).expect("refused");
        assert!(
            why.contains("member_role") && why.contains("ranks above the member tier"),
            "{why}"
        );
    }

    #[test]
    fn the_onboarding_gate_is_checked_only_when_it_is_on() {
        let g = onboarding_ladder(false);
        let mut cfg = crate::config::MembershipConfig {
            member_role: "full-member".to_string(),
            lapsed_role: "lapsed".to_string(),
            onboarding_role: "full-member".to_string(), // out of place, but unused
            ..Default::default()
        };
        assert_eq!(membership_config_error(&g, &cfg, false), None);

        cfg.onboarding_required = true;
        assert!(membership_config_error(&g, &cfg, true)
            .is_some_and(|w| w.contains("rank below the member role")));

        cfg.onboarding_role = "waiting".to_string();
        assert_eq!(membership_config_error(&g, &cfg, true), None);
        // No course to finish: switching the gate on is refused.
        assert!(membership_config_error(&g, &cfg, false).is_some_and(|w| w.contains("no course")));
    }

    #[test]
    fn the_member_and_lapsed_roles_are_still_checked_first() {
        let g = onboarding_ladder(false);
        let cfg = crate::config::MembershipConfig {
            member_role: "crew".to_string(),
            lapsed_role: "lapsed".to_string(),
            ..Default::default()
        };
        assert!(
            membership_config_error(&g, &cfg, true).is_some_and(|w| w.starts_with("member_role:"))
        );
    }

    // #271. Levels as seeded: guest 1, historical 2, active 3, staff 4.
    #[test]
    fn a_change_of_plan_moves_the_tier_the_module_gave_and_no_other() {
        // Full (active) -> supporter (historical): lowered.
        assert_eq!(
            plan_change_tier(3, 3, "historical", 2),
            Some("historical".to_string())
        );
        // Supporter -> full: raised.
        assert_eq!(
            plan_change_tier(2, 2, "active", 3),
            Some("active".to_string())
        );
        // Staff on a full plan: raised by hand, left alone both ways.
        assert_eq!(plan_change_tier(4, 3, "historical", 2), None);
        assert_eq!(plan_change_tier(4, 2, "active", 3), None);
        // Already where the new plan puts them: nothing to write.
        assert_eq!(plan_change_tier(3, 3, "active", 3), None);
        assert_eq!(plan_change_tier(3, 2, "active", 3), None);
        // Below the old plan's tier (lowered by hand): the next renewal would
        // raise them anyway, so the change does.
        assert_eq!(
            plan_change_tier(1, 3, "historical", 2),
            Some("historical".to_string())
        );
    }

    #[test]
    fn a_plan_is_refused_for_each_thing_wrong_with_it() {
        let g = graph();
        let bad = |name: &str, due: &str, period: &str, lapsed: &str| {
            plan_fields_error(&g, name, due, period, "active", lapsed)
                .unwrap_or_else(|| panic!("accepted {name:?} {due:?} {period:?} {lapsed:?}"))
        };
        assert!(bad("  ", "20.00", "monthly", "historical").contains("name"));
        assert!(bad(&"x".repeat(81), "20.00", "monthly", "historical").contains("80"));
        assert!(bad("S", "twenty", "monthly", "historical").contains("not a decimal"));
        // Zero and negative dues: a free plan is an exemption, not a plan.
        assert!(bad("S", "0", "monthly", "historical").contains("greater than zero"));
        assert!(bad("S", "0.00", "monthly", "historical").contains("greater than zero"));
        assert!(bad("S", "-5", "monthly", "historical").contains("greater than zero"));
        assert!(bad("S", "20.001", "monthly", "historical").contains("two decimal"));
        assert!(bad("S", "10000000000", "monthly", "historical").contains("too large"));
        assert!(bad("S", "20.00", "weekly", "historical").contains("due_period"));
        assert!(bad("S", "20.00", "Monthly", "historical").contains("due_period"));
        assert!(bad("S", "20.00", "monthly", "member").contains("no role named"));
        // A lapse must take something away: not the member role, not above it.
        assert!(bad("S", "20.00", "monthly", "active").contains("rank below"));
        assert!(bad("S", "20.00", "monthly", "admin").contains("rank below"));
    }

    // #275. Own plan always; any other only if it can be taken up.
    #[test]
    fn a_member_sees_their_own_plan_and_the_ones_they_could_take() {
        // (is_own, offered, archived, has_checkout_price)
        assert!(member_may_see(false, true, false, true));
        // Not offered: private, whatever else is true.
        assert!(!member_may_see(false, false, false, true));
        // Archived: takes no new members.
        assert!(!member_may_see(false, true, true, true));
        // No Stripe price: nothing to subscribe to.
        assert!(!member_may_see(false, true, false, false));
        // Their own, in every one of those states.
        assert!(member_may_see(true, false, false, true));
        assert!(member_may_see(true, true, true, true));
        assert!(member_may_see(true, true, false, false));
        assert!(member_may_see(true, false, true, false));
    }

    // #274. Five accounts over two plans; u(5) never joined anything.
    #[test]
    fn members_are_counted_by_standing_per_plan() {
        let u = Uuid::from_u128;
        let (default, student) = (u(100), u(200));
        let members = [
            (u(1), None, true),           // default, paying
            (u(2), None, false),          // default, lapsed
            (u(3), Some(student), true),  // student, exempt
            (u(4), Some(student), true),  // student, reduced rate
            (u(5), None, false),          // never a member
            (u(6), Some(student), false), // student, lapsed, override still on file
        ];
        let charged: HashSet<Uuid> = [u(1), u(2), u(4), u(6)].into_iter().collect();
        let exempt: HashSet<Uuid> = [u(3)].into_iter().collect();
        let overridden: HashSet<Uuid> = [u(4), u(6)].into_iter().collect();
        let got = plan_standing(&members, default, &charged, &exempt, &overridden);
        assert_eq!(
            got[&default],
            Standing {
                good: 1,
                lapsed: 1,
                exempt: 0,
                overridden: 0
            }
        );
        assert_eq!(
            got[&student],
            Standing {
                good: 2,
                lapsed: 1,
                exempt: 1,
                overridden: 2
            }
        );
        assert_eq!(got.len(), 2);
    }

    // The stored spelling round-trips, and is the CHECK's (lower case), not
    // the configuration file's (`Monthly`).
    #[test]
    fn a_period_round_trips_through_its_stored_spelling() {
        for p in [
            MembershipPeriod::Monthly,
            MembershipPeriod::Quarterly,
            MembershipPeriod::Yearly,
        ] {
            let s = period_as_str(p);
            assert_eq!(s, s.to_lowercase());
            assert_eq!(period_from_str(s), Some(p));
        }
        assert_eq!(period_from_str("Monthly"), None);
    }

    /// The seeded ladder plus the roles a plan might name (#271). Levels and
    /// permissions are written out here, not read from the seed, so the test
    /// states the shape it checks.
    fn graph() -> crate::rbac::RoleGraph {
        let id = |n: u128| Uuid::from_u128(n);
        let roles = vec![
            (id(1), "guest".to_string(), 1),
            (id(2), "historical".to_string(), 2),
            (id(3), "active".to_string(), 3),
            (id(4), "staff".to_string(), 4),
            (id(5), "admin".to_string(), 5),
            (id(10), "wood-shop".to_string(), 0),
            (id(11), "wood-shop-lead".to_string(), 0),
            (id(12), "keyholder".to_string(), 0),
            (id(13), "tall".to_string(), 4),
            (id(14), "admin-ish".to_string(), 0),
            (id(15), "like-active".to_string(), 0),
            (id(16), "member-perm".to_string(), 0),
            (id(17), "tall-tier".to_string(), 4),
        ];
        let perms = vec![
            (id(2), "member.history".to_string()),
            (id(3), "member.access".to_string()),
            (id(4), "staff.access".to_string()),
            (id(5), "admin.access".to_string()),
            (id(14), "admin.access".to_string()),
            (id(16), "member.access".to_string()),
        ];
        let edges = vec![
            (id(3), id(2)),
            (id(4), id(3)),
            (id(5), id(4)),
            (id(11), id(10)),
            (id(12), id(4)),
            (id(15), id(3)),
        ];
        crate::rbac::RoleGraph::from_rows(&roles, &perms, &edges).with_tiers(&[
            id(1),
            id(2),
            id(3),
            id(4),
            id(5),
            id(17),
        ])
    }

    #[test]
    fn an_extra_role_within_active_is_allowed() {
        let g = graph();
        assert_eq!(extra_role_error(&g, "wood-shop"), None);
        assert_eq!(extra_role_error(&g, "wood-shop-lead"), None);
        // A permission active holds is not above it.
        assert_eq!(extra_role_error(&g, "member-perm"), None);
        // Inheriting active itself carries exactly what active does.
        assert_eq!(extra_role_error(&g, "like-active"), None);
    }

    #[test]
    fn an_extra_role_reaching_staff_through_inheritance_is_refused() {
        let why = extra_role_error(&graph(), "keyholder").expect("refused");
        // It names what is above active, and not what active holds as well.
        assert!(why.contains("staff.access"), "{why}");
        assert!(!why.contains("member.access"), "{why}");
    }

    #[test]
    fn an_extra_role_with_its_own_admin_permission_is_refused() {
        let why = extra_role_error(&graph(), "admin-ish").expect("refused");
        assert!(why.contains("admin.access"), "{why}");
    }

    #[test]
    fn an_extra_role_ranked_above_active_is_refused() {
        let why = extra_role_error(&graph(), "tall").expect("refused");
        assert!(why.contains("ranks above active"), "{why}");
        // The tier it is measured against is named by what it carries.
    }

    #[test]
    fn a_tier_or_an_unknown_role_is_not_an_extra_role() {
        let g = graph();
        for tier in ["guest", "historical", "active", "staff", "admin"] {
            assert!(extra_role_error(&g, tier).is_some_and(|w| w.contains("is a tier")));
        }
        assert!(extra_role_error(&g, "nobody").is_some_and(|w| w.contains("no role named")));
    }

    #[test]
    fn with_no_member_tier_every_extra_role_is_refused() {
        let g = crate::rbac::RoleGraph::from_rows(
            &[(Uuid::from_u128(10), "wood-shop".to_string(), 0)],
            &[],
            &[],
        );
        assert!(extra_role_error(&g, "wood-shop").is_some());
    }

    #[test]
    fn plan_role_changes_grant_the_missing_and_take_the_unwanted() {
        let id = |n: u128| Uuid::from_u128(n);
        let (grant, remove) = plan_role_changes(&[id(3), id(1), id(2)], &[id(2), id(4)]);
        assert_eq!(grant, vec![id(1), id(3)]);
        assert_eq!(remove, vec![id(4)]);
        // Nothing wanted takes back everything the plan gave, and only that.
        assert_eq!(plan_role_changes(&[], &[id(2)]), (vec![], vec![id(2)]));
        assert_eq!(plan_role_changes(&[id(2)], &[id(2)]), (vec![], vec![]));
    }
}
