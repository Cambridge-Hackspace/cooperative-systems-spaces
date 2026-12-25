//! When the membership module may change roles on its own (cutover todo 4).
//!
//! Every role change the module makes because of money or time -- a payment
//! raising a member's tier, a lapse lowering it, a plan's extra role granted
//! or taken back -- is first put to a rule for its kind:
//!
//! * `automatic`: made at once, as it always was.
//! * `shadow`: not made. A proposal is recorded for an administrator, who
//!   applies or dismisses it from "Proposed role changes".
//! * `off`: not made, and nothing is recorded.
//!
//! A change an administrator makes directly (moving a member to a plan,
//! editing a plan's roles) is theirs and is never put to a rule.
//!
//! This module is the pure part: the modes, what shadow mode does with a
//! change given what is already on record, and when the daily digest is due.
//! The storage is in `database.rs`, the decisions are applied in
//! `membership.rs`.

use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

/// What the module may do with a change of one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Shadow,
    Automatic,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Shadow => "shadow",
            Mode::Automatic => "automatic",
        }
    }

    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "off" => Some(Mode::Off),
            "shadow" => Some(Mode::Shadow),
            "automatic" => Some(Mode::Automatic),
            _ => None,
        }
    }
}

/// Whether a change gives a role or takes one away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Grant,
    Removal,
}

impl ChangeKind {
    pub const ALL: [ChangeKind; 2] = [ChangeKind::Grant, ChangeKind::Removal];

    pub fn as_str(self) -> &'static str {
        match self {
            ChangeKind::Grant => "grant",
            ChangeKind::Removal => "removal",
        }
    }

    pub fn parse(s: &str) -> Option<ChangeKind> {
        match s {
            "grant" => Some(ChangeKind::Grant),
            "removal" => Some(ChangeKind::Removal),
            _ => None,
        }
    }
}

/// The change key of a member's tier.
pub const TIER_KEY: &str = "tier";

/// The change key of one extra role a plan grants.
pub fn plan_role_key(role_id: Uuid) -> String {
    format!("plan_role:{role_id}")
}

/// The kind of a move from one tier to another: up is a grant, anything
/// else a removal.
pub fn tier_kind(from_level: i16, to_level: i16) -> ChangeKind {
    if to_level > from_level {
        ChangeKind::Grant
    } else {
        ChangeKind::Removal
    }
}

/// One change the module wants to make to one person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub key: String,
    pub kind: ChangeKind,
    /// The tier now (a tier change), or the role taken back (a removal).
    pub from_role: Option<String>,
    /// The tier proposed (a tier change), or the role granted (a grant).
    pub to_role: Option<String>,
    /// The extra role, for a plan role change.
    pub role_id: Option<Uuid>,
    pub reason: String,
}

/// The part of a recorded proposal that says which change it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub id: Uuid,
    pub kind: ChangeKind,
    pub from_role: Option<String>,
    pub to_role: Option<String>,
}

impl Recorded {
    /// Whether this records the same change: same kind, from the same role,
    /// to the same role. The key is already the same.
    pub fn is(&self, change: &Change) -> bool {
        self.kind == change.kind
            && self.from_role == change.from_role
            && self.to_role == change.to_role
    }
}

/// What shadow mode does with a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShadowStep {
    /// Record a new open proposal.
    Insert,
    /// The same change is already open: note that it was wanted again.
    Touch(Uuid),
    /// Another change to the same thing is open: it is superseded by this one.
    Replace(Uuid),
    /// This change was dismissed and the dismissal holds; another open one is
    /// superseded, and nothing new is recorded.
    SupersedeOnly(Uuid),
    /// This change was dismissed and the dismissal holds: nothing to do.
    Suppressed,
}

/// What shadow mode does with `change`, given the open proposal for the same
/// person and key (if any) and whether a dismissal of this very change holds.
pub fn shadow_step(open: Option<&Recorded>, dismissed: bool, change: &Change) -> ShadowStep {
    match open {
        Some(o) if o.is(change) => ShadowStep::Touch(o.id),
        Some(o) if dismissed => ShadowStep::SupersedeOnly(o.id),
        Some(o) => ShadowStep::Replace(o.id),
        None if dismissed => ShadowStep::Suppressed,
        None => ShadowStep::Insert,
    }
}

/// A rule as stored: its scope, the kind it governs, and its mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub scope_kind: String,
    pub scope_id: Option<Uuid>,
    pub kind: ChangeKind,
    pub mode: Mode,
}

/// Scopes (cutover todo 5). A rule is for everyone, for the members who
/// arrived one way -- signed up through CS:S checkout, or brought over by the
/// stripe-link import -- or for one person. The two arrivals are the link
/// sources of `user_stripe_customers`.
pub const EVERYONE: &str = "everyone";
pub const CHECKOUT: &str = "checkout";
pub const IMPORT: &str = "import";
pub const PERSON: &str = "user";

/// The scopes a rule may name without a person.
pub const GROUPS: [&str; 3] = [EVERYONE, CHECKOUT, IMPORT];

