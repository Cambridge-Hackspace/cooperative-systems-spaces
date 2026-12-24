//! ToolPass -> CSS loader (step 2 of #38): `staged.sqlite` -> Postgres.
//!
//! Reads the intermediate SQLite produced by the transform (step 1, built with
//! the ToolPass data outside this repo) and writes it into the CSS database.
//!
//! Properties:
//!   * **Idempotent / re-runnable** — every entity is keyed on a natural id
//!     (email, external_id, (user,tool), card code, ledger external_reference,
//!     session source_reference), so a second run is a no-op, never a
//!     duplicate, and never an overwrite: a row that already exists is left
//!     exactly as it is. Per *row*, in every phase: the cutover run is a second run
//!     carrying a superset of the first extract, so a phase that skipped itself
//!     for already holding data would import none of what it was run for. The
//!     `toolpass` stack stage is the oracle for that (`e2e/run.sh`).
//!   * **Transactional** — the whole load is one transaction; `--dry-run` does
//!     all the work and rolls back, printing the counts it would have committed.
//!   * **CS:S wins on grants and tiers** — ToolPass stays in use beside CS:S
//!     until it is retired, so this loader is re-run to carry across what is
//!     new there. A waiver or tier assignment is therefore only ever *added*:
//!     one that exists is not touched (an admin may have changed its reason or
//!     tier in CS:S), and with `--baseline <previous staged.sqlite>` one that
//!     the previous extract already carried is not offered again at all, which
//!     is what keeps a grant revoked in CS:S revoked -- revoking deletes the
//!     row, so "absent" alone cannot tell revoked from never-imported. Without
//!     `--baseline` every staged grant is offered (the first migration).
//!   * **CS:S wins on roles too** — a member's tier is offered once. The
//!     account the loader creates gets the tier the extract gives it; an
//!     account the baseline already carried is never touched again, so a
//!     member whose membership lapsed in CS:S is not handed their old tier
//!     back by the next sync; and an account that was there before ToolPass
//!     listed it is raised to the staged tier, never lowered. See `role_offer`.
//!   * **Deleted in CS:S stays deleted** — a member the baseline carried who
//!     has no account now was removed in CS:S. They are not created again and
//!     nothing of theirs is loaded; the counts report how many (`left_deleted`).
//!   * **No Stripe** — plain Diesel inserts (no `StripeClient`), and it takes
//!     only a `--database-url`, never the app config, so it cannot read or use a
//!     Stripe key. Membership/Stripe columns on `users` are left NULL.
//!
//! Scope: users, tools, cards, tool-access grants (waivers), rate tiers +
//! assignments, and the full membership ledger. Usage sessions are a separate
//! pass (they need a `tool_usage_sessions` idempotency column).
//!
//! Usage: `toolpass-load --sqlite <staged.sqlite> --database-url <url>
//!   --encryption-key <hex> --index-key <hex> --device-pepper <hex>
//!   [--baseline <previous staged.sqlite>] [--dry-run]`
//!   (keys may also come from CSS_LOAD_ENCRYPTION_KEY / CSS_LOAD_INDEX_KEY /
//!   CSS_LOAD_DEVICE_PEPPER). Cards are sealed at insert (#108); the loader
//!   still never reads the app config.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::str::FromStr;

use bigdecimal::BigDecimal;
use chrono::{DateTime, Utc};
use diesel::pg::PgConnection;
use diesel::prelude::*;
use diesel_migrations::MigrationHarness;
use uuid::Uuid;

use css_lib::card_crypto::CardCipher;
use css_server::auth::PasswordHashUtil;
use css_server::database::MIGRATIONS;
use css_server::models::{
    CardStatus, LedgerEntryType, NewMembershipLedgerEntry, NewTool, NewToolRateTier,
    NewToolTierAssignment, NewTrainingWaiver, NewUser, NewUserCard, ResourceKind, ToolCategory,
    ToolStatus,
};
use css_server::rbac::RoleGraph;
use css_server::schema::{
    membership_ledger, resources, roles, tool_rate_tiers, tool_tier_assignments,
    tool_usage_sessions, tools, training_waivers, user_cards, user_emails, user_roles, users,
};
use diesel::dsl::sql;
use diesel::sql_types::{Bool, Text};

/// Insert shape for a migrated historical session. `status` is `settled` (a
/// completed session) and `hold_amount` 0 -- the prepaid-hold concept does not
/// apply to an import; `source_reference` carries the ToolPass session id for
/// idempotency/provenance.
#[derive(diesel::Insertable)]
#[diesel(table_name = tool_usage_sessions)]
struct NewMigratedSession {
    tool_id: Uuid,
    user_id: Uuid,
    started_at: DateTime<Utc>,
    hold_amount: BigDecimal,
    reported_seconds: Option<BigDecimal>,
    status: String,
    source_reference: Option<String>,
}

const MIGRATION_EMAIL: &str = "toolpass-migration@invalid.local";
const MIGRATION_USERNAME: &str = "toolpass_migration";
const LEDGER_CHUNK: usize = 2000;

// ── in-memory staging rows (read from SQLite before touching Postgres) ────────

