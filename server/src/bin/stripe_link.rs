//! `stripe-link` -- link the space's existing Stripe subscribers to their
//! CS:S accounts.
//!
//! Reads every live subscription from Stripe (active, past_due, unpaid,
//! trialing), decides for each what linking it means
//! (`css_server::stripe_link`), and prints a report: who would be linked, who
//! is linked already, what conflicts, and, for each subscriber no account
//! holds the address of, the accounts that might be the same person.
//!
//! Properties:
//!   * **A dry run unless `--commit`.** The dry run reads the database inside a
//!     READ ONLY transaction, so Postgres itself refuses a write, and nothing
//!     is written to Stripe in either mode: every Stripe call is a GET.
//!   * **Writes only links.** A commit inserts or refreshes rows of
//!     `user_stripe_customers` and nothing else: no ledger entry, no role, no
//!     enrollment, no plan. What a link then leads to is the membership
//!     module's business, and only once it is switched on.
//!   * **Links only through an address the account holds:** its sign-in
//!     address, or an added one its owner has confirmed. A name is offered as
//!     a candidate, never linked. A customer linked already is never moved.
//!   * **Never reads the app config.** The Stripe key comes from a file named
//!     on the command line (never the key itself, which `ps` would show), the
//!     database from `--database-url`. No migration is run: the server owns
//!     the schema, and a dry run must not change it.
//!   * **Idempotent.** A second commit finds every link in place and writes
//!     nothing new.
//!
//! Usage: `stripe-link --database-url <url> --stripe-key-file <path>
//!   [--stripe-base-url <url>] [--page-size <1-100>] [--commit]`
//!   (or CSS_LINK_DATABASE_URL / CSS_LINK_STRIPE_KEY_FILE).

use std::collections::HashMap;
use std::error::Error;

use diesel::pg::PgConnection;
use diesel::prelude::*;
use serde::Deserialize;
use uuid::Uuid;

use css_server::schema::{
    membership_plan_prices, membership_plans, user_emails, user_stripe_customers, users,
};
use css_server::stripe_link::{
    decide, describe_price, email_index, Account, Decision, ExistingLink, LiveSubscription,
};

/// The API version every call asks for. The account's default is from 2014,
/// whose subscription list cannot be asked for several statuses and whose
/// objects are shaped differently; naming the version keeps the shape fixed.
const STRIPE_VERSION: &str = "2022-11-15";
/// The statuses of a subscription that is still being paid, or still owed.
const LIVE_STATUSES: [&str; 4] = ["active", "past_due", "unpaid", "trialing"];

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

#[derive(Deserialize)]
struct List<T> {
    data: Vec<T>,
    #[serde(default)]
    has_more: bool,
}

#[derive(Deserialize)]
struct SubJson {
    id: String,
    status: String,
    customer: CustomerJson,
    items: List<ItemJson>,
}

#[derive(Deserialize)]
struct CustomerJson {
    id: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct ItemJson {
    price: PriceJson,
    #[serde(default = "one")]
    quantity: i64,
}

fn one() -> i64 {
    1
}

#[derive(Deserialize)]
struct PriceJson {
    id: String,
    #[serde(default)]
    unit_amount: Option<i64>,
    #[serde(default)]
    currency: Option<String>,
    #[serde(default)]
    recurring: Option<RecurringJson>,
}

#[derive(Deserialize)]
struct RecurringJson {
    interval: String,
    #[serde(default)]
    interval_count: Option<i64>,
}

#[derive(Deserialize)]
struct ChargeJson {
    #[serde(default)]
    billing_details: Option<BillingJson>,
}

#[derive(Deserialize)]
struct BillingJson {
    #[serde(default)]
    name: Option<String>,
}

struct Stripe {
    http: reqwest::Client,
    base: String,
    key: String,
    /// Subscriptions per page; Stripe's ceiling, 100, unless a test asks for
    /// fewer to walk the pages.
    page_size: u32,
}

impl Stripe {
    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, Box<dyn Error>> {
        let url = format!("{}/{}", self.base.trim_end_matches('/'), path);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(&self.key)
            .header("Stripe-Version", STRIPE_VERSION)
            .query(query)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            // The body is Stripe's error object; it never carries the key.
            return Err(format!("GET {path}: {status}: {text}").into());
        }
        Ok(serde_json::from_str(&text).map_err(|e| format!("GET {path}: {e}"))?)
    }

