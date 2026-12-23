//! Linking the space's existing Stripe subscribers to their CS:S accounts.
//!
//! Membership is moving onto CS:S without a flag day: the subscriptions that
//! already exist in Stripe are kept, and each is linked to the account it pays
//! for. Until now an account could only be linked by completing a checkout
//! from CS:S. This module decides, for each live subscription, what linking it
//! means; the `stripe-link` operator tool fetches the subscriptions, applies
//! these decisions, and writes only `user_stripe_customers`.
//!
//! The decisions are pure (no I/O) so they can be tested here, and they are
//! conservative:
//!
//! - A subscription is matched to an account only through an email address
//!   the account holds (its sign-in address or any added one, #118). A
//!   matching name is never enough to link; it is offered as a candidate for
//!   a person to confirm, because two members can share a name and one member
//!   can pay from an address CS:S has never seen.
//! - A customer already linked to an account stays with it. If its email now
//!   belongs to a different account, that is reported, never re-homed.
//! - An address that belongs to more than one account links to none of them.

use std::collections::{BTreeMap, HashMap};

use uuid::Uuid;

/// A live subscription, reduced to what the decision and the report need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSubscription {
    pub id: String,
    pub status: String,
    pub customer_id: String,
    pub customer_email: Option<String>,
    /// The customer's name, or the name on its latest payment when the
    /// customer record has none (it mostly has none).
    pub customer_name: Option<String>,
    pub price_id: Option<String>,
    /// Per unit, in minor units.
    pub unit_amount: Option<i64>,
    pub currency: Option<String>,
    pub interval: Option<String>,
    pub interval_count: Option<i64>,
    pub quantity: i64,
}

/// An account, as far as matching needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: Uuid,
    pub full_name: String,
    /// Every address the account holds, sign-in address included.
    pub emails: Vec<String>,
}

/// A customer already linked to an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingLink {
    pub user_id: Uuid,
    pub subscription_id: Option<String>,
    pub subscription_status: Option<String>,
}

/// Why an unmatched subscription might belong to an account, strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CandidateReason {
    /// The customer's name is the account's name.
    SameName,
    /// The two addresses have the same mailbox name at different domains.
    SameMailbox,
    /// The account's first and last name both appear in the customer's
    /// address, or the customer's in one of the account's.
    NameInAddress,
    /// The same surname and the same first initial.
    SurnameAndInitial,
}

impl CandidateReason {
    pub fn describe(&self) -> &'static str {
        match self {
            CandidateReason::SameName => "same name",
            CandidateReason::SameMailbox => "same mailbox name at another domain",
            CandidateReason::NameInAddress => "name appears in the other's address",
            CandidateReason::SurnameAndInitial => "same surname and first initial",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub user_id: Uuid,
    pub reason: CandidateReason,
}

/// What linking one subscription means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// No link yet; the email names exactly one account. Written by a commit.
    Link { user_id: Uuid },
    /// Linked to this account already, but the subscription or its status
    /// has changed since. Written by a commit.
    Refresh { user_id: Uuid },
    /// Linked to this account already, exactly as Stripe has it.
    AlreadyLinked { user_id: Uuid },
    /// Linked to one account, while its email now belongs to another. Left
    /// alone and reported.
    LinkedElsewhere { owner: Uuid, by_email: Uuid },
    /// The email belongs to more than one account. Left alone and reported.
    Ambiguous { user_ids: Vec<Uuid> },
    /// No account holds the email (or the customer has none). Reported with
    /// any accounts that might be the same person.
    Unmatched { candidates: Vec<Candidate> },
}

impl Decision {
    /// The account a commit would write a link for, if any.
    pub fn writes(&self) -> Option<Uuid> {
        match self {
            Decision::Link { user_id } | Decision::Refresh { user_id } => Some(*user_id),
            _ => None,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Decision::Link { .. } => "link",
            Decision::Refresh { .. } => "refresh",
            Decision::AlreadyLinked { .. } => "already-linked",
            Decision::LinkedElsewhere { .. } => "linked-elsewhere",
            Decision::Ambiguous { .. } => "ambiguous",
            Decision::Unmatched { .. } => "unmatched",
        }
    }
}

