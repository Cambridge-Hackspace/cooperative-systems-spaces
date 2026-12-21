//! Per-member dues overrides (#272): what one member owes for a period, and
//! what makes an override valid.
//!
//! Pure, like `membership_plans`: the rules take the plan's dues and the
//! member's override as arguments and touch no database, so "an override that
//! has ended charges the plan's dues again" is tested where it is written.

use std::str::FromStr;

use bigdecimal::BigDecimal;
use chrono::{DateTime, Utc};

/// The kinds of override, as the `membership_dues_overrides.kind` CHECK
/// spells them. Duplicated in the migration on purpose: the structural check
/// `text_check_vocabularies_match` compares the two.
pub mod override_kind {
    /// The member pays this amount per period instead of their plan's dues.
    pub const AMOUNT: &str = "amount";
    /// The member owes nothing, and so never lapses for want of payment.
    pub const EXEMPT: &str = "exempt";
}

/// A member's override that has not been revoked: what the dues logic needs
/// of the row.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveOverride {
    /// `None` is an exemption.
    pub amount: Option<BigDecimal>,
    /// When it stops applying; `None` is until someone removes it.
    pub ends_at: Option<DateTime<Utc>>,
}

impl LiveOverride {
    /// Whether the override applies to a period beginning at `at`. The end is
    /// exclusive: a period that begins at the very moment it ends is charged
    /// at the plan's dues.
    pub fn applies_at(&self, at: DateTime<Utc>) -> bool {
        match self.ends_at {
            Some(end) => at < end,
            None => true,
        }
    }
}

/// What a member owes for a period beginning at `at`.
///
/// Zero means exempt: nothing is charged, and the period is covered whatever
/// the balance. An override that does not apply at `at` leaves the plan's dues.
pub fn dues_for_period(
    plan_due: &BigDecimal,
    live: Option<&LiveOverride>,
    at: DateTime<Utc>,
) -> BigDecimal {
    match live {
        Some(o) if o.applies_at(at) => o.amount.clone().unwrap_or_else(|| BigDecimal::from(0)),
        _ => plan_due.clone(),
    }
}

/// An amount of dues to two places, for display: "3.00", and "0.00" for an
/// exempt member. `with_scale(2).to_string()` renders zero as "0", which reads
/// as a different kind of answer from every other amount.
pub fn money(amount: &BigDecimal) -> String {
    if *amount == BigDecimal::from(0) {
        return "0.00".to_string();
    }
    amount.with_scale(2).to_string()
}