struct SUser {
    tp: String,
    full_name: String,
    email: String,
    username: String,
    /// Primary tier role name from the RBAC taxonomy (guest/historical/active/
    /// staff/admin). The `users.role` enum is retired; the loader writes the
    /// user's tier straight into `user_roles`.
    role: String,
}
struct STool {
    tp: String,
    name: String,
    description: Option<String>,
    external_id: Option<String>,
    category: ToolCategory,
    status: ToolStatus,
}
struct SCard {
    user_tp: String,
    code: String,
    status: CardStatus,
}
struct STier {
    tool_tp: String,
    name: String,
    rate_per_min: Option<BigDecimal>,
}
struct SAssign {
    user_tp: String,
    tool_tp: String,
    tier_name: String,
}
struct SWaiver {
    user_tp: String,
    tool_tp: String,
    reason: String,
    waived_at: Option<DateTime<Utc>>,
}
struct SLedger {
    user_tp: String,
    amount: BigDecimal,
    currency: String,
    entry_type: LedgerEntryType,
    occurred_at: DateTime<Utc>,
    description: Option<String>,
    ext_ref: String,
}

struct SSession {
    source_ref: String,
    user_tp: String,
    tool_tp: String,
    started_at: DateTime<Utc>,
    reported_seconds: Option<BigDecimal>,
}

/// What an earlier extract already carried, as ToolPass ids: the members, and
/// the (member, tool) pairs. Read from `--baseline`; empty when none is given.
#[derive(Default)]
struct Baseline {
    /// Members the earlier extract carried. Their role has been offered once
    /// and is CS:S's since: see `role_offer`.
    users: HashSet<String>,
    waivers: HashSet<(String, String)>,
    assignments: HashSet<(String, String)>,
}

struct Staged {
    users: Vec<SUser>,
    tools: Vec<STool>,
    cards: Vec<SCard>,
    tiers: Vec<STier>,
    assignments: Vec<SAssign>,
    waivers: Vec<SWaiver>,
    ledger: Vec<SLedger>,
    sessions: Vec<SSession>,
}

/// Map a staged role string to an RBAC tier name. Accepts both the new taxonomy
/// (passed through) and the legacy ToolPass/enum names (member->active,
/// newbie->guest), so the loader is correct whether it reads a pre- or
/// post-reclassification `staged.sqlite`. Deny-biased: an unrecognised value
/// becomes `guest`, never a privileged tier.
///
/// These are the staged file's vocabulary, not names the server decides by
/// (#301): what each tier may do, and whether it exists at all, is read from
/// the roles table when the load runs.
fn role_of(s: &str) -> String {
    match s {
        "admin" => "admin",
        "staff" => "staff",
        "active" | "member" => "active",
        "historical" => "historical",
        "guest" | "newbie" => "guest",
        _ => "guest",
    }
    .to_string()
}
fn card_status_of(s: &str) -> CardStatus {
    match s {
        "active" => CardStatus::Active,
        "released" => CardStatus::Released,
        _ => CardStatus::Disabled,
    }
}
fn category_of(s: &str) -> ToolCategory {
    match s {
        "saw" => ToolCategory::Saw,
        "powertool" => ToolCategory::PowerTool,
        "hand_tools" => ToolCategory::HandTools,
        "measuring" => ToolCategory::Measuring,
        "safety" => ToolCategory::Safety,
        "electronics" => ToolCategory::Electronics,
        "woodworking" => ToolCategory::Woodworking,
        "metalworking" => ToolCategory::Metalworking,
        "3d_printing" => ToolCategory::ThreeDPrinting,
        "laser_cutting" => ToolCategory::LaserCutting,
        _ => ToolCategory::Other,
    }
}
fn status_of(s: &str) -> ToolStatus {
    match s {
        "in_use" => ToolStatus::InUse,
        "maintenance" => ToolStatus::Maintenance,
        "broken" => ToolStatus::Broken,
        "repair" => ToolStatus::Repair,
        "retired" => ToolStatus::Retired,
        _ => ToolStatus::Idle,
    }
}
fn entry_type_of(s: &str) -> LedgerEntryType {
    match s {
        "cash_payment" => LedgerEntryType::CashPayment,
        "adjustment" => LedgerEntryType::Adjustment,
        _ => LedgerEntryType::ToolUsage,
    }
}
fn ts(s: &str) -> Result<DateTime<Utc>, Box<dyn Error>> {
    Ok(DateTime::parse_from_rfc3339(s)?.with_timezone(&Utc))
}
fn bd(s: &str) -> Result<BigDecimal, Box<dyn Error>> {
    Ok(BigDecimal::from_str(s)?)
}