/// An address as compared: trimmed and lower-cased.
pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Every account holding each address. More than one account under an
/// address makes it ambiguous, so the index keeps them all.
pub fn email_index(accounts: &[Account]) -> HashMap<String, Vec<Uuid>> {
    let mut index: HashMap<String, Vec<Uuid>> = HashMap::new();
    for a in accounts {
        for e in &a.emails {
            let ids = index.entry(normalize_email(e)).or_default();
            if !ids.contains(&a.id) {
                ids.push(a.id);
            }
        }
    }
    for ids in index.values_mut() {
        ids.sort();
    }
    index
}

/// Decide what linking `sub` means. `links` is keyed on customer id.
pub fn decide(
    sub: &LiveSubscription,
    accounts: &[Account],
    index: &HashMap<String, Vec<Uuid>>,
    links: &HashMap<String, ExistingLink>,
) -> Decision {
    let by_email: &[Uuid] = sub
        .customer_email
        .as_deref()
        .and_then(|e| index.get(&normalize_email(e)))
        .map(|v| v.as_slice())
        .unwrap_or(&[]);

    if let Some(link) = links.get(&sub.customer_id) {
        // Linked already: it stays where it is. An address that now names
        // only some other account is worth a person's look.
        if let [other] = by_email {
            if *other != link.user_id {
                return Decision::LinkedElsewhere {
                    owner: link.user_id,
                    by_email: *other,
                };
            }
        }
        let same = link.subscription_id.as_deref() == Some(sub.id.as_str())
            && link.subscription_status.as_deref() == Some(sub.status.as_str());
        return if same {
            Decision::AlreadyLinked {
                user_id: link.user_id,
            }
        } else {
            Decision::Refresh {
                user_id: link.user_id,
            }
        };
    }

    match by_email {
        [one] => Decision::Link { user_id: *one },
        [] => Decision::Unmatched {
            candidates: candidates(sub, accounts),
        },
        many => Decision::Ambiguous {
            user_ids: many.to_vec(),
        },
    }
}

/// A name as compared: lower-case words of letters only. An address is not a
/// name: Stripe fills a customer's name with their address when they gave
/// none, and ToolPass did the same for accounts, and split into words
/// "ottertail2041@mail.example" has the surname "example" -- which every other
/// address-named account shares.
fn name_words(name: &str) -> Vec<String> {
    if name.contains('@') {
        return Vec::new();
    }
    name.split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect()
}

/// The part of an address before the @, lower-cased, with any +tag and the
/// dots removed. Short mailboxes ("info", "me") say nothing about a person.
fn mailbox(email: &str) -> Option<String> {
    let e = normalize_email(email);
    let (local, domain) = e.split_once('@')?;
    let local = local.split('+').next().unwrap_or(local).replace('.', "");
    (local.len() >= 4 && !domain.is_empty()).then_some(local)
}

fn domain(email: &str) -> Option<String> {
    normalize_email(email)
        .split_once('@')
        .map(|(_, d)| d.to_string())
}

/// First and last word of a name, each at least two letters.
fn first_last(name: &str) -> Option<(String, String)> {
    let w = name_words(name);
    if w.len() < 2 {
        return None;
    }
    let (f, l) = (w[0].clone(), w[w.len() - 1].clone());
    (f.len() >= 2 && l.len() >= 2).then_some((f, l))
}

fn name_in_address(name: &str, email: &str) -> bool {
    let (Some((f, l)), Some(local)) = (first_last(name), mailbox(email)) else {
        return false;
    };
    local.contains(&f) && local.contains(&l)
}