/// How a member arrived, from their Stripe links: checkout if any link was
/// made by checkout (signing up here is the permanent road, and wins over an
/// import), else import if any was imported, else neither (a member who pays
/// by other means, or not yet).
pub fn arrival<'a>(sources: impl IntoIterator<Item = &'a str>) -> Option<&'static str> {
    let mut imported = false;
    for s in sources {
        match s {
            CHECKOUT => return Some(CHECKOUT),
            IMPORT => imported = true,
            _ => {}
        }
    }
    imported.then_some(IMPORT)
}

/// The mode for a change of `kind` to `person`, who arrived by `arrival`:
/// their own rule, else the rule for how they arrived, else the rule for
/// everyone, else automatic, which is how the module behaved before rules
/// existed. The most specific rule wins, whatever it says.
pub fn mode_for(rules: &[Rule], person: Uuid, arrival: Option<&str>, kind: ChangeKind) -> Mode {
    let find = |scope: &str, id: Option<Uuid>| {
        rules
            .iter()
            .find(|r| r.kind == kind && r.scope_kind == scope && r.scope_id == id)
            .map(|r| r.mode)
    };
    find(PERSON, Some(person))
        .or_else(|| arrival.and_then(|a| find(a, None)))
        .or_else(|| find(EVERYONE, None))
        .unwrap_or(Mode::Automatic)
}

/// The digest is daily. It is sent from the renewal cycle, which runs once a
/// day at a time that drifts, so "due" is a little under a day after the last
/// one: a cycle a few seconds early must not skip a day.
pub const DIGEST_EVERY: i64 = 20;

pub fn digest_due(last: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    match last {
        None => true,
        Some(l) => now - l >= Duration::hours(DIGEST_EVERY),
    }
}

/// The digest's counts: open now, and proposed, applied and dismissed since
/// the last digest. No names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct DigestCounts {
    pub open: i64,
    pub proposed: i64,
    pub applied: i64,
    pub dismissed: i64,
    /// Members the onboarding gate holds (#298).
    pub onboarding_waiting: i64,
}