fn read_staged(path: &str) -> Result<Staged, Box<dyn Error>> {
    let sq =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;

    let mut users = Vec::new();
    let mut st = sq.prepare("SELECT tp_id,full_name,email,username,role FROM stg_users")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        users.push(SUser {
            tp: r.get(0)?,
            full_name: r.get(1)?,
            email: r.get(2)?,
            username: r.get(3)?,
            role: role_of(&r.get::<_, String>(4)?),
        });
    }

    let mut tools = Vec::new();
    let mut st =
        sq.prepare("SELECT tp_id,name,description,external_id,category,status FROM stg_tools")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        tools.push(STool {
            tp: r.get(0)?,
            name: r.get(1)?,
            description: r.get(2)?,
            external_id: r.get(3)?,
            category: category_of(&r.get::<_, String>(4)?),
            status: status_of(&r.get::<_, String>(5)?),
        });
    }

    let mut cards = Vec::new();
    let mut st = sq.prepare("SELECT user_tp_id,code,status FROM stg_cards")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        cards.push(SCard {
            user_tp: r.get(0)?,
            code: r.get(1)?,
            status: card_status_of(&r.get::<_, String>(2)?),
        });
    }

    let mut tiers = Vec::new();
    let mut st = sq.prepare("SELECT tool_tp_id,name,rate_per_min FROM stg_tool_tiers")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let rate: Option<String> = r.get(2)?;
        tiers.push(STier {
            tool_tp: r.get(0)?,
            name: r.get(1)?,
            rate_per_min: match rate {
                Some(s) => Some(bd(&s)?),
                None => None,
            },
        });
    }

    let mut assignments = Vec::new();
    let mut st = sq.prepare("SELECT user_tp_id,tool_tp_id,tier_name FROM stg_tier_assignments")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        assignments.push(SAssign {
            user_tp: r.get(0)?,
            tool_tp: r.get(1)?,
            tier_name: r.get(2)?,
        });
    }

    let mut waivers = Vec::new();
    let mut st = sq.prepare("SELECT user_tp_id,tool_tp_id,reason,waived_at FROM stg_waivers")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let w: Option<String> = r.get(3)?;
        waivers.push(SWaiver {
            user_tp: r.get(0)?,
            tool_tp: r.get(1)?,
            reason: r.get(2)?,
            waived_at: match w {
                Some(s) => Some(ts(&s)?),
                None => None,
            },
        });
    }

    let mut ledger = Vec::new();
    let mut st = sq.prepare(
        "SELECT user_tp_id,amount,currency,entry_type,occurred_at,description,ext_ref FROM stg_ledger",
    )?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        ledger.push(SLedger {
            user_tp: r.get(0)?,
            amount: bd(&r.get::<_, String>(1)?)?,
            currency: r.get(2)?,
            entry_type: entry_type_of(&r.get::<_, String>(3)?),
            occurred_at: ts(&r.get::<_, String>(4)?)?,
            description: r.get(5)?,
            ext_ref: r.get(6)?,
        });
    }

    let mut sessions = Vec::new();
    let mut st = sq.prepare(
        "SELECT source_ref,user_tp_id,tool_tp_id,started_at,reported_seconds FROM stg_sessions",
    )?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let secs: Option<String> = r.get(4)?;
        sessions.push(SSession {
            source_ref: r.get(0)?,
            user_tp: r.get(1)?,
            tool_tp: r.get(2)?,
            started_at: ts(&r.get::<_, String>(3)?)?,
            reported_seconds: match secs {
                Some(s) => Some(bd(&s)?),
                None => None,
            },
        });
    }

    Ok(Staged {
        users,
        tools,
        cards,
        tiers,
        assignments,
        waivers,
        ledger,
        sessions,
    })
}

/// The grant and tier-assignment keys of a previous extract. Only the keys:
/// what the baseline said about a grant is irrelevant, that it said anything
/// is what makes the grant CS:S's to keep or revoke from then on.
fn read_baseline(path: &str) -> Result<Baseline, Box<dyn Error>> {
    let sq =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut b = Baseline::default();
    {
        let mut st = sq.prepare("SELECT tp_id FROM stg_users")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            b.users.insert(r.get(0)?);
        }
    }
    for (table, into) in [
        ("stg_waivers", &mut b.waivers),
        ("stg_tier_assignments", &mut b.assignments),
    ] {
        let mut st = sq.prepare(&format!("SELECT user_tp_id,tool_tp_id FROM {table}"))?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            into.insert((r.get(0)?, r.get(1)?));
        }
    }
    Ok(b)
}

#[derive(Default, Debug)]
struct Counts {
    users: usize,
    /// Tier roles written: one per member created, and one per existing
    /// account raised because ToolPass newly lists it. Zero on a re-run.
    roles: usize,
    /// Members the baseline carried who have no account now: deleted in CS:S,
    /// and left that way, with everything of theirs.
    left_deleted: usize,
    tools: usize,
    cards: usize,
    tiers: usize,
    assignments: usize,
    waivers: usize,
    ledger: usize,
    sessions: usize,
}

/// What to do about one member's tier role.
#[derive(Debug, PartialEq, Eq)]
enum RoleOffer {
    /// Leave the account's roles exactly as they are.
    Leave,
    /// Make the staged tier the account's one tier.
    Set,
}