/// Accounts that might be the person behind an unmatched subscription, each
/// once under its strongest reason, strongest first.
pub fn candidates(sub: &LiveSubscription, accounts: &[Account]) -> Vec<Candidate> {
    let mut best: BTreeMap<Uuid, CandidateReason> = BTreeMap::new();
    let mut offer = |id: Uuid, r: CandidateReason| {
        let e = best.entry(id).or_insert(r);
        if r < *e {
            *e = r;
        }
    };
    let cname = sub.customer_name.as_deref().unwrap_or("");
    let cwords = name_words(cname);
    let cmail = sub.customer_email.as_deref().unwrap_or("");
    for a in accounts {
        let awords = name_words(&a.full_name);
        if !cwords.is_empty() && cwords == awords {
            offer(a.id, CandidateReason::SameName);
        }
        if let (Some(cm), Some(cd)) = (mailbox(cmail), domain(cmail)) {
            if a.emails.iter().any(|e| {
                mailbox(e).as_deref() == Some(cm.as_str())
                    && domain(e).as_deref() != Some(cd.as_str())
            }) {
                offer(a.id, CandidateReason::SameMailbox);
            }
        }
        if name_in_address(&a.full_name, cmail)
            || a.emails.iter().any(|e| name_in_address(cname, e))
        {
            offer(a.id, CandidateReason::NameInAddress);
        }
        if let (Some((cf, cl)), Some((af, al))) = (first_last(cname), first_last(&a.full_name)) {
            if cl == al && cf.chars().next() == af.chars().next() {
                offer(a.id, CandidateReason::SurnameAndInitial);
            }
        }
    }
    let mut out: Vec<Candidate> = best
        .into_iter()
        .map(|(user_id, reason)| Candidate { user_id, reason })
        .collect();
    out.sort_by(|a, b| a.reason.cmp(&b.reason).then(a.user_id.cmp(&b.user_id)));
    out
}