impl DigestCounts {
    /// Worth sending: something is waiting, or something happened. A day of
    /// nothing is not announced.
    pub fn worth_sending(&self) -> bool {
        self.open > 0
            || self.proposed > 0
            || self.applied > 0
            || self.dismissed > 0
            || self.onboarding_waiting > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(kind: ChangeKind, from: &str, to: &str) -> Change {
        Change {
            key: TIER_KEY.into(),
            kind,
            from_role: Some(from.into()),
            to_role: Some(to.into()),
            role_id: None,
            reason: "test".into(),
        }
    }

    fn recorded(id: u128, kind: ChangeKind, from: &str, to: &str) -> Recorded {
        Recorded {
            id: Uuid::from_u128(id),
            kind,
            from_role: Some(from.into()),
            to_role: Some(to.into()),
        }
    }

    #[test]
    fn a_new_change_is_recorded() {
        let c = change(ChangeKind::Removal, "active", "historical");
        assert_eq!(shadow_step(None, false, &c), ShadowStep::Insert);
    }

    #[test]
    fn the_same_change_again_only_touches_the_open_proposal() {
        let c = change(ChangeKind::Removal, "active", "historical");
        let o = recorded(1, ChangeKind::Removal, "active", "historical");
        assert_eq!(shadow_step(Some(&o), false, &c), ShadowStep::Touch(o.id));
    }

    #[test]
    fn another_change_to_the_same_thing_replaces_the_open_one() {
        // Each of kind, from and to makes it another change.
        let o = recorded(1, ChangeKind::Removal, "active", "historical");
        for c in [
            change(ChangeKind::Grant, "active", "historical"),
            change(ChangeKind::Removal, "staff", "historical"),
            change(ChangeKind::Removal, "active", "guest"),
        ] {
            assert_eq!(
                shadow_step(Some(&o), false, &c),
                ShadowStep::Replace(o.id),
                "{c:?}"
            );
        }
    }

    #[test]
    fn a_dismissed_change_is_not_proposed_again() {
        let c = change(ChangeKind::Removal, "active", "historical");
        assert_eq!(shadow_step(None, true, &c), ShadowStep::Suppressed);
    }

    #[test]
    fn a_dismissed_change_still_supersedes_another_open_one() {
        let c = change(ChangeKind::Removal, "active", "historical");
        let o = recorded(1, ChangeKind::Grant, "historical", "active");
        assert_eq!(
            shadow_step(Some(&o), true, &c),
            ShadowStep::SupersedeOnly(o.id)
        );
    }

    const ME: Uuid = Uuid::from_u128(7);
    const YOU: Uuid = Uuid::from_u128(8);

    fn rule(scope: &str, id: Option<Uuid>, kind: ChangeKind, mode: Mode) -> Rule {
        Rule {
            scope_kind: scope.into(),
            scope_id: id,
            kind,
            mode,
        }
    }

    #[test]
    fn with_no_rule_the_module_acts_as_it_always_did() {
        for k in ChangeKind::ALL {
            for a in [None, Some(CHECKOUT), Some(IMPORT)] {
                assert_eq!(mode_for(&[], ME, a, k), Mode::Automatic);
            }
        }
    }

    #[test]
    fn the_rule_for_everyone_decides_its_own_kind_only() {
        let rules = [rule(EVERYONE, None, ChangeKind::Removal, Mode::Shadow)];
        assert_eq!(
            mode_for(&rules, ME, None, ChangeKind::Removal),
            Mode::Shadow
        );
        assert_eq!(
            mode_for(&rules, ME, None, ChangeKind::Grant),
            Mode::Automatic
        );
    }

    #[test]
    fn how_they_arrived_beats_everyone_and_only_for_those_who_arrived_so() {
        // The cutover's rule: imported members' lapses are held, everyone
        // else's are made.
        let rules = [
            rule(EVERYONE, None, ChangeKind::Removal, Mode::Automatic),
            rule(IMPORT, None, ChangeKind::Removal, Mode::Shadow),
        ];
        let r = ChangeKind::Removal;
        assert_eq!(mode_for(&rules, ME, Some(IMPORT), r), Mode::Shadow);
        assert_eq!(mode_for(&rules, ME, Some(CHECKOUT), r), Mode::Automatic);
        assert_eq!(mode_for(&rules, ME, None, r), Mode::Automatic);
        // With no rule for their arrival, everyone's decides.
        let rules = [rule(EVERYONE, None, r, Mode::Off)];
        assert_eq!(mode_for(&rules, ME, Some(IMPORT), r), Mode::Off);
    }

    #[test]
    fn a_persons_rule_beats_everything_and_is_theirs_alone() {
        let g = ChangeKind::Grant;
        let rules = [
            rule(EVERYONE, None, g, Mode::Off),
            rule(IMPORT, None, g, Mode::Shadow),
            rule(PERSON, Some(ME), g, Mode::Automatic),
        ];
        assert_eq!(mode_for(&rules, ME, Some(IMPORT), g), Mode::Automatic);
        assert_eq!(mode_for(&rules, ME, None, g), Mode::Automatic);
        assert_eq!(mode_for(&rules, YOU, Some(IMPORT), g), Mode::Shadow);
        assert_eq!(mode_for(&rules, YOU, None, g), Mode::Off);
        // And it wins when it is the stricter one too.
        let rules = [
            rule(IMPORT, None, g, Mode::Automatic),
            rule(PERSON, Some(ME), g, Mode::Off),
        ];
        assert_eq!(mode_for(&rules, ME, Some(IMPORT), g), Mode::Off);
    }

    #[test]
    fn signing_up_here_wins_over_an_import() {
        assert_eq!(arrival([IMPORT, CHECKOUT]), Some(CHECKOUT));
        assert_eq!(arrival([CHECKOUT, IMPORT]), Some(CHECKOUT));
        assert_eq!(arrival([IMPORT, IMPORT]), Some(IMPORT));
        assert_eq!(arrival([]), None);
    }

    #[test]
    fn up_is_a_grant_and_level_or_down_a_removal() {
        assert_eq!(tier_kind(2, 3), ChangeKind::Grant);
        assert_eq!(tier_kind(3, 3), ChangeKind::Removal);
        assert_eq!(tier_kind(3, 2), ChangeKind::Removal);
    }

    #[test]
    fn modes_and_kinds_read_back_what_they_write() {
        for m in [Mode::Off, Mode::Shadow, Mode::Automatic] {
            assert_eq!(Mode::parse(m.as_str()), Some(m));
        }
        for k in ChangeKind::ALL {
            assert_eq!(ChangeKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(Mode::parse("proposed"), None);
        assert_eq!(ChangeKind::parse("revoke"), None);
    }

    #[test]
    fn the_first_digest_is_due_at_once() {
        assert!(digest_due(None, Utc::now()));
    }

    #[test]
    fn a_digest_is_due_a_little_under_a_day_after_the_last() {
        let now = Utc::now();
        assert!(!digest_due(
            Some(now - Duration::hours(DIGEST_EVERY) + Duration::seconds(1)),
            now
        ));
        assert!(digest_due(Some(now - Duration::hours(DIGEST_EVERY)), now));
        // A daily cycle a few minutes early is still due.
        assert!(digest_due(
            Some(now - Duration::hours(24) + Duration::minutes(5)),
            now
        ));
    }

    #[test]
    fn a_quiet_day_is_not_announced_and_any_count_is() {
        assert!(!DigestCounts::default().worth_sending());
        for c in [
            DigestCounts {
                open: 1,
                ..Default::default()
            },
            DigestCounts {
                proposed: 1,
                ..Default::default()
            },
            DigestCounts {
                applied: 1,
                ..Default::default()
            },
            DigestCounts {
                dismissed: 1,
                ..Default::default()
            },
            // #298: a member the onboarding gate holds is waiting too.
            DigestCounts {
                onboarding_waiting: 1,
                ..Default::default()
            },
        ] {
            assert!(c.worth_sending(), "{c:?}");
        }
    }
}