/// Whether the staged tier is written for a member: CS:S wins.
///
/// A role is offered once. The loader used to add the staged tier to every
/// member on every run, beside whatever they held -- so a member whose
/// membership lapsed in CS:S (active -> historical) was handed `active` back by
/// the next sync, because ToolPass still listed them as a member.
///
/// * An account the loader has just created gets the staged tier: it has none.
///   (That is only ever a member new to ToolPass: one the baseline carried
///   who has no account was deleted in CS:S, and is not created again.)
/// * An account that was already there, for a member the baseline carried, is
///   left alone. Its tier was offered by an earlier load and has been CS:S's to
///   change ever since.
/// * An account that was already there, for a member NEW to ToolPass (someone
///   who registered in CS:S first), is raised to the staged tier if that
///   outranks every tier it holds, and never lowered.
///
/// `staged_rank` and `held_rank` are ranks on the tier ladder (guest 1 ..
/// admin 5); `held_rank` is the highest tier the account holds, 0 for none.
fn role_offer(created: bool, in_baseline: bool, staged_rank: i16, held_rank: i16) -> RoleOffer {
    if created {
        return RoleOffer::Set;
    }
    if in_baseline {
        return RoleOffer::Leave;
    }
    if staged_rank > held_rank {
        RoleOffer::Set
    } else {
        RoleOffer::Leave
    }
}

/// The highest tier an account holds, as its stored level; 0 for none.
fn held_tier_rank(
    conn: &mut PgConnection,
    graph: &RoleGraph,
    uid: Uuid,
) -> Result<i16, diesel::result::Error> {
    let held: Vec<Uuid> = user_roles::table
        .filter(user_roles::user_id.eq(uid))
        .select(user_roles::role_id)
        .load(conn)?;
    Ok(held
        .iter()
        .filter_map(|id| graph.name_of(*id))
        .filter(|name| graph.is_tier(name))
        .filter_map(|name| graph.level_of_name(&name))
        .max()
        .unwrap_or(0))
}

/// Make `role_name` the account's one tier: its other tier roles go, its
/// non-tier roles stay. The same shape as the server's `set_user_primary_role`.
fn set_tier_role(
    conn: &mut PgConnection,
    role_id: &HashMap<String, Uuid>,
    uid: Uuid,
    role_name: &str,
) -> Result<(), diesel::result::Error> {
    let tier_ids: Vec<Uuid> = roles::table
        .filter(roles::is_tier.eq(true))
        .select(roles::id)
        .load(conn)?;
    diesel::delete(
        user_roles::table
            .filter(user_roles::user_id.eq(uid))
            .filter(user_roles::role_id.eq_any(&tier_ids)),
    )
    .execute(conn)?;
    assign_tier_role(conn, role_id, uid, role_name)
}

/// Assign a user's primary tier by writing straight into `user_roles` (the
/// `users.role` enum is retired). Idempotent; errors loudly if the tier role is
/// absent from the seed rather than silently leaving the user unauthorized.
fn assign_tier_role(
    conn: &mut PgConnection,
    role_id: &HashMap<String, Uuid>,
    uid: Uuid,
    role_name: &str,
) -> Result<(), diesel::result::Error> {
    let rid = *role_id.get(role_name).ok_or_else(|| {
        diesel::result::Error::QueryBuilderError(
            format!("tier role {role_name:?} not found in roles table").into(),
        )
    })?;
    diesel::insert_into(user_roles::table)
        .values((user_roles::user_id.eq(uid), user_roles::role_id.eq(rid)))
        .on_conflict_do_nothing()
        .execute(conn)?;
    Ok(())
}

