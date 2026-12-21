//! Membership plans (#270): what a plan's terms are, and what makes one valid.
//!
//! Pure on purpose. Everything here takes the plan row and the configuration
//! as arguments and touches no database, so the rules -- above all "the
//! default plan is the configuration's" -- are unit-tested where they are
//! written. `membership` applies the terms; `api::membership` applies the
//! validation.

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
        lapsed_role: plan.lapsed_role.clone(),
        is_default: false,
    }
}

/// Why a plan's fields are not acceptable, or `None` when they are (#270).
///
/// `member_rank` is the tier rank of `membership.member_role`. The rules are
/// the ones boot validation applies to `[membership]`, applied to a plan: dues
/// are a positive amount of at most two decimal places (zero is an exemption,
/// which is a per-member decision, not a plan), the period is one of the three,
/// and the lapsed role is a tier strictly below the member role, so a lapse
/// always takes something away.
pub fn plan_fields_error(
    name: &str,
    due_amount: &str,
    due_period: &str,
    lapsed_role: &str,
    member_rank: usize,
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
    match crate::models::role::tier_rank(lapsed_role) {
        None => Some(format!("lapsed_role {lapsed_role:?} is not a tier role")),
        Some(rank) if rank >= member_rank => Some(format!(
            "lapsed_role {lapsed_role:?} must rank below the member role, so a lapse \
             takes something away"
        )),
        Some(_) => None,
    }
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
        }
    }

    fn config() -> MembershipConfig {
        MembershipConfig {
            due_amount: "75.00".to_string(),
            due_period: MembershipPeriod::Monthly,
            lapsed_role: "historical".to_string(),
            plan_name: "Full membership".to_string(),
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
        assert_eq!(t.name, "Student");
        assert!(!t.is_default);
        assert_eq!(t.plan_id, Uuid::from_u128(7));
    }

    // The member role is `active` (rank 3) throughout.
    #[test]
    fn a_well_formed_plan_is_accepted() {
        assert_eq!(
            plan_fields_error("Student", "20.00", "yearly", "historical", 3),
            None
        );
        assert_eq!(
            plan_fields_error("Student", "5", "monthly", "guest", 3),
            None
        );
        assert_eq!(
            plan_fields_error("Student", "0.01", "quarterly", "guest", 3),
            None
        );
    }

    #[test]
    fn a_plan_is_refused_for_each_thing_wrong_with_it() {
        let bad = |name: &str, due: &str, period: &str, lapsed: &str| {
            plan_fields_error(name, due, period, lapsed, 3)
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
        assert!(bad("S", "20.00", "monthly", "member").contains("not a tier"));
        // A lapse must take something away: not the member role, not above it.
        assert!(bad("S", "20.00", "monthly", "active").contains("rank below"));
        assert!(bad("S", "20.00", "monthly", "admin").contains("rank below"));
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
}
