//! Stripe prices and membership plans (#273): which plan a price means, which
//! price a plan sells, and what a payment's price does to a member's plan.
//!
//! Pure, like `membership_plans`. The one rule everything here serves: **a
//! price no plan claims is never guessed.** The money is still credited; the
//! member's plan is left alone; someone is told.

use uuid::Uuid;

/// Every price the deployment knows, and the plan each means.
///
/// The default plan is the configuration's (see `membership_plans`), and so is
/// its checkout price: `stripe.price_id` always means the default plan and is
/// always what a default-plan checkout sells, with no row to drift from it.
/// Rows add further prices -- to any plan, the default included.
#[derive(Debug, Clone, Default)]
pub struct PriceMap {
    pub default_plan: Uuid,
    /// `stripe.price_id`, trimmed; empty when none is configured.
    pub config_price: String,
    /// `(price id, plan id, is the plan's checkout price)`.
    pub rows: Vec<(String, Uuid, bool)>,
}

impl PriceMap {
    /// The plan a price means, or `None` when no plan claims it.
    pub fn plan_for(&self, price: &str) -> Option<Uuid> {
        let price = price.trim();
        if price.is_empty() {
            return None;
        }
        if price == self.config_price {
            return Some(self.default_plan);
        }
        self.rows
            .iter()
            .find(|(p, _, _)| p == price)
            .map(|(_, plan, _)| *plan)
    }

    /// The price a new checkout for this plan sells, if it has one.
    pub fn checkout_price(&self, plan: Uuid) -> Option<String> {
        if plan == self.default_plan {
            return (!self.config_price.is_empty()).then(|| self.config_price.clone());
        }
        self.rows
            .iter()
            .find(|(_, p, checkout)| *p == plan && *checkout)
            .map(|(price, _, _)| price.clone())
    }

    /// Every price of a plan as `(price id, is checkout)`, the configured one
    /// first.
    pub fn prices_of(&self, plan: Uuid) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        if plan == self.default_plan && !self.config_price.is_empty() {
            out.push((self.config_price.clone(), true));
        }
        out.extend(
            self.rows
                .iter()
                .filter(|(price, p, _)| *p == plan && *price != self.config_price)
                .map(|(price, _, checkout)| (price.clone(), *checkout)),
        );
        out
    }
}

/// What a payment's price does to the paying member's plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PriceDecision {
    /// The price is their plan's: nothing to do.
    Keep,
    /// The price is another plan's: they are on that plan now.
    Move(Uuid),
    /// Not to be guessed. The plan is left as it is and an admin is told why.
    Unresolved(&'static str),
}

/// Why a price could not be resolved, as the alert spells it.
pub mod unresolved {
    pub const UNKNOWN_PRICE: &str = "unknown_price";
    pub const QUANTITY: &str = "quantity_not_one";
}

/// Decide what a subscription's price means for a member.
///
/// * A price no plan claims is unresolved, whatever else is true.
/// * A quantity other than one means the amount paid is not the plan's dues.
///   That is how a pay-what-you-choose subscriber is carried ($1 x quantity),
///   and it is in order when they have an amount override saying what they
///   owe. Without one it is unresolved: the plan's dues would be charged
///   against a payment that is some multiple of something else.
pub fn price_decision(
    map: &PriceMap,
    current_plan: Uuid,
    price: &str,
    quantity: i64,
    has_amount_override: bool,
) -> PriceDecision {
    let Some(plan) = map.plan_for(price) else {
        return PriceDecision::Unresolved(unresolved::UNKNOWN_PRICE);
    };
    if quantity != 1 && !has_amount_override {
        return PriceDecision::Unresolved(unresolved::QUANTITY);
    }
    if plan == current_plan {
        PriceDecision::Keep
    } else {
        PriceDecision::Move(plan)
    }
}