/// All Postgres writes, in FK order. Diesel errors only (SQLite is already read).
fn load(
    conn: &mut PgConnection,
    s: &Staged,
    baseline: &Baseline,
    cipher: &CardCipher,
) -> Result<Counts, diesel::result::Error> {
    let mut c = Counts::default();

    // Migration system user: owns migrated tools and is the actor on waivers /
    // tier assignments. A random password it can never be used with.
    let mig_hash = PasswordHashUtil::hash(&Uuid::new_v4().to_string())
        .map_err(|e| diesel::result::Error::QueryBuilderError(Box::new(e)))?;
    diesel::insert_into(users::table)
        .values(&NewUser::new(
            MIGRATION_USERNAME.to_string(),
            MIGRATION_EMAIL.to_string(),
            mig_hash,
            "ToolPass Migration".to_string(),
        ))
        .on_conflict(users::email)
        .do_nothing()
        .execute(conn)?;
    let mig_id: Uuid = users::table
        .filter(users::email.eq(MIGRATION_EMAIL))
        .select(users::id)
        .first(conn)?;

    // RBAC (#65/#77): authorization resolves through `user_roles` and the
    // `users.role` enum is retired, so each loaded user's primary tier is
    // written straight into `user_roles` -- without it a loaded member would be
    // denied every gated route. These inserts bypass `create_user` (which syncs
    // this in-process), so do it here. Resolve the tier role ids once.
    let role_id: HashMap<String, Uuid> = roles::table
        .select((roles::name, roles::id))
        .load::<(String, Uuid)>(conn)?
        .into_iter()
        .collect();
    let graph = RoleGraph::load(conn)?;
    // The migration account gets the tier that carries admin access,
    // whatever it is called.
    let admin_tier = graph
        .lowest_tier_with("admin.access")
        .ok_or(diesel::result::Error::NotFound)?;
    assign_tier_role(conn, &role_id, mig_id, &admin_tier)?;

    // Users — insert-if-absent by email, then resolve id (rebuilds the map on a
    // re-run too). Random password; members set a real one via the reset flow.
    //
    // #118: "absent" means no account holds the address under ANY of its
    // addresses, not only as its primary -- a member merged under a new primary
    // keeps their ToolPass address as a secondary, and re-running the loader
    // must find them there rather than re-create them (which the global
    // uniqueness on user_emails would refuse anyway, loudly, mid-load).
    let mut user_id: HashMap<String, Uuid> = HashMap::new();
    for u in &s.users {
        let held: Option<Uuid> = user_emails::table
            .filter(
                sql::<Bool>("lower(user_emails.email) = ").bind::<Text, _>(u.email.to_lowercase()),
            )
            .select(user_emails::user_id)
            .first(conn)
            .optional()?;
        let known = baseline.users.contains(&u.tp);
        let created = held.is_none();
        let id: Uuid = match held {
            Some(id) => id,
            // Deleted in CS:S stays deleted. The baseline carried this member,
            // so an earlier load created their account; there is none now, so
            // someone removed it. They are not put in `user_id`, and every
            // later phase skips rows whose member is not there -- so none of
            // their cards, grants, ledger or sessions come back either.
            None if known => {
                c.left_deleted += 1;
                continue;
            }
            None => {
                let hash = PasswordHashUtil::hash(&Uuid::new_v4().to_string())
                    .map_err(|e| diesel::result::Error::QueryBuilderError(Box::new(e)))?;
                let id = diesel::insert_into(users::table)
                    .values(&NewUser::new(
                        u.username.clone(),
                        u.email.clone(),
                        hash,
                        u.full_name.clone(),
                    ))
                    .returning(users::id)
                    .get_result(conn)?;
                c.users += 1;
                id
            }
        };
        // The tier: offered once, then CS:S's (see `role_offer`).
        let staged_rank = if graph.is_tier(&u.role) {
            graph.level_of_name(&u.role).unwrap_or(0)
        } else {
            0
        };
        let held_rank = if created {
            0
        } else {
            held_tier_rank(conn, &graph, id)?
        };
        if role_offer(created, known, staged_rank, held_rank) == RoleOffer::Set {
            set_tier_role(conn, &role_id, id, &u.role)?;
            c.roles += 1;
        }
        user_id.insert(u.tp.clone(), id);
    }

    // Tool default rate = the "Default Rate" tier's rate, if the tool has one.
    let mut tool_default_rate: HashMap<String, Option<BigDecimal>> = HashMap::new();
    for t in &s.tiers {
        if t.name == "Default Rate" {
            tool_default_rate.insert(t.tool_tp.clone(), t.rate_per_min.clone());
        }
    }

    // Tools — find-or-insert by external_id (else name); migration user owns them.
    let mut tool_id: HashMap<String, Uuid> = HashMap::new();
    for t in &s.tools {
        let existing: Option<Uuid> = match &t.external_id {
            Some(x) => tools::table
                .filter(tools::external_id.eq(x))
                .select(tools::id)
                .first(conn)
                .optional()?,
            None => tools::table
                .filter(tools::name.eq(&t.name))
                .select(tools::id)
                .first(conn)
                .optional()?,
        };
        let id = match existing {
            Some(id) => id,
            None => {
                let new_tool = NewTool {
                    name: t.name.clone(),
                    description: t.description.clone(),
                    category: t.category.clone(),
                    status: Some(t.status.clone()),
                    barcode: None,
                    serial_number: None,
                    location: None,
                    purchase_date: None,
                    purchase_price: None,
                    maintenance_notes: None,
                    requires_training: Some(true),
                    created_by: mig_id,
                    external_id: t.external_id.clone(),
                    place_id: None,
                    schedule_id: None,
                    usage_flat_fee: None,
                    usage_rate_per_min: tool_default_rate.get(&t.tp).cloned().flatten(),
                    usage_max_session_minutes: None,
                };
                let id: Uuid = diesel::insert_into(tools::table)
                    .values(&new_tool)
                    .returning(tools::id)
                    .get_result(conn)?;
                // #101: every tool IS a resource. Same-transaction parent row; the
                // shared-PK FK is deferred so insert order does not matter here.
                diesel::insert_into(resources::table)
                    .values((
                        resources::id.eq(id),
                        resources::kind.eq("tool"),
                        // #271: a tool is open unless an administrator restricts
                        // it; the column's SQL default is the fail-closed one.
                        resources::default_effect.eq(ResourceKind::Tool.default_effect()),
                    ))
                    .execute(conn)?;
                c.tools += 1;
                id
            }
        };
        tool_id.insert(t.tp.clone(), id);
    }

    // Rate tiers — find-or-insert by (tool_id, name).
    let mut tier_id: HashMap<(String, String), Uuid> = HashMap::new();
    for t in &s.tiers {
        let Some(&tid) = tool_id.get(&t.tool_tp) else {
            continue;
        };
        let existing: Option<Uuid> = tool_rate_tiers::table
            .filter(tool_rate_tiers::tool_id.eq(tid))
            .filter(tool_rate_tiers::name.eq(&t.name))
            .select(tool_rate_tiers::id)
            .first(conn)
            .optional()?;
        let id = match existing {
            Some(id) => id,
            None => {
                let id: Uuid = diesel::insert_into(tool_rate_tiers::table)
                    .values(&NewToolRateTier {
                        tool_id: tid,
                        name: t.name.clone(),
                        flat_fee: None,
                        rate_per_min: t.rate_per_min.clone(),
                        max_session_minutes: None,
                    })
                    .returning(tool_rate_tiers::id)
                    .get_result(conn)?;
                c.tiers += 1;
                id
            }
        };
        tier_id.insert((t.tool_tp.clone(), t.name.clone()), id);
    }

    // Waivers — the legacy access grants; insert-if-absent on (user, tool),
    // and not at all if the baseline extract already carried the grant. Counted
    // by rows actually written, so a dry run reports the delta.
    for w in &s.waivers {
        if baseline
            .waivers
            .contains(&(w.user_tp.clone(), w.tool_tp.clone()))
        {
            continue;
        }
        let (Some(&uid), Some(&tid)) = (user_id.get(&w.user_tp), tool_id.get(&w.tool_tp)) else {
            continue;
        };
        c.waivers += diesel::insert_into(training_waivers::table)
            .values(&NewTrainingWaiver {
                user_id: uid,
                tool_id: tid,
                reason: w.reason.clone(),
                waived_by: Some(mig_id),
                waived_at: w.waived_at,
                expires_at: None,
            })
            .on_conflict((training_waivers::user_id, training_waivers::tool_id))
            .do_nothing()
            .execute(conn)?;
    }

    // Tier assignments — insert-if-absent on (user, tool), under the same
    // baseline rule as waivers.
    for a in &s.assignments {
        if baseline
            .assignments
            .contains(&(a.user_tp.clone(), a.tool_tp.clone()))
        {
            continue;
        }
        let (Some(&uid), Some(&tid)) = (user_id.get(&a.user_tp), tool_id.get(&a.tool_tp)) else {
            continue;
        };
        let Some(&trid) = tier_id.get(&(a.tool_tp.clone(), a.tier_name.clone())) else {
            continue;
        };
        c.assignments += diesel::insert_into(tool_tier_assignments::table)
            .values(&NewToolTierAssignment {
                user_id: uid,
                tool_id: tid,
                tier_id: trid,
                assigned_by: Some(mig_id),
            })
            .on_conflict((
                tool_tier_assignments::user_id,
                tool_tier_assignments::tool_id,
            ))
            .do_nothing()
            .execute(conn)?;
    }

    // Cards — insert-if-absent by (user, blind index). A code may recur across
    // members as a released reissue, so key on the pair, not the code alone.
    // The plaintext column is gone (#108): the loader seals each card at insert
    // with the operator-supplied keys, so there is nothing left to backfill,
    // and the blind index is both what we dedupe on and what a swipe resolves
    // by. A seal failure is mapped onto a Diesel error so the whole load still
    // rolls back as one transaction.
    let seal_err = |e: css_lib::card_crypto::CardCryptoError| {
        diesel::result::Error::QueryBuilderError(Box::new(e))
    };
    for card in &s.cards {
        let Some(&uid) = user_id.get(&card.user_tp) else {
            continue;
        };
        let sealed = cipher.seal(&card.code).map_err(seal_err)?;
        let wire_digest = cipher.wire_digest(&card.code).map_err(seal_err)?;
        let exists: Option<Uuid> = user_cards::table
            .filter(user_cards::user_id.eq(uid))
            .filter(user_cards::code_bidx.eq(sealed.blind_index.clone()))
            .select(user_cards::id)
            .first(conn)
            .optional()?;
        if exists.is_none() {
            diesel::insert_into(user_cards::table)
                .values(&NewUserCard {
                    user_id: uid,
                    code_encrypted: Some(sealed.ciphertext.clone()),
                    code_nonce: Some(sealed.nonce.clone()),
                    code_bidx: Some(sealed.blind_index.clone()),
                    code_wire_digest: Some(wire_digest),
                    status: Some(card.status.clone()),
                })
                .execute(conn)?;
            c.cards += 1;
        }
    }

    // Ledger — idempotent per *entry* on `external_reference`
    // (`toolpass:txn:{member}:{txn}`), which carries a partial unique index
    // (`WHERE external_reference IS NOT NULL`, #38's migration). A partial index
    // can only be named as a conflict target alongside its own predicate, which
    // is what `filter_target` emits; without it Postgres finds no index matching
    // the target and the statement errors instead of skipping the row.
    //
    // This was idempotent per *member*: skip a member any of whose migrated
    // entries were already present. That is right for re-running one extract and
    // wrong for the cutover, which is the run that matters -- the final extract
    // carries every entry a member has accrued since the first load, and all of
    // them were discarded for the member not being new.
    let batch: Vec<NewMembershipLedgerEntry> = s
        .ledger
        .iter()
        .filter_map(|e| {
            let uid = user_id.get(&e.user_tp)?;
            Some(NewMembershipLedgerEntry {
                user_id: *uid,
                entry_type: e.entry_type.clone(),
                amount: e.amount.clone(),
                currency: e.currency.clone(),
                occurred_at: e.occurred_at,
                description: e.description.clone(),
                external_reference: Some(e.ext_ref.clone()),
                created_by: None,
            })
        })
        .collect();
    for chunk in batch.chunks(LEDGER_CHUNK) {
        // `execute` returns rows actually inserted, so the reported count is
        // what arrived rather than what was offered.
        c.ledger += diesel::insert_into(membership_ledger::table)
            .values(chunk)
            .on_conflict(membership_ledger::external_reference)
            .filter_target(membership_ledger::external_reference.is_not_null())
            .do_nothing()
            .execute(conn)?;
    }

    // Sessions -- historical usage records, idempotent per row on
    // `source_reference` (the ToolPass session id), same partial-index reasoning
    // as the ledger above. status is `settled` and hold_amount 0 -- the
    // prepaid-hold concept does not apply to an import.
    //
    // This was idempotent at the phase level: skip every session if *any*
    // migrated session existed. The first load therefore imported the whole
    // history and every run after it imported nothing, so the cutover load --
    // whose entire purpose is the sessions accrued since the first -- would have
    // committed zero of them and reported success.
    let batch: Vec<NewMigratedSession> = s
        .sessions
        .iter()
        .filter_map(|se| {
            let uid = user_id.get(&se.user_tp)?;
            let tid = tool_id.get(&se.tool_tp)?;
            Some(NewMigratedSession {
                tool_id: *tid,
                user_id: *uid,
                started_at: se.started_at,
                hold_amount: BigDecimal::from(0),
                reported_seconds: se.reported_seconds.clone(),
                status: "settled".to_string(),
                source_reference: Some(se.source_ref.clone()),
            })
        })
        .collect();
    for chunk in batch.chunks(LEDGER_CHUNK) {
        c.sessions += diesel::insert_into(tool_usage_sessions::table)
            .values(chunk)
            .on_conflict(tool_usage_sessions::source_reference)
            .filter_target(tool_usage_sessions::source_reference.is_not_null())
            .do_nothing()
            .execute(conn)?;
    }

    Ok(c)
}