/// How a subscription's price reads in the report: "75.00 usd / 1 month",
/// times the quantity when it is not one.
pub fn describe_price(sub: &LiveSubscription) -> String {
    let amount = match (sub.unit_amount, sub.currency.as_deref()) {
        (Some(a), Some(c)) => format!("{}.{:02} {}", a / 100, (a % 100).abs(), c),
        (Some(a), None) => format!("{}.{:02}", a / 100, (a % 100).abs()),
        _ => "unknown amount".to_string(),
    };
    let every = match (sub.interval_count, sub.interval.as_deref()) {
        (Some(n), Some(i)) => format!(" / {n} {i}"),
        (None, Some(i)) => format!(" / {i}"),
        _ => String::new(),
    };
    let qty = if sub.quantity == 1 {
        String::new()
    } else {
        format!(" x{}", sub.quantity)
    };
    format!("{amount}{every}{qty}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn acct(n: u128, name: &str, emails: &[&str]) -> Account {
        Account {
            id: id(n),
            full_name: name.to_string(),
            emails: emails.iter().map(|e| e.to_string()).collect(),
        }
    }

    fn sub(customer: &str, email: Option<&str>, name: Option<&str>) -> LiveSubscription {
        LiveSubscription {
            id: format!("sub_{customer}"),
            status: "active".to_string(),
            customer_id: customer.to_string(),
            customer_email: email.map(|e| e.to_string()),
            customer_name: name.map(|n| n.to_string()),
            price_id: Some("price_std".to_string()),
            unit_amount: Some(7500),
            currency: Some("usd".to_string()),
            interval: Some("month".to_string()),
            interval_count: Some(1),
            quantity: 1,
        }
    }

    fn roster() -> Vec<Account> {
        vec![
            acct(
                1,
                "Ada Lovelace",
                &["ada@example.org", "ada.work@lab.example"],
            ),
            acct(2, "Bruno Ganz", &["bruno@example.org"]),
            acct(3, "Shared One", &["shared@example.org"]),
            acct(4, "Shared Two", &["Shared@Example.org"]),
        ]
    }

    fn decide_with(s: &LiveSubscription, links: &HashMap<String, ExistingLink>) -> Decision {
        let r = roster();
        decide(s, &r, &email_index(&r), links)
    }

    #[test]
    fn an_address_the_account_holds_links_it_whatever_its_case() {
        let d = decide_with(
            &sub("c1", Some("  ADA@example.org "), None),
            &HashMap::new(),
        );
        assert_eq!(d, Decision::Link { user_id: id(1) });
        assert_eq!(d.writes(), Some(id(1)));
    }

    #[test]
    fn an_added_address_links_as_well_as_the_sign_in_one() {
        let d = decide_with(
            &sub("c1", Some("ada.work@lab.example"), None),
            &HashMap::new(),
        );
        assert_eq!(d, Decision::Link { user_id: id(1) });
    }

    #[test]
    fn an_address_two_accounts_hold_links_neither() {
        let d = decide_with(
            &sub("c1", Some("shared@example.org"), None),
            &HashMap::new(),
        );
        assert_eq!(
            d,
            Decision::Ambiguous {
                user_ids: vec![id(3), id(4)]
            }
        );
        assert_eq!(d.writes(), None);
    }

    #[test]
    fn a_matching_name_alone_never_links() {
        let d = decide_with(
            &sub("c1", Some("someone@else.example"), Some("Ada Lovelace")),
            &HashMap::new(),
        );
        assert_eq!(d.writes(), None);
        assert_eq!(
            d,
            Decision::Unmatched {
                candidates: vec![Candidate {
                    user_id: id(1),
                    reason: CandidateReason::SameName
                }]
            }
        );
    }

    #[test]
    fn a_customer_with_no_email_is_unmatched_not_an_error() {
        let d = decide_with(&sub("c1", None, None), &HashMap::new());
        assert_eq!(d, Decision::Unmatched { candidates: vec![] });
    }

    fn linked(
        user: u128,
        sub_id: Option<&str>,
        status: Option<&str>,
    ) -> HashMap<String, ExistingLink> {
        HashMap::from([(
            "c1".to_string(),
            ExistingLink {
                user_id: id(user),
                subscription_id: sub_id.map(|s| s.to_string()),
                subscription_status: status.map(|s| s.to_string()),
            },
        )])
    }

    #[test]
    fn a_link_exactly_as_stripe_has_it_is_left_alone() {
        let d = decide_with(
            &sub("c1", Some("ada@example.org"), None),
            &linked(1, Some("sub_c1"), Some("active")),
        );
        assert_eq!(d, Decision::AlreadyLinked { user_id: id(1) });
        assert_eq!(d.writes(), None);
    }

    #[test]
    fn a_changed_subscription_or_status_is_refreshed_on_the_same_account() {
        let s = sub("c1", Some("ada@example.org"), None);
        for l in [
            linked(1, Some("sub_old"), Some("active")),
            linked(1, Some("sub_c1"), Some("past_due")),
            linked(1, None, None),
        ] {
            assert_eq!(decide_with(&s, &l), Decision::Refresh { user_id: id(1) });
        }
    }

    #[test]
    fn a_linked_customer_whose_email_moved_is_reported_never_rehomed() {
        let d = decide_with(
            &sub("c1", Some("bruno@example.org"), None),
            &linked(1, Some("sub_c1"), Some("active")),
        );
        assert_eq!(
            d,
            Decision::LinkedElsewhere {
                owner: id(1),
                by_email: id(2)
            }
        );
        assert_eq!(d.writes(), None);
    }

    #[test]
    fn a_linked_customer_whose_email_no_account_holds_stays_linked() {
        let d = decide_with(
            &sub("c1", Some("gone@nowhere.example"), None),
            &linked(1, Some("sub_c1"), Some("active")),
        );
        assert_eq!(d, Decision::AlreadyLinked { user_id: id(1) });
    }

    fn reasons(s: &LiveSubscription) -> Vec<(Uuid, CandidateReason)> {
        candidates(s, &roster())
            .into_iter()
            .map(|c| (c.user_id, c.reason))
            .collect()
    }

    #[test]
    fn the_same_mailbox_at_another_domain_is_a_candidate() {
        assert_eq!(
            reasons(&sub("c", Some("bruno+stripe@gmail.example"), None)),
            vec![(id(2), CandidateReason::SameMailbox)]
        );
    }

    #[test]
    fn a_short_mailbox_says_nothing() {
        // Under four letters: "joe" at two domains is no evidence of one person.
        let r = vec![acct(9, "Front Desk", &["joe@a.example"])];
        assert!(candidates(&sub("c", Some("joe@b.example"), None), &r).is_empty());
        // Four is enough.
        let r = vec![acct(9, "Front Desk", &["joel@a.example"])];
        assert_eq!(
            candidates(&sub("c", Some("joel@b.example"), None), &r).len(),
            1
        );
    }

    #[test]
    fn a_name_in_the_address_is_a_candidate_both_ways() {
        assert_eq!(
            reasons(&sub("c", Some("ada.lovelace1815@mail.example"), None)),
            vec![(id(1), CandidateReason::NameInAddress)]
        );
        let r = vec![acct(7, "", &["grace.hopper@navy.example"])];
        let found: Vec<_> = candidates(&sub("c", Some("gh@x.example"), Some("Grace Hopper")), &r)
            .into_iter()
            .map(|c| c.reason)
            .collect();
        assert_eq!(found, vec![CandidateReason::NameInAddress]);
    }

    #[test]
    fn a_surname_and_initial_is_the_weakest_candidate() {
        assert_eq!(
            reasons(&sub("c", Some("x@y.example"), Some("A. Lovelace"))),
            vec![]
        );
        assert_eq!(
            reasons(&sub("c", Some("x@y.example"), Some("Augusta Lovelace"))),
            vec![(id(1), CandidateReason::SurnameAndInitial)]
        );
        assert_eq!(
            reasons(&sub("c", Some("x@y.example"), Some("Brenda Lovelace"))),
            vec![]
        );
    }

    #[test]
    fn an_address_given_as_a_name_is_no_name() {
        // From the prod dry run: every unmatched subscriber's name was their
        // address, and each was offered every account named by an address
        // with the same first letter, as "same surname" example.
        let r = vec![
            acct(7, "oakleyfern@mail.example", &["oakleyfern@mail.example"]),
            acct(8, "Orla Example", &["orla@x.example"]),
        ];
        let named_by_address = sub(
            "c",
            Some("ottertail2041@mail.example"),
            Some("ottertail2041@mail.example"),
        );
        assert!(candidates(&named_by_address, &r).is_empty());
        // Nor is an account's address-name a name to match a real one against.
        assert!(candidates(
            &sub("c", Some("x@y.example"), Some("Oscar Mail Example")),
            &r[..1]
        )
        .is_empty());
        // A real name still matches as before.
        let r = vec![acct(9, "Orla Example", &["orla@x.example"])];
        assert_eq!(
            candidates(&sub("c", Some("x@y.example"), Some("Olive Example")), &r)
                .into_iter()
                .map(|c| c.reason)
                .collect::<Vec<_>>(),
            vec![CandidateReason::SurnameAndInitial]
        );
    }

    #[test]
    fn an_account_is_offered_once_under_its_strongest_reason_strongest_first() {
        let r = vec![
            acct(5, "Augusta Lovelace", &["x@y.example"]),
            acct(6, "Ada Lovelace", &["ada@example.org"]),
        ];
        let got: Vec<_> = candidates(
            &sub("c", Some("ada@else.example"), Some("Ada Lovelace")),
            &r,
        )
        .into_iter()
        .map(|c| (c.user_id, c.reason))
        .collect();
        assert_eq!(
            got,
            vec![
                (id(6), CandidateReason::SameName),
                (id(5), CandidateReason::SurnameAndInitial)
            ]
        );
    }

    #[test]
    fn prices_read_as_amount_period_and_quantity() {
        let mut s = sub("c", None, None);
        assert_eq!(describe_price(&s), "75.00 usd / 1 month");
        s.unit_amount = Some(1205);
        s.quantity = 3;
        assert_eq!(describe_price(&s), "12.05 usd / 1 month x3");
        s.unit_amount = None;
        s.interval = None;
        s.interval_count = None;
        assert_eq!(describe_price(&s), "unknown amount x3");
    }
}