/// Cutover todo 5, the highway: a member brought over by the stripe-link
/// import still pays a price from before CS:S, which no plan may claim. That
/// is not to be alerted on every month. Where they are on the default plan
/// and paid at least its dues, they are taken to be paying the standard
/// dues: their plan is kept and nothing is unresolved. Paying more (dues
/// plus a donation) still counts; paying less, or being on another plan,
/// is still for an administrator to look at. A member who signed up through
/// checkout is never guessed for: their price is one a plan offered them.
pub fn standard_for_import(
    decision: PriceDecision,
    imported: bool,
    on_default_plan: bool,
    paid_minor: Option<i64>,
    dues_minor: i64,
) -> PriceDecision {
    match decision {
        PriceDecision::Unresolved(_)
            if imported
                && on_default_plan
                && dues_minor > 0
                && paid_minor.is_some_and(|p| p >= dues_minor) =>
        {
            PriceDecision::Keep
        }
        d => d,
    }
}

/// What a subscription costs per period, in minor units: its first item's
/// unit amount times its quantity. `None` where the item does not carry its
/// price expanded.
pub fn subscription_amount(sub: &serde_json::Value) -> Option<i64> {
    let item = sub.get("items")?.get("data")?.as_array()?.first()?;
    let unit = item.get("price")?.get("unit_amount")?.as_i64()?;
    let quantity = item.get("quantity").and_then(|q| q.as_i64()).unwrap_or(1);
    unit.checked_mul(quantity)
}

/// Why a plan's set of prices was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PricesError {
    /// Malformed: the request itself is wrong.
    Invalid(String),
    /// A price that already means another plan.
    Taken(String),
}

impl PricesError {
    pub fn message(&self) -> &str {
        match self {
            PricesError::Invalid(m) | PricesError::Taken(m) => m,
        }
    }
}

/// Why a plan's set of prices is not acceptable, or `None` when it is.
///
/// `prices` are the prices to record as rows for `plan`; `checkout` names the
/// one new checkouts sell. The default plan's checkout price is the
/// configuration's and is not set here, and the configured price is never a
/// row.
pub fn prices_error(
    map: &PriceMap,
    plan: Uuid,
    prices: &[String],
    checkout: Option<&str>,
) -> Option<PricesError> {
    use PricesError::{Invalid, Taken};
    let is_default = plan == map.default_plan;
    let mut seen: Vec<&str> = Vec::new();
    for raw in prices {
        let price = raw.trim();
        if price.is_empty() {
            return Some(Invalid("a price id may not be blank".to_string()));
        }
        if price.chars().count() > 255 || price.chars().any(char::is_whitespace) {
            return Some(Invalid(format!("{raw:?} is not a Stripe price id")));
        }
        if seen.contains(&price) {
            return Some(Invalid(format!("price {price} is listed twice")));
        }
        seen.push(price);
        if price == map.config_price {
            return Some(if is_default {
                Invalid(format!(
                    "price {price} is the configured stripe.price_id and is already the \
                     default plan's"
                ))
            } else {
                Taken(format!(
                    "price {price} is the configured stripe.price_id, which is the default plan's"
                ))
            });
        }
        if map
            .rows
            .iter()
            .any(|(p, other, _)| p == price && *other != plan)
        {
            return Some(Taken(format!(
                "price {price} already belongs to another plan"
            )));
        }
    }
    match checkout.map(str::trim) {
        Some(_) if is_default => Some(Invalid(
            "the default plan's checkout price is stripe.price_id in the server configuration"
                .to_string(),
        )),
        Some(c) if !seen.contains(&c) => Some(Invalid(format!(
            "checkout price {c} is not one of the plan's prices"
        ))),
        _ => None,
    }
}

/// The price and quantity a Stripe subscription object is for: its first item.
pub fn subscription_price(sub: &serde_json::Value) -> Option<(String, i64)> {
    line_price(sub.get("items")?.get("data")?.as_array()?.first()?)
}