fn arg(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_mapping_covers_the_toolpass_types_and_defaults_safe() {
        // Legacy ToolPass/enum names map onto the RBAC taxonomy...
        assert_eq!(role_of("member"), "active");
        assert_eq!(role_of("newbie"), "guest");
        assert_eq!(role_of("admin"), "admin");
        assert_eq!(role_of("staff"), "staff");
        // ...and post-reclassification taxonomy names pass straight through.
        assert_eq!(role_of("active"), "active");
        assert_eq!(role_of("historical"), "historical");
        assert_eq!(role_of("guest"), "guest");
        // An unrecognised role must NOT silently become a privileged one.
        assert_eq!(role_of("something-else"), "guest");
    }

    // The tier ladder: guest 1, historical 2, active 3, staff 4, admin 5.
    #[test]
    fn a_created_account_always_gets_its_staged_tier() {
        // It holds nothing, so there is nothing of CS:S's to respect.
        assert_eq!(role_offer(true, false, 3, 0), RoleOffer::Set);
        assert_eq!(role_offer(true, false, 1, 0), RoleOffer::Set);
    }

    #[test]
    fn a_member_the_baseline_carried_keeps_whatever_css_says() {
        // Lapsed in CS:S (historical, 2) while ToolPass still says member
        // (active, 3): the defect this rule exists for.
        assert_eq!(role_offer(false, true, 3, 2), RoleOffer::Leave);
        // Stripped of every tier in CS:S: still not handed one back.
        assert_eq!(role_offer(false, true, 3, 0), RoleOffer::Leave);
        // Promoted in CS:S: obviously left alone.
        assert_eq!(role_offer(false, true, 3, 4), RoleOffer::Leave);
    }

    #[test]
    fn an_account_new_to_toolpass_is_raised_and_never_lowered() {
        // Registered in CS:S as a guest, now a ToolPass member.
        assert_eq!(role_offer(false, false, 3, 1), RoleOffer::Set);
        assert_eq!(role_offer(false, false, 3, 0), RoleOffer::Set);
        // Already at the staged tier, or above it.
        assert_eq!(role_offer(false, false, 3, 3), RoleOffer::Leave);
        assert_eq!(role_offer(false, false, 2, 3), RoleOffer::Leave);
        assert_eq!(role_offer(false, false, 3, 5), RoleOffer::Leave);
    }

    #[test]
    fn card_status_defaults_to_disabled_not_active() {
        assert_eq!(card_status_of("active"), CardStatus::Active);
        assert_eq!(card_status_of("released"), CardStatus::Released);
        // Deny-biased: anything unexpected is disabled, never active.
        assert_eq!(card_status_of("weird"), CardStatus::Disabled);
    }

    #[test]
    fn tool_category_and_status_map_the_known_values() {
        assert_eq!(category_of("laser_cutting"), ToolCategory::LaserCutting);
        assert_eq!(category_of("saw"), ToolCategory::Saw);
        assert_eq!(category_of("powertool"), ToolCategory::PowerTool);
        assert_eq!(category_of("mystery"), ToolCategory::Other);
        assert_eq!(status_of("maintenance"), ToolStatus::Maintenance);
        assert_eq!(status_of("anything"), ToolStatus::Idle);
    }

    #[test]
    fn ledger_type_never_maps_to_stripe() {
        assert_eq!(entry_type_of("cash_payment").as_str(), "cash_payment");
        assert_eq!(entry_type_of("adjustment").as_str(), "adjustment");
        assert_eq!(entry_type_of("tool_usage").as_str(), "tool_usage");
        // The default is a non-Stripe type; the loader must never mint a
        // stripe_payment/refund from migrated data.
        let s = entry_type_of("whatever").as_str();
        assert!(!s.starts_with("stripe"), "got {s}");
    }

    #[test]
    fn money_and_timestamp_parse() {
        assert_eq!(
            bd("-49.17").unwrap(),
            BigDecimal::from_str("-49.17").unwrap()
        );
        assert_eq!(bd("0").unwrap(), BigDecimal::from_str("0").unwrap());
        let t = ts("2021-12-12T22:00:00Z").unwrap();
        assert_eq!(t.to_rfc3339(), "2021-12-12T22:00:00+00:00");
        assert!(ts("not-a-date").is_err());
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let sqlite = arg("--sqlite").ok_or("--sqlite <path> is required")?;
    let db_url = arg("--database-url")
        .or_else(|| std::env::var("CSS_LOAD_DATABASE_URL").ok())
        .ok_or("--database-url <url> (or CSS_LOAD_DATABASE_URL) is required")?;
    // Cards are stored sealed only (#108), so the loader needs the deployment's
    // card keys. Passed on the CLI/env exactly like the database URL -- never
    // read from the app config, keeping this a self-contained operator tool.
    let enc = arg("--encryption-key")
        .or_else(|| std::env::var("CSS_LOAD_ENCRYPTION_KEY").ok())
        .ok_or("--encryption-key <hex> (or CSS_LOAD_ENCRYPTION_KEY) is required")?;
    let idx = arg("--index-key")
        .or_else(|| std::env::var("CSS_LOAD_INDEX_KEY").ok())
        .ok_or("--index-key <hex> (or CSS_LOAD_INDEX_KEY) is required")?;
    let pep = arg("--device-pepper")
        .or_else(|| std::env::var("CSS_LOAD_DEVICE_PEPPER").ok())
        .ok_or("--device-pepper <hex> (or CSS_LOAD_DEVICE_PEPPER) is required")?;
    let cipher = CardCipher::from_hex(&enc, &idx, &pep)
        .map_err(|e| format!("card keys are invalid: {e}"))?;
    let dry_run = std::env::args().any(|a| a == "--dry-run");
    let baseline = match arg("--baseline") {
        Some(path) => {
            let b = read_baseline(&path).map_err(|e| format!("--baseline {path}: {e}"))?;
            eprintln!(
                "baseline: {} member(s), {} grant(s) and {} tier assignment(s) already offered by {path}",
                b.users.len(),
                b.waivers.len(),
                b.assignments.len(),
            );
            b
        }
        None => Baseline::default(),
    };

    eprintln!("reading staged SQLite: {sqlite}");
    let staged = read_staged(&sqlite)?;
    eprintln!(
        "staged: {} users, {} tools, {} cards, {} tiers, {} assignments, {} waivers, {} ledger, {} sessions",
        staged.users.len(),
        staged.tools.len(),
        staged.cards.len(),
        staged.tiers.len(),
        staged.assignments.len(),
        staged.waivers.len(),
        staged.ledger.len(),
        staged.sessions.len(),
    );
    let admins = staged.users.iter().filter(|u| u.role == "admin").count();
    eprintln!("note: {admins} member(s) map to role=admin (ToolPass Group Admins)");

    let mut conn = PgConnection::establish(&db_url)?;
    conn.run_pending_migrations(MIGRATIONS)
        .map_err(|e| format!("migrations failed: {e}"))?;

    // One transaction; --dry-run rolls back via a sentinel error after counting.
    let outcome = conn.transaction::<Counts, diesel::result::Error, _>(|conn| {
        let counts = load(conn, &staged, &baseline, &cipher)?;
        println!(
            "{}counts: {:?}",
            if dry_run { "[dry-run] " } else { "" },
            counts
        );
        if dry_run {
            return Err(diesel::result::Error::RollbackTransaction);
        }
        Ok(counts)
    });

    match outcome {
        Ok(_) => {
            println!("committed.");
            Ok(())
        }
        Err(diesel::result::Error::RollbackTransaction) => {
            println!("dry-run: rolled back, nothing written.");
            Ok(())
        }
        Err(e) => Err(Box::new(e)),
    }
}