/// Why an override is not acceptable, or `None` when it is.
///
/// An amount is positive with at most two decimal places; owing nothing is an
/// exemption and is said outright, so an exemption carries no amount. Every
/// override has a reason: it is a decision about one person and someone will
/// later ask why. An end date, if given, is in the future -- an override that
/// is already over is a record of nothing.
pub fn override_fields_error(
    kind: &str,
    amount: Option<&str>,
    reason: &str,
    ends_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Option<String> {
    match kind {
        override_kind::AMOUNT => {
            let Some(raw) = amount else {
                return Some("an amount override needs an amount".to_string());
            };
            let due = match BigDecimal::from_str(raw.trim()) {
                Ok(d) => d,
                Err(_) => return Some(format!("amount {raw:?} is not a decimal amount")),
            };
            if due <= BigDecimal::from(0) {
                return Some(
                    "amount must be greater than zero; a member who owes nothing is exempt"
                        .to_string(),
                );
            }
            if due.with_scale(2) != due {
                return Some(format!("amount {raw:?} has more than two decimal places"));
            }
            if due >= BigDecimal::from(10_000_000_000i64) {
                return Some(format!("amount {raw:?} is too large"));
            }
        }
        override_kind::EXEMPT => {
            if amount.is_some() {
                return Some("an exemption carries no amount".to_string());
            }
        }
        other => return Some(format!("kind {other:?} must be amount or exempt")),
    }
    if reason.trim().is_empty() {
        return Some("an override needs a reason".to_string());
    }
    if reason.trim().chars().count() > 500 {
        return Some("an override's reason is at most 500 characters".to_string());
    }
    if let Some(end) = ends_at {
        if end <= now {
            return Some("ends_at must be in the future".to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2027, 3, day, 12, 0, 0).unwrap()
    }
    fn money_of(s: &str) -> BigDecimal {
        BigDecimal::from_str(s).unwrap()
    }
    fn amount(s: &str, ends: Option<DateTime<Utc>>) -> LiveOverride {
        LiveOverride {
            amount: Some(money_of(s)),
            ends_at: ends,
        }
    }
    fn exempt(ends: Option<DateTime<Utc>>) -> LiveOverride {
        LiveOverride {
            amount: None,
            ends_at: ends,
        }
    }

    #[test]
    fn no_override_owes_the_plans_dues() {
        assert_eq!(
            dues_for_period(&money_of("75.00"), None, at(10)),
            money_of("75.00")
        );
    }

    #[test]
    fn an_amount_override_replaces_the_plans_dues() {
        let o = amount("10.00", None);
        assert_eq!(
            dues_for_period(&money_of("75.00"), Some(&o), at(10)),
            money_of("10.00")
        );
        // Above the plan's dues too: it is an amount, not a discount.
        let o = amount("90.00", None);
        assert_eq!(
            dues_for_period(&money_of("75.00"), Some(&o), at(10)),
            money_of("90.00")
        );
    }

    #[test]
    fn an_exemption_owes_nothing() {
        let o = exempt(None);
        assert_eq!(
            dues_for_period(&money_of("75.00"), Some(&o), at(10)),
            money_of("0")
        );
    }

    // The end is exclusive, and after it the plan's dues are back -- for an
    // amount and for an exemption alike.
    #[test]
    fn an_override_that_has_ended_owes_the_plans_dues_again() {
        let plan = money_of("75.00");
        let o = amount("10.00", Some(at(15)));
        assert_eq!(dues_for_period(&plan, Some(&o), at(14)), money_of("10.00"));
        assert_eq!(dues_for_period(&plan, Some(&o), at(15)), plan);
        assert_eq!(dues_for_period(&plan, Some(&o), at(16)), plan);
        let e = exempt(Some(at(15)));
        assert_eq!(dues_for_period(&plan, Some(&e), at(14)), money_of("0"));
        assert_eq!(dues_for_period(&plan, Some(&e), at(15)), plan);
    }

    #[test]
    fn money_is_always_two_places() {
        assert_eq!(
            money(&super::dues_for_period(
                &money_of("75.00"),
                Some(&exempt(None)),
                at(10)
            )),
            "0.00"
        );
        assert_eq!(money(&money_of("3")), "3.00");
        assert_eq!(money(&money_of("3.5")), "3.50");
        assert_eq!(money(&money_of("10.00")), "10.00");
    }

    #[test]
    fn a_well_formed_override_is_accepted() {
        let now = at(10);
        assert_eq!(
            override_fields_error("amount", Some("10.00"), "hardship", None, now),
            None
        );
        assert_eq!(
            override_fields_error("amount", Some("0.01"), "hardship", Some(at(11)), now),
            None
        );
        assert_eq!(
            override_fields_error("exempt", None, "founder", None, now),
            None
        );
    }

    #[test]
    fn an_override_is_refused_for_each_thing_wrong_with_it() {
        let now = at(10);
        let bad = |kind: &str, amount: Option<&str>, reason: &str, ends: Option<DateTime<Utc>>| {
            override_fields_error(kind, amount, reason, ends, now)
                .unwrap_or_else(|| panic!("accepted {kind:?} {amount:?} {reason:?} {ends:?}"))
        };
        assert!(bad("amount", None, "r", None).contains("needs an amount"));
        assert!(bad("amount", Some("ten"), "r", None).contains("not a decimal"));
        // Zero is an exemption and must be called one.
        assert!(bad("amount", Some("0"), "r", None).contains("greater than zero"));
        assert!(bad("amount", Some("0.00"), "r", None).contains("greater than zero"));
        assert!(bad("amount", Some("-5"), "r", None).contains("greater than zero"));
        assert!(bad("amount", Some("1.001"), "r", None).contains("two decimal"));
        assert!(bad("amount", Some("10000000000"), "r", None).contains("too large"));
        assert!(bad("exempt", Some("5.00"), "r", None).contains("no amount"));
        assert!(bad("free", None, "r", None).contains("amount or exempt"));
        assert!(bad("Exempt", None, "r", None).contains("amount or exempt"));
        assert!(bad("exempt", None, "   ", None).contains("needs a reason"));
        assert!(bad("exempt", None, &"x".repeat(501), None).contains("500"));
        assert!(bad("exempt", None, "r", Some(at(9))).contains("future"));
        assert!(bad("exempt", None, "r", Some(now)).contains("future"));
    }
}