/// The price and quantity a Stripe invoice object was for: its first line that
/// names a price. `None` for an invoice that names none -- a one-off invoice,
/// or one from an integration that does not send lines -- which then says
/// nothing about the member's plan.
pub fn invoice_price(invoice: &serde_json::Value) -> Option<(String, i64)> {
    invoice
        .get("lines")?
        .get("data")?
        .as_array()?
        .iter()
        .find_map(line_price)
}

/// One line or subscription item. Stripe has spelled the price three ways:
/// `price: {id}` and `price: "id"` (through 2025-02), and
/// `pricing.price_details.price` on invoice lines since.
fn line_price(line: &serde_json::Value) -> Option<(String, i64)> {
    let id_of = |v: &serde_json::Value| -> Option<String> {
        v.as_str()
            .map(str::to_string)
            .or_else(|| v.get("id")?.as_str().map(str::to_string))
    };
    let price = line
        .get("price")
        .and_then(id_of)
        .or_else(|| id_of(line.get("pricing")?.get("price_details")?.get("price")?))?;
    if price.trim().is_empty() {
        return None;
    }
    let quantity = line.get("quantity").and_then(|q| q.as_i64()).unwrap_or(1);
    Some((price, quantity))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_imported_payer_of_at_least_the_dues_is_on_the_standard_plan() {
        let unknown = PriceDecision::Unresolved(unresolved::UNKNOWN_PRICE);
        let quantity = PriceDecision::Unresolved(unresolved::QUANTITY);
        // The dues, and the dues with a donation on top (cal: an $85 payer is
        // still a member), and $76.50.
        for paid in [7500, 8500, 7650] {
            assert_eq!(
                standard_for_import(unknown.clone(), true, true, Some(paid), 7500),
                PriceDecision::Keep
            );
        }
        // $1 x 80 is $80 paid.
        assert_eq!(
            standard_for_import(quantity.clone(), true, true, Some(8000), 7500),
            PriceDecision::Keep
        );
        // Less than the dues is still for an administrator.
        assert_eq!(
            standard_for_import(unknown.clone(), true, true, Some(7499), 7500),
            unknown
        );
        assert_eq!(
            standard_for_import(quantity.clone(), true, true, Some(1200), 7500),
            quantity
        );
    }

    #[test]
    fn only_an_imported_payer_on_the_default_plan_with_a_known_amount_is_guessed_for() {
        let unknown = PriceDecision::Unresolved(unresolved::UNKNOWN_PRICE);
        // Signed up through checkout: never guessed for.
        assert_eq!(
            standard_for_import(unknown.clone(), false, true, Some(7500), 7500),
            unknown
        );
        // On another plan: an administrator put them there.
        assert_eq!(
            standard_for_import(unknown.clone(), true, false, Some(7500), 7500),
            unknown
        );
        // No amount to judge by.
        assert_eq!(
            standard_for_import(unknown.clone(), true, true, None, 7500),
            unknown
        );
        // A free default plan says nothing about what a payment means.
        assert_eq!(
            standard_for_import(unknown.clone(), true, true, Some(0), 0),
            unknown
        );
        // A decision that was not unresolved is left as it was.
        let mv = PriceDecision::Move(STUDENT);
        assert_eq!(
            standard_for_import(mv.clone(), true, true, Some(1), 7500),
            mv
        );
        assert_eq!(
            standard_for_import(PriceDecision::Keep, true, true, Some(1), 7500),
            PriceDecision::Keep
        );
    }

    #[test]
    fn a_subscription_costs_its_unit_amount_times_its_quantity() {
        let sub = |item: serde_json::Value| json!({ "items": { "data": [item] } });
        assert_eq!(
            subscription_amount(&sub(json!({ "price": { "id": "p", "unit_amount": 7500 } }))),
            Some(7500)
        );
        assert_eq!(
            subscription_amount(&sub(
                json!({ "price": { "id": "p", "unit_amount": 100 }, "quantity": 12 })
            )),
            Some(1200)
        );
        assert_eq!(subscription_amount(&sub(json!({ "price": "p" }))), None);
        assert_eq!(subscription_amount(&json!({})), None);
    }

    const DEFAULT: Uuid = Uuid::from_u128(1);
    const STUDENT: Uuid = Uuid::from_u128(2);
    const SUPPORTER: Uuid = Uuid::from_u128(3);

    fn map() -> PriceMap {
        PriceMap {
            default_plan: DEFAULT,
            config_price: "price_full".to_string(),
            rows: vec![
                ("price_full_old".to_string(), DEFAULT, false),
                // The older price first: a plan sells its checkout price, not
                // whichever it happens to list first.
                ("price_student_old".to_string(), STUDENT, false),
                ("price_student".to_string(), STUDENT, true),
            ],
        }
    }

    #[test]
    fn a_price_means_the_plan_that_claims_it() {
        let m = map();
        assert_eq!(m.plan_for("price_full"), Some(DEFAULT));
        assert_eq!(m.plan_for("price_full_old"), Some(DEFAULT));
        assert_eq!(m.plan_for("price_student"), Some(STUDENT));
        // Several prices, one plan.
        assert_eq!(m.plan_for("price_student_old"), Some(STUDENT));
        assert_eq!(m.plan_for("price_nobody"), None);
        assert_eq!(m.plan_for(""), None);
    }

    // With no price configured, an empty price must not "match" the empty
    // configuration and land on the default plan.
    #[test]
    fn no_configured_price_claims_nothing() {
        let m = PriceMap {
            config_price: String::new(),
            ..map()
        };
        assert_eq!(m.plan_for(""), None);
        assert_eq!(m.plan_for("price_full"), None);
        assert_eq!(m.checkout_price(DEFAULT), None);
        assert_eq!(
            m.prices_of(DEFAULT),
            vec![("price_full_old".to_string(), false)]
        );
    }

    #[test]
    fn a_plan_sells_its_checkout_price() {
        let m = map();
        assert_eq!(m.checkout_price(DEFAULT), Some("price_full".to_string()));
        assert_eq!(m.checkout_price(STUDENT), Some("price_student".to_string()));
        // A plan with prices but none marked, and a plan with none.
        assert_eq!(m.checkout_price(SUPPORTER), None);
        assert_eq!(
            m.prices_of(DEFAULT),
            vec![
                ("price_full".to_string(), true),
                ("price_full_old".to_string(), false)
            ]
        );
        assert_eq!(m.prices_of(SUPPORTER), vec![]);
    }

    #[test]
    fn a_known_price_keeps_or_moves() {
        let m = map();
        assert_eq!(
            price_decision(&m, DEFAULT, "price_full", 1, false),
            PriceDecision::Keep
        );
        assert_eq!(
            price_decision(&m, DEFAULT, "price_student", 1, false),
            PriceDecision::Move(STUDENT)
        );
        assert_eq!(
            price_decision(&m, STUDENT, "price_full_old", 1, false),
            PriceDecision::Move(DEFAULT)
        );
    }

    #[test]
    fn an_unknown_price_is_never_guessed() {
        let m = map();
        for (qty, has_override) in [(1, false), (1, true), (7, true), (7, false)] {
            assert_eq!(
                price_decision(&m, DEFAULT, "price_nobody", qty, has_override),
                PriceDecision::Unresolved(unresolved::UNKNOWN_PRICE)
            );
        }
    }

    // $1 x 25 on a known price: in order with an amount override, which says
    // what they owe; unresolved without one.
    #[test]
    fn a_quantity_other_than_one_needs_an_amount_override() {
        let m = map();
        assert_eq!(
            price_decision(&m, DEFAULT, "price_student", 25, false),
            PriceDecision::Unresolved(unresolved::QUANTITY)
        );
        assert_eq!(
            price_decision(&m, DEFAULT, "price_full", 0, false),
            PriceDecision::Unresolved(unresolved::QUANTITY)
        );
        assert_eq!(
            price_decision(&m, DEFAULT, "price_student", 25, true),
            PriceDecision::Move(STUDENT)
        );
        assert_eq!(
            price_decision(&m, DEFAULT, "price_full", 25, true),
            PriceDecision::Keep
        );
    }

    #[test]
    fn a_plans_prices_are_accepted_or_refused() {
        let m = map();
        let s = |v: &[&str]| v.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        assert_eq!(
            prices_error(
                &m,
                STUDENT,
                &s(&["price_student", "price_new"]),
                Some("price_new")
            ),
            None
        );
        assert_eq!(prices_error(&m, STUDENT, &s(&[]), None), None);
        assert_eq!(
            prices_error(&m, DEFAULT, &s(&["price_full_old", "price_x"]), None),
            None
        );
        let bad = |plan: Uuid, prices: &[&str], checkout: Option<&str>| {
            prices_error(&m, plan, &s(prices), checkout)
                .unwrap_or_else(|| panic!("accepted {prices:?} {checkout:?}"))
        };
        let taken = |e: &PricesError| matches!(e, PricesError::Taken(_));
        assert!(bad(STUDENT, &["  "], None).message().contains("blank"));
        assert!(bad(STUDENT, &["price a"], None)
            .message()
            .contains("not a Stripe price"));
        assert!(bad(STUDENT, &["price_a", "price_a"], None)
            .message()
            .contains("twice"));
        // A price belongs to at most one plan.
        assert!(bad(SUPPORTER, &["price_student"], None)
            .message()
            .contains("another plan"));
        // Taken is a conflict with what exists; the rest are malformed.
        assert!(taken(&bad(SUPPORTER, &["price_student"], None)));
        assert!(taken(&bad(STUDENT, &["price_full"], None)));
        assert!(!taken(&bad(DEFAULT, &["price_full"], None)));
        assert!(!taken(&bad(STUDENT, &["price_a", "price_a"], None)));
        assert!(bad(STUDENT, &["price_full_old"], None)
            .message()
            .contains("another plan"));
        // The configured price is the default plan's, and not a row.
        assert!(bad(STUDENT, &["price_full"], None)
            .message()
            .contains("default plan's"));
        assert!(bad(DEFAULT, &["price_full"], None)
            .message()
            .contains("already"));
        assert!(bad(STUDENT, &["price_a"], Some("price_b"))
            .message()
            .contains("not one of"));
        assert!(bad(DEFAULT, &["price_x"], Some("price_x"))
            .message()
            .contains("server configuration"));
    }

    #[test]
    fn a_price_is_read_from_every_spelling_stripe_has_used() {
        let expanded = json!({"lines": {"data": [{"price": {"id": "price_a"}, "quantity": 3}]}});
        assert_eq!(invoice_price(&expanded), Some(("price_a".to_string(), 3)));
        let bare = json!({"lines": {"data": [{"price": "price_b"}]}});
        assert_eq!(invoice_price(&bare), Some(("price_b".to_string(), 1)));
        let newer = json!({"lines": {"data": [
            {"description": "proration"},
            {"pricing": {"price_details": {"price": "price_c"}}, "quantity": 2}
        ]}});
        assert_eq!(invoice_price(&newer), Some(("price_c".to_string(), 2)));
        // No lines, empty lines, a line with no price: nothing is claimed.
        assert_eq!(
            invoice_price(&json!({"id": "in_1", "amount_paid": 1000})),
            None
        );
        assert_eq!(invoice_price(&json!({"lines": {"data": []}})), None);
        assert_eq!(
            invoice_price(&json!({"lines": {"data": [{"price": ""}]}})),
            None
        );

        let sub = json!({"items": {"data": [{"price": {"id": "price_s"}, "quantity": 25}]}});
        assert_eq!(subscription_price(&sub), Some(("price_s".to_string(), 25)));
        assert_eq!(
            subscription_price(&json!({"id": "sub_1", "status": "active"})),
            None
        );
    }
}