    async fn live_subscriptions(&self) -> Result<Vec<LiveSubscription>, Box<dyn Error>> {
        let mut out = Vec::new();
        for status in LIVE_STATUSES {
            let mut after: Option<String> = None;
            loop {
                let mut q = vec![
                    ("status", status.to_string()),
                    ("limit", self.page_size.to_string()),
                    ("expand[]", "data.customer".to_string()),
                ];
                if let Some(a) = &after {
                    q.push(("starting_after", a.clone()));
                }
                let page: List<SubJson> = self.get("v1/subscriptions", &q).await?;
                after = page.data.last().map(|s| s.id.clone());
                for s in page.data {
                    out.push(reduce(s));
                }
                if !page.has_more || after.is_none() {
                    break;
                }
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out.dedup_by(|a, b| a.id == b.id);
        Ok(out)
    }

    /// The name on one of the customer's recent payments, for a customer
    /// record that has none.
    async fn payer_name(&self, customer: &str) -> Result<Option<String>, Box<dyn Error>> {
        let q = [
            ("customer", customer.to_string()),
            ("limit", "5".to_string()),
        ];
        let charges: List<ChargeJson> = self.get("v1/charges", &q).await?;
        Ok(charges
            .data
            .into_iter()
            .filter_map(|c| c.billing_details.and_then(|b| b.name))
            .find(|n| !n.trim().is_empty()))
    }
}

fn reduce(s: SubJson) -> LiveSubscription {
    let item = s.items.data.into_iter().next();
    let (price, quantity) = match item {
        Some(i) => (Some(i.price), i.quantity),
        None => (None, 1),
    };
    LiveSubscription {
        id: s.id,
        status: s.status,
        customer_id: s.customer.id,
        customer_email: s.customer.email.filter(|e| !e.trim().is_empty()),
        customer_name: s.customer.name.filter(|n| !n.trim().is_empty()),
        price_id: price.as_ref().map(|p| p.id.clone()),
        unit_amount: price.as_ref().and_then(|p| p.unit_amount),
        currency: price.as_ref().and_then(|p| p.currency.clone()),
        interval: price
            .as_ref()
            .and_then(|p| p.recurring.as_ref().map(|r| r.interval.clone())),
        interval_count: price
            .as_ref()
            .and_then(|p| p.recurring.as_ref().and_then(|r| r.interval_count)),
        quantity,
    }
}

/// What the database knows, read once.
struct Who {
    email: String,
    active: bool,
    /// Whether the sign-in address has been confirmed.
    confirmed: bool,
}

struct Known {
    accounts: Vec<Account>,
    /// id -> how the report names the account
    who: HashMap<Uuid, Who>,
    links: HashMap<String, ExistingLink>,
    /// price id -> plan name
    plans: HashMap<String, String>,
}

fn read_known(conn: &mut PgConnection) -> QueryResult<Known> {
    let rows: Vec<(Uuid, String, String, bool, bool)> = users::table
        .select((
            users::id,
            users::full_name,
            users::email,
            users::is_active,
            users::email_verified_at.is_not_null(),
        ))
        .load(conn)?;
    // An added address counts only once its owner has confirmed it: anyone
    // can add any address to their own account, and one that matched
    // unconfirmed would let them claim a paying member's subscription. The
    // sign-in address always counts (most accounts carried over from
    // ToolPass never confirmed theirs); the report says when it is
    // unconfirmed.
    let extra: Vec<(Uuid, String)> = user_emails::table
        .filter(user_emails::verified_at.is_not_null())
        .select((user_emails::user_id, user_emails::email))
        .load(conn)?;
    let mut emails: HashMap<Uuid, Vec<String>> = HashMap::new();
    for (uid, e) in extra {
        emails.entry(uid).or_default().push(e);
    }
    let mut who = HashMap::new();
    let mut accounts = Vec::new();
    for (id, full_name, email, active, confirmed) in rows {
        let mut all = emails.remove(&id).unwrap_or_default();
        all.push(email.clone());
        who.insert(
            id,
            Who {
                email,
                active,
                confirmed,
            },
        );
        accounts.push(Account {
            id,
            full_name,
            emails: all,
        });
    }
    let links = user_stripe_customers::table
        .select((
            user_stripe_customers::customer_id,
            user_stripe_customers::user_id,
            user_stripe_customers::subscription_id,
            user_stripe_customers::subscription_status,
        ))
        .load::<(String, Uuid, Option<String>, Option<String>)>(conn)?
        .into_iter()
        .map(|(c, user_id, subscription_id, subscription_status)| {
            (
                c,
                ExistingLink {
                    user_id,
                    subscription_id,
                    subscription_status,
                },
            )
        })
        .collect();
    let plans = membership_plan_prices::table
        .inner_join(
            membership_plans::table.on(membership_plans::id.eq(membership_plan_prices::plan_id)),
        )
        .select((membership_plan_prices::price_id, membership_plans::name))
        .load::<(String, String)>(conn)?
        .into_iter()
        .collect();
    Ok(Known {
        accounts,
        who,
        links,
        plans,
    })
}

/// Write one link: a new row, or the subscription and status of one this
/// account already has. One row each; anything else is an error that rolls
/// the whole commit back.
fn write_link(conn: &mut PgConnection, sub: &LiveSubscription, uid: Uuid) -> QueryResult<()> {
    let owner: Option<Uuid> = user_stripe_customers::table
        .filter(user_stripe_customers::customer_id.eq(&sub.customer_id))
        .select(user_stripe_customers::user_id)
        .first(conn)
        .optional()?;
    let n = match owner {
        None => diesel::insert_into(user_stripe_customers::table)
            .values((
                user_stripe_customers::user_id.eq(uid),
                user_stripe_customers::customer_id.eq(&sub.customer_id),
                user_stripe_customers::subscription_id.eq(Some(&sub.id)),
                user_stripe_customers::subscription_status.eq(Some(&sub.status)),
                user_stripe_customers::link_source.eq(css_server::models::LINK_IMPORT),
            ))
            .execute(conn)?,
        Some(o) if o == uid => diesel::update(
            user_stripe_customers::table
                .filter(user_stripe_customers::customer_id.eq(&sub.customer_id)),
        )
        .set((
            user_stripe_customers::subscription_id.eq(Some(&sub.id)),
            user_stripe_customers::subscription_status.eq(Some(&sub.status)),
            user_stripe_customers::updated_at.eq(chrono::Utc::now()),
        ))
        .execute(conn)?,
        // Never re-home a customer another account holds.
        Some(_) => 0,
    };
    if n != 1 {
        return Err(diesel::result::Error::NotFound);
    }
    Ok(())
}

#[derive(Debug, Default)]
struct Counts {
    subscriptions: usize,
    link: usize,
    refresh: usize,
    already_linked: usize,
    linked_elsewhere: usize,
    ambiguous: usize,
    unmatched: usize,
    unmatched_with_candidates: usize,
    no_plan_price: usize,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let db_url = arg("--database-url")
        .or_else(|| std::env::var("CSS_LINK_DATABASE_URL").ok())
        .ok_or("--database-url <url> (or CSS_LINK_DATABASE_URL) is required")?;
    let key_file = arg("--stripe-key-file")
        .or_else(|| std::env::var("CSS_LINK_STRIPE_KEY_FILE").ok())
        .ok_or("--stripe-key-file <path> (or CSS_LINK_STRIPE_KEY_FILE) is required")?;
    let key = std::fs::read_to_string(&key_file)
        .map_err(|e| format!("--stripe-key-file {key_file}: {e}"))?
        .trim()
        .to_string();
    if key.is_empty() {
        return Err(format!("--stripe-key-file {key_file} is empty").into());
    }
    let commit = std::env::args().any(|a| a == "--commit");
    let stripe = Stripe {
        http: reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()?,
        base: arg("--stripe-base-url").unwrap_or_else(|| "https://api.stripe.com".to_string()),
        key,
        page_size: match arg("--page-size") {
            Some(n) => n
                .parse()
                .ok()
                .filter(|n| (1..=100).contains(n))
                .ok_or("--page-size must be 1 to 100")?,
            None => 100,
        },
    };

    eprintln!("reading live subscriptions from Stripe");
    let mut subs = stripe.live_subscriptions().await?;
    eprintln!("{} live subscription(s)", subs.len());

    let mut conn = PgConnection::establish(&db_url)?;
    // Read once, outside any write, to find who needs a payer name looked up
    // (the only further Stripe calls).
    let known = conn
        .build_transaction()
        .read_only()
        .run(|c| read_known(c))?;
    let index = email_index(&known.accounts);
    for s in subs.iter_mut() {
        let d = decide(s, &known.accounts, &index, &known.links);
        if matches!(d, Decision::Unmatched { .. }) && s.customer_name.is_none() {
            s.customer_name = stripe.payer_name(&s.customer_id).await?;
        }
    }

    let run = |c: &mut PgConnection| -> QueryResult<Counts> {
        // Decided again inside the transaction that writes, so a link made
        // between the two reads is seen.
        let known = read_known(c)?;
        let index = email_index(&known.accounts);
        let mut counts = Counts {
            subscriptions: subs.len(),
            ..Counts::default()
        };
        let person = |id: &Uuid| -> String {
            let name = known
                .accounts
                .iter()
                .find(|a| a.id == *id)
                .map(|a| a.full_name.clone())
                .unwrap_or_default();
            match known.who.get(id) {
                Some(w) => format!(
                    "{name} <{}> ({id}{}{})",
                    w.email,
                    if w.active { "" } else { ", inactive" },
                    if w.confirmed {
                        ""
                    } else {
                        ", sign-in address unconfirmed"
                    }
                ),
                None => format!("({id})"),
            }
        };
        for s in &subs {
            let d = decide(s, &known.accounts, &index, &known.links);
            let plan = match s.price_id.as_deref().and_then(|p| known.plans.get(p)) {
                Some(name) => format!("plan {name}"),
                None => {
                    counts.no_plan_price += 1;
                    format!(
                        "no plan claims {}",
                        s.price_id.as_deref().unwrap_or("(no price)")
                    )
                }
            };
            println!(
                "{} {} {} <{}> \"{}\" {} [{}]",
                s.id,
                s.status,
                s.customer_id,
                s.customer_email.as_deref().unwrap_or(""),
                s.customer_name.as_deref().unwrap_or(""),
                describe_price(s),
                plan,
            );
            match &d {
                Decision::Link { user_id } => {
                    counts.link += 1;
                    println!("  link: {}", person(user_id));
                }
                Decision::Refresh { user_id } => {
                    counts.refresh += 1;
                    println!("  refresh: {}", person(user_id));
                }
                Decision::AlreadyLinked { user_id } => {
                    counts.already_linked += 1;
                    println!("  already linked: {}", person(user_id));
                }
                Decision::LinkedElsewhere { owner, by_email } => {
                    counts.linked_elsewhere += 1;
                    println!(
                        "  LINKED ELSEWHERE, left alone: linked to {}, but the address is {}'s",
                        person(owner),
                        person(by_email)
                    );
                }
                Decision::Ambiguous { user_ids } => {
                    counts.ambiguous += 1;
                    println!("  AMBIGUOUS, left alone: the address belongs to");
                    for u in user_ids {
                        println!("    {}", person(u));
                    }
                }
                Decision::Unmatched { candidates } => {
                    counts.unmatched += 1;
                    if candidates.is_empty() {
                        println!("  UNMATCHED: no account looks like this subscriber");
                    } else {
                        counts.unmatched_with_candidates += 1;
                        println!("  UNMATCHED; might be:");
                        for cand in candidates {
                            println!(
                                "    {} -- {}",
                                person(&cand.user_id),
                                cand.reason.describe()
                            );
                        }
                    }
                }
            }
            if commit {
                if let Some(uid) = d.writes() {
                    write_link(c, s, uid)?;
                }
            }
        }
        Ok(counts)
    };

    let counts = if commit {
        conn.build_transaction().serializable().run(run)?
    } else {
        conn.build_transaction().read_only().run(run)?
    };
    println!(
        "{}counts: {:?}",
        if commit { "" } else { "[dry-run] " },
        counts
    );
    if commit {
        println!(
            "committed: {} link(s) written, {} refreshed, of {} subscription(s).",
            counts.link, counts.refresh, counts.subscriptions
        );
    } else {
        println!(
            "dry-run: read only, nothing written ({} subscription(s) read).",
            counts.subscriptions
        );
    }
    Ok(())
}
