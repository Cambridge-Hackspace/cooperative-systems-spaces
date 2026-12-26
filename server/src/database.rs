use anyhow::Result;
use diesel::pg::PgConnection;
use diesel::prelude::*;
use diesel::r2d2::{ConnectionManager, Pool, PoolError, PooledConnection};
use diesel::{Connection, ExpressionMethods, QueryDsl, RunQueryDsl, SelectableHelper};
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use std::fmt;
use tracing::{debug, error, info, warn};

use crate::config::DatabaseConfig;
use crate::models::{
    CardResolution, CardStatus, NewTrainingWaiver, NewUser, NewUserCard, TrainingWaiver,
    UpdateUser, User, UserCard,
};
use crate::schema::{training_waivers, user_cards, user_emails, users};

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations");

/// Type alias for our database connection pool
pub type DbPool = Pool<ConnectionManager<PgConnection>>;

/// Type alias for a pooled database connection
pub type DbConnection = PooledConnection<ConnectionManager<PgConnection>>;

/// Custom error type for database operations
#[derive(Debug)]
pub enum DatabaseError {
    /// Connection pool error
    Pool(PoolError),
    /// Diesel database error
    Diesel(diesel::result::Error),
    /// Migration error
    Migration(Box<dyn std::error::Error + Send + Sync>),
    /// Connection timeout
    ConnectionTimeout,
    /// Generic database error
    Other(String),
}

impl fmt::Display for DatabaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DatabaseError::Pool(err) => write!(f, "Database pool error: {}", err),
            DatabaseError::Diesel(err) => write!(f, "Database query error: {}", err),
            DatabaseError::Migration(err) => write!(f, "Database migration error: {}", err),
            DatabaseError::ConnectionTimeout => write!(f, "Database connection timeout"),
            DatabaseError::Other(msg) => write!(f, "Database error: {}", msg),
        }
    }
}

impl std::error::Error for DatabaseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DatabaseError::Pool(err) => Some(err),
            DatabaseError::Diesel(err) => Some(err),
            DatabaseError::Migration(err) => Some(err.as_ref()),
            DatabaseError::ConnectionTimeout => None,
            DatabaseError::Other(_) => None,
        }
    }
}

impl From<PoolError> for DatabaseError {
    fn from(err: PoolError) -> Self {
        DatabaseError::Pool(err)
    }
}

impl From<diesel::result::Error> for DatabaseError {
    fn from(err: diesel::result::Error) -> Self {
        DatabaseError::Diesel(err)
    }
}

#[derive(Clone)]
pub struct DatabaseManager {
    pool: DbPool,
    /// Optional sink for newly-created audit logs, consumed by the webhook
    /// dispatcher. Set once at startup via [`set_webhook_sender`].
    webhook_tx: std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<crate::models::AuditLog>>,
    /// A second, independent sink for the same audit events, consumed by the
    /// Groups.io mailing-list sync. Kept separate from `webhook_tx` on purpose:
    /// the two dispatchers must not be able to starve or block one another, and
    /// each is registered (or absent) on its own.
    groupsio_tx: std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<crate::models::AuditLog>>,
    /// Cached RBAC role graph (roles + permission matrix + inheritance), the
    /// authorization decisions read from. Loaded once at startup by
    /// [`reload_rbac`] after migrations seed it; held behind an `RwLock` so a
    /// future role/permission edit can rebuild it in place (Phase 3) without a
    /// restart. Defaults to an empty graph, which grants nothing -- so a manager
    /// that was never loaded denies rather than silently permits.
    rbac_graph: std::sync::Arc<std::sync::RwLock<std::sync::Arc<crate::rbac::RoleGraph>>>,
    /// The live configuration, for the site timezone a schedule-gated access
    /// rule is read in (#271: a tool now runs its rules here, as a door does in
    /// `DoorService`). Set once at startup; see [`site_tz`].
    config: std::sync::OnceLock<std::sync::Arc<crate::config::ConfigManager>>,
}

#[cfg(any(test, feature = "test-support"))]
impl DatabaseManager {
    /// A manager whose pool is created **without opening any connection**.
    ///
    /// Every query through it fails fast with a pool error, which handlers map
    /// to a 500. It exists so the request-rejection surface — authentication,
    /// routing, method dispatch, body decoding — can be tested without a live
    /// PostgreSQL, which is most of the server's security-relevant behavior
    /// and none of which reaches the database. `AuthUser::from_request_parts`
    /// checks the header, the `Bearer` prefix and the JWT signature *before*
    /// its single `find_user_by_id`, so every negative case is reachable here.
    ///
    /// This is a rig, not a lowered bar. Production [`DatabaseManager::new`] is
    /// untouched: it keeps its eager connectivity probe and its blocking
    /// `min_idle` pool build. What is being routed around is an *environment*
    /// without a database, not a defect in the code.
    ///
    /// **500 is the universal "you reached the dead pool" signal**, and it is
    /// distinct in both status and body shape from every legitimate rejection.
    /// Tests built on this must therefore:
    ///
    /// * assert with `assert_eq!` on an exact status, never `is_client_error()`;
    /// * treat an unexpected 500 as a failure of the test's own premise rather
    ///   than as a result — a row whose true offline answer is 500 belongs to
    ///   the container tier, not here;
    /// * include a liveness case asserting that one known DB-reaching endpoint
    ///   *does* return 500, so that wiring a real database into this fixture
    ///   fails loudly instead of silently reinterpreting every negative result.
    ///
    /// Port 1 gives an immediate `ECONNREFUSED` rather than a routable
    /// blackhole; `min_idle(0)` stops the background reaper churning; the short
    /// timeout means a DB-reaching handler answers in milliseconds rather than
    /// after the configured thirty seconds.
    pub fn disconnected() -> Self {
        let manager = ConnectionManager::<PgConnection>::new("postgres://127.0.0.1:1/none");
        let pool = Pool::builder()
            .max_size(1)
            .min_idle(Some(0))
            .connection_timeout(std::time::Duration::from_millis(50))
            .build_unchecked(manager);
        Self {
            pool,
            webhook_tx: std::sync::OnceLock::new(),
            groupsio_tx: std::sync::OnceLock::new(),
            config: std::sync::OnceLock::new(),
            rbac_graph: std::sync::Arc::new(std::sync::RwLock::new(std::sync::Arc::new(
                crate::rbac::RoleGraph::default(),
            ))),
        }
    }
}

impl DatabaseManager {
    /// Create a new database manager with connection pool
    pub fn new(config: &DatabaseConfig) -> Result<Self, DatabaseError> {
        let database_url = config.get_url();

        info!("Initializing database connection pool");
        debug!("Database URL: {}", mask_password(&database_url));

        // Test database connectivity first
        info!("Testing database connectivity...");
        let _test_conn = PgConnection::establish(&database_url).map_err(|e| {
            error!("Failed to establish test database connection: {}", e);
            DatabaseError::Other(format!("Connection failed: {}", e))
        })?;
        info!("Database connectivity test successful");

        // Create connection manager
        let manager = ConnectionManager::<PgConnection>::new(&database_url);

        // Build the connection pool
        let pool = Pool::builder()
            .max_size(config.max_connections)
            .min_idle(Some(config.min_connections))
            .connection_timeout(std::time::Duration::from_secs(
                config.connect_timeout_seconds,
            ))
            .idle_timeout(Some(std::time::Duration::from_secs(
                config.idle_timeout_seconds,
            )))
            .build(manager)
            .map_err(|e| {
                error!("Failed to create database connection pool: {}", e);
                DatabaseError::Pool(e)
            })?;

        info!(
            "Database connection pool created successfully (min: {}, max: {})",
            config.min_connections, config.max_connections
        );

        Ok(Self {
            pool,
            webhook_tx: std::sync::OnceLock::new(),
            groupsio_tx: std::sync::OnceLock::new(),
            config: std::sync::OnceLock::new(),
            rbac_graph: std::sync::Arc::new(std::sync::RwLock::new(std::sync::Arc::new(
                crate::rbac::RoleGraph::default(),
            ))),
        })
    }

    /// Rebuild the cached RBAC role graph from the database. Called once at
    /// startup after migrations have seeded the roles, and again (Phase 3) after
    /// any role/permission/inheritance edit. Fails loudly if the RBAC tables are
    /// missing or unreadable -- an unseeded graph would deny every gated route.
    pub fn reload_rbac(&self) -> Result<(), DatabaseError> {
        let mut conn = self.get_connection()?;
        let graph = crate::rbac::RoleGraph::load(&mut conn).map_err(DatabaseError::Diesel)?;
        *self
            .rbac_graph
            .write()
            .expect("rbac_graph lock is never held across a panic") = std::sync::Arc::new(graph);
        Ok(())
    }

    /// A snapshot of the cached RBAC role graph.
    pub fn rbac(&self) -> std::sync::Arc<crate::rbac::RoleGraph> {
        self.rbac_graph
            .read()
            .expect("rbac_graph lock is never held across a panic")
            .clone()
    }

    /// Does the role named `role_name` (through inheritance) hold `key`? The
    /// enforcement entry point for the extractors and in-handler gates. Reads
    /// the cached graph, so it is infallible and allocation-cheap.
    pub fn role_has_permission(&self, role_name: &str, key: &str) -> bool {
        self.rbac().has_permission_for_role_name(role_name, key)
    }

    /// Does the user hold `key` through any of their assigned roles (expanded by
    /// inheritance)? The multi-role enforcement entry point: resolves the user's
    /// `user_roles` set against the cached graph. Fallible because it reads the
    /// assignment table per call -- the extractors re-load it every request so a
    /// role change takes effect without re-issuing the token.
    pub fn user_has_permission(
        &self,
        user_id: uuid::Uuid,
        key: &str,
    ) -> Result<bool, DatabaseError> {
        let mut conn = self.get_connection()?;
        let role_ids =
            crate::rbac::roles_for_user(&mut conn, user_id).map_err(DatabaseError::Diesel)?;
        Ok(self.rbac().has_permission(&role_ids, key))
    }

    /// A user's assigned role names and their effective permissions, both sorted.
    /// Backs `GET /api/auth/me`, so the frontend can gate on permissions and show
    /// the roles a user holds. Resolves through `user_roles` -- the same source
    /// enforcement reads -- so what `me` reports and what the gates enforce agree.
    pub fn user_roles_and_permissions(
        &self,
        user_id: uuid::Uuid,
    ) -> Result<(Vec<String>, Vec<String>), DatabaseError> {
        use crate::schema::roles;
        let mut conn = self.get_connection()?;
        // Two single-table reads rather than a join: the RBAC tables are
        // deliberately not registered for cross-table queries in schema.rs, and
        // the role set per user is tiny.
        let ids = crate::rbac::roles_for_user(&mut conn, user_id).map_err(DatabaseError::Diesel)?;
        let mut names: Vec<String> = roles::table
            .filter(roles::id.eq_any(&ids))
            .select(roles::name)
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        names.sort();
        let mut permissions: Vec<String> = self
            .rbac()
            .effective_permissions(&ids)
            .into_iter()
            .collect();
        permissions.sort();
        Ok((names, permissions))
    }

    // ===== RBAC administration (#65 Phase 3c) =====================================
    //
    // Writes to the roles / role_permissions / role_inheritance tables change the
    // cached graph, so each calls `reload_rbac` after committing. Writes to
    // `user_roles` (assignment) do not touch the graph -- only which roles a user
    // holds -- so they skip the reload. Policy (protecting system roles, cycle
    // rejection, last-admin protection) lives in the handlers so it can answer a
    // 4xx; these methods just perform the write.

    /// One role by id, or `None`.
    pub fn get_role(
        &self,
        role_id: uuid::Uuid,
    ) -> Result<Option<crate::rbac::Role>, DatabaseError> {
        use crate::schema::roles;
        let mut conn = self.get_connection()?;
        roles::table
            .find(role_id)
            .select(crate::rbac::Role::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// The role ids assigned to a user (for last-admin simulation in the UI).
    pub fn user_role_ids(&self, user_id: uuid::Uuid) -> Result<Vec<uuid::Uuid>, DatabaseError> {
        let mut conn = self.get_connection()?;
        crate::rbac::roles_for_user(&mut conn, user_id).map_err(DatabaseError::Diesel)
    }

    /// The permission catalog keys (for validating grants).
    pub fn permission_keys(&self) -> Result<Vec<String>, DatabaseError> {
        use crate::schema::permissions;
        let mut conn = self.get_connection()?;
        permissions::table
            .select(permissions::key)
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Create a custom (non-system) role.
    pub fn create_role(
        &self,
        name: &str,
        description: &str,
        level: i16,
        display_name: Option<&str>,
        is_tier: bool,
    ) -> Result<crate::rbac::Role, DatabaseError> {
        use crate::schema::roles;
        let mut conn = self.get_connection()?;
        let role = diesel::insert_into(roles::table)
            .values((
                roles::name.eq(name),
                roles::description.eq(description),
                roles::level.eq(level),
                roles::display_name.eq(display_name),
                roles::is_tier.eq(is_tier),
            ))
            .returning(crate::rbac::Role::as_returning())
            .get_result::<crate::rbac::Role>(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        self.reload_rbac()?;
        Ok(role)
    }

    /// Update a role's description, level and/or display name (name,
    /// `is_system` and `is_tier` are fixed). `display_name: Some(None)` clears
    /// it.
    pub fn update_role(
        &self,
        role_id: uuid::Uuid,
        description: Option<String>,
        level: Option<i16>,
        display_name: Option<Option<String>>,
    ) -> Result<crate::rbac::Role, DatabaseError> {
        use crate::schema::roles;
        let mut conn = self.get_connection()?;
        let role = conn
            .transaction::<crate::rbac::Role, diesel::result::Error, _>(|conn| {
                if let Some(d) = &description {
                    diesel::update(roles::table.find(role_id))
                        .set(roles::description.eq(d))
                        .execute(conn)?;
                }
                if let Some(l) = level {
                    diesel::update(roles::table.find(role_id))
                        .set(roles::level.eq(l))
                        .execute(conn)?;
                }
                if let Some(dn) = &display_name {
                    diesel::update(roles::table.find(role_id))
                        .set(roles::display_name.eq(dn))
                        .execute(conn)?;
                }
                diesel::update(roles::table.find(role_id))
                    .set(roles::updated_at.eq(chrono::Utc::now()))
                    .execute(conn)?;
                roles::table
                    .find(role_id)
                    .select(crate::rbac::Role::as_select())
                    .first(conn)
            })
            .map_err(DatabaseError::Diesel)?;
        self.reload_rbac()?;
        Ok(role)
    }

    /// Delete a role. FK cascades remove its grants, inheritance edges, and user
    /// assignments. The handler refuses this for system roles.
    pub fn delete_role(&self, role_id: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::roles;
        let mut conn = self.get_connection()?;
        let n = diesel::delete(roles::table.find(role_id))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        self.reload_rbac()?;
        Ok(n)
    }

    /// Replace a role's direct permission grants with `keys`.
    pub fn set_role_permissions(
        &self,
        role_id: uuid::Uuid,
        keys: &[String],
    ) -> Result<(), DatabaseError> {
        use crate::schema::role_permissions;
        let mut conn = self.get_connection()?;
        conn.transaction::<(), diesel::result::Error, _>(|conn| {
            diesel::delete(role_permissions::table.filter(role_permissions::role_id.eq(role_id)))
                .execute(conn)?;
            for key in keys {
                diesel::insert_into(role_permissions::table)
                    .values((
                        role_permissions::role_id.eq(role_id),
                        role_permissions::permission_key.eq(key),
                    ))
                    .on_conflict((role_permissions::role_id, role_permissions::permission_key))
                    .do_nothing()
                    .execute(conn)?;
            }
            Ok(())
        })
        .map_err(DatabaseError::Diesel)?;
        self.reload_rbac()?;
        Ok(())
    }

    /// Replace a role's inheritance edges (the roles it inherits from). The
    /// handler validates acyclicity before calling.
    pub fn set_role_inheritance(
        &self,
        role_id: uuid::Uuid,
        parents: &[uuid::Uuid],
    ) -> Result<(), DatabaseError> {
        use crate::schema::role_inheritance;
        let mut conn = self.get_connection()?;
        conn.transaction::<(), diesel::result::Error, _>(|conn| {
            diesel::delete(role_inheritance::table.filter(role_inheritance::role_id.eq(role_id)))
                .execute(conn)?;
            for parent in parents {
                diesel::insert_into(role_inheritance::table)
                    .values((
                        role_inheritance::role_id.eq(role_id),
                        role_inheritance::inherits_role_id.eq(parent),
                    ))
                    .on_conflict((
                        role_inheritance::role_id,
                        role_inheritance::inherits_role_id,
                    ))
                    .do_nothing()
                    .execute(conn)?;
            }
            Ok(())
        })
        .map_err(DatabaseError::Diesel)?;
        self.reload_rbac()?;
        Ok(())
    }

    /// Assign a role to a user (idempotent). Does not change the graph, so no
    /// reload. This is an *additional* assignment: it does not touch the user's
    /// primary tier (see `set_user_primary_role`).
    pub fn assign_user_role(
        &self,
        user_id: uuid::Uuid,
        role_id: uuid::Uuid,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_roles;
        let mut conn = self.get_connection()?;
        diesel::insert_into(user_roles::table)
            .values((
                user_roles::user_id.eq(user_id),
                user_roles::role_id.eq(role_id),
            ))
            .on_conflict((user_roles::user_id, user_roles::role_id))
            // Held already, perhaps through a plan (#271): it is now also held
            // by hand, so a lapse will not take it.
            .do_update()
            .set(user_roles::by_hand.eq(true))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(())
    }

    /// Take back a role an administrator gave (#271). Only the hand-given
    /// half goes: a role the member's plan also grants stays while the plan
    /// grants it, and one the plan alone grants is not the administrator's to
    /// remove here.
    pub fn unassign_user_role(
        &self,
        user_id: uuid::Uuid,
        role_id: uuid::Uuid,
    ) -> Result<Unassigned, DatabaseError> {
        use crate::schema::user_roles;
        let mut conn = self.get_connection()?;
        conn.transaction::<Unassigned, diesel::result::Error, _>(|conn| {
            let row = user_roles::table
                .filter(user_roles::user_id.eq(user_id))
                .filter(user_roles::role_id.eq(role_id))
                .select((user_roles::by_hand, user_roles::by_plan))
                .for_update()
                .first::<(bool, bool)>(conn)
                .optional()?;
            let target = user_roles::table
                .filter(user_roles::user_id.eq(user_id))
                .filter(user_roles::role_id.eq(role_id));
            Ok(match row {
                None => Unassigned::NotHeld,
                Some((false, _)) => Unassigned::OnlyByPlan,
                Some((true, true)) => {
                    diesel::update(target)
                        .set(user_roles::by_hand.eq(false))
                        .execute(conn)?;
                    Unassigned::StillByPlan
                }
                Some((true, false)) => {
                    diesel::delete(target).execute(conn)?;
                    Unassigned::Removed
                }
            })
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Each role a user holds with where it came from (#271): `(role id,
    /// name, by_hand, by_plan)`, by name.
    pub fn user_role_sources(
        &self,
        user_id: uuid::Uuid,
    ) -> Result<Vec<(uuid::Uuid, String, bool, bool)>, DatabaseError> {
        use crate::schema::{roles, user_roles};
        let mut conn = self.get_connection()?;
        let held: Vec<(uuid::Uuid, bool, bool)> = user_roles::table
            .filter(user_roles::user_id.eq(user_id))
            .select((
                user_roles::role_id,
                user_roles::by_hand,
                user_roles::by_plan,
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let ids: Vec<uuid::Uuid> = held.iter().map(|(id, _, _)| *id).collect();
        let names: std::collections::HashMap<uuid::Uuid, String> = roles::table
            .filter(roles::id.eq_any(&ids))
            .select((roles::id, roles::name))
            .load::<(uuid::Uuid, String)>(&mut conn)
            .map_err(DatabaseError::Diesel)?
            .into_iter()
            .collect();
        let mut out: Vec<(uuid::Uuid, String, bool, bool)> = held
            .into_iter()
            .filter_map(|(id, hand, plan)| names.get(&id).map(|n| (id, n.clone(), hand, plan)))
            .collect();
        out.sort_by(|a, b| a.1.cmp(&b.1));
        Ok(out)
    }

    /// The roles a user's plan has granted them (#271).
    pub fn plan_granted_roles(
        &self,
        user_id: uuid::Uuid,
    ) -> Result<Vec<uuid::Uuid>, DatabaseError> {
        use crate::schema::user_roles;
        let mut conn = self.get_connection()?;
        user_roles::table
            .filter(user_roles::user_id.eq(user_id))
            .filter(user_roles::by_plan.eq(true))
            .select(user_roles::role_id)
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Everyone holding a role their plan granted (#271), so the cycle can
    /// take it back from a member who is no longer enrolled.
    pub fn users_with_plan_roles(&self) -> Result<Vec<uuid::Uuid>, DatabaseError> {
        use crate::schema::user_roles;
        let mut conn = self.get_connection()?;
        user_roles::table
            .filter(user_roles::by_plan.eq(true))
            .select(user_roles::user_id)
            .distinct()
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Record that a plan granted `role_id` (#271). A role the member already
    /// held by hand keeps that too.
    pub fn grant_plan_role(
        &self,
        user_id: uuid::Uuid,
        role_id: uuid::Uuid,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_roles;
        let mut conn = self.get_connection()?;
        diesel::insert_into(user_roles::table)
            .values((
                user_roles::user_id.eq(user_id),
                user_roles::role_id.eq(role_id),
                user_roles::by_hand.eq(false),
                user_roles::by_plan.eq(true),
            ))
            .on_conflict((user_roles::user_id, user_roles::role_id))
            .do_update()
            .set(user_roles::by_plan.eq(true))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(())
    }

    /// Take back what a plan granted (#271): the role goes unless it was also
    /// given by hand, in which case only the plan's mark goes.
    pub fn revoke_plan_role(
        &self,
        user_id: uuid::Uuid,
        role_id: uuid::Uuid,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_roles;
        let mut conn = self.get_connection()?;
        conn.transaction::<(), diesel::result::Error, _>(|conn| {
            let target = user_roles::table
                .filter(user_roles::user_id.eq(user_id))
                .filter(user_roles::role_id.eq(role_id));
            diesel::delete(target.filter(user_roles::by_hand.eq(false))).execute(conn)?;
            diesel::update(target)
                .set(user_roles::by_plan.eq(false))
                .execute(conn)?;
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// The extra roles each plan grants (#271): plan id to `(role id, name)`,
    /// by name. A plan with none is absent.
    pub fn membership_plan_roles(
        &self,
    ) -> Result<std::collections::HashMap<uuid::Uuid, Vec<(uuid::Uuid, String)>>, DatabaseError>
    {
        use crate::schema::{membership_plan_roles, roles};
        let mut conn = self.get_connection()?;
        let rows: Vec<(uuid::Uuid, uuid::Uuid)> = membership_plan_roles::table
            .select((
                membership_plan_roles::plan_id,
                membership_plan_roles::role_id,
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let ids: Vec<uuid::Uuid> = rows.iter().map(|(_, r)| *r).collect();
        let names: std::collections::HashMap<uuid::Uuid, String> = roles::table
            .filter(roles::id.eq_any(&ids))
            .select((roles::id, roles::name))
            .load::<(uuid::Uuid, String)>(&mut conn)
            .map_err(DatabaseError::Diesel)?
            .into_iter()
            .collect();
        let mut out: std::collections::HashMap<uuid::Uuid, Vec<(uuid::Uuid, String)>> =
            std::collections::HashMap::new();
        for (plan, role) in rows {
            if let Some(name) = names.get(&role) {
                out.entry(plan).or_default().push((role, name.clone()));
            }
        }
        for v in out.values_mut() {
            v.sort_by(|a, b| a.1.cmp(&b.1));
        }
        Ok(out)
    }

    /// Replace the extra roles `plan_id` grants (#271). Members gain or lose
    /// them at the next cycle.
    pub fn replace_membership_plan_roles(
        &self,
        plan_id: uuid::Uuid,
        role_ids: &[uuid::Uuid],
    ) -> Result<(), DatabaseError> {
        use crate::schema::membership_plan_roles;
        let mut conn = self.get_connection()?;
        conn.transaction::<(), diesel::result::Error, _>(|conn| {
            diesel::delete(
                membership_plan_roles::table.filter(membership_plan_roles::plan_id.eq(plan_id)),
            )
            .execute(conn)?;
            for role in role_ids {
                diesel::insert_into(membership_plan_roles::table)
                    .values((
                        membership_plan_roles::plan_id.eq(plan_id),
                        membership_plan_roles::role_id.eq(role),
                    ))
                    .on_conflict_do_nothing()
                    .execute(conn)?;
            }
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// A full read of the RBAC configuration for the admin API: every role, the
    /// permission catalog, the role x permission grants, and the inheritance
    /// edges. Returned as raw rows for the handler to assemble; read straight
    /// from the tables (not the cached graph) so descriptions and `is_system`
    /// come through and the view reflects the database exactly.
    #[allow(clippy::type_complexity)]
    pub fn rbac_snapshot(
        &self,
    ) -> Result<
        (
            Vec<crate::rbac::Role>,
            Vec<(String, String)>,         // permissions: (key, description)
            Vec<(uuid::Uuid, String)>,     // role_permissions: (role_id, permission_key)
            Vec<(uuid::Uuid, uuid::Uuid)>, // role_inheritance: (role_id, inherits_role_id)
        ),
        DatabaseError,
    > {
        use crate::schema::{permissions, role_inheritance, role_permissions, roles};
        let mut conn = self.get_connection()?;
        let role_rows: Vec<crate::rbac::Role> = roles::table
            .select(crate::rbac::Role::as_select())
            .order(roles::level.asc())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let perm_rows: Vec<(String, String)> = permissions::table
            .select((permissions::key, permissions::description))
            .order(permissions::key.asc())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let grant_rows: Vec<(uuid::Uuid, String)> = role_permissions::table
            .select((role_permissions::role_id, role_permissions::permission_key))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let edge_rows: Vec<(uuid::Uuid, uuid::Uuid)> = role_inheritance::table
            .select((
                role_inheritance::role_id,
                role_inheritance::inherits_role_id,
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok((role_rows, perm_rows, grant_rows, edge_rows))
    }

    /// Register the channel the webhook dispatcher listens on. Called once at
    /// startup after the dispatcher is created. Subsequent calls are ignored.
    /// Give the manager the live configuration. Called once at startup;
    /// subsequent calls are ignored.
    pub fn set_config_manager(&self, config: std::sync::Arc<crate::config::ConfigManager>) {
        let _ = self.config.set(config);
    }

    /// The site timezone, read from the live configuration each time (the
    /// configuration can be reloaded). UTC only where no configuration was ever
    /// given -- a manager built for a test.
    pub fn site_tz(&self) -> chrono_tz::Tz {
        match self.config.get() {
            Some(c) => crate::schedules::resolve_tz(&c.get_config().site.timezone),
            None => chrono_tz::UTC,
        }
    }

    pub fn set_webhook_sender(
        &self,
        tx: tokio::sync::mpsc::UnboundedSender<crate::models::AuditLog>,
    ) {
        let _ = self.webhook_tx.set(tx);
    }

    /// Register the channel the Groups.io sync listens on. Called once at
    /// startup after the sync service is created. Subsequent calls are ignored.
    pub fn set_groupsio_sender(
        &self,
        tx: tokio::sync::mpsc::UnboundedSender<crate::models::AuditLog>,
    ) {
        let _ = self.groupsio_tx.set(tx);
    }

    /// Get a connection from the pool
    pub fn get_connection(&self) -> Result<DbConnection, DatabaseError> {
        self.pool.get().map_err(|e| {
            warn!("Failed to get connection from pool: {}", e);
            DatabaseError::Pool(e)
        })
    }

    /// Get a reference to the connection pool
    pub fn pool(&self) -> &DbPool {
        &self.pool
    }

    /// Run database migrations
    pub fn run_migrations(&self) -> Result<(), DatabaseError> {
        info!("Running database migrations...");

        let mut conn = self.get_connection()?;

        conn.run_pending_migrations(MIGRATIONS).map_err(|e| {
            error!("Failed to run database migrations: {}", e);
            DatabaseError::Migration(e)
        })?;

        info!("Database migrations completed successfully");
        Ok(())
    }

    /// Check database health
    pub fn health_check(&self) -> Result<(), DatabaseError> {
        debug!("Performing database health check");

        let mut conn = self.get_connection()?;

        // Run a simple query to verify the connection is working
        diesel::sql_query("SELECT 1")
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        debug!("Database health check passed");
        Ok(())
    }

    /// Get connection pool status
    pub fn pool_status(&self) -> PoolStatus {
        let state = self.pool.state();
        PoolStatus {
            connections: state.connections,
            idle_connections: state.idle_connections,
        }
    }
}

/// Connection pool status information
/// A door's strike profile (#182), read off its `strike` binding(s). See
/// `DatabaseManager::door_strike`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrikeProfile {
    /// How long the latch is released on a yes, in ms.
    pub pulse_ms: i32,
    /// Whether the latch may be held released for an open-access window.
    pub hold_open_access: bool,
}

#[derive(Debug, Clone)]
pub struct PoolStatus {
    pub connections: u32,
    pub idle_connections: u32,
}

impl fmt::Display for PoolStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Pool status: {} total connections, {} idle",
            self.connections, self.idle_connections
        )
    }
}

/// Mask password in database URL for logging
fn mask_password(url: &str) -> String {
    if let Ok(parsed) = url::Url::parse(url) {
        let mut masked = parsed.clone();
        if parsed.password().is_some() {
            let _ = masked.set_password(Some("***"));
        }
        masked.to_string()
    } else {
        // If URL parsing fails, just mask anything that looks like a password
        if let Some(at_pos) = url.find('@') {
            if let Some(colon_pos) = url[..at_pos].rfind(':') {
                let mut masked = url.to_string();
                if let Some(schema_pos) = url.find("://") {
                    let start = schema_pos + 3;
                    if colon_pos > start {
                        masked.replace_range(colon_pos + 1..at_pos, "***");
                    }
                }
                masked
            } else {
                url.to_string()
            }
        } else {
            url.to_string()
        }
    }
}

/// Initialize database connection pool and optionally run migrations
pub async fn initialize_database(
    config: &DatabaseConfig,
) -> Result<DatabaseManager, DatabaseError> {
    let db_manager = DatabaseManager::new(config)?;

    // Run migrations if auto_migrate is enabled
    if config.auto_migrate {
        db_manager.run_migrations()?;
    }

    // Perform initial health check
    db_manager.health_check()?;

    // Load the RBAC role graph now that migrations have seeded it. Done here,
    // after health_check, so a broken schema surfaces as a startup failure
    // rather than as every gated route silently denying at runtime.
    db_manager.reload_rbac()?;

    let status = db_manager.pool_status();
    info!("Database initialization complete. {}", status);

    Ok(db_manager)
}

/// Replace a user's role assignments with the single role named `role_name`.
///
/// Phase 3 keeps `users.role` (the primary role) and `user_roles` in lockstep:
/// authorization resolves through `user_roles`, so every `users.role` write
/// funnels through here inside the same transaction. Multi-role assignment
/// (adding roles beyond the primary) writes `user_roles` directly and is layered
/// on separately; until then a user has exactly one assignment, matching their
/// primary role. An unseeded role name clears the assignments rather than
/// failing -- consistent with the resolver, which grants an unknown role nothing.
fn sync_user_roles_to(
    conn: &mut PgConnection,
    user_id: uuid::Uuid,
    role_name: &str,
) -> Result<(), diesel::result::Error> {
    use crate::schema::{roles, user_roles};
    diesel::delete(user_roles::table.filter(user_roles::user_id.eq(user_id))).execute(conn)?;
    let role_id: Option<uuid::Uuid> = roles::table
        .filter(roles::name.eq(role_name))
        .select(roles::id)
        .first::<uuid::Uuid>(conn)
        .optional()?;
    if let Some(role_id) = role_id {
        diesel::insert_into(user_roles::table)
            .values((
                user_roles::user_id.eq(user_id),
                user_roles::role_id.eq(role_id),
            ))
            .on_conflict((user_roles::user_id, user_roles::role_id))
            .do_nothing()
            .execute(conn)?;
    }
    Ok(())
}

/// What taking back a hand-given role did (#271).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unassigned {
    /// It was held by hand only, and is gone.
    Removed,
    /// The hand-given half went; the member's plan still grants it.
    StillByPlan,
    /// Only the member's plan grants it: nothing to take back by hand.
    OnlyByPlan,
    /// The user does not hold it.
    NotHeld,
}

/// User-related database operations
impl DatabaseManager {
    /// Create a new user.
    ///
    /// Runs in a transaction so the `user_roles` assignment lands with the row:
    /// authorization resolves through `user_roles`, so a user inserted without a
    /// matching assignment would be denied every gated route. Keeps the single
    /// `users.role` and `user_roles` in lockstep (one row, the primary role);
    /// multi-role assignment is layered on later.
    pub fn create_user(&self, new_user: &NewUser, role: &str) -> Result<User, DatabaseError> {
        let mut conn = self.get_connection()?;
        conn.transaction::<User, diesel::result::Error, _>(|conn| {
            let user = diesel::insert_into(users::table)
                .values(new_user)
                .returning(User::as_returning())
                .get_result::<User>(conn)?;
            sync_user_roles_to(conn, user.id, role)?;
            Ok(user)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// The user's primary (display) role: the highest-level role they hold, or
    /// `guest` when they hold none. The `users.role` enum is retired; this is the
    /// single-role view derived from `user_roles`.
    pub fn user_primary_role(&self, user_id: uuid::Uuid) -> Result<String, DatabaseError> {
        use crate::schema::roles;
        let mut conn = self.get_connection()?;
        let ids = crate::rbac::roles_for_user(&mut conn, user_id).map_err(DatabaseError::Diesel)?;
        let name: Option<String> = roles::table
            .filter(roles::id.eq_any(&ids))
            .order(roles::level.desc())
            .select(roles::name)
            .first::<String>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;
        // No role at all reads as the lowest tier, what an account starts
        // with (#301); an empty string only on a deployment with no tiers.
        Ok(name.unwrap_or_else(|| self.rbac().lowest_tier().unwrap_or_default()))
    }

    /// A user's effective tier level (max over their assigned roles' inheritance
    /// closures), for "this tier or higher" gates now that `users.role`/`rank()`
    /// are gone. 0 when the user holds no roles.
    pub fn user_effective_level(&self, user_id: uuid::Uuid) -> Result<i16, DatabaseError> {
        let mut conn = self.get_connection()?;
        let ids = crate::rbac::roles_for_user(&mut conn, user_id).map_err(DatabaseError::Diesel)?;
        Ok(self.rbac().effective_level(&ids))
    }

    /// Effective tier levels for many users in one pass (for door allow-list
    /// expansion, which walks the whole active roster). Users absent from the
    /// result hold no roles (treat as level 0).
    pub fn effective_levels_for(
        &self,
        user_ids: &[uuid::Uuid],
    ) -> Result<std::collections::HashMap<uuid::Uuid, i16>, DatabaseError> {
        let graph = self.rbac();
        Ok(self
            .roles_by_user(user_ids)?
            .into_iter()
            .map(|(uid, ids)| (uid, graph.effective_level(&ids)))
            .collect())
    }

    /// The roles each user was given (`user_roles`, before inheritance), in one
    /// pass. Users absent from the result hold no roles. Rule expansion needs
    /// the roles themselves, not only their level, to answer `has_role` (#271).
    pub fn roles_by_user(
        &self,
        user_ids: &[uuid::Uuid],
    ) -> Result<std::collections::HashMap<uuid::Uuid, Vec<uuid::Uuid>>, DatabaseError> {
        use crate::schema::user_roles;
        let mut conn = self.get_connection()?;
        let rows: Vec<(uuid::Uuid, uuid::Uuid)> = user_roles::table
            .filter(user_roles::user_id.eq_any(user_ids))
            .select((user_roles::user_id, user_roles::role_id))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let mut by_user: std::collections::HashMap<uuid::Uuid, Vec<uuid::Uuid>> =
            std::collections::HashMap::new();
        for (uid, rid) in rows {
            by_user.entry(uid).or_default().push(rid);
        }
        Ok(by_user)
    }

    /// What `resource_id` does when no allow rule matches (#271). A resource
    /// with no row is restricted: an unknown resource must not open.
    pub fn resource_default_effect(
        &self,
        resource_id: uuid::Uuid,
    ) -> Result<crate::access_engine::DefaultEffect, DatabaseError> {
        use crate::schema::resources;
        let mut conn = self.get_connection()?;
        let value: Option<String> = resources::table
            .find(resource_id)
            .select(resources::default_effect)
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;
        Ok(value
            .map(|v| crate::access_engine::DefaultEffect::from_column(&v))
            .unwrap_or(crate::access_engine::DefaultEffect::Restricted))
    }

    /// Set a user's single tier role (guest/historical/active/staff/admin),
    /// preserving any additional non-tier roles they were granted. Replaces the
    /// legacy `users.role` write.
    pub fn set_user_primary_role(
        &self,
        user_id: uuid::Uuid,
        role_name: &str,
    ) -> Result<(), DatabaseError> {
        use crate::schema::{roles, user_roles};
        let mut conn = self.get_connection()?;
        conn.transaction::<(), diesel::result::Error, _>(|conn| {
            let tier_ids: Vec<uuid::Uuid> = roles::table
                .filter(roles::is_tier.eq(true))
                .select(roles::id)
                .load(conn)?;
            diesel::delete(
                user_roles::table
                    .filter(user_roles::user_id.eq(user_id))
                    .filter(user_roles::role_id.eq_any(&tier_ids)),
            )
            .execute(conn)?;
            if let Some(role_id) = roles::table
                .filter(roles::name.eq(role_name))
                .select(roles::id)
                .first::<uuid::Uuid>(conn)
                .optional()?
            {
                diesel::insert_into(user_roles::table)
                    .values((
                        user_roles::user_id.eq(user_id),
                        user_roles::role_id.eq(role_id),
                    ))
                    .on_conflict((user_roles::user_id, user_roles::role_id))
                    .do_nothing()
                    .execute(conn)?;
            }
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Update a tool
    pub fn update_tool(
        &self,
        tool_id: uuid::Uuid,
        payload: &crate::api::tools::UpdateToolRequest,
    ) -> Result<crate::models::Tool, DatabaseError> {
        use crate::schema::tools::dsl::*;

        let mut conn = self.get_connection()?;

        // Create a modified payload that includes the updated_at timestamp
        let update_payload = payload.clone();

        // Use the AsChangeset implementation to only update non-None fields
        diesel::update(tools.filter(id.eq(tool_id)))
            .set((&update_payload, updated_at.eq(chrono::Utc::now())))
            .returning(crate::models::Tool::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Mark a device as heard from now. Returns whether a row was updated.
    ///
    /// `space_devices.last_seen_at` is what `bypass::sweep_once` reads and what
    /// the admin device list calls "online", and until #161 it had exactly one
    /// writer: the inbound `heartbeat` handler, reached only by a device
    /// publishing on the site broker or the WebSocket. A module behind an edge
    /// speaks neither -- it talks to the edge's local broker -- so its row stayed
    /// NULL for its whole life, `classify_liveness` read NULL as silent, and the
    /// sweep recorded it silent once and never again. The detector could not
    /// report the one transition it exists for, for precisely the device class it
    /// was written to cover.
    ///
    /// `false` means no live device has that id. The caller decides whether that
    /// is worth a warning; it is not an error here, because the id came off the
    /// wire and a bad one is a client problem rather than a database fault.
    pub fn touch_device_last_seen(&self, device_id: uuid::Uuid) -> Result<bool, DatabaseError> {
        use crate::schema::space_devices;
        let mut conn = self.get_connection()?;
        let rows = diesel::update(space_devices::table)
            .filter(space_devices::id.eq(device_id))
            .filter(space_devices::deleted_at.is_null())
            .set(space_devices::last_seen_at.eq(chrono::Utc::now()))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(rows > 0)
    }

    /// Update tool status
    pub fn update_tool_status(
        &self,
        tool_id: uuid::Uuid,
        new_status: &crate::models::ToolStatus,
    ) -> Result<crate::models::Tool, DatabaseError> {
        use crate::schema::tools::dsl::*;

        let mut conn = self.get_connection()?;

        diesel::update(tools.filter(id.eq(tool_id)))
            .set((status.eq(new_status), updated_at.eq(chrono::Utc::now())))
            .returning(crate::models::Tool::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Atomically transition a tool from Idle to InUse (#120/M2). Returns true
    /// iff this call made the transition; false means the row was not Idle -- a
    /// concurrent activation already won, or the status changed. tool_on checked
    /// tool.status on a loaded row and then called the unconditional
    /// update_tool_status, a check-then-act that let two requests both activate;
    /// this compare-and-set closes that window.
    pub fn try_activate_tool(&self, tool_id: uuid::Uuid) -> Result<bool, DatabaseError> {
        use crate::schema::tools::dsl::*;
        let mut conn = self.get_connection()?;
        let affected = diesel::update(
            tools
                .filter(id.eq(tool_id))
                .filter(status.eq(crate::models::ToolStatus::Idle)),
        )
        .set((
            status.eq(crate::models::ToolStatus::InUse),
            updated_at.eq(chrono::Utc::now()),
        ))
        .execute(&mut conn)
        .map_err(DatabaseError::Diesel)?;
        Ok(affected == 1)
    }

    /// Find user by ID
    pub fn find_user_by_id(&self, user_id: uuid::Uuid) -> Result<Option<User>, DatabaseError> {
        let mut conn = self.get_connection()?;

        let user = users::table
            .select(User::as_select())
            .filter(users::id.eq(user_id))
            .first::<User>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;
        Ok(user)
    }

    /// Find a user by username
    pub fn find_user_by_username(&self, username: &str) -> Result<Option<User>, DatabaseError> {
        let mut conn = self.get_connection()?;

        let user = users::table
            .select(User::as_select())
            .filter(users::username.eq(username))
            .first::<User>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;
        Ok(user)
    }

    /// Find a user by email address
    pub fn find_user_by_email(&self, email: &str) -> Result<Option<User>, DatabaseError> {
        use diesel::dsl::sql;
        use diesel::sql_types::{Bool, Text};

        let mut conn = self.get_connection()?;

        // Case-insensitive (#120/#3 + M8). This was `email = $1`, so a mixed-case
        // registrant could not be found by the lowercased reset/resend path, and
        // ADMIN@x resolved as a different account from admin@x. Compared as
        // `lower(email) = $1` against the lower(email) functional index; the
        // needle is bound (via .bind), never interpolated.
        //
        // #118: resolved through `user_emails`, so ANY of a user's addresses --
        // primary or secondary, confirmed or not -- finds the account. The
        // address is a lookup key here, not a proof: what an unconfirmed
        // secondary may do is decided by the caller (login still requires the
        // primary to be confirmed; reset mail only goes to a confirmed address).
        let needle = email.trim().to_lowercase();
        let user = users::table
            .inner_join(user_emails::table)
            .select(User::as_select())
            .filter(sql::<Bool>("lower(user_emails.email) = ").bind::<Text, _>(needle))
            .first::<User>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;
        Ok(user)
    }

    // --- Email addresses (#118) -------------------------------------------
    //
    // `user_emails` is the source of truth; `users.email`/`email_verified_at`
    // are a trigger-maintained mirror of the primary row. Nothing here writes
    // the users columns -- the database refuses that (see the migration).

    /// Every address a user holds, primary first, then oldest first.
    pub fn list_user_emails(
        &self,
        uid: uuid::Uuid,
    ) -> Result<Vec<crate::models::UserEmail>, DatabaseError> {
        use crate::schema::user_emails::dsl::*;
        let mut conn = self.get_connection()?;
        user_emails
            .filter(user_id.eq(uid))
            .order((is_primary.desc(), created_at.asc()))
            .select(crate::models::UserEmail::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every address of every user, in one pass (the duplicates report walks
    /// the whole roster and must not issue one query per account).
    pub fn list_all_user_emails(&self) -> Result<Vec<crate::models::UserEmail>, DatabaseError> {
        use crate::schema::user_emails::dsl::*;
        let mut conn = self.get_connection()?;
        user_emails
            .select(crate::models::UserEmail::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// One address row by its id, scoped to the user so a caller cannot act on
    /// another account's address by guessing an id.
    pub fn get_user_email(
        &self,
        uid: uuid::Uuid,
        email_id: uuid::Uuid,
    ) -> Result<Option<crate::models::UserEmail>, DatabaseError> {
        use crate::schema::user_emails::dsl::*;
        let mut conn = self.get_connection()?;
        user_emails
            .filter(user_id.eq(uid))
            .filter(id.eq(email_id))
            .select(crate::models::UserEmail::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// The row holding an address (any user's), compared case-insensitively.
    pub fn find_user_email(
        &self,
        email_addr: &str,
    ) -> Result<Option<crate::models::UserEmail>, DatabaseError> {
        use diesel::dsl::sql;
        use diesel::sql_types::{Bool, Text};
        let mut conn = self.get_connection()?;
        let needle = email_addr.trim().to_lowercase();
        user_emails::table
            .select(crate::models::UserEmail::as_select())
            .filter(sql::<Bool>("lower(user_emails.email) = ").bind::<Text, _>(needle))
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Add a secondary, unconfirmed address to a user.
    ///
    /// A claim is global: once a row exists nobody else can register or add
    /// the same address. So an unconfirmed secondary that was never confirmed
    /// must not squat the address forever -- a stale claim (unconfirmed,
    /// non-primary, created before `stale_before`) held by ANY user is evicted
    /// first, in the same transaction. The confirmation token's own lifetime
    /// is the natural `stale_before`. A confirmed or primary claim is never
    /// evicted; those surface as the unique-index conflict the caller maps to
    /// 409.
    pub fn add_user_email(
        &self,
        uid: uuid::Uuid,
        email_addr: &str,
        stale_before: chrono::DateTime<chrono::Utc>,
    ) -> Result<crate::models::UserEmail, DatabaseError> {
        use crate::schema::user_emails::dsl::*;
        use diesel::dsl::sql;
        use diesel::sql_types::{Bool, Text};
        let mut conn = self.get_connection()?;
        let needle = email_addr.trim().to_lowercase();
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::delete(
                user_emails
                    .filter(sql::<Bool>("lower(user_emails.email) = ").bind::<Text, _>(needle))
                    .filter(verified_at.is_null())
                    .filter(is_primary.eq(false))
                    .filter(created_at.lt(stale_before)),
            )
            .execute(conn)?;
            diesel::insert_into(user_emails)
                .values(crate::models::NewUserEmail {
                    user_id: uid,
                    email: email_addr.trim().to_string(),
                    is_primary: false,
                    verified_at: None,
                })
                .returning(crate::models::UserEmail::as_returning())
                .get_result(conn)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Remove a secondary address. The primary is excluded by the filter, so a
    /// request to remove it affects zero rows and is reported as NotFound
    /// rather than leaving the account without an address.
    pub fn remove_user_email(
        &self,
        uid: uuid::Uuid,
        email_id: uuid::Uuid,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_emails::dsl::*;
        let mut conn = self.get_connection()?;
        let affected = diesel::delete(
            user_emails
                .filter(user_id.eq(uid))
                .filter(id.eq(email_id))
                .filter(is_primary.eq(false)),
        )
        .execute(&mut conn)
        .map_err(DatabaseError::Diesel)?;
        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }
        Ok(())
    }

    /// Make an existing (confirmed) address the primary. Returns the address
    /// that was primary before, for the `user_email_change` audit payload the
    /// mailing-list sync consumes. Demotes first, then promotes, because the
    /// partial unique index allows one primary per user at any instant; the
    /// mirror trigger then rewrites `users.email`.
    pub fn set_primary_user_email(
        &self,
        uid: uuid::Uuid,
        email_id: uuid::Uuid,
    ) -> Result<String, DatabaseError> {
        use crate::schema::user_emails::dsl::*;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let target: crate::models::UserEmail = user_emails
                .filter(user_id.eq(uid))
                .filter(id.eq(email_id))
                .select(crate::models::UserEmail::as_select())
                .first(conn)?;
            if target.verified_at.is_none() {
                // Refused at the storage layer too, not only by the handler: an
                // unconfirmed primary would let an account be re-addressed to a
                // mailbox nobody has proven they own.
                return Err(diesel::result::Error::RollbackTransaction);
            }
            let old: String = user_emails
                .filter(user_id.eq(uid))
                .filter(is_primary.eq(true))
                .select(email)
                .first(conn)?;
            diesel::update(
                user_emails
                    .filter(user_id.eq(uid))
                    .filter(is_primary.eq(true)),
            )
            .set(is_primary.eq(false))
            .execute(conn)?;
            let promoted = diesel::update(user_emails.filter(id.eq(email_id)))
                .set(is_primary.eq(true))
                .execute(conn)?;
            if promoted != 1 {
                return Err(diesel::result::Error::NotFound);
            }
            Ok(old)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Replace the primary address outright: the new address becomes the
    /// primary, unconfirmed, and the old primary row is deleted. This is what
    /// `PUT /api/users/{id}` with an `email` has always meant -- the old
    /// address is gone, the new one must be confirmed -- now expressed on the
    /// table that owns addresses. Returns the new row.
    pub fn replace_primary_user_email(
        &self,
        uid: uuid::Uuid,
        new_email: &str,
        stale_before: chrono::DateTime<chrono::Utc>,
    ) -> Result<crate::models::UserEmail, DatabaseError> {
        use crate::schema::user_emails::dsl::*;
        use diesel::dsl::sql;
        use diesel::sql_types::{Bool, Text};
        let mut conn = self.get_connection()?;
        let needle = new_email.trim().to_lowercase();
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::delete(
                user_emails
                    .filter(sql::<Bool>("lower(user_emails.email) = ").bind::<Text, _>(needle))
                    .filter(verified_at.is_null())
                    .filter(is_primary.eq(false))
                    .filter(created_at.lt(stale_before)),
            )
            .execute(conn)?;
            let removed = diesel::delete(
                user_emails
                    .filter(user_id.eq(uid))
                    .filter(is_primary.eq(true)),
            )
            .execute(conn)?;
            if removed != 1 {
                return Err(diesel::result::Error::NotFound);
            }
            diesel::insert_into(user_emails)
                .values(crate::models::NewUserEmail {
                    user_id: uid,
                    email: new_email.trim().to_string(),
                    is_primary: true,
                    verified_at: None,
                })
                .returning(crate::models::UserEmail::as_returning())
                .get_result(conn)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Find a user by a value in their profile JSON field
    /// Uses PostgreSQL JSONB operators to query efficiently
    pub fn find_user_by_profile_field(
        &self,
        field_name: &str,
        field_value: &str,
    ) -> Result<Option<User>, DatabaseError> {
        use diesel::dsl::sql;
        use diesel::sql_types::{Bool, Text};

        // #120/M12: field_name is interpolated into the SQL below (only the value
        // is bound), so it must be a bare identifier. It comes from config today
        // (toolguard.profile_field) and is not remotely writable, but a stray
        // quote would corrupt the query, and the interpolation becomes an
        // injection the moment the field is ever admin-editable. Reject anything
        // that is not ^[A-Za-z0-9_]+$ before it reaches the query. Checked before
        // acquiring a connection so it holds even against a dead pool.
        if field_name.is_empty()
            || !field_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(DatabaseError::Other(format!(
                "invalid profile field name (must be [A-Za-z0-9_]+): {field_name:?}"
            )));
        }

        let mut conn = self.get_connection()?;

        // Match either a scalar text value (`profile->>'field' = $1`) or a
        // text element inside an array (`profile->'field' ? $1`). This lets a
        // single profile field hold either one identifier (e.g. a card ID) or
        // a list of identifiers.
        let val = field_value.to_string();
        let predicate = sql::<Bool>(&format!("(profile->>'{}' = ", field_name))
            .bind::<Text, _>(val.clone())
            .sql(&format!(") OR (profile->'{}' ? ", field_name))
            .bind::<Text, _>(val)
            .sql(")");

        let user = users::table
            .select(User::as_select())
            .filter(predicate)
            .first::<User>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;

        Ok(user)
    }

    /// Resolve a scanned card code to a member, regardless of card status.
    ///
    /// Checks first-class `user_cards` first, then falls back to the legacy
    /// single value in `users.profile[profile_field]` (treated as active). A
    /// live (active/disabled) card — unique per code — wins over any released
    /// row sharing that code; a released-only code resolves to its most recent
    /// released row so a presentation is still attributable to its old owner.
    /// Find the card a presented code belongs to.
    ///
    /// Selects on the blind index when this deployment has keys, because the
    /// sealed value is non-deterministic and cannot be matched directly. Rows
    /// the backfill has not reached yet still carry plaintext and are found the
    /// old way, so a swipe works throughout the migration rather than only
    /// after it -- a member turned away at a laser because an operator had not
    /// finished a backfill is not an acceptable intermediate state.
    pub fn resolve_card(
        &self,
        profile_field: &str,
        code: &str,
        cipher: Option<&css_lib::card_crypto::CardCipher>,
    ) -> Result<CardResolution, DatabaseError> {
        let mut conn = self.get_connection()?;

        // With the plaintext `code` column dropped (#108) a card row is
        // reachable only by its blind index, which needs the cipher. A
        // deployment without keys is refused at startup, so `None` here means
        // only the legacy profile-field scheme below can still answer -- the
        // card table cannot be searched at all. Prefer a live (non-released)
        // row, then fall back to the most recent released one, exactly as
        // before; the only thing gone is the plaintext-fallback arm.
        let card = match cipher {
            Some(c) => {
                let bidx = c.blind_index(code);
                let live = user_cards::table
                    .filter(user_cards::code_bidx.eq(bidx.clone()))
                    .filter(user_cards::status.ne(CardStatus::Released))
                    .select(UserCard::as_select())
                    .first::<UserCard>(&mut conn)
                    .optional()
                    .map_err(DatabaseError::Diesel)?;
                match live {
                    Some(c) => Some(c),
                    None => user_cards::table
                        .filter(user_cards::code_bidx.eq(bidx))
                        .filter(user_cards::status.eq(CardStatus::Released))
                        .order(user_cards::created_at.desc())
                        .select(UserCard::as_select())
                        .first::<UserCard>(&mut conn)
                        .optional()
                        .map_err(DatabaseError::Diesel)?,
                }
            }
            None => None,
        };

        if let Some(card) = card {
            let user = users::table
                .find(card.user_id)
                .select(User::as_select())
                .first::<User>(&mut conn)
                .map_err(DatabaseError::Diesel)?;
            return Ok(if card.status.grants_access() {
                CardResolution::Active {
                    user,
                    card: Some(card),
                }
            } else {
                CardResolution::Revoked { user, card }
            });
        }

        // Legacy fallback: a single value in the profile JSONB field.
        match self.find_user_by_profile_field(profile_field, code)? {
            Some(user) => Ok(CardResolution::Active { user, card: None }),
            None => Ok(CardResolution::Unknown),
        }
    }

    /// Record that a card was just used (best-effort).
    pub fn touch_card_last_used(&self, card_id: uuid::Uuid) -> Result<(), DatabaseError> {
        let mut conn = self.get_connection()?;
        diesel::update(user_cards::table.find(card_id))
            .set((
                user_cards::last_used_at.eq(diesel::dsl::now),
                user_cards::updated_at.eq(diesel::dsl::now),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(())
    }

    /// All cards belonging to a member, newest first.
    pub fn list_user_cards(&self, user_id: uuid::Uuid) -> Result<Vec<UserCard>, DatabaseError> {
        let mut conn = self.get_connection()?;
        user_cards::table
            .filter(user_cards::user_id.eq(user_id))
            .order(user_cards::created_at.desc())
            .select(UserCard::as_select())
            .load::<UserCard>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Issue a new active card to a member. Fails with a unique-violation if the
    /// code already belongs to a live (active/disabled) card.
    /// `cipher` is `None` on a deployment that has not been given card keys
    /// yet; the card is then stored in plaintext exactly as before, which is
    /// what lets the migration be rolled out without a flag day.
    pub fn create_card(
        &self,
        user_id: uuid::Uuid,
        code: &str,
        cipher: Option<&css_lib::card_crypto::CardCipher>,
    ) -> Result<UserCard, DatabaseError> {
        let mut conn = self.get_connection()?;
        // The plaintext `code` column is gone (#108): a card can be stored only
        // sealed, which needs the cipher. Startup refuses to run without keys,
        // so a `None` here cannot happen in a real deployment -- but a caller
        // that reaches it anyway gets an error, never a row with neither a
        // plaintext nor a blind index that nothing could ever resolve.
        let cipher = cipher.ok_or_else(|| {
            DatabaseError::Other(
                "card encryption keys are required to issue a card (#108)".to_string(),
            )
        })?;
        let sealed = cipher
            .seal(code)
            .map_err(|e| DatabaseError::Other(format!("could not seal card: {e}")))?;
        // Computed at issue rather than per sync: the KDF is deliberately slow,
        // and deriving it for every member on every device poll would cost tens
        // of seconds of CPU each time.
        let wire_digest = cipher
            .wire_digest(code)
            .map_err(|e| DatabaseError::Other(format!("could not digest card: {e}")))?;
        let new_card = NewUserCard {
            user_id,
            code_encrypted: Some(sealed.ciphertext.clone()),
            code_nonce: Some(sealed.nonce.clone()),
            code_bidx: Some(sealed.blind_index.clone()),
            code_wire_digest: Some(wire_digest),
            status: Some(CardStatus::Active),
        };
        diesel::insert_into(user_cards::table)
            .values(&new_card)
            .returning(UserCard::as_returning())
            .get_result::<UserCard>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Disable a card (revoke access, keep it bound to the member).
    pub fn disable_card(
        &self,
        card_id: uuid::Uuid,
        reason: Option<&str>,
    ) -> Result<UserCard, DatabaseError> {
        let mut conn = self.get_connection()?;
        diesel::update(user_cards::table.find(card_id))
            .set((
                user_cards::status.eq(CardStatus::Disabled),
                user_cards::disabled_at.eq(diesel::dsl::now),
                user_cards::disabled_reason.eq(reason.map(|s| s.to_string())),
                user_cards::updated_at.eq(diesel::dsl::now),
            ))
            .returning(UserCard::as_returning())
            .get_result::<UserCard>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Release a card back to the pool (revoke access; code may be reissued).
    pub fn release_card(&self, card_id: uuid::Uuid) -> Result<UserCard, DatabaseError> {
        let mut conn = self.get_connection()?;
        diesel::update(user_cards::table.find(card_id))
            .set((
                user_cards::status.eq(CardStatus::Released),
                user_cards::released_at.eq(diesel::dsl::now),
                user_cards::updated_at.eq(diesel::dsl::now),
            ))
            .returning(UserCard::as_returning())
            .get_result::<UserCard>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Update user information
    pub fn update_user(
        &self,
        user_id: uuid::Uuid,
        updates: &UpdateUser,
    ) -> Result<User, DatabaseError> {
        let mut conn = self.get_connection()?;

        // Set updated_at to current time if not explicitly provided
        let mut updates = updates.clone();
        if updates.updated_at.is_none() {
            updates.updated_at = Some(chrono::Utc::now().naive_utc());
        }

        // Role is no longer a `users` column; the tier role lives in `user_roles`
        // and is set via `set_user_primary_role`. This only touches profile/
        // status/etc. fields.
        //
        // #120/M9: any password change revokes live sessions. Every write that
        // sets password_hash -- self-service change, admin reset, or a reset
        // token -- comes through here, so bumping token_version in the same
        // transaction is the one place that cannot be forgotten. Updates that do
        // not touch the password leave token_version alone.
        conn.transaction::<User, diesel::result::Error, _>(|conn| {
            let user = diesel::update(users::table.filter(users::id.eq(user_id)))
                .set(&updates)
                .returning(User::as_returning())
                .get_result::<User>(conn)?;
            if updates.password_hash.is_some() {
                return diesel::update(users::table.filter(users::id.eq(user_id)))
                    .set(users::token_version.eq(users::token_version + 1))
                    .returning(User::as_returning())
                    .get_result::<User>(conn);
            }
            Ok(user)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Update user profile only
    pub fn update_user_profile(
        &self,
        user_id: uuid::Uuid,
        profile: &serde_json::Value,
    ) -> Result<User, DatabaseError> {
        let mut conn = self.get_connection()?;

        let updated_user = diesel::update(users::table.filter(users::id.eq(user_id)))
            .set((
                users::profile.eq(profile),
                users::updated_at.eq(chrono::Utc::now().naive_utc()),
            ))
            .returning(User::as_returning())
            .get_result::<User>(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        Ok(updated_user)
    }

    /// Delete a user
    /// Delete user (soft delete by setting is_active = false)
    pub fn deactivate_user(&self, user_id: uuid::Uuid) -> Result<User, DatabaseError> {
        let mut conn = self.get_connection()?;

        diesel::update(users::table.filter(users::id.eq(user_id)))
            .set((
                users::is_active.eq(false),
                users::updated_at.eq(chrono::Utc::now().naive_utc()),
            ))
            .returning(User::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Hard delete user (permanently remove from database)
    pub fn delete_user(&self, user_id: uuid::Uuid) -> Result<(), DatabaseError> {
        let mut conn = self.get_connection()?;

        // The row count is the answer, not a detail to discard.
        // Deleting nothing reported success.
        let affected = diesel::delete(users::table.filter(users::id.eq(user_id)))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }

        Ok(())
    }

    /// List users with pagination
    pub fn list_users(&self, limit: i64, offset: i64) -> Result<Vec<User>, DatabaseError> {
        let mut conn = self.get_connection()?;

        let users = users::table
            .select(User::as_select())
            .filter(users::is_active.eq(true))
            .order(users::created_at.desc())
            .limit(limit)
            .offset(offset)
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(users)
    }

    /// List users with pagination (alias for compatibility)
    pub fn list_users_paginated(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<User>, DatabaseError> {
        self.list_users(limit, offset)
    }

    /// Count total users
    pub fn count_users(&self) -> Result<i64, DatabaseError> {
        let mut conn = self.get_connection()?;

        let count = users::table
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(count)
    }

    /// List all users
    pub fn get_all_users(&self) -> Result<Vec<User>, DatabaseError> {
        let mut conn = self.get_connection()?;

        let users = users::table
            .select(User::as_select())
            .order(users::created_at.desc())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(users)
    }

    /// Get all active users (for training roster)
    pub fn get_all_active_users(&self) -> Result<Vec<User>, DatabaseError> {
        let mut conn = self.get_connection()?;

        let users = users::table
            .select(User::as_select())
            .filter(users::is_active.eq(true))
            .order(users::created_at.desc())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(users)
    }

    /// Check if a user is a trainer for a specific tool

    /// Check if a user is a trainer for any tool

    /// Count active users
    pub fn count_active_users(&self) -> Result<i64, DatabaseError> {
        let mut conn = self.get_connection()?;

        let count = users::table
            .filter(users::is_active.eq(true))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(count)
    }

    /// Get audit logs with pagination and filtering
    pub fn get_audit_logs(
        &self,
        offset: i64,
        limit: i64,
        event_type_filter: Option<String>,
    ) -> Result<Vec<crate::models::AuditLog>, diesel::result::Error> {
        use crate::schema::audit_logs::dsl::*;

        let mut conn = self
            .pool
            .get()
            .map_err(|_| diesel::result::Error::NotFound)?;

        let mut query = audit_logs.order(created_at.desc()).into_boxed();

        if let Some(event_filter) = event_type_filter {
            query = query.filter(event_type.eq(event_filter));
        }

        query
            .limit(limit)
            .offset(offset)
            .load::<crate::models::AuditLog>(&mut conn)
    }

    /// Create a new audit log entry
    pub fn create_audit_log(
        &self,
        new_audit_log: &crate::models::NewAuditLog,
    ) -> Result<crate::models::AuditLog, DatabaseError> {
        use crate::schema::audit_logs;

        let mut conn = self.get_connection()?;

        let created: crate::models::AuditLog = diesel::insert_into(audit_logs::table)
            .values(new_audit_log)
            .returning(crate::models::AuditLog::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        // Fan the event out to the webhook dispatcher, if one is registered.
        // Never fails the audit write: a closed/absent channel is ignored.
        if let Some(tx) = self.webhook_tx.get() {
            let _ = tx.send(created.clone());
        }
        // ...and independently to the Groups.io sync, same contract. A send that
        // fails means the sender is registered but its consumer task is gone -- a
        // real fault worth logging, unlike an absent sender (the module is simply
        // disabled).
        if let Some(tx) = self.groupsio_tx.get() {
            if tx.send(created.clone()).is_err() {
                tracing::error!(
                    "groupsio_tx send failed (consumer gone) for {}",
                    created.event_type
                );
            }
        }

        Ok(created)
    }

    /// Get tools with filtering
    pub fn get_tools(
        &self,
        query: crate::api::tools::ToolQuery,
    ) -> Result<Vec<crate::models::Tool>, DatabaseError> {
        use crate::schema::tools::dsl::*;

        let mut conn = self.get_connection()?;

        let mut diesel_query = tools.into_boxed();

        if let Some(cat) = query.category {
            diesel_query = diesel_query.filter(category.eq(cat));
        }

        if let Some(stat) = query.status {
            diesel_query = diesel_query.filter(status.eq(stat));
        }

        if let Some(training_required) = query.requires_training {
            diesel_query = diesel_query.filter(requires_training.eq(training_required));
        }

        // Apply pagination
        let page = query.page.unwrap_or(1);
        let per_page = std::cmp::min(query.per_page.unwrap_or(50), 100);
        let offset = (page - 1) * per_page;

        diesel_query
            .order(created_at.desc())
            .limit(per_page as i64)
            .offset(offset as i64)
            .load::<crate::models::Tool>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Get a tool by ID
    pub fn get_tool_by_id(
        &self,
        tool_id: uuid::Uuid,
    ) -> Result<Option<crate::models::Tool>, DatabaseError> {
        use crate::schema::tools::dsl::*;

        let mut conn = self.get_connection()?;

        tools
            .find(tool_id)
            .first::<crate::models::Tool>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Get a tool by external_id (for ToolGuard integration)
    pub fn get_tool_by_external_id(
        &self,
        external_id_value: &str,
    ) -> Result<Option<crate::models::Tool>, DatabaseError> {
        use crate::schema::tools::dsl::*;

        let mut conn = self.get_connection()?;

        tools
            .filter(external_id.eq(external_id_value))
            .first::<crate::models::Tool>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Create a new tool
    pub fn create_tool(
        &self,
        new_tool: &crate::models::NewTool,
    ) -> Result<crate::models::Tool, DatabaseError> {
        use crate::schema::{resources, tools};

        let mut conn = self.get_connection()?;

        // #101: every tool IS a resource. The tool row is inserted first (its id
        // is generated here), then the parent `resources` row with the same id, in
        // one transaction; the shared-PK FK is DEFERRABLE INITIALLY DEFERRED, so it
        // is checked at commit rather than rejecting the tool insert.
        conn.transaction(|conn| {
            let created: crate::models::Tool = diesel::insert_into(tools::table)
                .values(new_tool)
                .returning(crate::models::Tool::as_returning())
                .get_result(conn)?;
            diesel::insert_into(resources::table)
                .values(crate::models::NewResource::of_kind(
                    created.id,
                    crate::models::ResourceKind::Tool,
                ))
                .execute(conn)?;
            Ok(created)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Get all tools with InUse status (for boot-reset)
    pub fn get_inuse_tools(&self) -> Result<Vec<crate::models::Tool>, DatabaseError> {
        use crate::schema::tools::dsl::*;

        let mut conn = self.get_connection()?;

        tools
            .into_boxed()
            .filter(status.eq(crate::models::ToolStatus::InUse))
            .load::<crate::models::Tool>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Delete a tool
    pub fn delete_tool(&self, tool_id: uuid::Uuid) -> Result<(), DatabaseError> {
        use crate::schema::{resources, tools};

        let mut conn = self.get_connection()?;

        // #101: delete the tool (cascading to its dependents as before), then its
        // parent `resources` row, in one transaction so no orphan resource is left.
        conn.transaction(|conn| {
            // The row count is the answer, not a detail to discard.
            // Deleting nothing reported success.
            let affected = diesel::delete(tools::table.find(tool_id)).execute(conn)?;
            if affected == 0 {
                return Err(diesel::result::Error::NotFound);
            }
            diesel::delete(resources::table.find(tool_id)).execute(conn)?;
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Create a tool event
    pub fn create_tool_event(
        &self,
        new_event: &crate::models::NewToolEvent,
    ) -> Result<crate::models::ToolEvent, DatabaseError> {
        use crate::schema::tool_events;

        let mut conn = self.get_connection()?;

        diesel::insert_into(tool_events::table)
            .values(new_event)
            .returning(crate::models::ToolEvent::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }
    /// Get tool events
    /// The most recent `activated` event for a tool, if it has ever had one:
    /// when, and by whom, its current session began (#173).
    pub fn latest_activation(
        &self,
        tid: uuid::Uuid,
    ) -> Result<Option<crate::models::ToolEvent>, DatabaseError> {
        use crate::schema::tool_events::dsl::*;

        let mut conn = self.get_connection()?;
        tool_events
            .filter(tool_id.eq(tid))
            .filter(event_type.eq("activated"))
            .order(created_at.desc())
            .first::<crate::models::ToolEvent>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_tool_events(
        &self,
        _tool_id: uuid::Uuid,
    ) -> Result<Vec<crate::models::ToolEvent>, DatabaseError> {
        use crate::schema::tool_events::dsl::*;

        let mut conn = self.get_connection()?;

        tool_events
            .filter(tool_id.eq(_tool_id))
            .order(created_at.desc())
            .load::<crate::models::ToolEvent>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Check if user has valid training for a tool
    pub fn user_has_valid_training(
        &self,
        user_id: uuid::Uuid,
        tool_id: uuid::Uuid,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::{tool_training_types, user_tool_training};

        let mut conn = self.get_connection()?;

        let training_count: i64 = user_tool_training::table
            .inner_join(tool_training_types::table)
            .filter(user_tool_training::user_id.eq(user_id))
            .filter(tool_training_types::tool_id.eq(tool_id))
            .filter(
                user_tool_training::expires_at
                    .is_null()
                    .or(user_tool_training::expires_at.gt(chrono::Utc::now())),
            )
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        Ok(training_count > 0)
    }

    /// Check if a tool has any training types defined
    pub fn tool_has_training_types(&self, tool_id: uuid::Uuid) -> Result<bool, DatabaseError> {
        use crate::schema::tool_training_types;

        let mut conn = self.get_connection()?;

        let training_type_count: i64 = tool_training_types::table
            .filter(tool_training_types::tool_id.eq(tool_id))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        Ok(training_type_count > 0)
    }

    /// Check if a tool has any training steps defined
    pub fn tool_has_training_steps(&self, tool_id: uuid::Uuid) -> Result<bool, DatabaseError> {
        use crate::schema::training_steps;

        let mut conn = self.get_connection()?;

        let step_count: i64 = training_steps::table
            .filter(training_steps::tool_id.eq(tool_id))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        Ok(step_count > 0)
    }

    /// Check if a user has completed all required training steps for a tool
    /// Returns true if all steps are completed, false otherwise
    pub fn user_has_completed_all_training_steps(
        &self,
        user_id: uuid::Uuid,
        tool_id: uuid::Uuid,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::{training_steps, user_training_progress};

        let mut conn = self.get_connection()?;

        // Get all training steps for the tool
        let all_steps: Vec<uuid::Uuid> = training_steps::table
            .filter(training_steps::tool_id.eq(tool_id))
            .select(training_steps::id)
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        // If no steps exist, consider it as "no training required"
        if all_steps.is_empty() {
            return Ok(true);
        }

        // For each step, check if the user has completed it
        for step_id in &all_steps {
            let progress = user_training_progress::table
                .filter(user_training_progress::user_id.eq(user_id))
                .filter(user_training_progress::training_step_id.eq(step_id))
                .select((
                    user_training_progress::status,
                    user_training_progress::expires_at,
                ))
                .first::<(
                    crate::models::TrainingStatus,
                    Option<chrono::DateTime<chrono::Utc>>,
                )>(&mut conn)
                .optional()
                .map_err(DatabaseError::Diesel)?;

            match progress {
                Some((status, expires_at)) => {
                    // Check if completed
                    if status != crate::models::TrainingStatus::Completed {
                        return Ok(false);
                    }

                    // Also check if it's expired
                    if let Some(expiry) = expires_at {
                        if expiry < chrono::Utc::now() {
                            return Ok(false); // Training expired
                        }
                    }
                }
                None => {
                    // User hasn't started this step
                    return Ok(false);
                }
            }
        }

        // All steps completed and valid
        Ok(true)
    }

    /// Whether the user has an active (unexpired) training waiver for the tool.
    pub fn user_has_active_waiver(
        &self,
        user_id: uuid::Uuid,
        tool_id: uuid::Uuid,
    ) -> Result<bool, DatabaseError> {
        let mut conn = self.get_connection()?;
        let count: i64 = training_waivers::table
            .filter(training_waivers::user_id.eq(user_id))
            .filter(training_waivers::tool_id.eq(tool_id))
            .filter(
                training_waivers::expires_at
                    .is_null()
                    .or(training_waivers::expires_at.gt(diesel::dsl::now)),
            )
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(count > 0)
    }

    /// The single source of truth for "may this user use this tool", used by
    /// both the online tool-on path and the edge sync builder.
    ///
    /// - Ungated (no training steps AND not `requires_training`) → open to all.
    /// - Otherwise authorized iff an active waiver exists, or (when the tool has
    ///   steps) the user has completed all of them. A `requires_training` tool
    ///   with no steps and no waiver is therefore closed — the case that lets a
    ///   migrated ToolPass grant preserve its access restriction.
    pub fn user_is_authorized_for_tool(
        &self,
        user_id: uuid::Uuid,
        tool_id: uuid::Uuid,
        requires_training: bool,
    ) -> Result<bool, DatabaseError> {
        // Emergency lockout is a hard override, independent of who is asking:
        // a tool whose own firmware self-tripped, or whose circuit is in
        // lockout, is denied outright (#44). Checked before every other arm --
        // including the free-tool early return below -- so a locked circuit's
        // step-less tool is still refused. Both the web self-check and the edge
        // allow-list resolve through this one rule, so they cannot disagree.
        // #101: the decision runs through the one access engine
        // (`access_engine::may`) rather than a bespoke sequence, so the tool path
        // and the door path (`DoorService::evaluate`) cannot diverge. The tool's
        // lockout + training state is materialized here and handed to `may` as a
        // resource policy; behaviour is identical to the previous inline sequence
        // (lockout is a hard override; an ungated tool is open; otherwise a waiver
        // or completed steps). Pinned by the door_vectors equivalence and
        // tool_access_agrees oracles.
        let locked_out = self.tool_is_locked_out(tool_id)?;
        let has_steps = self.tool_has_training_steps(tool_id)?;
        let training_ok = if !has_steps && !requires_training {
            true
        } else if self.user_has_active_waiver(user_id, tool_id)? {
            true
        } else if has_steps {
            self.user_has_completed_all_training_steps(user_id, tool_id)?
        } else {
            // requires_training, no steps, no waiver.
            false
        };

        // #271: a tool is a resource like a door, so its access rules apply
        // here exactly as they do to a door. Until now this path handed the
        // engine no rules and a hard-coded "open", so a rule on a tool did
        // nothing. The default comes from the resource (every tool open until
        // an administrator restricts it, which is what the backfill set).
        let rules = self.list_rules_for_door(tool_id)?;
        let default_effect = self.resource_default_effect(tool_id)?;
        let policy = crate::access_engine::ResourcePolicy {
            locked_out,
            unavailable: None,
            default_effect,
            // The online tool path does not schedule-gate the resource itself
            // today; #101 preserves that here. A schedule on a RULE is honoured
            // (it was never reached before #271 because no rule was).
            schedule_id: None,
            training_ok: Some(training_ok),
            metered_ok: None,
        };
        let graph = self.rbac();
        let roles = self
            .roles_by_user(&[user_id])?
            .remove(&user_id)
            .unwrap_or_default();
        // A kind=card rule stores a card wire-digest. First-class cards carry
        // theirs; a legacy card that lives only in the profile is digested with
        // the card key, which this layer does not hold, so it cannot match a
        // card rule on a tool (it never could: tools read no rules before).
        let card_digests = {
            use crate::schema::user_cards;
            let mut conn = self.get_connection()?;
            user_cards::table
                .filter(user_cards::status.eq(crate::models::CardStatus::Active))
                .filter(user_cards::user_id.eq(user_id))
                .select(user_cards::code_wire_digest)
                .load::<Option<Vec<u8>>>(&mut conn)
                .map_err(DatabaseError::Diesel)?
                .into_iter()
                .flatten()
                .map(hex::encode)
                .collect()
        };
        let principal = crate::access_engine::Principal {
            user_id: Some(user_id),
            level: graph.effective_level(&roles),
            roles,
            card_digests,
            is_active: true,
        };
        let schedules = if rules.iter().any(|r| r.schedule_id.is_some()) {
            self.list_schedules()?
        } else {
            Vec::new()
        };
        let decision = crate::access_engine::may(
            &principal,
            &policy,
            &rules,
            &schedules,
            self.site_tz(),
            chrono::Utc::now(),
            &graph,
            crate::access_engine::Action::Use,
        );
        Ok(decision.is_allow())
    }

    /// Grant (or update, keyed on (user, tool)) a training waiver.
    pub fn upsert_waiver(
        &self,
        waiver: &NewTrainingWaiver,
    ) -> Result<TrainingWaiver, DatabaseError> {
        let mut conn = self.get_connection()?;
        diesel::insert_into(training_waivers::table)
            .values(waiver)
            .on_conflict((training_waivers::user_id, training_waivers::tool_id))
            .do_update()
            .set((
                training_waivers::reason.eq(&waiver.reason),
                training_waivers::waived_by.eq(waiver.waived_by),
                training_waivers::expires_at.eq(waiver.expires_at),
                training_waivers::updated_at.eq(diesel::dsl::now),
            ))
            .returning(TrainingWaiver::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// All waivers held by a member, newest first.
    pub fn list_waivers_for_user(
        &self,
        user_id: uuid::Uuid,
    ) -> Result<Vec<TrainingWaiver>, DatabaseError> {
        let mut conn = self.get_connection()?;
        training_waivers::table
            .filter(training_waivers::user_id.eq(user_id))
            .order(training_waivers::created_at.desc())
            .select(TrainingWaiver::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Revoke (delete) a waiver by id; returns the deleted row for auditing.
    pub fn revoke_waiver(&self, id: uuid::Uuid) -> Result<TrainingWaiver, DatabaseError> {
        let mut conn = self.get_connection()?;
        diesel::delete(training_waivers::table.find(id))
            .returning(TrainingWaiver::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // ==================== TOOL RATE TIERS (#34) ====================

    /// Resolve the effective billing rate for a member on a tool: the member's
    /// assigned tier if any, else the tool's own default (`usage_*`). `max`
    /// falls back tier -> tool. The one place tier resolution lives, so the web
    /// self-check, the edge allow-list, and the session hold cannot disagree.
    /// (An assignment applies regardless of the tier's `active` flag; `active`
    /// only governs whether the tier is offered for new assignments.)
    pub fn resolve_effective_billing(
        &self,
        uid: uuid::Uuid,
        tool: &crate::models::Tool,
    ) -> Result<crate::tool_billing::EffectiveRate, DatabaseError> {
        use crate::schema::{tool_rate_tiers as t, tool_tier_assignments as a};
        let mut conn = self.get_connection()?;
        let assigned = a::table
            .inner_join(t::table)
            .filter(a::user_id.eq(uid))
            .filter(a::tool_id.eq(tool.id))
            .select((t::id, t::flat_fee, t::rate_per_min, t::max_session_minutes))
            .first::<(
                uuid::Uuid,
                Option<bigdecimal::BigDecimal>,
                Option<bigdecimal::BigDecimal>,
                Option<i32>,
            )>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;
        Ok(match assigned {
            Some((tier_id, flat, rate, max)) => crate::tool_billing::EffectiveRate {
                flat_fee: flat,
                rate_per_min: rate,
                max_session_minutes: max.or(tool.usage_max_session_minutes),
                tier_id: Some(tier_id),
            },
            None => crate::tool_billing::EffectiveRate {
                flat_fee: tool.usage_flat_fee.clone(),
                rate_per_min: tool.usage_rate_per_min.clone(),
                max_session_minutes: tool.usage_max_session_minutes,
                tier_id: None,
            },
        })
    }

    pub fn list_tiers_for_tool(
        &self,
        tid: uuid::Uuid,
    ) -> Result<Vec<crate::models::ToolRateTier>, DatabaseError> {
        use crate::schema::tool_rate_tiers::dsl::*;
        let mut conn = self.get_connection()?;
        tool_rate_tiers
            .filter(tool_id.eq(tid))
            .order(name.asc())
            .select(crate::models::ToolRateTier::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_tier(&self, tid: uuid::Uuid) -> Result<crate::models::ToolRateTier, DatabaseError> {
        use crate::schema::tool_rate_tiers::dsl::*;
        let mut conn = self.get_connection()?;
        tool_rate_tiers
            .find(tid)
            .select(crate::models::ToolRateTier::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn create_tier(
        &self,
        new_tier: &crate::models::NewToolRateTier,
    ) -> Result<crate::models::ToolRateTier, DatabaseError> {
        use crate::schema::tool_rate_tiers;
        let mut conn = self.get_connection()?;
        diesel::insert_into(tool_rate_tiers::table)
            .values(new_tier)
            .returning(crate::models::ToolRateTier::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn update_tier(
        &self,
        tid: uuid::Uuid,
        changes: &crate::models::UpdateToolRateTier,
    ) -> Result<crate::models::ToolRateTier, DatabaseError> {
        use crate::schema::tool_rate_tiers::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(tool_rate_tiers.find(tid))
            .set(changes)
            .returning(crate::models::ToolRateTier::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn delete_tier(&self, tid: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::tool_rate_tiers::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(tool_rate_tiers.find(tid))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_tier_assignments_for_tool(
        &self,
        tid: uuid::Uuid,
    ) -> Result<Vec<crate::models::ToolTierAssignment>, DatabaseError> {
        use crate::schema::tool_tier_assignments::dsl::*;
        let mut conn = self.get_connection()?;
        tool_tier_assignments
            .filter(tool_id.eq(tid))
            .select(crate::models::ToolTierAssignment::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Assign (or re-assign, keyed on (user, tool)) a member to a rate tier.
    pub fn upsert_tier_assignment(
        &self,
        assignment: &crate::models::NewToolTierAssignment,
    ) -> Result<crate::models::ToolTierAssignment, DatabaseError> {
        use crate::schema::tool_tier_assignments::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::insert_into(tool_tier_assignments)
            .values(assignment)
            .on_conflict((user_id, tool_id))
            .do_update()
            .set((
                tier_id.eq(assignment.tier_id),
                assigned_by.eq(assignment.assigned_by),
                updated_at.eq(chrono::Utc::now()),
            ))
            .returning(crate::models::ToolTierAssignment::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Clear a member's tier on a tool (back to the tool default). Returns the
    /// number of rows removed (0 = none was set).
    pub fn clear_tier_assignment(
        &self,
        uid: uuid::Uuid,
        tid: uuid::Uuid,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::tool_tier_assignments::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(
            tool_tier_assignments
                .filter(user_id.eq(uid))
                .filter(tool_id.eq(tid)),
        )
        .execute(&mut conn)
        .map_err(DatabaseError::Diesel)
    }

    /// Every (user, tool) tier assignment joined to its tier's rate, for
    /// building the allow-list once without an N+1 per-(user,tool) lookup.
    #[allow(clippy::type_complexity)]
    pub fn all_tier_rates(
        &self,
    ) -> Result<
        Vec<(
            uuid::Uuid,
            uuid::Uuid,
            Option<bigdecimal::BigDecimal>,
            Option<bigdecimal::BigDecimal>,
            Option<i32>,
        )>,
        DatabaseError,
    > {
        use crate::schema::{tool_rate_tiers as t, tool_tier_assignments as a};
        let mut conn = self.get_connection()?;
        a::table
            .inner_join(t::table)
            .select((
                a::user_id,
                a::tool_id,
                t::flat_fee,
                t::rate_per_min,
                t::max_session_minutes,
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // ==================== TRAINING SYSTEM DATABASE METHODS ====================

    /// Create a new training step
    pub fn create_training_step(
        &self,
        new_step: &crate::models::NewTrainingStep,
    ) -> Result<crate::models::TrainingStep, DatabaseError> {
        use crate::schema::training_steps;

        let mut conn = self.get_connection()?;

        diesel::insert_into(training_steps::table)
            .values(new_step)
            .returning(crate::models::TrainingStep::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Get training steps with optional filtering
    pub fn get_training_steps(
        &self,
        query: &crate::api::training::TrainingQuery,
    ) -> Result<Vec<crate::models::TrainingStep>, DatabaseError> {
        use crate::schema::training_steps::dsl::*;

        let mut conn = self.get_connection()?;
        let mut diesel_query = training_steps.into_boxed();

        if let Some(tool_id_filter) = query.tool_id {
            diesel_query = diesel_query.filter(tool_id.eq(tool_id_filter));
        }
        if let Some(course_filter) = &query.course {
            diesel_query = diesel_query.filter(course.eq(course_filter.clone()));
        }

        let steps = diesel_query
            .order(step_number.asc())
            .select(crate::models::TrainingStep::as_select())
            .load::<crate::models::TrainingStep>(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        Ok(steps)
    }

    /// Get a specific training step by ID
    pub fn get_training_step_by_id(
        &self,
        step_id: uuid::Uuid,
    ) -> Result<Option<crate::models::TrainingStep>, DatabaseError> {
        use crate::schema::training_steps::dsl::*;

        let mut conn = self.get_connection()?;

        let step = training_steps
            .filter(id.eq(step_id))
            .select(crate::models::TrainingStep::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;

        Ok(step)
    }

    /// Update a training step
    pub fn update_training_step(
        &self,
        step_id: uuid::Uuid,
        update_step: &crate::models::UpdateTrainingStep,
    ) -> Result<crate::models::TrainingStep, DatabaseError> {
        use crate::schema::training_steps::dsl::*;

        let mut conn = self.get_connection()?;

        diesel::update(training_steps.filter(id.eq(step_id)))
            .set((update_step, updated_at.eq(chrono::Utc::now())))
            .returning(crate::models::TrainingStep::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Update training step position/order
    pub fn update_training_step_position(
        &self,
        step_id: uuid::Uuid,
        new_step_number: i32,
    ) -> Result<(), DatabaseError> {
        use crate::schema::training_steps::dsl::*;

        let mut conn = self.get_connection()?;

        // The row count is the answer, not a detail to discard.
        // Renumbering a step that does not exist reported success.
        let affected = diesel::update(training_steps.filter(id.eq(step_id)))
            .set((
                step_number.eq(new_step_number),
                updated_at.eq(chrono::Utc::now()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }

        Ok(())
    }

    /// Check if any users have progress for this training step
    pub fn has_user_progress_for_step(&self, step_id: uuid::Uuid) -> Result<bool, DatabaseError> {
        let mut conn = self.get_connection()?;

        let count: i64 = crate::schema::user_training_progress::table
            .filter(crate::schema::user_training_progress::training_step_id.eq(step_id))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        Ok(count > 0)
    }

    /// Delete a training step
    pub fn delete_training_step(&self, step_id: uuid::Uuid) -> Result<(), DatabaseError> {
        use crate::schema::training_steps::dsl::*;

        let mut conn = self.get_connection()?;

        // The row count is the answer, not a detail to discard.
        // Deleting nothing reported success.
        let affected = diesel::delete(training_steps.filter(id.eq(step_id)))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }

        Ok(())
    }

    /// Add a training prerequisite
    pub fn add_training_prerequisite(
        &self,
        new_prereq: &crate::models::NewTrainingPrerequisite,
    ) -> Result<crate::models::TrainingPrerequisite, DatabaseError> {
        use crate::schema::training_prerequisites;

        let mut conn = self.get_connection()?;

        diesel::insert_into(training_prerequisites::table)
            .values(new_prereq)
            .returning(crate::models::TrainingPrerequisite::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Get training prerequisites for a step
    pub fn get_training_prerequisites(
        &self,
        step_id: uuid::Uuid,
    ) -> Result<Vec<crate::models::TrainingStep>, DatabaseError> {
        use crate::schema::{training_prerequisites, training_steps};

        let mut conn = self.get_connection()?;

        let prerequisites = training_prerequisites::table
            .inner_join(
                training_steps::table
                    .on(training_steps::id.eq(training_prerequisites::prerequisite_step_id)),
            )
            .filter(training_prerequisites::training_step_id.eq(step_id))
            .select(crate::models::TrainingStep::as_select())
            .load::<crate::models::TrainingStep>(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        Ok(prerequisites)
    }

    /// Remove a training prerequisite
    pub fn remove_training_prerequisite(&self, prereq_id: uuid::Uuid) -> Result<(), DatabaseError> {
        use crate::schema::training_prerequisites::dsl::*;

        let mut conn = self.get_connection()?;

        // The row count is the answer, not a detail to discard.
        // Reached with a `training_steps` id where this deletes from
        // `training_prerequisites`, so it matched nothing on every call and
        // answered 200 -- the prerequisite stayed on screen.
        let affected = diesel::delete(training_prerequisites.filter(id.eq(prereq_id)))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }

        Ok(())
    }

    /// Get user training progress with filtering
    pub fn get_user_training_progress(
        &self,
        user_id_param: uuid::Uuid,
        query: &crate::api::training::TrainingQuery,
    ) -> Result<Vec<crate::models::UserTrainingProgress>, DatabaseError> {
        use crate::schema::user_training_progress::dsl::*;

        let mut conn = self.get_connection()?;
        let mut diesel_query = user_training_progress.into_boxed();

        diesel_query = diesel_query.filter(user_id.eq(user_id_param));

        if let Some(status_filter) = &query.status {
            diesel_query = diesel_query.filter(status.eq(status_filter));
        }

        if let Some(instructor_filter) = query.instructor_id {
            diesel_query = diesel_query.filter(instructor_id.eq(instructor_filter));
        }

        let progress = diesel_query
            .select(crate::models::UserTrainingProgress::as_select())
            .load::<crate::models::UserTrainingProgress>(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        Ok(progress)
    }

    /// Get specific user training progress for a step
    pub fn get_user_training_progress_for_step(
        &self,
        user_id_param: uuid::Uuid,
        step_id: uuid::Uuid,
    ) -> Result<Option<crate::models::UserTrainingProgress>, DatabaseError> {
        use crate::schema::user_training_progress::dsl::*;

        let mut conn = self.get_connection()?;

        let progress = user_training_progress
            .filter(user_id.eq(user_id_param))
            .filter(training_step_id.eq(step_id))
            .select(crate::models::UserTrainingProgress::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;

        Ok(progress)
    }

    /// Update user training progress
    pub fn update_user_training_progress(
        &self,
        user_id_param: uuid::Uuid,
        step_id: uuid::Uuid,
        update_progress: &crate::models::UpdateUserTrainingProgress,
    ) -> Result<crate::models::UserTrainingProgress, DatabaseError> {
        use crate::schema::user_training_progress::dsl::*;

        let mut conn = self.get_connection()?;

        diesel::update(
            user_training_progress
                .filter(user_id.eq(user_id_param))
                .filter(training_step_id.eq(step_id)),
        )
        .set((update_progress, updated_at.eq(chrono::Utc::now())))
        .returning(crate::models::UserTrainingProgress::as_returning())
        .get_result(&mut conn)
        .map_err(DatabaseError::Diesel)
    }

    /// Check if user is a certified instructor for a training step
    pub fn is_certified_instructor(
        &self,
        user_id: uuid::Uuid,
        step_id: uuid::Uuid,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::training_instructors;

        let mut conn = self.get_connection()?;

        let count: i64 = training_instructors::table
            .filter(training_instructors::user_id.eq(user_id))
            .filter(training_instructors::training_step_id.eq(step_id))
            .filter(
                training_instructors::expires_at
                    .is_null()
                    .or(training_instructors::expires_at.gt(chrono::Utc::now())),
            )
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        Ok(count > 0)
    }

    /// Certify a user as instructor
    pub fn certify_instructor(
        &self,
        new_instructor: &crate::models::NewTrainingInstructor,
    ) -> Result<crate::models::TrainingInstructor, DatabaseError> {
        use crate::schema::training_instructors;

        let mut conn = self.get_connection()?;

        diesel::insert_into(training_instructors::table)
            .values(new_instructor)
            .returning(crate::models::TrainingInstructor::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Get training instructors with filtering
    pub fn get_training_instructors(
        &self,
        query: &crate::api::training::TrainingQuery,
    ) -> Result<Vec<crate::models::TrainingInstructor>, DatabaseError> {
        use crate::schema::training_instructors::dsl::*;

        let mut conn = self.get_connection()?;
        let mut diesel_query = training_instructors.into_boxed();

        if let Some(user_filter) = query.user_id {
            diesel_query = diesel_query.filter(user_id.eq(user_filter));
        }

        let instructors = diesel_query
            .select(crate::models::TrainingInstructor::as_select())
            .load::<crate::models::TrainingInstructor>(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        Ok(instructors)
    }

    /// Revoke instructor certification
    pub fn revoke_instructor_certification(
        &self,
        instructor_id: uuid::Uuid,
    ) -> Result<(), DatabaseError> {
        use crate::schema::training_instructors::dsl::*;

        let mut conn = self.get_connection()?;

        // The row count is the answer, not a detail to discard.
        // Revoking a certification nobody held reported success.
        let affected = diesel::delete(training_instructors.filter(id.eq(instructor_id)))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }

        Ok(())
    }

    // ==================== TRAINERS DATABASE METHODS ====================

    /// Create a new training record
    /// Record a training completion by upserting the user's `user_training_progress`
    /// row for a step. This is the one shared completion path -- the cmi5 grant
    /// and any other sign-off flow call it -- so the web and edge access checks
    /// stay in agreement (`checks/tests/tool_access_agrees.rs`). It deliberately
    /// lives here in `database.rs`, not in `cmi5.rs`
    /// (`checks/tests/cmi5_grant_goes_through_the_gate.rs`). `completed_at` and
    /// `expires_at` are set only for a `completed` status, the latter from the
    /// step's retraining interval.
    pub fn record_step_completion(
        &self,
        trainee_user_id: uuid::Uuid,
        training_step_id: uuid::Uuid,
        instructor_id: uuid::Uuid,
        completion_status: &str,
        notes: Option<String>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_training_progress;

        let training_status = match completion_status {
            "completed" => crate::models::TrainingStatus::Completed,
            "partial" => crate::models::TrainingStatus::InProgress,
            "failed" => crate::models::TrainingStatus::Failed,
            _ => crate::models::TrainingStatus::InProgress,
        };

        let expires_at = if training_status == crate::models::TrainingStatus::Completed {
            if let Some(step) = self.get_training_step_by_id(training_step_id)? {
                step.calculate_expiry_date()
            } else {
                None
            }
        } else {
            None
        };
        let completed_at = if training_status == crate::models::TrainingStatus::Completed {
            Some(chrono::Utc::now())
        } else {
            None
        };

        let new_progress = crate::models::NewUserTrainingProgress {
            user_id: trainee_user_id,
            training_step_id,
            status: Some(training_status.clone()),
            instructor_id: Some(instructor_id),
            started_at: Some(chrono::Utc::now()),
            notes: notes.clone(),
        };

        let mut conn = self.get_connection()?;
        diesel::insert_into(user_training_progress::table)
            .values(&new_progress)
            .on_conflict((
                user_training_progress::user_id,
                user_training_progress::training_step_id,
            ))
            .do_update()
            .set((
                user_training_progress::status.eq(training_status),
                user_training_progress::instructor_id.eq(instructor_id),
                user_training_progress::completed_at.eq(completed_at),
                user_training_progress::expires_at.eq(expires_at),
                user_training_progress::notes.eq(&notes),
                user_training_progress::updated_at.eq(chrono::Utc::now()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(())
    }

    /// Get training records with users information

    /// Get training records for a specific user (either as trainer or trainee)

    /// Update a training record

    /// Create a new tool trainer assignment

    /// Get tool trainers with optional filtering

    /// Update tool trainer assignment

    /// Remove tool trainer assignment (soft delete).
    ///
    /// Note the `_param` suffixes. `use ...::dsl::*` brings every *column* of
    /// the table into scope, so a parameter named `user_id` is shadowed by the
    /// column named `user_id` -- and `.filter(user_id.eq(user_id))` then
    /// compiles as `user_id = user_id`, which is true for every row.
    ///
    /// A near-duplicate of this function existed with exactly that mistake. It
    /// was reachable from nothing, which is the only reason it never ran: an
    /// "unassign this trainer from this tool" that deactivated every trainer
    /// assignment in the table. rustc's only complaint was "unused variable".
    /// `checks/tests/dsl_glob_shadowing.rs` now fails on the pattern.

    /// Get training history for a specific tool with detailed information
    pub fn get_training_history_for_tool(
        &self,
        tool_id: uuid::Uuid,
        query: &crate::api::training::TrainingHistoryQuery,
    ) -> Result<Vec<crate::api::training::TrainingHistoryRecord>, DatabaseError> {
        use crate::schema::{tools, training_steps, user_training_progress, users};
        let mut conn = self.get_connection()?;

        // Training history is derived from the structured progress table
        // (`user_training_progress`) joined to the tool's steps -- the free-form
        // `training_records` table it used to read has been retired. A row is a
        // step completion: the trainee is `user_id`, the person who signed it off
        // is `instructor_id`, and the date is `completed_at` (falling back to
        // `created_at` for not-yet-complete rows).
        let tool_name: Option<String> = tools::table
            .filter(tools::id.eq(tool_id))
            .select(tools::name)
            .first::<String>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;
        let Some(tool_name) = tool_name else {
            return Ok(Vec::new());
        };

        // Column-level filters run in SQL. The status filter runs in Rust (the
        // enum column, like elsewhere, is not filtered in SQL) and the date
        // filter runs against the derived `training_date`, so pagination is
        // applied last, in Rust, over the fully filtered set. The per-tool
        // progress set is small (users x that tool's steps).
        let mut q = user_training_progress::table
            .inner_join(
                training_steps::table
                    .on(training_steps::id.eq(user_training_progress::training_step_id)),
            )
            .filter(training_steps::tool_id.eq(tool_id))
            .into_boxed();
        if let Some(trainee) = query.trainee_id {
            q = q.filter(user_training_progress::user_id.eq(trainee));
        }
        if let Some(trainer) = query.trainer_id {
            q = q.filter(user_training_progress::instructor_id.eq(trainer));
        }
        if let Some(step) = query.step_id {
            q = q.filter(user_training_progress::training_step_id.eq(step));
        }

        #[allow(clippy::type_complexity)]
        let rows: Vec<(
            uuid::Uuid,                            // progress id
            uuid::Uuid,                            // trainee user_id
            Option<uuid::Uuid>,                    // instructor_id
            uuid::Uuid,                            // training_step_id
            crate::models::TrainingStatus,         // status
            Option<chrono::DateTime<chrono::Utc>>, // completed_at
            Option<String>,                        // notes
            chrono::DateTime<chrono::Utc>,         // created_at
            chrono::DateTime<chrono::Utc>,         // updated_at
            String,                                // step_name
            i32,                                   // step_number
        )> = q
            .select((
                user_training_progress::id,
                user_training_progress::user_id,
                user_training_progress::instructor_id,
                user_training_progress::training_step_id,
                user_training_progress::status,
                user_training_progress::completed_at,
                user_training_progress::notes,
                user_training_progress::created_at,
                user_training_progress::updated_at,
                training_steps::step_name,
                training_steps::step_number,
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        let status_filter = query.completion_status.as_deref();
        let mut history_records: Vec<crate::api::training::TrainingHistoryRecord> = Vec::new();
        for (
            id,
            trainee_user_id,
            instructor_id,
            training_step_id,
            status,
            completed_at,
            notes,
            created_at,
            updated_at,
            step_name,
            step_number,
        ) in rows
        {
            let completion_status = status.as_str().to_string();
            if let Some(f) = status_filter {
                if completion_status != f {
                    continue;
                }
            }
            let training_date = completed_at.unwrap_or(created_at).date_naive();
            if let Some(from) = query.start_date {
                if training_date < from {
                    continue;
                }
            }
            if let Some(until) = query.end_date {
                if training_date > until {
                    continue;
                }
            }

            // The person who signed it off; falls back to the trainee for a
            // self-directed completion (e.g. cmi5) that records itself as actor.
            let trainer_user_id = instructor_id.unwrap_or(trainee_user_id);

            let (trainee_name, trainee_email) = users::table
                .filter(users::id.eq(trainee_user_id))
                .select((users::full_name, users::email))
                .first::<(String, String)>(&mut conn)
                .map_err(DatabaseError::Diesel)?;
            let (trainer_name, trainer_email) = users::table
                .filter(users::id.eq(trainer_user_id))
                .select((users::full_name, users::email))
                .first::<(String, String)>(&mut conn)
                .map_err(DatabaseError::Diesel)?;

            history_records.push(crate::api::training::TrainingHistoryRecord {
                id,
                tool_id,
                tool_name: tool_name.clone(),
                training_step_id,
                step_name,
                step_number,
                trainee_user_id,
                trainee_name,
                trainee_email,
                trainer_user_id,
                trainer_name,
                trainer_email,
                training_date,
                completion_status,
                minutes_trained: None,
                notes,
                created_at: created_at.naive_utc(),
                updated_at: updated_at.naive_utc(),
            });
        }

        // Newest first, then paginate over the filtered set.
        history_records.sort_by(|a, b| b.training_date.cmp(&a.training_date));
        let per_page = query.per_page.unwrap_or(50).clamp(1, 500) as usize;
        let page = query.page.unwrap_or(1).max(1) as usize;
        let start = (page - 1).saturating_mul(per_page);
        let paged = history_records
            .into_iter()
            .skip(start)
            .take(per_page)
            .collect();
        Ok(paged)
    }

    /// Check if user can access a tool (all training complete and valid)
    pub fn can_access_tool(
        &self,
        user_id: uuid::Uuid,
        tool_id: uuid::Uuid,
        metered_gate: Option<&crate::tool_billing::MeteredGate>,
    ) -> Result<bool, DatabaseError> {
        // First check if tool requires training
        let tool = self
            .get_tool_by_id(tool_id)?
            .ok_or_else(|| DatabaseError::Diesel(diesel::result::Error::NotFound))?;

        // Training gate, one rule, one implementation.
        //
        // The web path used to re-derive the answer with a bare existence test
        // that read neither `status` nor `expires_at`, while the sync path asked
        // `user_has_completed_all_training_steps`, which reads both -- so the web
        // UI told members they could use machines the door would not open.
        //
        // Deliberately still not identical to the sync path: that one keys off
        // `tool_has_training_steps` and ignores `tool.requires_training`, so a
        // tool with the flag off and steps configured is answered differently
        // there than here. checks/tests/tool_access_agrees.rs pins both halves.
        // One shared rule for the training gate: step completion, an active
        // waiver, or the tool not being access-controlled.
        if !self.user_is_authorized_for_tool(user_id, tool_id, tool.requires_training)? {
            return Ok(false);
        }

        // Metered-billing gate (Phase 2). When tool billing is on, the same
        // affordability + membership check the live guard and the edge allow-list
        // apply, so the web self-report agrees with what the machine will do
        // rather than promising access a member cannot afford.
        if let Some(gate) = metered_gate {
            let Some(_user) = self.find_user_by_id(user_id)? else {
                return Ok(false);
            };
            let available = self.available_balance(user_id)?;
            let is_member = self.user_has_permission(user_id, "member.access")?;
            // #34: gate on THIS member's resolved rate (their tier, else the tool
            // default), not the tool's default rate.
            let eff = self.resolve_effective_billing(user_id, &tool)?;
            if !gate.authorizes_rate(
                &eff.flat_fee,
                &eff.rate_per_min,
                eff.max_session_minutes,
                &available,
                is_member,
            ) {
                return Ok(false);
            }
        }

        Ok(true)
    }

    // Placeholder implementations for complex training methods
    // These would need full business logic implementation

    /// Get comprehensive training overview for a tool
    pub fn get_tool_training_overview(
        &self,
        tool_id: uuid::Uuid,
        user_id: uuid::Uuid,
    ) -> Result<crate::models::ToolTrainingOverview, DatabaseError> {
        // Implementation: Get tool and training steps
        let tool = self
            .get_tool_by_id(tool_id)?
            .ok_or_else(|| DatabaseError::Diesel(diesel::result::Error::NotFound))?;

        // Get all training steps for this tool with user progress
        let steps = self.get_tool_training_steps_with_progress(tool_id, user_id)?;

        // Calculate overall progress
        let overall_progress = if steps.is_empty() {
            0.0_f32
        } else {
            let completed_steps = steps
                .iter()
                .filter(|s| {
                    s.user_progress.as_ref().map_or(false, |p| {
                        p.status == crate::models::TrainingStatus::Completed
                    })
                })
                .count();
            // Convert to percentage (0.25 becomes 25.0)
            (completed_steps as f32 / steps.len() as f32) * 100.0
        };

        // Find next step to complete - any step that's available and not completed
        let next_step = steps
            .iter()
            .find(|s| {
                // Step is available and either has no progress or progress is not completed
                s.is_available
                    && s.user_progress.as_ref().map_or(true, |p| {
                        p.status != crate::models::TrainingStatus::Completed
                    })
            })
            .map(|s| s.step.clone());

        Ok(crate::models::ToolTrainingOverview {
            tool_id,
            tool_name: tool.name,
            steps,
            overall_progress,
            // This overview field means "training complete", so it is the
            // training-only answer -- no metered gate here.
            can_access_tool: self.can_access_tool(user_id, tool_id, None)?,
            next_step,
        })
    }

    /// Get tool training steps with user progress
    pub fn get_tool_training_steps_with_progress(
        &self,
        tool_id_param: uuid::Uuid,
        user_id_param: uuid::Uuid,
    ) -> Result<Vec<crate::models::TrainingStepWithProgress>, DatabaseError> {
        use crate::schema::{training_steps, user_training_progress};

        let mut conn = self.get_connection()?;

        // Get all training steps for the tool
        let steps: Vec<crate::models::TrainingStep> = training_steps::table
            .filter(training_steps::tool_id.eq(tool_id_param))
            .order(training_steps::step_number.asc())
            .select(crate::models::TrainingStep::as_select())
            .load::<crate::models::TrainingStep>(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        let mut result = Vec::new();

        for step in steps {
            // Get user's progress for this step (if any)
            let user_progress: Option<crate::models::UserTrainingProgress> =
                user_training_progress::table
                    .filter(user_training_progress::user_id.eq(user_id_param))
                    .filter(user_training_progress::training_step_id.eq(step.id))
                    .select(crate::models::UserTrainingProgress::as_select())
                    .first(&mut conn)
                    .optional()
                    .map_err(DatabaseError::Diesel)?;

            // Prerequisites concept removed - return empty vector
            let prerequisites = Vec::new();

            // All training steps are available by default (no prerequisites)
            let is_available = true;

            // Check if instructor is required for this step
            let instructor_required = step.requires_instructor();

            result.push(crate::models::TrainingStepWithProgress {
                step,
                prerequisites,
                user_progress,
                is_available,
                instructor_required,
            });
        }

        Ok(result)
    }

    /// The space's course (#295) with one member's progress on each step, and
    /// the state it adds up to.
    pub fn space_course_overview(
        &self,
        user_id_param: uuid::Uuid,
    ) -> Result<crate::models::SpaceCourseOverview, DatabaseError> {
        use crate::schema::{training_steps, user_training_progress};

        let mut conn = self.get_connection()?;
        let steps: Vec<crate::models::TrainingStep> = training_steps::table
            .filter(training_steps::course.eq(crate::models::COURSE_SPACE))
            .order(training_steps::step_number.asc())
            .select(crate::models::TrainingStep::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let step_ids: Vec<uuid::Uuid> = steps.iter().map(|s| s.id).collect();
        let progress: Vec<crate::models::UserTrainingProgress> = user_training_progress::table
            .filter(user_training_progress::user_id.eq(user_id_param))
            .filter(user_training_progress::training_step_id.eq_any(&step_ids))
            .select(crate::models::UserTrainingProgress::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let tuples: Vec<_> = progress
            .iter()
            .map(|p| (p.training_step_id, p.status.clone(), p.expires_at))
            .collect();
        let state = crate::models::course_state(&step_ids, &tuples, chrono::Utc::now());
        let steps = steps
            .into_iter()
            .map(|step| {
                let user_progress = progress
                    .iter()
                    .find(|p| p.training_step_id == step.id)
                    .cloned();
                let instructor_required = step.requires_instructor();
                crate::models::TrainingStepWithProgress {
                    step,
                    prerequisites: Vec::new(),
                    user_progress,
                    is_available: true,
                    instructor_required,
                }
            })
            .collect();
        Ok(crate::models::SpaceCourseOverview { state, steps })
    }

    /// Whether the space has a course at all (#295): the onboarding gate
    /// (#297) refuses to switch on without one, since nobody could finish it.
    pub fn space_course_has_steps(&self) -> Result<bool, DatabaseError> {
        use crate::schema::training_steps;

        let mut conn = self.get_connection()?;
        let steps: i64 = training_steps::table
            .filter(training_steps::course.eq(crate::models::COURSE_SPACE))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(steps > 0)
    }

    /// Whether a member has completed the space's course (#295): every step
    /// completed and none expired. The one question onboarding (#294) asks.
    pub fn onboarding_state(
        &self,
        user_id_param: uuid::Uuid,
    ) -> Result<crate::models::OnboardingState, DatabaseError> {
        Ok(self.space_course_overview(user_id_param)?.state)
    }

    /// Check if user can start a training step (no prerequisites - all steps available)
    pub fn can_start_training_step(
        &self,
        _user_id: uuid::Uuid,
        _step_id: uuid::Uuid,
    ) -> Result<bool, DatabaseError> {
        // Prerequisites concept removed - all training steps are available by default
        // Users can start any training step regardless of other completed steps
        Ok(true)
    }

    /// Start a training session
    pub fn start_training_session(
        &self,
        user_id_param: uuid::Uuid,
        request: &crate::models::StartTrainingRequest,
    ) -> Result<crate::models::UserTrainingProgress, DatabaseError> {
        use crate::schema::user_training_progress;

        let mut conn = self.get_connection()?;

        // Create or update progress record
        let new_progress = crate::models::NewUserTrainingProgress {
            user_id: user_id_param,
            training_step_id: request.training_step_id,
            status: Some(crate::models::TrainingStatus::InProgress),
            instructor_id: request.instructor_id,
            started_at: Some(chrono::Utc::now()),
            notes: request.notes.clone(),
        };

        diesel::insert_into(user_training_progress::table)
            .values(&new_progress)
            .on_conflict((
                user_training_progress::user_id,
                user_training_progress::training_step_id,
            ))
            .do_update()
            .set((
                user_training_progress::status.eq(crate::models::TrainingStatus::InProgress),
                user_training_progress::instructor_id.eq(request.instructor_id),
                user_training_progress::started_at.eq(chrono::Utc::now()),
                user_training_progress::updated_at.eq(chrono::Utc::now()),
            ))
            .returning(crate::models::UserTrainingProgress::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Complete a training session
    pub fn complete_training_session(
        &self,
        user_id_param: uuid::Uuid,
        request: &crate::models::CompleteTrainingRequest,
    ) -> Result<crate::models::UserTrainingProgress, DatabaseError> {
        use crate::schema::user_training_progress;

        let mut conn = self.get_connection()?;

        let final_status = if request.passed {
            crate::models::TrainingStatus::Completed
        } else {
            crate::models::TrainingStatus::Failed
        };

        // One load, two values derived from it: how long the certification
        // lasts, and what documentation the trainee was agreeing to at the
        // moment they agreed.
        let step = self.get_training_step_by_id(request.training_step_id)?;

        let expires_at = if request.passed {
            step.as_ref().and_then(|s| s.calculate_expiry_date())
        } else {
            None
        };

        // Snapshotted on every completion that has a document, not only on a
        // self-attestation. training_steps.training_materials_url is mutable,
        // and a trainer signing somebody off against a written procedure has
        // exactly the same problem if the procedure is edited afterwards: the
        // record would silently come to mean something nobody agreed to.
        let acknowledged_materials_url =
            step.as_ref().and_then(|s| s.training_materials_url.clone());

        let res = diesel::update(
            user_training_progress::table
                .filter(user_training_progress::user_id.eq(user_id_param))
                .filter(user_training_progress::training_step_id.eq(request.training_step_id)),
        )
        .set((
            user_training_progress::status.eq(final_status),
            user_training_progress::completed_at.eq(chrono::Utc::now()),
            user_training_progress::expires_at.eq(expires_at),
            user_training_progress::assessment_score.eq(request.assessment_score),
            user_training_progress::notes.eq(&request.notes),
            user_training_progress::acknowledged_materials_url.eq(acknowledged_materials_url),
            user_training_progress::updated_at.eq(chrono::Utc::now()),
        ))
        .returning(crate::models::UserTrainingProgress::as_returning())
        .get_result(&mut conn)
        .map_err(DatabaseError::Diesel)?;
        Ok(res)
    }
}

// ==================== TRAINER ASSIGNMENT METHODS ====================

impl DatabaseManager {
    /// Assign a user as a trainer for a specific tool

    /// Get all active trainers for a specific tool

    /// Get a specific tool trainer assignment

    /// Check if a user is an active trainer for a specific tool

    /// Get training records with optional filters

    // ── ToolGuard ────────────────────────────────────────────────────────────

    /// Look up a device by its auth token.
    /// Returns (device_id, stored_hash) if found.
    ///
    /// #120 (#14): the column stores `SHA-256(token)`, not the token itself, so a
    /// database read (backup, dump, stray SELECT) no longer yields a working
    /// credential for every device. The presented plaintext is hashed here and
    /// the lookup is by hash -- still one indexed equality, so no scan.
    pub fn find_device_by_auth_token(
        &self,
        token: &str,
    ) -> Result<Option<(uuid::Uuid, String)>, DatabaseError> {
        use crate::schema::{space_device_auth, space_devices};

        let mut conn = self.get_connection()?;

        let token_hash = crate::tokens::hash_token(token);
        let result = space_device_auth::table
            .inner_join(space_devices::table)
            .filter(space_device_auth::auth_token.eq(token_hash))
            .filter(space_devices::deleted_at.is_null())
            .select((space_device_auth::device_id, space_device_auth::auth_token))
            .first::<(uuid::Uuid, String)>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;

        Ok(result)
    }

    /// Whether a device is bound to a specific tool through `tool_modules`.
    ///
    /// #120 (#14): a device's Bearer token authorizes tool operations only for
    /// the tools that device is actually wired to. This is the same binding that
    /// scopes the device's sync payload (#104), applied to actuation so a reader
    /// for one tool cannot energise another by presenting its own valid token.
    pub fn device_is_bound_to_tool(
        &self,
        device_id: uuid::Uuid,
        tool_id: uuid::Uuid,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::device_bindings;
        use diesel::dsl::exists;
        use diesel::select;

        let mut conn = self.get_connection()?;

        select(exists(
            device_bindings::table
                .filter(device_bindings::device_id.eq(device_id))
                // A tool's id is its resource id, so the tool_id param matches here.
                .filter(device_bindings::resource_id.eq(tool_id)),
        ))
        .get_result::<bool>(&mut conn)
        .map_err(DatabaseError::Diesel)
    }

    /// Whether a device is bound to a tool in a SPECIFIC role.
    ///
    /// #101 slice 6: metered billing needs more than "this device serves that
    /// tool" -- a billable report must come from the thing that actually switches
    /// the tool, so it demands the `power` role. This replaces the per-tool
    /// `external_api_key` that used to bind a charge to a tool: the binding
    /// provides the same per-tool scoping, and the device's secret is hashed at
    /// rest where the key was a plaintext column.
    pub fn device_is_bound_to_tool_in_role(
        &self,
        device_id: uuid::Uuid,
        tool_id: uuid::Uuid,
        role: &str,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::device_bindings;
        use diesel::dsl::exists;
        use diesel::select;

        let mut conn = self.get_connection()?;
        select(exists(
            device_bindings::table
                .filter(device_bindings::device_id.eq(device_id))
                .filter(device_bindings::resource_id.eq(tool_id))
                .filter(device_bindings::role.eq(role.to_string())),
        ))
        .get_result::<bool>(&mut conn)
        .map_err(DatabaseError::Diesel)
    }

    /// Whether `edge_id` coordinates a tool that `subject_id` is bound to, in
    /// any role (#170).
    ///
    /// The relay rule for an alive pulse. It deliberately asks for ANY role on
    /// the subject's side: liveness is not a claim about a circuit, so the
    /// reason `device_is_bound_to_tool_in_role` narrows the power relay to
    /// `power` does not apply -- and applying it anyway is what left a reader's
    /// silence unsatisfiable at the server.
    pub fn device_coordinates_device(
        &self,
        edge_id: uuid::Uuid,
        subject_id: uuid::Uuid,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::device_bindings;
        use diesel::dsl::exists;
        use diesel::select;

        let mut conn = self.get_connection()?;
        // Two statements rather than one nested subselect: diesel will not
        // nest a `device_bindings` subquery inside an `exists` over
        // `device_bindings` without an alias, and the repo has none.
        let coordinated = device_bindings::table
            .filter(device_bindings::device_id.eq(edge_id))
            .filter(device_bindings::role.eq(crate::models::binding_role::EDGE))
            .select(device_bindings::resource_id)
            .load::<uuid::Uuid>(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        if coordinated.is_empty() {
            return Ok(false);
        }
        select(exists(
            device_bindings::table
                .filter(device_bindings::device_id.eq(subject_id))
                .filter(device_bindings::resource_id.eq_any(coordinated)),
        ))
        .get_result::<bool>(&mut conn)
        .map_err(DatabaseError::Diesel)
    }

    /// The `kind` of a resource ("door" or "tool"), or `None` if there is no such
    /// resource. #101: a binding may name any resource, so the endpoint needs to
    /// know one exists without caring which subtype it is.
    pub fn resource_kind(&self, resource_id: uuid::Uuid) -> Result<Option<String>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        resources::table
            .filter(resources::id.eq(resource_id))
            .select(resources::kind)
            .first::<String>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// The device bound to this resource as its coordinator (role `edge`), or
    /// `None` if nothing is bound.
    ///
    /// #101: replaces `doors.edge_device_id`. A partial unique index guarantees at
    /// most one coordinator per resource, so there is no ambiguity to resolve here
    /// -- a second one could not be inserted.
    pub fn door_edge_device(
        &self,
        resource_id: uuid::Uuid,
    ) -> Result<Option<uuid::Uuid>, DatabaseError> {
        use crate::schema::device_bindings;

        let mut conn = self.get_connection()?;
        device_bindings::table
            .filter(device_bindings::resource_id.eq(resource_id))
            .filter(device_bindings::role.eq(crate::models::binding_role::EDGE))
            .select(device_bindings::device_id)
            .first::<uuid::Uuid>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Every `(device, resource)` binding on the site, for deciding which
    /// devices a change concerns without one query per device (#180).
    pub fn device_binding_pairs(&self) -> Result<Vec<(uuid::Uuid, uuid::Uuid)>, DatabaseError> {
        use crate::schema::device_bindings;

        let mut conn = self.get_connection()?;
        device_bindings::table
            .select((device_bindings::device_id, device_bindings::resource_id))
            .load::<(uuid::Uuid, uuid::Uuid)>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every resource's `kind`, for building a snapshot without one query per
    /// entry (#182).
    pub fn resource_kinds(&self) -> Result<Vec<(uuid::Uuid, String)>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        resources::table
            .select((resources::id, resources::kind))
            .load::<(uuid::Uuid, String)>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every resource's `(kind, session_profile)` (#182), for the wiring snapshot.
    pub fn resource_profiles(&self) -> Result<Vec<(uuid::Uuid, String, String)>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        resources::table
            .select((resources::id, resources::kind, resources::session_profile))
            .load::<(uuid::Uuid, String, String)>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every resource row (#228), for the administrator's wiring page.
    pub fn list_resources(&self) -> Result<Vec<crate::models::Resource>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        resources::table
            .select(crate::models::Resource::as_select())
            .order(resources::created_at.asc())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// The resources set to name their member on a yes (#228).
    pub fn identifying_resources(
        &self,
    ) -> Result<std::collections::HashSet<uuid::Uuid>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        Ok(resources::table
            .filter(resources::identify_member.eq(true))
            .select(resources::id)
            .load::<uuid::Uuid>(&mut conn)
            .map_err(DatabaseError::Diesel)?
            .into_iter()
            .collect())
    }

    /// The resources that require signed messages on the local broker (#249).
    pub fn signed_resources(&self) -> Result<std::collections::HashSet<uuid::Uuid>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        Ok(resources::table
            .filter(resources::require_signed.eq(true))
            .select(resources::id)
            .load::<uuid::Uuid>(&mut conn)
            .map_err(DatabaseError::Diesel)?
            .into_iter()
            .collect())
    }

    /// Require signed messages on the local broker for one resource, or stop
    /// requiring them (#249). Any kind.
    pub fn update_resource_require_signed(
        &self,
        resource_id: uuid::Uuid,
        require: bool,
    ) -> Result<Option<crate::models::Resource>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        diesel::update(resources::table.find(resource_id))
            .set((
                resources::require_signed.eq(require),
                resources::updated_at.eq(chrono::Utc::now()),
            ))
            .returning(crate::models::Resource::as_returning())
            .get_result(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Set what a resource does when no allow rule matches (#271).
    pub fn update_resource_default_effect(
        &self,
        resource_id: uuid::Uuid,
        effect: &str,
    ) -> Result<Option<crate::models::Resource>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        diesel::update(resources::table.find(resource_id))
            .set((
                resources::default_effect.eq(effect),
                resources::updated_at.eq(chrono::Utc::now()),
            ))
            .returning(crate::models::Resource::as_returning())
            .get_result(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// The resources a yes on signs the member in to an app (#241).
    pub fn signing_in_resources(
        &self,
    ) -> Result<std::collections::HashSet<uuid::Uuid>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        Ok(resources::table
            .filter(resources::sign_in_app.is_not_null())
            .select(resources::id)
            .load::<uuid::Uuid>(&mut conn)
            .map_err(DatabaseError::Diesel)?
            .into_iter()
            .collect())
    }

    /// Turn naming the member on or off for one resource (#228). The column's
    /// CHECK refuses it on anything but a tool; callers check the kind first so
    /// the refusal reads as a 400 and not as a database fault.
    pub fn update_resource_identify_member(
        &self,
        resource_id: uuid::Uuid,
        identify: bool,
    ) -> Result<Option<crate::models::Resource>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        diesel::update(resources::table.find(resource_id))
            .set((
                resources::identify_member.eq(identify),
                resources::updated_at.eq(chrono::Utc::now()),
            ))
            .returning(crate::models::Resource::as_returning())
            .get_result(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// The app a resource signs in to (#241), or none. The column's CHECK
    /// refuses an app on a resource that does not identify its member;
    /// callers check first so the refusal reads as a 400.
    pub fn update_resource_sign_in_app(
        &self,
        resource_id: uuid::Uuid,
        app: Option<uuid::Uuid>,
    ) -> Result<Option<crate::models::Resource>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        diesel::update(resources::table.find(resource_id))
            .set((
                resources::sign_in_app.eq(app),
                resources::updated_at.eq(chrono::Utc::now()),
            ))
            .returning(crate::models::Resource::as_returning())
            .get_result(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Who must also give a TOTP code at a card sign-in on a resource (#241).
    pub fn update_resource_second_factor(
        &self,
        resource_id: uuid::Uuid,
        factor: &str,
    ) -> Result<Option<crate::models::Resource>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        diesel::update(resources::table.find(resource_id))
            .set((
                resources::second_factor.eq(factor),
                resources::updated_at.eq(chrono::Utc::now()),
            ))
            .returning(crate::models::Resource::as_returning())
            .get_result(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// One resource row, or `None`.
    pub fn get_resource(
        &self,
        resource_id: uuid::Uuid,
    ) -> Result<Option<crate::models::Resource>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        resources::table
            .find(resource_id)
            .select(crate::models::Resource::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Open a session on a resource (#190), or return the one already open:
    /// a second badge at a room in use joins the session rather than failing
    /// the badge. The partial unique index is what makes "already open" a
    /// race-free fact rather than a read-then-insert.
    pub fn open_resource_session(
        &self,
        resource_id: uuid::Uuid,
        user_id: Option<uuid::Uuid>,
        device_id: Option<uuid::Uuid>,
    ) -> Result<crate::models::ResourceSession, DatabaseError> {
        use crate::schema::resource_sessions;

        let mut conn = self.get_connection()?;
        let inserted = diesel::insert_into(resource_sessions::table)
            .values(&crate::models::NewResourceSession {
                resource_id,
                user_id,
                device_id,
            })
            .returning(crate::models::ResourceSession::as_select())
            .get_result(&mut conn);
        match inserted {
            Ok(session) => Ok(session),
            Err(diesel::result::Error::DatabaseError(
                diesel::result::DatabaseErrorKind::UniqueViolation,
                _,
            )) => resource_sessions::table
                .filter(resource_sessions::resource_id.eq(resource_id))
                .filter(resource_sessions::closed_at.is_null())
                .select(crate::models::ResourceSession::as_select())
                .first(&mut conn)
                .map_err(DatabaseError::Diesel),
            Err(e) => Err(DatabaseError::Diesel(e)),
        }
    }

    /// Close a resource's open session (#190), saying who. `None` when none
    /// was open, which a late stop is allowed to find.
    pub fn close_resource_session(
        &self,
        resource_id: uuid::Uuid,
        by: &str,
    ) -> Result<Option<crate::models::ResourceSession>, DatabaseError> {
        use crate::schema::resource_sessions;

        let mut conn = self.get_connection()?;
        diesel::update(
            resource_sessions::table
                .filter(resource_sessions::resource_id.eq(resource_id))
                .filter(resource_sessions::closed_at.is_null()),
        )
        .set((
            resource_sessions::closed_at.eq(diesel::dsl::now),
            resource_sessions::closed_by.eq(by),
        ))
        .returning(crate::models::ResourceSession::as_select())
        .get_result(&mut conn)
        .optional()
        .map_err(DatabaseError::Diesel)
    }

    /// Every open resource session (#190), oldest first.
    pub fn open_resource_sessions(
        &self,
    ) -> Result<Vec<crate::models::ResourceSession>, DatabaseError> {
        use crate::schema::resource_sessions;

        let mut conn = self.get_connection()?;
        resource_sessions::table
            .filter(resource_sessions::closed_at.is_null())
            .order(resource_sessions::opened_at.asc())
            .select(crate::models::ResourceSession::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// `(id, username, full_name)` for the named users, for naming who holds
    /// a session without a join through a table that has no reason to know
    /// about sessions.
    pub fn user_names(
        &self,
        ids: &[uuid::Uuid],
    ) -> Result<Vec<(uuid::Uuid, String, String)>, DatabaseError> {
        use crate::schema::users::dsl::*;

        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut conn = self.get_connection()?;
        users
            .filter(id.eq_any(ids))
            .select((id, username, full_name))
            .load::<(uuid::Uuid, String, String)>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Set a resource's session profile (#182). `None` when no such resource.
    /// The caller validates the vocabulary; the CHECK constraint is the backstop.
    pub fn update_resource_session_profile(
        &self,
        resource_id: uuid::Uuid,
        profile: &str,
    ) -> Result<Option<crate::models::Resource>, DatabaseError> {
        use crate::schema::resources;

        let mut conn = self.get_connection()?;
        diesel::update(resources::table.find(resource_id))
            .set((
                resources::session_profile.eq(profile),
                resources::updated_at.eq(chrono::Utc::now()),
            ))
            .returning(crate::models::Resource::as_returning())
            .get_result(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// The strike profile of a door (#182): the pulse its latch is released for
    /// on a yes, and whether it is held for an open-access window. `None` when
    /// the door has no `strike` binding, in which case the caller uses the site
    /// default pulse and the hold is allowed.
    ///
    /// Several strike bindings on one resource (a room with two latches) share
    /// one pulse on the wire today: the earliest binding's. The hold is the
    /// conjunction -- an administrator who says one latch must not be held has
    /// said the door must not be, since the device holds what the snapshot tells
    /// it to and the snapshot is per door.
    pub fn door_strike(
        &self,
        resource_id: uuid::Uuid,
    ) -> Result<Option<StrikeProfile>, DatabaseError> {
        use crate::schema::device_bindings;

        let mut conn = self.get_connection()?;
        let rows = device_bindings::table
            .filter(device_bindings::resource_id.eq(resource_id))
            .filter(device_bindings::role.eq(crate::models::binding_role::STRIKE))
            .order(device_bindings::created_at.asc())
            .select((device_bindings::pulse_ms, device_bindings::hold_open_access))
            .load::<(i32, bool)>(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let first = match rows.first() {
            Some((pulse, _)) => *pulse,
            None => return Ok(None),
        };
        Ok(Some(StrikeProfile {
            pulse_ms: first,
            hold_open_access: rows.iter().all(|(_, hold)| *hold),
        }))
    }

    /// A device's declared `capabilities` blob, or `None` if no such device
    /// exists. #101: the source for role-vs-capability checks at bind time and for
    /// the firmware-enforcement descriptors that used to live on a binding's
    /// `params`.
    pub fn space_device_capabilities(
        &self,
        device_id: uuid::Uuid,
    ) -> Result<Option<serde_json::Value>, DatabaseError> {
        use crate::schema::space_devices;

        let mut conn = self.get_connection()?;
        space_devices::table
            .filter(space_devices::id.eq(device_id))
            // A soft-deleted device reads as absent, so a binding cannot name one.
            .filter(space_devices::deleted_at.is_null())
            .select(space_devices::capabilities)
            .first::<serde_json::Value>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// The device's command-channel HMAC key (unsealed), or `None` if it has
    /// none -- registered before #121, or minted without a cipher. #120 (#121):
    /// stored sealed at rest, opened here with the card cipher when the server
    /// needs to sign a command to, or verify an event from, this device.
    pub fn device_command_key(
        &self,
        device_id: uuid::Uuid,
        cipher: &css_lib::card_crypto::CardCipher,
    ) -> Result<Option<Vec<u8>>, DatabaseError> {
        use crate::schema::space_device_auth;
        let mut conn = self.get_connection()?;
        let row: Option<(Option<Vec<u8>>, Option<Vec<u8>>)> = space_device_auth::table
            .filter(space_device_auth::device_id.eq(device_id))
            .select((
                space_device_auth::command_key_sealed,
                space_device_auth::command_key_nonce,
            ))
            .first::<(Option<Vec<u8>>, Option<Vec<u8>>)>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;
        match row {
            Some((Some(sealed), Some(nonce))) => {
                let key = cipher
                    .open(&sealed, &nonce)
                    .map_err(|e| DatabaseError::Other(format!("open device command key: {e}")))?;
                Ok(Some(key.into_bytes()))
            }
            _ => Ok(None),
        }
    }

    /// Return the IDs of all non-deleted devices (for MQTT broadcast).
    pub fn list_approved_devices(&self) -> Result<Vec<uuid::Uuid>, DatabaseError> {
        use crate::schema::space_devices::dsl::*;

        let mut conn = self.get_connection()?;

        space_devices
            .filter(deleted_at.is_null())
            .select(id)
            .load::<uuid::Uuid>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// The allow-list for **one device**.
    ///
    /// Scoped by `tool_modules` binding (#104). It used to take a device id at
    /// the API layer, echo it into the response, and return every tool and
    /// every member's card value to whoever asked -- so one compromised reader
    /// yielded the card identifier of the entire membership plus the full
    /// authorization matrix.
    ///
    /// Deny by default, with no special case for any device kind: a device
    /// receives the tools it is bound to and the users authorized for those
    /// tools, and a device bound to nothing receives nothing. An edge that
    /// coordinates twenty tools has twenty bindings. That is more rows than
    /// inferring scope from a place or a device kind, and it is an explicit
    /// grant an administrator made rather than one the topology implied.
    pub fn get_toolguard_sync_data(
        &self,
        device_id: uuid::Uuid,
        profile_field: &str,
        metered_gate: Option<&crate::tool_billing::MeteredGate>,
        // Still needed after #108: legacy profile-field identifiers have no card
        // row with a stored wire digest, so they are digested on the fly below.
        // First-class cards use their stored digest and need no cipher here.
        cipher: Option<&css_lib::card_crypto::CardCipher>,
    ) -> Result<
        (
            // Each entry with the user it is for (#228). The id stays on the
            // server: only the resource policy sends it, and only for members
            // of a resource that identifies.
            Vec<(uuid::Uuid, crate::api::toolguard::ToolGuardSyncUser)>,
            Vec<crate::api::toolguard::ToolGuardSyncTool>,
        ),
        DatabaseError,
    > {
        use crate::api::toolguard::{ToolGuardSyncTool, ToolGuardSyncUser};
        use crate::schema::{tools, users};

        let mut conn = self.get_connection()?;

        // Load all users
        let all_users = users::table
            .select(crate::models::User::as_select())
            .load::<crate::models::User>(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        // Only the tools this device is bound to. Everything downstream narrows
        // from here: a user's authorized list is computed against these, and the
        // top-level tool list is built from those authorizations.
        let bound: Vec<uuid::Uuid> = {
            use crate::schema::device_bindings;
            // Joined to `tools` on purpose. This is the TOOLguard payload, and since
            // #101 a binding can name any resource -- a device that coordinates a
            // door has that door's id among its bindings. Filtering on device_id
            // alone would carry a door id into the tool authorization scope; it
            // matches no tool so nothing leaked, but the scope of a security-
            // relevant query should not depend on a downstream lookup failing.
            device_bindings::table
                .inner_join(tools::table.on(tools::id.eq(device_bindings::resource_id)))
                .filter(device_bindings::device_id.eq(device_id))
                .select(device_bindings::resource_id)
                .distinct()
                .load(&mut conn)
                .map_err(DatabaseError::Diesel)?
        };
        if bound.is_empty() {
            // Loud, because the deny-by-default answer and a misconfiguration
            // look identical from the device's side: an empty allow-list. The
            // device will refuse every card and report nothing wrong.
            tracing::warn!(
                "Device {} has no tool bindings, so its sync payload is \
                 empty and it will authorize nobody. Bind it to the tools it \
                 serves.",
                device_id
            );
        }
        let all_tools = tools::table
            .filter(tools::id.eq_any(&bound))
            .select(crate::models::Tool::as_select())
            .load::<crate::models::Tool>(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        // First-class active cards, grouped by user, loaded once. These are
        // unioned below with any legacy profile-field identifier(s) so both
        // schemes work during and after migration. Disabled/released cards are
        // excluded, so a revoked card never reaches an edge allow-list.
        let active_cards = user_cards::table
            .filter(user_cards::status.eq(CardStatus::Active))
            .select((user_cards::user_id, user_cards::code_wire_digest))
            .load::<(uuid::Uuid, Option<Vec<u8>>)>(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        // What a device will hold, resolved here rather than at the payload.
        //
        // The stored wire digest is the only thing a device matches on, and
        // with `user_cards.code` dropped (#108) it is the only thing left: a
        // card is sealed at issue and the drop migration refuses to run while
        // any row is unsealed, so every active card carries a digest here.
        // Falling back to the plaintext *code* was the disclosure this change
        // exists to end, and it is gone.
        let mut cards_by_user: std::collections::HashMap<uuid::Uuid, Vec<Vec<u8>>> =
            std::collections::HashMap::new();
        for (uid, stored) in active_cards {
            if let Some(d) = stored {
                cards_by_user.entry(uid).or_default().push(d);
            }
        }

        // #34: preload every (user, tool) tier rate once, so the per-tool
        // affordability filter below resolves the member's rate without an N+1.
        #[allow(clippy::type_complexity)]
        let tier_rates: std::collections::HashMap<
            (uuid::Uuid, uuid::Uuid),
            (
                Option<bigdecimal::BigDecimal>,
                Option<bigdecimal::BigDecimal>,
                Option<i32>,
            ),
        > = self
            .all_tier_rates()?
            .into_iter()
            .map(|(u, t, f, r, m)| ((u, t), (f, r, m)))
            .collect();

        let mut sync_users = Vec::new();
        // Track which tools appear in at least one user's authorized list
        let mut authorized_tool_ids_set: std::collections::HashSet<uuid::Uuid> =
            std::collections::HashSet::new();

        // Membership is an effective tier level at or above the lowest tier
        // carrying "member.access" -- the member tier, found by what it
        // carries rather than its name (#301). Precomputed once for the whole
        // roster to avoid a per-user query. No such tier: nobody is a member.
        let member_levels =
            self.effective_levels_for(&all_users.iter().map(|u| u.id).collect::<Vec<_>>())?;
        let active_level = {
            let graph = self.rbac();
            graph
                .lowest_tier_with("member.access")
                .and_then(|name| graph.level_of_name(&name))
                .unwrap_or(i16::MAX)
        };

        for user in &all_users {
            // The profile field may be either a scalar string (one identifier)
            // or an array of strings (many identifiers per user). Empty/missing
            // values are skipped.
            let mut identifiers: Vec<Vec<u8>> = Vec::new();
            let profile_values: Vec<String> = match user.profile.get(profile_field) {
                Some(v) if v.is_string() => v
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| vec![s.to_string()])
                    .unwrap_or_default(),
                Some(v) if v.is_array() => v
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|e| e.as_str())
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                            .collect()
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            // Legacy profile-field identifiers have no row to have been
            // backfilled, so they are digested here. There are few of them once
            // #33's first-class cards are in use, which is what keeps the slow
            // KDF off the hot path for the bulk of the membership.
            if let Some(c) = cipher {
                for v in &profile_values {
                    if let Ok(d) = c.wire_digest(v) {
                        if !identifiers.contains(&d) {
                            identifiers.push(d);
                        }
                    }
                }
            }

            // Union in the member's first-class active cards (deduped).
            if let Some(digests) = cards_by_user.get(&user.id) {
                for d in digests {
                    if !identifiers.contains(d) {
                        identifiers.push(d.clone());
                    }
                }
            }

            if identifiers.is_empty() {
                continue;
            }

            // Authorization is per-user, so compute it once and reuse across
            // every identifier this user exposes.
            //
            // Training is the first gate (unchanged). When tool billing is on, a
            // metered tool the member cannot currently afford (or, if required,
            // is not a member for) is additionally dropped here -- the per-user
            // affordability filter that makes edge-local actuation safe. Money is
            // never charged here; this only shapes the offered list. Available
            // balance is read once per user (not per tool).
            let metered_ctx = metered_gate.map(|g| {
                let available = self
                    .available_balance(user.id)
                    .unwrap_or_else(|_| bigdecimal::BigDecimal::from(0));
                let is_member = member_levels.get(&user.id).copied().unwrap_or(0) >= active_level;
                (g, available, is_member)
            });
            let mut authorized_tool_ids = Vec::new();
            for tool in &all_tools {
                let mut authorized =
                    self.user_is_authorized_for_tool(user.id, tool.id, tool.requires_training)?;

                if authorized {
                    if let Some((gate, available, is_member)) = &metered_ctx {
                        // #34: resolve this member's rate (their tier, else the
                        // tool default) from the preloaded map.
                        let (eflat, erate, emax) = match tier_rates.get(&(user.id, tool.id)) {
                            Some((f, r, m)) => {
                                (f.clone(), r.clone(), m.or(tool.usage_max_session_minutes))
                            }
                            None => (
                                tool.usage_flat_fee.clone(),
                                tool.usage_rate_per_min.clone(),
                                tool.usage_max_session_minutes,
                            ),
                        };
                        authorized =
                            gate.authorizes_rate(&eflat, &erate, emax, available, *is_member);
                    }
                }

                if authorized {
                    authorized_tool_ids.push(tool.id);
                    authorized_tool_ids_set.insert(tool.id);
                }
            }

            // A member authorized for nothing this device serves has no reason to
            // be in its payload, and their card value is exactly what must not
            // be there. Dropping them is the difference between scoping the
            // tools and scoping the exposure.
            if authorized_tool_ids.is_empty() {
                continue;
            }

            for digest in identifiers {
                sync_users.push((
                    user.id,
                    ToolGuardSyncUser {
                        profile_field_digest: hex::encode(digest),
                        full_name: user.full_name.clone(),
                        is_active: user.is_active,
                        authorized_tool_ids: authorized_tool_ids.clone(),
                    },
                ));
            }
        }

        // Build the top-level tools list from all tools that appear in any user's authorized set
        let sync_tools = all_tools
            .iter()
            .filter(|t| authorized_tool_ids_set.contains(&t.id))
            .map(|t| ToolGuardSyncTool {
                id: t.id,
                external_id: t.external_id.clone(),
                name: t.name.clone(),
                status: t.status.clone(),
                requires_online: metered_gate.map(|g| g.requires_online(t)).unwrap_or(false),
            })
            .collect();

        Ok((sync_users, sync_tools))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mask_password() {
        let url = "postgresql://user:password@localhost:5432/database";
        let masked = mask_password(url);
        assert!(masked.contains("***"));
        assert!(!masked.contains("password"));
    }

    #[test]
    fn test_mask_password_no_password() {
        let url = "postgresql://user@localhost:5432/database";
        let masked = mask_password(url);
        assert_eq!(url, masked);
    }

    #[test]
    fn test_database_config_url_construction() {
        let config = DatabaseConfig {
            host: "localhost".to_string(),
            port: 5432,
            database: "test_db".to_string(),
            username: "test_user".to_string(),
            password: "test_pass".to_string(),
            url: None,
            ..Default::default()
        };

        let url = config.get_url();
        assert_eq!(
            url,
            "postgresql://test_user:test_pass@localhost:5432/test_db"
        );
    }

    #[test]
    fn test_database_config_explicit_url() {
        let explicit_url = "postgresql://custom:url@example.com:1234/custom_db";
        let config = DatabaseConfig {
            url: Some(explicit_url.to_string()),
            ..Default::default()
        };

        let url = config.get_url();
        assert_eq!(url, explicit_url);
    }
}

// ---------------------------------------------------------------------------
// Webhook system
// ---------------------------------------------------------------------------

impl DatabaseManager {
    // --- Auth headers (reusable, write-only credentials) ------------------

    pub fn create_webhook_auth_header(
        &self,
        new_header: &crate::models::NewWebhookAuthHeader,
    ) -> Result<crate::models::WebhookAuthHeader, DatabaseError> {
        use crate::schema::webhook_auth_headers;
        let mut conn = self.get_connection()?;
        diesel::insert_into(webhook_auth_headers::table)
            .values(new_header)
            .returning(crate::models::WebhookAuthHeader::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_webhook_auth_headers(
        &self,
    ) -> Result<Vec<crate::models::WebhookAuthHeader>, DatabaseError> {
        use crate::schema::webhook_auth_headers::dsl::*;
        let mut conn = self.get_connection()?;
        webhook_auth_headers
            .order(created_at.desc())
            .select(crate::models::WebhookAuthHeader::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_webhook_auth_header(
        &self,
        header_id: uuid::Uuid,
    ) -> Result<crate::models::WebhookAuthHeader, DatabaseError> {
        use crate::schema::webhook_auth_headers::dsl::*;
        let mut conn = self.get_connection()?;
        webhook_auth_headers
            .find(header_id)
            .select(crate::models::WebhookAuthHeader::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn update_webhook_auth_header(
        &self,
        header_id: uuid::Uuid,
        changes: &crate::models::UpdateWebhookAuthHeader,
    ) -> Result<crate::models::WebhookAuthHeader, DatabaseError> {
        use crate::schema::webhook_auth_headers::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(webhook_auth_headers.find(header_id))
            .set(changes)
            .returning(crate::models::WebhookAuthHeader::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn delete_webhook_auth_header(
        &self,
        header_id: uuid::Uuid,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::webhook_auth_headers::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(webhook_auth_headers.find(header_id))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Number of webhooks currently referencing the given auth header.
    pub fn count_webhook_auth_header_usage(
        &self,
        header_id: uuid::Uuid,
    ) -> Result<i64, DatabaseError> {
        use crate::schema::webhook_auth_links::dsl::*;
        let mut conn = self.get_connection()?;
        webhook_auth_links
            .filter(auth_header_id.eq(header_id))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // --- Webhooks ---------------------------------------------------------

    /// Create a webhook together with its event subscriptions and auth links,
    /// in a single transaction.
    pub fn create_webhook(
        &self,
        new_webhook: &crate::models::NewWebhook,
        event_types: &[String],
        auth_header_ids: &[uuid::Uuid],
    ) -> Result<crate::models::Webhook, DatabaseError> {
        use crate::schema::{webhook_auth_links, webhook_event_subscriptions, webhooks};
        let mut conn = self.get_connection()?;

        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let webhook: crate::models::Webhook = diesel::insert_into(webhooks::table)
                .values(new_webhook)
                .returning(crate::models::Webhook::as_returning())
                .get_result(conn)?;

            let subs: Vec<crate::models::NewWebhookEventSubscription> = event_types
                .iter()
                .map(|et| crate::models::NewWebhookEventSubscription {
                    webhook_id: webhook.id,
                    event_type: et.clone(),
                })
                .collect();
            if !subs.is_empty() {
                diesel::insert_into(webhook_event_subscriptions::table)
                    .values(&subs)
                    .execute(conn)?;
            }

            let links: Vec<crate::models::NewWebhookAuthLink> = auth_header_ids
                .iter()
                .map(|hid| crate::models::NewWebhookAuthLink {
                    webhook_id: webhook.id,
                    auth_header_id: *hid,
                })
                .collect();
            if !links.is_empty() {
                diesel::insert_into(webhook_auth_links::table)
                    .values(&links)
                    .execute(conn)?;
            }

            Ok(webhook)
        })
        .map_err(DatabaseError::Diesel)
    }

    pub fn list_webhooks(&self) -> Result<Vec<crate::models::Webhook>, DatabaseError> {
        use crate::schema::webhooks::dsl::*;
        let mut conn = self.get_connection()?;
        webhooks
            .order(created_at.desc())
            .select(crate::models::Webhook::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_webhook(
        &self,
        webhook_id: uuid::Uuid,
    ) -> Result<crate::models::Webhook, DatabaseError> {
        use crate::schema::webhooks::dsl::*;
        let mut conn = self.get_connection()?;
        webhooks
            .find(webhook_id)
            .select(crate::models::Webhook::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Update webhook fields. When `event_types` / `auth_header_ids` are
    /// `Some`, the corresponding set is replaced wholesale.
    pub fn update_webhook(
        &self,
        webhook_id: uuid::Uuid,
        changes: &crate::models::UpdateWebhook,
        event_types: Option<&[String]>,
        auth_header_ids: Option<&[uuid::Uuid]>,
    ) -> Result<crate::models::Webhook, DatabaseError> {
        use crate::schema::{webhook_auth_links, webhook_event_subscriptions, webhooks};
        let mut conn = self.get_connection()?;

        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let webhook: crate::models::Webhook = diesel::update(webhooks::table.find(webhook_id))
                .set(changes)
                .returning(crate::models::Webhook::as_returning())
                .get_result(conn)?;

            if let Some(events) = event_types {
                diesel::delete(
                    webhook_event_subscriptions::table
                        .filter(webhook_event_subscriptions::webhook_id.eq(webhook_id)),
                )
                .execute(conn)?;
                let subs: Vec<crate::models::NewWebhookEventSubscription> = events
                    .iter()
                    .map(|et| crate::models::NewWebhookEventSubscription {
                        webhook_id,
                        event_type: et.clone(),
                    })
                    .collect();
                if !subs.is_empty() {
                    diesel::insert_into(webhook_event_subscriptions::table)
                        .values(&subs)
                        .execute(conn)?;
                }
            }

            if let Some(ids) = auth_header_ids {
                diesel::delete(
                    webhook_auth_links::table.filter(webhook_auth_links::webhook_id.eq(webhook_id)),
                )
                .execute(conn)?;
                let links: Vec<crate::models::NewWebhookAuthLink> = ids
                    .iter()
                    .map(|hid| crate::models::NewWebhookAuthLink {
                        webhook_id,
                        auth_header_id: *hid,
                    })
                    .collect();
                if !links.is_empty() {
                    diesel::insert_into(webhook_auth_links::table)
                        .values(&links)
                        .execute(conn)?;
                }
            }

            Ok(webhook)
        })
        .map_err(DatabaseError::Diesel)
    }

    pub fn delete_webhook(&self, webhook_id: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::webhooks::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(webhooks.find(webhook_id))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Event types a webhook is subscribed to.
    pub fn get_webhook_event_types(
        &self,
        webhook_id_arg: uuid::Uuid,
    ) -> Result<Vec<String>, DatabaseError> {
        use crate::schema::webhook_event_subscriptions::dsl::*;
        let mut conn = self.get_connection()?;
        webhook_event_subscriptions
            .filter(webhook_id.eq(webhook_id_arg))
            .select(event_type)
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// A webhook's class subscriptions (#87).
    pub fn get_webhook_class_subscriptions(
        &self,
        webhook_id_arg: uuid::Uuid,
    ) -> Result<Vec<crate::models::WebhookClassSubscription>, DatabaseError> {
        use crate::schema::webhook_class_subscriptions::dsl::*;
        let mut conn = self.get_connection()?;
        webhook_class_subscriptions
            .filter(webhook_id.eq(webhook_id_arg))
            .order(created_at.asc())
            .select(crate::models::WebhookClassSubscription::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Replace a webhook's class subscriptions (#87). `(category, min_severity)`
    /// pairs, already validated against the Rust vocabularies by the caller.
    pub fn replace_webhook_class_subscriptions(
        &self,
        webhook_id_arg: uuid::Uuid,
        subs: &[(Option<String>, String)],
    ) -> Result<(), DatabaseError> {
        use crate::schema::webhook_class_subscriptions;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::delete(
                webhook_class_subscriptions::table
                    .filter(webhook_class_subscriptions::webhook_id.eq(webhook_id_arg)),
            )
            .execute(conn)?;
            let rows: Vec<crate::models::NewWebhookClassSubscription> = subs
                .iter()
                .map(|(cat, sev)| crate::models::NewWebhookClassSubscription {
                    webhook_id: webhook_id_arg,
                    category: cat.clone(),
                    min_severity: sev.clone(),
                })
                .collect();
            if !rows.is_empty() {
                diesel::insert_into(webhook_class_subscriptions::table)
                    .values(&rows)
                    .execute(conn)?;
            }
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Enabled webhooks whose class subscriptions match an event of
    /// `category_arg` whose severity is one of `at_or_below` -- the caller
    /// passes every severity string at or below the event's, so the floor
    /// comparison stays in Rust's vocabulary rather than in SQL ordering.
    pub fn get_enabled_webhooks_for_class(
        &self,
        category_arg: &str,
        at_or_below: &[String],
    ) -> Result<Vec<crate::models::Webhook>, DatabaseError> {
        use crate::schema::{webhook_class_subscriptions, webhooks};
        let mut conn = self.get_connection()?;
        webhooks::table
            .inner_join(
                webhook_class_subscriptions::table
                    .on(webhook_class_subscriptions::webhook_id.eq(webhooks::id)),
            )
            .filter(webhooks::enabled.eq(true))
            .filter(
                webhook_class_subscriptions::category
                    .is_null()
                    .or(webhook_class_subscriptions::category.eq(category_arg)),
            )
            .filter(webhook_class_subscriptions::min_severity.eq_any(at_or_below))
            .select(crate::models::Webhook::as_select())
            .distinct()
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// IDs of auth headers linked to a webhook.
    pub fn get_webhook_auth_header_ids(
        &self,
        webhook_id_arg: uuid::Uuid,
    ) -> Result<Vec<uuid::Uuid>, DatabaseError> {
        use crate::schema::webhook_auth_links::dsl::*;
        let mut conn = self.get_connection()?;
        webhook_auth_links
            .filter(webhook_id.eq(webhook_id_arg))
            .select(auth_header_id)
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Full auth header rows (incl. secret values) for a webhook — used only
    /// by the dispatcher when building an outgoing request.
    pub fn get_webhook_auth_headers_for_dispatch(
        &self,
        webhook_id_arg: uuid::Uuid,
    ) -> Result<Vec<crate::models::WebhookAuthHeader>, DatabaseError> {
        use crate::schema::{webhook_auth_headers, webhook_auth_links};
        let mut conn = self.get_connection()?;
        webhook_auth_links::table
            .inner_join(
                webhook_auth_headers::table
                    .on(webhook_auth_links::auth_header_id.eq(webhook_auth_headers::id)),
            )
            .filter(webhook_auth_links::webhook_id.eq(webhook_id_arg))
            .select(crate::models::WebhookAuthHeader::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Enabled webhooks subscribed to a given event type.
    pub fn get_enabled_webhooks_for_event(
        &self,
        event_type_arg: &str,
    ) -> Result<Vec<crate::models::Webhook>, DatabaseError> {
        use crate::schema::{webhook_event_subscriptions, webhooks};
        let mut conn = self.get_connection()?;
        webhooks::table
            .inner_join(
                webhook_event_subscriptions::table
                    .on(webhook_event_subscriptions::webhook_id.eq(webhooks::id)),
            )
            .filter(webhooks::enabled.eq(true))
            .filter(webhook_event_subscriptions::event_type.eq(event_type_arg))
            .select(crate::models::Webhook::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // --- Deliveries -------------------------------------------------------

    pub fn record_webhook_delivery(
        &self,
        delivery: &crate::models::NewWebhookDelivery,
    ) -> Result<crate::models::WebhookDelivery, DatabaseError> {
        use crate::schema::webhook_deliveries;
        let mut conn = self.get_connection()?;
        diesel::insert_into(webhook_deliveries::table)
            .values(delivery)
            .returning(crate::models::WebhookDelivery::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_webhook_deliveries(
        &self,
        webhook_id_filter: Option<uuid::Uuid>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<crate::models::WebhookDelivery>, DatabaseError> {
        use crate::schema::webhook_deliveries::dsl::*;
        let mut conn = self.get_connection()?;
        let mut query = webhook_deliveries.order(created_at.desc()).into_boxed();
        if let Some(wid) = webhook_id_filter {
            query = query.filter(webhook_id.eq(wid));
        }
        query
            .limit(limit)
            .offset(offset)
            .select(crate::models::WebhookDelivery::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }
}

// ---------------------------------------------------------------------------
// MFA system
// ---------------------------------------------------------------------------

impl DatabaseManager {
    // --- TOTP ------------------------------------------------------------
    //
    // #118: several authenticators per user. A row with `confirmed_at` NULL
    // is a setup in progress; login tries every confirmed row, and each row
    // keeps its own replay watermark.

    /// Every TOTP row a user has, confirmed first, then oldest first.
    pub fn list_user_totp(
        &self,
        uid: uuid::Uuid,
    ) -> Result<Vec<crate::models::UserMfaTotp>, DatabaseError> {
        use crate::schema::user_mfa_totp::dsl::*;
        let mut conn = self.get_connection()?;
        user_mfa_totp
            .filter(user_id.eq(uid))
            .order((confirmed_at.is_not_null().desc(), created_at.asc()))
            .select(crate::models::UserMfaTotp::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Begin a TOTP setup: insert a NEW unconfirmed row for the secret and
    /// drop any earlier unconfirmed row the user had (one setup in flight).
    /// Confirmed rows are never touched -- this is the #120/#9 guarantee
    /// (an abandoned or hijacked setup cannot destroy a live factor) with
    /// the pending-secret column replaced by the row itself.
    pub fn begin_totp_setup(
        &self,
        uid: uuid::Uuid,
        new_secret_base32: &str,
        new_label: &str,
    ) -> Result<crate::models::UserMfaTotp, DatabaseError> {
        use crate::schema::user_mfa_totp::dsl::*;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::delete(
                user_mfa_totp
                    .filter(user_id.eq(uid))
                    .filter(confirmed_at.is_null()),
            )
            .execute(conn)?;
            diesel::insert_into(user_mfa_totp)
                .values(crate::models::NewUserMfaTotp {
                    user_id: uid,
                    secret_base32: new_secret_base32.to_string(),
                    label: new_label.to_string(),
                })
                .returning(crate::models::UserMfaTotp::as_returning())
                .get_result(conn)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Confirm one row (#120/#9, #120/#12). `last_used_step` resets to NULL:
    /// the replay watermark tracks *login* steps, and a freshly confirmed
    /// factor has consumed none. Scoped to the user so a row id cannot confirm
    /// another account's setup.
    pub fn finalize_totp_confirmation(
        &self,
        uid: uuid::Uuid,
        totp_id: uuid::Uuid,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_mfa_totp::dsl::*;
        let mut conn = self.get_connection()?;
        let affected = diesel::update(user_mfa_totp.filter(user_id.eq(uid)).filter(id.eq(totp_id)))
            .set((
                confirmed_at.eq(Some(chrono::Utc::now())),
                last_used_step.eq(None::<i64>),
                updated_at.eq(chrono::Utc::now()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }
        Ok(())
    }

    /// Advance ONE authenticator's replay watermark after a login verify
    /// (#120/#12). Reads the row count so a vanished row is a NotFound, not a
    /// silent success.
    pub fn update_totp_last_used_step(
        &self,
        totp_id: uuid::Uuid,
        step: i64,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_mfa_totp::dsl::*;
        let mut conn = self.get_connection()?;
        let affected = diesel::update(user_mfa_totp.filter(id.eq(totp_id)))
            .set((
                last_used_step.eq(Some(step)),
                updated_at.eq(chrono::Utc::now()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }
        Ok(())
    }

    /// Remove one authenticator (scoped to the user). Zero rows is NotFound.
    pub fn delete_user_totp(
        &self,
        uid: uuid::Uuid,
        totp_id: uuid::Uuid,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_mfa_totp::dsl::*;
        let mut conn = self.get_connection()?;
        let affected = diesel::delete(user_mfa_totp.filter(user_id.eq(uid)).filter(id.eq(totp_id)))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }
        Ok(())
    }

    // --- WebAuthn --------------------------------------------------------

    pub fn list_user_webauthn(
        &self,
        uid: uuid::Uuid,
    ) -> Result<Vec<crate::models::UserMfaWebauthn>, DatabaseError> {
        use crate::schema::user_mfa_webauthn::dsl::*;
        let mut conn = self.get_connection()?;
        user_mfa_webauthn
            .filter(user_id.eq(uid))
            .order(created_at.desc())
            .select(crate::models::UserMfaWebauthn::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn insert_user_webauthn(
        &self,
        new_row: &crate::models::NewUserMfaWebauthn,
    ) -> Result<crate::models::UserMfaWebauthn, DatabaseError> {
        use crate::schema::user_mfa_webauthn;
        let mut conn = self.get_connection()?;
        diesel::insert_into(user_mfa_webauthn::table)
            .values(new_row)
            .returning(crate::models::UserMfaWebauthn::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Delete one of a user's WebAuthn credentials by row id.
    pub fn delete_user_webauthn(
        &self,
        uid: uuid::Uuid,
        row_id: uuid::Uuid,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::user_mfa_webauthn::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(
            user_mfa_webauthn
                .filter(id.eq(row_id))
                .filter(user_id.eq(uid)),
        )
        .execute(&mut conn)
        .map_err(DatabaseError::Diesel)
    }

    pub fn touch_user_webauthn_last_used(
        &self,
        uid: uuid::Uuid,
        cred_id_bytes: &[u8],
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_mfa_webauthn::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(
            user_mfa_webauthn
                .filter(user_id.eq(uid))
                .filter(credential_id.eq(cred_id_bytes)),
        )
        .set(last_used_at.eq(Some(chrono::Utc::now())))
        .execute(&mut conn)
        .map_err(DatabaseError::Diesel)?;
        Ok(())
    }

    // --- Recovery codes --------------------------------------------------

    pub fn replace_user_recovery_codes(
        &self,
        uid: uuid::Uuid,
        hashes: Vec<String>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_mfa_recovery_codes::dsl::*;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::delete(user_mfa_recovery_codes.filter(user_id.eq(uid))).execute(conn)?;
            let rows: Vec<crate::models::NewUserMfaRecoveryCode> = hashes
                .into_iter()
                .map(|h| crate::models::NewUserMfaRecoveryCode {
                    user_id: uid,
                    code_hash: h,
                })
                .collect();
            if !rows.is_empty() {
                diesel::insert_into(user_mfa_recovery_codes)
                    .values(&rows)
                    .execute(conn)?;
            }
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Unused recovery codes for the user. Caller hashes-and-compares.
    pub fn list_unused_recovery_codes(
        &self,
        uid: uuid::Uuid,
    ) -> Result<Vec<crate::models::UserMfaRecoveryCode>, DatabaseError> {
        use crate::schema::user_mfa_recovery_codes::dsl::*;
        let mut conn = self.get_connection()?;
        user_mfa_recovery_codes
            .filter(user_id.eq(uid))
            .filter(used_at.is_null())
            .select(crate::models::UserMfaRecoveryCode::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn mark_recovery_code_used(&self, code_id: uuid::Uuid) -> Result<(), DatabaseError> {
        use crate::schema::user_mfa_recovery_codes::dsl::*;
        let mut conn = self.get_connection()?;
        // #120/H8: compare-and-set, not a bare id match. The `used_at IS NULL`
        // filter makes consuming a code atomic: two concurrent logins presenting
        // the same code both list it as unused and both reach here, but only the
        // first UPDATE matches (affected == 1). The loser matches zero rows and
        // is rejected, so a single code cannot authenticate twice. Without the
        // filter both UPDATEs matched by id and both succeeded. The row count is
        // the answer, not a detail to discard.
        let affected = diesel::update(
            user_mfa_recovery_codes
                .filter(id.eq(code_id))
                .filter(used_at.is_null()),
        )
        .set(used_at.eq(Some(chrono::Utc::now())))
        .execute(&mut conn)
        .map_err(DatabaseError::Diesel)?;
        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }

        Ok(())
    }

    pub fn count_unused_recovery_codes(&self, uid: uuid::Uuid) -> Result<i64, DatabaseError> {
        use crate::schema::user_mfa_recovery_codes::dsl::*;
        let mut conn = self.get_connection()?;
        user_mfa_recovery_codes
            .filter(user_id.eq(uid))
            .filter(used_at.is_null())
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // --- account tokens: password reset and email confirmation -----------
    //
    // Both flows keep the same shape, and both consume their token with a
    // single filtered UPDATE rather than a read followed by a write. The
    // reasoning is the one recorded at api/devices.rs:229-247, where a
    // check-then-claim let one device invite mint two devices: between the
    // SELECT that finds the row unused and the UPDATE that spends it, another
    // request can do the same. Here the consequence is worse than a duplicate
    // device -- two concurrent requests could each set a different password
    // from one emailed link, and only one of the two people would know which
    // won.
    //
    // The expiry check is inside the statement for the same reason. A
    // preceding `if row.expires_at > now` is a race with the clock as well as
    // with other writers.

    /// Store a reset token, invalidating any the user already had.
    ///
    /// Old tokens are spent rather than deleted, so a reset that was requested
    /// twice leaves a trail of both. Invalidating them keeps at most one live
    /// credential per account, and makes "I clicked the older email" fail
    /// cleanly instead of succeeding confusingly.
    pub fn create_password_reset_token(
        &self,
        uid: uuid::Uuid,
        hash: String,
        expiry: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::password_reset_tokens::dsl::*;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::update(
                password_reset_tokens
                    .filter(user_id.eq(uid))
                    .filter(used_at.is_null()),
            )
            .set(used_at.eq(Some(chrono::Utc::now())))
            .execute(conn)?;

            diesel::insert_into(password_reset_tokens)
                .values(crate::models::NewPasswordResetToken {
                    user_id: uid,
                    token_hash: hash,
                    expires_at: expiry,
                })
                .execute(conn)?;
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Spend a reset token, returning the user it belonged to.
    ///
    /// `Ok(None)` covers unknown, expired and already-spent alike -- the caller
    /// must not distinguish them for the requester, and there is nothing useful
    /// it could do differently.
    pub fn claim_password_reset_token(
        &self,
        hash: &str,
    ) -> Result<Option<uuid::Uuid>, DatabaseError> {
        use crate::schema::password_reset_tokens::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(
            password_reset_tokens
                .filter(token_hash.eq(hash))
                .filter(used_at.is_null())
                .filter(expires_at.gt(chrono::Utc::now())),
        )
        .set(used_at.eq(Some(chrono::Utc::now())))
        .returning(user_id)
        .get_result::<uuid::Uuid>(&mut conn)
        .optional()
        .map_err(DatabaseError::Diesel)
    }

    /// Store an email confirmation token for one address, invalidating any
    /// live token the user already had FOR THAT ADDRESS (#118: a pending
    /// confirmation of a secondary must not cancel the primary's, or vice
    /// versa). `email_id` of `None` means the primary address.
    pub fn create_email_verification_token(
        &self,
        uid: uuid::Uuid,
        email_id: Option<uuid::Uuid>,
        hash: String,
        expiry: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::email_verification_tokens::dsl::*;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::update(
                email_verification_tokens
                    .filter(user_id.eq(uid))
                    .filter(user_email_id.is_not_distinct_from(email_id))
                    .filter(used_at.is_null()),
            )
            .set(used_at.eq(Some(chrono::Utc::now())))
            .execute(conn)?;

            diesel::insert_into(email_verification_tokens)
                .values(crate::models::NewEmailVerificationToken {
                    user_id: uid,
                    token_hash: hash,
                    expires_at: expiry,
                    user_email_id: email_id,
                })
                .execute(conn)?;
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Spend an email confirmation token, returning the user it belonged to
    /// and the address row it confirms (`None` = that user's primary).
    pub fn claim_email_verification_token(
        &self,
        hash: &str,
    ) -> Result<Option<(uuid::Uuid, Option<uuid::Uuid>)>, DatabaseError> {
        use crate::schema::email_verification_tokens::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(
            email_verification_tokens
                .filter(token_hash.eq(hash))
                .filter(used_at.is_null())
                .filter(expires_at.gt(chrono::Utc::now())),
        )
        .set(used_at.eq(Some(chrono::Utc::now())))
        .returning((user_id, user_email_id))
        .get_result::<(uuid::Uuid, Option<uuid::Uuid>)>(&mut conn)
        .optional()
        .map_err(DatabaseError::Diesel)
    }

    /// Record that one of a user's addresses has been confirmed. `email_id` of
    /// `None` confirms the primary (a token issued before #118 names no row).
    /// The mirror trigger carries a primary's confirmation onto
    /// `users.email_verified_at`.
    ///
    /// Idempotent by construction: confirming twice is not an error, and the
    /// second call simply refreshes the timestamp.
    pub fn mark_email_verified(
        &self,
        uid: uuid::Uuid,
        email_id: Option<uuid::Uuid>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_emails::dsl::*;
        let mut conn = self.get_connection()?;
        let now = Some(chrono::Utc::now());
        let affected = match email_id {
            Some(eid) => diesel::update(user_emails.filter(user_id.eq(uid)).filter(id.eq(eid)))
                .set(verified_at.eq(now))
                .execute(&mut conn),
            None => diesel::update(
                user_emails
                    .filter(user_id.eq(uid))
                    .filter(is_primary.eq(true)),
            )
            .set(verified_at.eq(now))
            .execute(&mut conn),
        }
        .map_err(DatabaseError::Diesel)?;

        if affected == 0 {
            // Reported rather than discarded, per
            // checks/tests/writes_report_what_they_changed.rs: a confirmation
            // that updated nothing means the account went away between claiming
            // the token and writing the result, and silently returning Ok would
            // leave the address unconfirmed with the token already spent.
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }
        Ok(())
    }

    /// Set (or clear) a member's mailing-list opt-out timestamp.
    ///
    /// `Some(ts)` records an explicit opt-out; `None` clears it back to
    /// subscribed-by-default. A dedicated setter rather than a field on
    /// `UpdateUser` because the column must be settable to NULL, which the
    /// skip-on-None changeset cannot express. Reports NotFound when it changed
    /// nothing, per writes_report_what_they_changed.
    pub fn set_mailing_list_opt_out(
        &self,
        uid: uuid::Uuid,
        opt_out_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::users::dsl::*;
        let mut conn = self.get_connection()?;
        let affected = diesel::update(users.filter(id.eq(uid)))
            .set((
                mailing_list_opt_out_at.eq(opt_out_at),
                updated_at.eq(chrono::Utc::now().naive_utc()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }
        Ok(())
    }

    /// Emails of every member who should be on the mailing list: active, with a
    /// verified address, and not opted out. This is the reconciler's notion of
    /// "intended subscribed" -- the set Groups.io is made to mirror.
    pub fn list_mailing_list_intended(&self) -> Result<Vec<String>, DatabaseError> {
        use crate::schema::users::dsl::*;
        let mut conn = self.get_connection()?;
        users
            .filter(is_active.eq(true))
            .filter(email_verified_at.is_not_null())
            .filter(mailing_list_opt_out_at.is_null())
            .select(email)
            .load::<String>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Record one Groups.io reconciliation pass.
    pub fn record_groupsio_sync_run(
        &self,
        run: &crate::models::NewGroupsioSyncRun,
    ) -> Result<crate::models::GroupsioSyncRun, DatabaseError> {
        use crate::schema::groupsio_sync_runs;
        let mut conn = self.get_connection()?;
        diesel::insert_into(groupsio_sync_runs::table)
            .values(run)
            .returning(crate::models::GroupsioSyncRun::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// The most recent reconciliation passes, newest first.
    pub fn latest_groupsio_sync_runs(
        &self,
        limit: i64,
    ) -> Result<Vec<crate::models::GroupsioSyncRun>, DatabaseError> {
        use crate::schema::groupsio_sync_runs::dsl::*;
        let mut conn = self.get_connection()?;
        groupsio_sync_runs
            .order(started_at.desc())
            .limit(limit)
            .select(crate::models::GroupsioSyncRun::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // --- membership dues ledger ------------------------------------------

    /// Insert one ledger entry.
    pub fn insert_ledger_entry(
        &self,
        entry: &crate::models::NewMembershipLedgerEntry,
    ) -> Result<crate::models::MembershipLedgerEntry, DatabaseError> {
        use crate::schema::membership_ledger;
        let mut conn = self.get_connection()?;
        diesel::insert_into(membership_ledger::table)
            .values(entry)
            .returning(crate::models::MembershipLedgerEntry::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Whether a ledger entry already exists for a Stripe reference id. The
    /// second oracle for webhook idempotency, alongside the partial unique index:
    /// callers check this before inserting so a redelivered event is a no-op
    /// rather than a unique-violation error to swallow.
    pub fn ledger_entry_exists_for_reference(
        &self,
        reference: &str,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::membership_ledger::dsl::*;
        let mut conn = self.get_connection()?;
        let n: i64 = membership_ledger
            .filter(external_reference.eq(reference))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(n > 0)
    }

    /// A member's current balance: the sum of their ledger amounts, or zero if
    /// they have none. The single source of truth for entitlement -- there is no
    /// cached balance column to drift from this.
    ///
    /// Summed in Rust rather than with `diesel::dsl::sum`: that name is an
    /// ambiguous glob re-export in diesel 2.3 (a `sum` type alias and a `sum`
    /// function both land in `dsl`), which is a hard error under
    /// `deny(future_incompatible)`. A member's ledger is small, so loading the
    /// amounts and folding them is cheap and unambiguous.
    pub fn user_balance(&self, uid: uuid::Uuid) -> Result<bigdecimal::BigDecimal, DatabaseError> {
        use crate::schema::membership_ledger::dsl::*;
        let mut conn = self.get_connection()?;
        let amounts: Vec<bigdecimal::BigDecimal> = membership_ledger
            .filter(user_id.eq(uid))
            .select(amount)
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(amounts
            .into_iter()
            .fold(bigdecimal::BigDecimal::from(0), |acc, a| acc + a))
    }

    /// A member's ledger, newest first, for the admin drill-down.
    pub fn list_user_ledger(
        &self,
        uid: uuid::Uuid,
        limit: i64,
    ) -> Result<Vec<crate::models::MembershipLedgerEntry>, DatabaseError> {
        use crate::schema::membership_ledger::dsl::*;
        let mut conn = self.get_connection()?;
        membership_ledger
            .filter(user_id.eq(uid))
            .order(occurred_at.desc())
            .limit(limit)
            .select(crate::models::MembershipLedgerEntry::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// How many active users have administrator access. The last-admin guard
    /// reads this before a billing-driven demotion: an admin whose lapse would
    /// take the count to zero is never demoted.
    ///
    /// "Admin" is no longer the `users.role == Admin` enum value but *effective*
    /// authority: an active user any of whose assigned roles grants `admin.access`
    /// through inheritance. Resolving that is the resolver's job, so this loads
    /// the active users' role assignments in one join and expands them against
    /// the cached graph. The join runs in SQL; the inheritance closure (which SQL
    /// cannot express without a recursive CTE) runs in Rust over a small set.
    pub fn count_active_admins(&self) -> Result<i64, DatabaseError> {
        use crate::schema::{user_roles, users};
        let mut conn = self.get_connection()?;
        // Two single-table reads rather than a join (the RBAC tables are not
        // registered for cross-table queries): the active user ids, and every
        // role assignment, grouped and expanded in Rust over the cached graph.
        let active: std::collections::HashSet<uuid::Uuid> = users::table
            .filter(users::is_active.eq(true))
            .select(users::id)
            .load::<uuid::Uuid>(&mut conn)
            .map_err(DatabaseError::Diesel)?
            .into_iter()
            .collect();
        let assignments: Vec<(uuid::Uuid, uuid::Uuid)> = user_roles::table
            .select((user_roles::user_id, user_roles::role_id))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        let mut by_user: std::collections::HashMap<uuid::Uuid, Vec<uuid::Uuid>> =
            std::collections::HashMap::new();
        for (uid, role_id) in assignments {
            if active.contains(&uid) {
                by_user.entry(uid).or_default().push(role_id);
            }
        }

        let graph = self.rbac();
        Ok(by_user
            .values()
            .filter(|role_ids| graph.has_permission(role_ids, "admin.access"))
            .count() as i64)
    }

    // ── Membership plans (#270) ─────────────────────────────────────────────

    /// The default plan: the one `[membership]` describes, and the one a user
    /// with no plan of their own is on. The migration creates it and nothing
    /// can delete or archive it, so its absence is a broken database.
    pub fn default_membership_plan(&self) -> Result<crate::models::MembershipPlan, DatabaseError> {
        use crate::schema::membership_plans::dsl::*;
        let mut conn = self.get_connection()?;
        membership_plans
            .filter(is_default.eq(true))
            .select(crate::models::MembershipPlan::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// One plan by id.
    pub fn membership_plan(
        &self,
        plan_id: uuid::Uuid,
    ) -> Result<Option<crate::models::MembershipPlan>, DatabaseError> {
        use crate::schema::membership_plans::dsl::*;
        let mut conn = self.get_connection()?;
        membership_plans
            .filter(id.eq(plan_id))
            .select(crate::models::MembershipPlan::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// The plan a user is on: their own, or the default when they have none.
    pub fn membership_plan_of(
        &self,
        plan_id: Option<uuid::Uuid>,
    ) -> Result<crate::models::MembershipPlan, DatabaseError> {
        if let Some(pid) = plan_id {
            if let Some(plan) = self.membership_plan(pid)? {
                return Ok(plan);
            }
        }
        self.default_membership_plan()
    }

    /// Every plan, the default first, then by name.
    pub fn list_membership_plans(
        &self,
    ) -> Result<Vec<crate::models::MembershipPlan>, DatabaseError> {
        use crate::schema::membership_plans::dsl::*;
        let mut conn = self.get_connection()?;
        membership_plans
            .order((is_default.desc(), name.asc()))
            .select(crate::models::MembershipPlan::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// `(plan, is enrolled)` for every user who is on a plan of their own or
    /// enrolled in dues, for the per-plan counts. A `None` plan is the default.
    pub fn membership_plan_population(
        &self,
    ) -> Result<Vec<(Option<uuid::Uuid>, bool)>, DatabaseError> {
        use crate::schema::users::dsl::*;
        let mut conn = self.get_connection()?;
        let rows: Vec<(Option<uuid::Uuid>, Option<chrono::DateTime<chrono::Utc>>)> = users
            .filter(
                membership_plan_id
                    .is_not_null()
                    .or(membership_next_due_at.is_not_null()),
            )
            .select((membership_plan_id, membership_next_due_at))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(rows.into_iter().map(|(p, d)| (p, d.is_some())).collect())
    }

    pub fn create_membership_plan(
        &self,
        new: &crate::models::NewMembershipPlan,
    ) -> Result<crate::models::MembershipPlan, DatabaseError> {
        use crate::schema::membership_plans::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::insert_into(membership_plans)
            .values(new)
            .returning(crate::models::MembershipPlan::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Apply an edit; `None` when there is no such plan.
    pub fn update_membership_plan(
        &self,
        plan_id: uuid::Uuid,
        changes: &crate::models::UpdateMembershipPlan,
    ) -> Result<Option<crate::models::MembershipPlan>, DatabaseError> {
        use crate::schema::membership_plans::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(membership_plans.filter(id.eq(plan_id)))
            .set((changes, updated_at.eq(chrono::Utc::now())))
            .returning(crate::models::MembershipPlan::as_returning())
            .get_result(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Archive (`Some(now)`) or restore (`None`) a plan. The default cannot be
    /// archived: the caller refuses it, and a CHECK refuses it again.
    pub fn set_membership_plan_archived(
        &self,
        plan_id: uuid::Uuid,
        when: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<Option<crate::models::MembershipPlan>, DatabaseError> {
        use crate::schema::membership_plans::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(membership_plans.filter(id.eq(plan_id)))
            .set((archived_at.eq(when), updated_at.eq(chrono::Utc::now())))
            .returning(crate::models::MembershipPlan::as_returning())
            .get_result(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Delete a plan nobody is on. A plan with members is refused by the
    /// foreign key (`ON DELETE RESTRICT`), which surfaces as a database error
    /// the caller has already ruled out by counting. Returns rows deleted.
    pub fn delete_membership_plan(&self, plan_id: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::membership_plans::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(
            membership_plans
                .filter(id.eq(plan_id))
                .filter(is_default.eq(false)),
        )
        .execute(&mut conn)
        .map_err(DatabaseError::Diesel)
    }

    /// How many users are on this plan by name (not the default's NULL).
    pub fn count_users_on_membership_plan(
        &self,
        plan_id: uuid::Uuid,
    ) -> Result<i64, DatabaseError> {
        use crate::schema::users::dsl::*;
        let mut conn = self.get_connection()?;
        users
            .filter(membership_plan_id.eq(plan_id))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // ----- standing by plan (#274) -----

    /// Every account as `(user, plan, enrolled)`; no plan is the default.
    pub fn membership_members(
        &self,
    ) -> Result<Vec<(uuid::Uuid, Option<uuid::Uuid>, bool)>, DatabaseError> {
        use crate::schema::users::dsl::*;
        let mut conn = self.get_connection()?;
        let rows: Vec<(
            uuid::Uuid,
            Option<uuid::Uuid>,
            Option<chrono::DateTime<chrono::Utc>>,
        )> = users
            .select((id, membership_plan_id, membership_next_due_at))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(rows
            .into_iter()
            .map(|(u, p, d)| (u, p, d.is_some()))
            .collect())
    }

    /// The users the ledger has ever charged dues: everyone who has been a
    /// paying member, whether or not they still are.
    pub fn users_ever_charged_dues(
        &self,
    ) -> Result<std::collections::HashSet<uuid::Uuid>, DatabaseError> {
        // Raw SQL: the `ledger_entry_type` SQL type has no `QueryId`, so a
        // Diesel filter cannot bind it, and loading every row to filter here
        // would read the whole ledger for a set of members.
        #[derive(diesel::QueryableByName)]
        struct Row {
            #[diesel(sql_type = diesel::sql_types::Uuid)]
            user_id: uuid::Uuid,
        }
        let mut conn = self.get_connection()?;
        let rows: Vec<Row> = diesel::sql_query(
            "SELECT DISTINCT user_id FROM membership_ledger WHERE entry_type = 'dues_charge'",
        )
        .load(&mut conn)
        .map_err(DatabaseError::Diesel)?;
        Ok(rows.into_iter().map(|r| r.user_id).collect())
    }

    /// Every override that has not been revoked, whoever's it is.
    pub fn all_live_dues_overrides(
        &self,
    ) -> Result<Vec<crate::models::MembershipDuesOverride>, DatabaseError> {
        use crate::schema::membership_dues_overrides::dsl::*;
        let mut conn = self.get_connection()?;
        membership_dues_overrides
            .filter(revoked_at.is_null())
            .select(crate::models::MembershipDuesOverride::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // ----- Stripe prices of plans (#273) -----

    /// Every recorded price as `(price id, plan id, is checkout)`. The
    /// configured `stripe.price_id` is not a row: see `membership_prices`.
    pub fn membership_plan_price_rows(
        &self,
    ) -> Result<Vec<(String, uuid::Uuid, bool)>, DatabaseError> {
        use crate::schema::membership_plan_prices::dsl::*;
        let mut conn = self.get_connection()?;
        membership_plan_prices
            .order(created_at.asc())
            .select((price_id, plan_id, is_checkout))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Replace a plan's recorded prices with `prices`, `checkout` marking the
    /// one new checkouts sell. One transaction: the set is never half-written.
    /// A price another plan holds is refused by the primary key.
    pub fn replace_membership_plan_prices(
        &self,
        plan: uuid::Uuid,
        prices: &[String],
        checkout: Option<&str>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::membership_plan_prices::dsl::*;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::delete(membership_plan_prices.filter(plan_id.eq(plan))).execute(conn)?;
            for p in prices {
                diesel::insert_into(membership_plan_prices)
                    .values((
                        price_id.eq(p),
                        plan_id.eq(plan),
                        is_checkout.eq(checkout == Some(p.as_str())),
                    ))
                    .execute(conn)?;
            }
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    // ----- per-member dues overrides (#272) -----

    /// A member's override that has not been revoked, if any. It may have
    /// ended: `membership_dues` decides whether it still applies.
    pub fn live_dues_override(
        &self,
        uid: uuid::Uuid,
    ) -> Result<Option<crate::models::MembershipDuesOverride>, DatabaseError> {
        use crate::schema::membership_dues_overrides::dsl::*;
        let mut conn = self.get_connection()?;
        membership_dues_overrides
            .filter(user_id.eq(uid))
            .filter(revoked_at.is_null())
            .select(crate::models::MembershipDuesOverride::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Every override a member has had, newest first.
    pub fn list_dues_overrides(
        &self,
        uid: uuid::Uuid,
    ) -> Result<Vec<crate::models::MembershipDuesOverride>, DatabaseError> {
        use crate::schema::membership_dues_overrides::dsl::*;
        let mut conn = self.get_connection()?;
        membership_dues_overrides
            .filter(user_id.eq(uid))
            .order(created_at.desc())
            .select(crate::models::MembershipDuesOverride::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Record an override, revoking the one it replaces in the same
    /// transaction: a member has at most one that is not revoked, and the
    /// partial unique index holds that against a concurrent writer.
    pub fn set_dues_override(
        &self,
        new: &crate::models::NewMembershipDuesOverride,
    ) -> Result<crate::models::MembershipDuesOverride, DatabaseError> {
        use crate::schema::membership_dues_overrides::dsl::*;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::update(
                membership_dues_overrides
                    .filter(user_id.eq(new.user_id))
                    .filter(revoked_at.is_null()),
            )
            .set((revoked_at.eq(chrono::Utc::now()), revoked_by.eq(new.set_by)))
            .execute(conn)?;
            diesel::insert_into(membership_dues_overrides)
                .values(new)
                .returning(crate::models::MembershipDuesOverride::as_returning())
                .get_result(conn)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Revoke a member's override; `None` when they have none to revoke.
    pub fn revoke_dues_override(
        &self,
        uid: uuid::Uuid,
        actor: Option<uuid::Uuid>,
    ) -> Result<Option<crate::models::MembershipDuesOverride>, DatabaseError> {
        use crate::schema::membership_dues_overrides::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(
            membership_dues_overrides
                .filter(user_id.eq(uid))
                .filter(revoked_at.is_null()),
        )
        .set((revoked_at.eq(chrono::Utc::now()), revoked_by.eq(actor)))
        .returning(crate::models::MembershipDuesOverride::as_returning())
        .get_result(&mut conn)
        .optional()
        .map_err(DatabaseError::Diesel)
    }

    /// Put a user on a plan; `None` is the default plan.
    pub fn set_user_membership_plan(
        &self,
        uid: uuid::Uuid,
        plan_id: Option<uuid::Uuid>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::users::dsl::*;
        let mut conn = self.get_connection()?;
        let affected = diesel::update(users.filter(id.eq(uid)))
            .set((
                membership_plan_id.eq(plan_id),
                updated_at.eq(chrono::Utc::now().naive_utc()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }
        Ok(())
    }

    // --- onboarding grace (#299) ---------------------------------------------

    /// When the grace the onboarding launch gave `uid` ends, if it gave any.
    pub fn onboarding_grace_deadline(
        &self,
        uid: uuid::Uuid,
    ) -> Result<Option<chrono::DateTime<chrono::Utc>>, DatabaseError> {
        use crate::schema::onboarding_grace::dsl::*;
        let mut conn = self.get_connection()?;
        onboarding_grace
            .filter(user_id.eq(uid))
            .select(deadline)
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Give each of `uids` grace until `until`, unless they already have
    /// some: a second launch never extends a deadline. Returns how many were
    /// given it now.
    pub fn grant_onboarding_grace(
        &self,
        uids: &[uuid::Uuid],
        at: chrono::DateTime<chrono::Utc>,
        until: chrono::DateTime<chrono::Utc>,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::onboarding_grace::dsl::*;
        if uids.is_empty() {
            return Ok(0);
        }
        let mut conn = self.get_connection()?;
        // Granted at the instant the deadline was counted from, not at the
        // database's now(), which is later: with a grace of 0 days the
        // deadline would fall before it and the table's check refuse the row.
        let rows: Vec<_> = uids
            .iter()
            .map(|uid| (user_id.eq(*uid), granted_at.eq(at), deadline.eq(until)))
            .collect();
        diesel::insert_into(onboarding_grace)
            .values(&rows)
            .on_conflict_do_nothing()
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // --- onboarding reminders (#298) -----------------------------------------

    /// A held member's reminder state: when the gate first held them, when
    /// they were last emailed, and how many emails they have had. `None`
    /// when they are not held.
    pub fn onboarding_reminder(
        &self,
        uid: uuid::Uuid,
    ) -> Result<
        Option<(
            chrono::DateTime<chrono::Utc>,
            Option<chrono::DateTime<chrono::Utc>>,
            i32,
        )>,
        DatabaseError,
    > {
        use crate::schema::onboarding_reminders::dsl::*;
        let mut conn = self.get_connection()?;
        onboarding_reminders
            .filter(user_id.eq(uid))
            .select((held_since, last_sent_at, sent_count))
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Record that the gate holds `uid`, from now unless it already did.
    pub fn hold_onboarding(&self, uid: uuid::Uuid) -> Result<(), DatabaseError> {
        use crate::schema::onboarding_reminders::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::insert_into(onboarding_reminders)
            .values(user_id.eq(uid))
            .on_conflict_do_nothing()
            .execute(&mut conn)
            .map(|_| ())
            .map_err(DatabaseError::Diesel)
    }

    /// Record that the gate no longer holds `uid`: their reminders stop.
    pub fn release_onboarding(&self, uid: uuid::Uuid) -> Result<(), DatabaseError> {
        use crate::schema::onboarding_reminders::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(onboarding_reminders.filter(user_id.eq(uid)))
            .execute(&mut conn)
            .map(|_| ())
            .map_err(DatabaseError::Diesel)
    }

    /// Make the table say exactly who is held: a row for each of `held`
    /// (kept if it exists, so `held_since` is when the hold began), and none
    /// for anyone else. One transaction.
    pub fn track_onboarding_holds(&self, held: &[uuid::Uuid]) -> Result<(), DatabaseError> {
        use crate::schema::onboarding_reminders::dsl::*;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::delete(onboarding_reminders.filter(diesel::dsl::not(user_id.eq_any(held))))
                .execute(conn)?;
            if !held.is_empty() {
                let rows: Vec<_> = held.iter().map(|uid| user_id.eq(*uid)).collect();
                diesel::insert_into(onboarding_reminders)
                    .values(&rows)
                    .on_conflict_do_nothing()
                    .execute(conn)?;
            }
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Claim the next email for `uid`: count it sent now, but only if the
    /// count still reads `expected`. True when this caller won the claim.
    pub fn claim_onboarding_mail(
        &self,
        uid: uuid::Uuid,
        expected: i32,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::onboarding_reminders::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(
            onboarding_reminders
                .filter(user_id.eq(uid))
                .filter(sent_count.eq(expected)),
        )
        .set((sent_count.eq(expected + 1), last_sent_at.eq(Some(now))))
        .execute(&mut conn)
        .map(|n| n == 1)
        .map_err(DatabaseError::Diesel)
    }

    /// Give back a claim whose email was not sent.
    pub fn unclaim_onboarding_mail(
        &self,
        uid: uuid::Uuid,
        expected: i32,
        previous: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::onboarding_reminders::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(
            onboarding_reminders
                .filter(user_id.eq(uid))
                .filter(sent_count.eq(expected + 1)),
        )
        .set((sent_count.eq(expected), last_sent_at.eq(previous)))
        .execute(&mut conn)
        .map(|_| ())
        .map_err(DatabaseError::Diesel)
    }

    /// Everyone the gate holds, longest-waiting first, for the admin list:
    /// `(user, held_since, last_sent_at, sent_count)`.
    pub fn onboarding_waiting(
        &self,
    ) -> Result<
        Vec<(
            User,
            chrono::DateTime<chrono::Utc>,
            Option<chrono::DateTime<chrono::Utc>>,
            i32,
        )>,
        DatabaseError,
    > {
        use crate::schema::onboarding_reminders::dsl as r;
        use crate::schema::users;
        let mut conn = self.get_connection()?;
        r::onboarding_reminders
            .inner_join(users::table.on(users::id.eq(r::user_id)))
            .order(r::held_since.asc())
            .select((
                User::as_select(),
                r::held_since,
                r::last_sent_at,
                r::sent_count,
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// How many members the gate holds, for the digest.
    pub fn onboarding_waiting_count(&self) -> Result<i64, DatabaseError> {
        use crate::schema::onboarding_reminders::dsl::*;
        let mut conn = self.get_connection()?;
        onboarding_reminders
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every enrolled user (has a membership clock), for the renewal cycle.
    pub fn enrolled_users(&self) -> Result<Vec<User>, DatabaseError> {
        use crate::schema::users::dsl::*;
        let mut conn = self.get_connection()?;
        users
            .filter(membership_next_due_at.is_not_null())
            .select(User::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every (user, Stripe customer) pair, for the invoice-poll backbone
    /// (which must re-credit even a lapsed, un-enrolled member whose renewal
    /// webhook was missed -- so this is not restricted to enrolled users).
    /// #118: one user may appear several times, once per customer id; every
    /// one of them is polled, because a payment on any of them is real money.
    pub fn users_with_stripe_customer(
        &self,
    ) -> Result<Vec<(User, crate::models::UserStripeCustomer)>, DatabaseError> {
        use crate::schema::user_stripe_customers;
        let mut conn = self.get_connection()?;
        user_stripe_customers::table
            .inner_join(users::table)
            .select((
                User::as_select(),
                crate::models::UserStripeCustomer::as_select(),
            ))
            .order(user_stripe_customers::created_at.asc())
            .load::<(User, crate::models::UserStripeCustomer)>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Map a Stripe customer id back to the platform user (webhook handling).
    /// Any of a user's customer ids resolves to them (#118).
    pub fn find_user_by_stripe_customer_id(
        &self,
        customer: &str,
    ) -> Result<Option<User>, DatabaseError> {
        use crate::schema::user_stripe_customers;
        let mut conn = self.get_connection()?;
        user_stripe_customers::table
            .inner_join(users::table)
            .filter(user_stripe_customers::customer_id.eq(customer))
            .select(User::as_select())
            .first::<User>(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Every Stripe customer a user is known by, oldest first.
    pub fn list_stripe_customers(
        &self,
        uid: uuid::Uuid,
    ) -> Result<Vec<crate::models::UserStripeCustomer>, DatabaseError> {
        use crate::schema::user_stripe_customers::dsl::*;
        let mut conn = self.get_connection()?;
        user_stripe_customers
            .filter(user_id.eq(uid))
            .order(created_at.asc())
            .select(crate::models::UserStripeCustomer::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// The customer checkout and the Billing Portal should use: the one with
    /// a live subscription, else the most recently updated, else `None`
    /// (first checkout -- Stripe will create one).
    pub fn current_stripe_customer(
        &self,
        uid: uuid::Uuid,
    ) -> Result<Option<crate::models::UserStripeCustomer>, DatabaseError> {
        use crate::schema::user_stripe_customers::dsl::*;
        let mut conn = self.get_connection()?;
        user_stripe_customers
            .filter(user_id.eq(uid))
            .order((subscription_id.is_not_null().desc(), updated_at.desc()))
            .select(crate::models::UserStripeCustomer::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Whether any of the user's customers carries a live subscription. Only
    /// one need be live for the member to be "on a subscription"; the ledger
    /// still records payments from all of them.
    pub fn user_has_stripe_subscription(&self, uid: uuid::Uuid) -> Result<bool, DatabaseError> {
        use crate::schema::user_stripe_customers::dsl::*;
        use diesel::dsl::count_star;
        let mut conn = self.get_connection()?;
        let n: i64 = user_stripe_customers
            .filter(user_id.eq(uid))
            .filter(subscription_id.is_not_null())
            .select(count_star())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(n > 0)
    }

    /// Set (or clear, with `None`) a member's next-due anniversary. Clearing it
    /// un-enrolls them: a lapse ends the membership rather than carrying a debt.
    pub fn set_membership_next_due(
        &self,
        uid: uuid::Uuid,
        next_due: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::users::dsl::*;
        let mut conn = self.get_connection()?;
        let affected = diesel::update(users.filter(id.eq(uid)))
            .set((
                membership_next_due_at.eq(next_due),
                updated_at.eq(chrono::Utc::now().naive_utc()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }
        Ok(())
    }

    /// Link a Stripe customer to a user, carrying the subscription it was
    /// completed with. Idempotent on the customer id: a redelivered
    /// `checkout.session.completed` updates the row rather than failing the
    /// unique index. A customer that already belongs to a DIFFERENT account
    /// is never re-homed: that is reported as NotFound-shaped (zero rows the
    /// caller may write) and surfaced by the caller, not absorbed.
    pub fn link_stripe_customer(
        &self,
        uid: uuid::Uuid,
        customer: &str,
        subscription: Option<&str>,
        status: Option<&str>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_stripe_customers::dsl::*;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let owner: Option<uuid::Uuid> = user_stripe_customers
                .filter(customer_id.eq(customer))
                .select(user_id)
                .first(conn)
                .optional()?;
            let affected = match owner {
                Some(existing) if existing != uid => 0,
                Some(_) => diesel::update(user_stripe_customers.filter(customer_id.eq(customer)))
                    .set((
                        subscription_id.eq(subscription),
                        subscription_status.eq(status),
                        updated_at.eq(chrono::Utc::now()),
                    ))
                    .execute(conn)?,
                None => diesel::insert_into(user_stripe_customers)
                    .values(crate::models::NewUserStripeCustomer {
                        user_id: uid,
                        customer_id: customer.to_string(),
                        subscription_id: subscription.map(|s| s.to_string()),
                        subscription_status: status.map(|s| s.to_string()),
                        link_source: crate::models::LINK_CHECKOUT.to_string(),
                    })
                    .execute(conn)?,
            };
            if affected == 0 {
                return Err(diesel::result::Error::NotFound);
            }
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Record a customer's subscription id and last-seen status together.
    /// Both are set each call (either may be `None`), so a cancellation clears
    /// the id while stamping the status. Keyed on the CUSTOMER (#118): the
    /// event names a customer, and the user may have several.
    pub fn set_stripe_subscription(
        &self,
        customer: &str,
        subscription: Option<&str>,
        status: Option<&str>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::user_stripe_customers::dsl::*;
        let mut conn = self.get_connection()?;
        let affected = diesel::update(user_stripe_customers.filter(customer_id.eq(customer)))
            .set((
                subscription_id.eq(subscription),
                subscription_status.eq(status),
                updated_at.eq(chrono::Utc::now()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }
        Ok(())
    }

    /// Record one membership renewal-cycle pass.
    pub fn record_membership_sync_run(
        &self,
        run: &crate::models::NewMembershipSyncRun,
    ) -> Result<crate::models::MembershipSyncRun, DatabaseError> {
        use crate::schema::membership_sync_runs;
        let mut conn = self.get_connection()?;
        diesel::insert_into(membership_sync_runs::table)
            .values(run)
            .returning(crate::models::MembershipSyncRun::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// The most recent renewal-cycle passes, newest first.
    pub fn latest_membership_sync_runs(
        &self,
        limit: i64,
    ) -> Result<Vec<crate::models::MembershipSyncRun>, DatabaseError> {
        use crate::schema::membership_sync_runs::dsl::*;
        let mut conn = self.get_connection()?;
        membership_sync_runs
            .order(started_at.desc())
            .limit(limit)
            .select(crate::models::MembershipSyncRun::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // --- metered tool-billing sessions -----------------------------------

    /// Sum of the still-open holds for a user (summed in Rust to dodge the
    /// `diesel::dsl::sum` glob ambiguity, as `user_balance` does).
    pub fn sum_open_tool_holds(
        &self,
        uid: uuid::Uuid,
    ) -> Result<bigdecimal::BigDecimal, DatabaseError> {
        use crate::schema::tool_usage_sessions::dsl::*;
        let mut conn = self.get_connection()?;
        let holds: Vec<bigdecimal::BigDecimal> = tool_usage_sessions
            .filter(user_id.eq(uid))
            .filter(status.eq("open"))
            .select(hold_amount)
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(holds
            .into_iter()
            .fold(bigdecimal::BigDecimal::from(0), |acc, h| acc + h))
    }

    /// A member's available balance: ledger balance minus open holds. This is
    /// what the metered-tool gate reads, so concurrent sessions cannot
    /// double-spend the same funds.
    pub fn available_balance(
        &self,
        uid: uuid::Uuid,
    ) -> Result<bigdecimal::BigDecimal, DatabaseError> {
        Ok(self.user_balance(uid)? - self.sum_open_tool_holds(uid)?)
    }

    /// The open session for a tool, if any (at most one, per the partial unique
    /// index). Used to correlate a usage report to its session and to settle.
    pub fn open_tool_session_for_tool(
        &self,
        tid: uuid::Uuid,
    ) -> Result<Option<crate::models::ToolUsageSession>, DatabaseError> {
        use crate::schema::tool_usage_sessions::dsl::*;
        let mut conn = self.get_connection()?;
        tool_usage_sessions
            .filter(tool_id.eq(tid))
            .filter(status.eq("open"))
            .select(crate::models::ToolUsageSession::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Open a session (place the hold).
    pub fn insert_tool_session(
        &self,
        session: &crate::models::NewToolUsageSession,
    ) -> Result<crate::models::ToolUsageSession, DatabaseError> {
        use crate::schema::tool_usage_sessions;
        let mut conn = self.get_connection()?;
        diesel::insert_into(tool_usage_sessions::table)
            .values(session)
            .returning(crate::models::ToolUsageSession::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Accumulate device-reported usage onto an open session (validated/capped by
    /// the caller). No-op if the session is not open.
    pub fn add_reported_seconds(
        &self,
        session_id: uuid::Uuid,
        seconds: bigdecimal::BigDecimal,
        sensed: bool,
    ) -> Result<(), DatabaseError> {
        use crate::schema::tool_usage_sessions::dsl::*;
        use diesel::dsl::sql;
        use diesel::sql_types::{Nullable, Numeric};
        let mut conn = self.get_connection()?;
        // #120/M13: accumulate in a single atomic UPDATE
        // (COALESCE(column, 0) + $n) rather than SELECT-add-in-Rust-then-UPDATE.
        // The read-modify-write let two concurrent device reports on the same
        // session read the same base and clobber each other, underbilling by
        // one report -- directly gameable by parallel reporting. A zero-row
        // update means the session is no longer open, so nothing accumulates
        // (the settle path bounds the charge by wall-clock and the cap
        // regardless).
        //
        // #193: by source. A report from a device that senses the machine
        // (`sensed`: it carried `active_seconds`) accumulates into the sensed
        // figure and that figure IS `reported_seconds`. A report from a device
        // that only switches power accumulates into the unsensed figure, which
        // is `reported_seconds` only while no sensing device has spoken: a
        // plug's power-on time and a sensor's working time are two
        // measurements of one session, and their sum is a measurement of
        // nothing. Still one statement: every SET reads the row as it was,
        // so the new total is computed from the old one under the row lock.
        let update = diesel::update(
            tool_usage_sessions
                .filter(id.eq(session_id))
                .filter(status.eq("open")),
        );
        if sensed {
            update
                .set((
                    reported_sensed_seconds.eq(sql::<Nullable<Numeric>>(
                        "COALESCE(reported_sensed_seconds, 0) + ",
                    )
                    .bind::<Numeric, _>(seconds.clone())),
                    reported_seconds.eq(sql::<Nullable<Numeric>>(
                        "COALESCE(reported_sensed_seconds, 0) + ",
                    )
                    .bind::<Numeric, _>(seconds)),
                ))
                .execute(&mut conn)
                .map_err(DatabaseError::Diesel)?;
        } else {
            update
                .set((
                    reported_unsensed_seconds.eq(sql::<Nullable<Numeric>>(
                        "COALESCE(reported_unsensed_seconds, 0) + ",
                    )
                    .bind::<Numeric, _>(seconds.clone())),
                    reported_seconds.eq(sql::<Nullable<Numeric>>(
                        "CASE WHEN reported_sensed_seconds IS NULL THEN COALESCE(reported_unsensed_seconds, 0) + ",
                    )
                    .bind::<Numeric, _>(seconds)
                    .sql(" ELSE reported_seconds END")),
                ))
                .execute(&mut conn)
                .map_err(DatabaseError::Diesel)?;
        }
        Ok(())
    }

    /// Accumulate a device's reported *active* seconds onto the open session
    /// (#169) -- the time the module's working signal was asserted, as opposed
    /// to the usage it calls billable.
    ///
    /// Atomic for the same reason as `add_reported_seconds` above: a module is
    /// expected to send periodic increments, so two in flight on one session
    /// must not read the same base. This figure bills only when the tool's
    /// `usage_basis` is `active`, but it accumulates either way, so the
    /// gameability argument applies to it whenever it does bill.
    pub fn add_reported_active_seconds(
        &self,
        session_id: uuid::Uuid,
        seconds: bigdecimal::BigDecimal,
    ) -> Result<(), DatabaseError> {
        use crate::schema::tool_usage_sessions::dsl::*;
        use diesel::dsl::sql;
        use diesel::sql_types::Numeric;
        let mut conn = self.get_connection()?;
        diesel::update(
            tool_usage_sessions
                .filter(id.eq(session_id))
                .filter(status.eq("open")),
        )
        .set(
            reported_active_seconds.eq(sql::<diesel::sql_types::Nullable<Numeric>>(
                "COALESCE(reported_active_seconds, 0) + ",
            )
            .bind::<Numeric, _>(seconds)),
        )
        .execute(&mut conn)
        .map_err(DatabaseError::Diesel)?;
        Ok(())
    }

    /// Settle an open session: record the charge/usage and close it. Returns
    /// `true` iff this call was the one that closed it -- **idempotent**: a second
    /// settle (a replayed report) matches no open row and returns `false`, so a
    /// charge is posted at most once.
    pub fn settle_tool_session(
        &self,
        session_id: uuid::Uuid,
        reported: Option<bigdecimal::BigDecimal>,
        charged: bigdecimal::BigDecimal,
        ledger_entry: Option<uuid::Uuid>,
        new_status: &str,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::tool_usage_sessions::dsl::*;
        let mut conn = self.get_connection()?;
        let affected = diesel::update(
            tool_usage_sessions
                .filter(id.eq(session_id))
                .filter(status.eq("open")),
        )
        .set((
            ended_at.eq(Some(chrono::Utc::now())),
            reported_seconds.eq(reported),
            charged_amount.eq(Some(charged)),
            ledger_entry_id.eq(ledger_entry),
            status.eq(new_status),
        ))
        .execute(&mut conn)
        .map_err(DatabaseError::Diesel)?;
        Ok(affected > 0)
    }

    /// Open sessions started before `cutoff`, for the abandoned-session sweep.
    pub fn open_tool_sessions_older_than(
        &self,
        cutoff: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<crate::models::ToolUsageSession>, DatabaseError> {
        use crate::schema::tool_usage_sessions::dsl::*;
        let mut conn = self.get_connection()?;
        tool_usage_sessions
            .filter(status.eq("open"))
            .filter(started_at.lt(cutoff))
            .select(crate::models::ToolUsageSession::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// A member's recent tool sessions, for the admin/self view.
    pub fn list_tool_sessions_for_user(
        &self,
        uid: uuid::Uuid,
        limit: i64,
    ) -> Result<Vec<crate::models::ToolUsageSession>, DatabaseError> {
        use crate::schema::tool_usage_sessions::dsl::*;
        let mut conn = self.get_connection()?;
        tool_usage_sessions
            .filter(user_id.eq(uid))
            .order(started_at.desc())
            .limit(limit)
            .select(crate::models::ToolUsageSession::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // --- users.mfa_enrolled_at -------------------------------------------

    pub fn set_user_mfa_enrolled(
        &self,
        uid: uuid::Uuid,
        when: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::users::dsl::*;
        let mut conn = self.get_connection()?;
        // The row count is the answer, not a detail to discard.
        // The flag that says an account has a second factor.
        let affected = diesel::update(users.filter(id.eq(uid)))
            .set(mfa_enrolled_at.eq(when))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        if affected == 0 {
            return Err(DatabaseError::Diesel(diesel::result::Error::NotFound));
        }

        Ok(())
    }

    /// Wipe every MFA artifact for a user in a single transaction and clear
    /// `mfa_enrolled_at`. Used by the admin "reset MFA" recovery action.
    pub fn reset_user_mfa(&self, uid: uuid::Uuid) -> Result<(), DatabaseError> {
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::delete(
                crate::schema::user_mfa_totp::table
                    .filter(crate::schema::user_mfa_totp::user_id.eq(uid)),
            )
            .execute(conn)?;
            diesel::delete(
                crate::schema::user_mfa_webauthn::table
                    .filter(crate::schema::user_mfa_webauthn::user_id.eq(uid)),
            )
            .execute(conn)?;
            diesel::delete(
                crate::schema::user_mfa_recovery_codes::table
                    .filter(crate::schema::user_mfa_recovery_codes::user_id.eq(uid)),
            )
            .execute(conn)?;
            diesel::update(crate::schema::users::table.filter(crate::schema::users::id.eq(uid)))
                .set(
                    crate::schema::users::mfa_enrolled_at
                        .eq::<Option<chrono::DateTime<chrono::Utc>>>(None),
                )
                .execute(conn)?;
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    // ---------------------------------------------------------------------
    // Door access
    // ---------------------------------------------------------------------

    pub fn list_doors(&self) -> Result<Vec<crate::models::Door>, DatabaseError> {
        use crate::schema::doors::dsl::*;
        let mut conn = self.get_connection()?;
        doors
            .order(name.asc())
            .select(crate::models::Door::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_door(&self, did: uuid::Uuid) -> Result<crate::models::Door, DatabaseError> {
        use crate::schema::doors::dsl::*;
        let mut conn = self.get_connection()?;
        doors
            .find(did)
            .select(crate::models::Door::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn create_door(
        &self,
        new_door: &crate::models::NewDoor,
    ) -> Result<crate::models::Door, DatabaseError> {
        use crate::schema::{access_rules, doors, resources};

        // #101: seed a standing staff grant unless the tier is missing from this
        // deployment's RBAC. A `kind=role` rule is matched by NAME through
        // `RoleGraph::level_of_name`, and an unresolvable name matches nobody -- so
        // seeding one blindly could leave a dead rule on every door and a door
        // nothing could open remotely. Resolved before the transaction opens.
        // The staff tier is the lowest tier carrying "staff.access", whatever
        // it is called (#301).
        let staff_tier = self.rbac().lowest_tier_with("staff.access");

        let mut conn = self.get_connection()?;
        // #101: every door IS a resource -- insert the door then its parent
        // `resources` row in one transaction (deferred shared-PK FK). See create_tool.
        conn.transaction(|conn| {
            let created: crate::models::Door = diesel::insert_into(doors::table)
                .values(new_door)
                .returning(crate::models::Door::as_returning())
                .get_result(conn)?;
            diesel::insert_into(resources::table)
                .values(crate::models::NewResource::of_kind(
                    created.id,
                    crate::models::ResourceKind::Door,
                ))
                .execute(conn)?;

            // A door is `Restricted`: with no rule at all it denies EVERYONE,
            // administrators included. That used to be masked because a remote
            // unlock skipped the engine; now that it composes with the rules, a
            // freshly created door with no rules would be one nobody could open.
            //
            // So the capability every admin already had implicitly is written down
            // explicitly, per door, where it can be audited and revoked. Matching is
            // `principal.level >= level_of_name("staff")`, so one rule covers admin
            // too. After the `resources` row, because the FK points at it;
            // `on_conflict` because the UNIQUE(resource_id, kind, value, effect)
            // makes re-seeding the same grant a no-op rather than an error.
            if let Some(staff) = &staff_tier {
                diesel::insert_into(access_rules::table)
                    .values(crate::models::NewAccessRule {
                        resource_id: created.id,
                        kind: crate::models::DoorRuleKind::Role.as_str().to_string(),
                        value: staff.clone(),
                        effect: crate::models::DoorRuleEffect::Allow.as_str().to_string(),
                        schedule_id: None,
                    })
                    .on_conflict_do_nothing()
                    .execute(conn)?;
            }
            Ok(created)
        })
        .map_err(DatabaseError::Diesel)
    }

    pub fn update_door(
        &self,
        did: uuid::Uuid,
        changes: &crate::models::UpdateDoor,
    ) -> Result<crate::models::Door, DatabaseError> {
        use crate::schema::doors::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(doors.find(did))
            .set(changes)
            .returning(crate::models::Door::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn delete_door(&self, did: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::{doors, resources};
        let mut conn = self.get_connection()?;
        // #101: remove the door and its parent `resources` row together.
        conn.transaction(|conn| {
            let affected = diesel::delete(doors::table.find(did)).execute(conn)?;
            diesel::delete(resources::table.find(did)).execute(conn)?;
            Ok(affected)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Doors served by a specific edge device (#101: through its `edge` binding,
    /// which replaced `doors.edge_device_id`).
    pub fn list_doors_for_device(
        &self,
        edge_id: uuid::Uuid,
    ) -> Result<Vec<crate::models::Door>, DatabaseError> {
        use crate::schema::{device_bindings, doors};
        let mut conn = self.get_connection()?;
        doors::table
            .inner_join(device_bindings::table.on(device_bindings::resource_id.eq(doors::id)))
            .filter(device_bindings::device_id.eq(edge_id))
            .filter(device_bindings::role.eq(crate::models::binding_role::EDGE))
            .select(crate::models::Door::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Distinct devices that coordinate at least one DOOR.
    /// Used for "republish to every device whose state might have changed".
    ///
    /// Joined to `doors` rather than reading every `edge` binding, so an `edge`
    /// binding on some other kind of resource cannot pull a device into the door
    /// republish set.
    pub fn list_door_device_ids(&self) -> Result<Vec<uuid::Uuid>, DatabaseError> {
        use crate::schema::{device_bindings, doors};
        let mut conn = self.get_connection()?;
        device_bindings::table
            .inner_join(doors::table.on(doors::id.eq(device_bindings::resource_id)))
            .filter(device_bindings::role.eq(crate::models::binding_role::EDGE))
            .select(device_bindings::device_id)
            .distinct()
            .load::<uuid::Uuid>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_rules_for_door(
        &self,
        did: uuid::Uuid,
    ) -> Result<Vec<crate::models::AccessRule>, DatabaseError> {
        use crate::schema::access_rules::dsl::*;
        let mut conn = self.get_connection()?;
        access_rules
            .filter(resource_id.eq(did))
            .order(created_at.asc())
            .select(crate::models::AccessRule::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn insert_door_rule(
        &self,
        new_rule: &crate::models::NewAccessRule,
    ) -> Result<crate::models::AccessRule, DatabaseError> {
        use crate::schema::access_rules;
        let mut conn = self.get_connection()?;
        diesel::insert_into(access_rules::table)
            .values(new_rule)
            .returning(crate::models::AccessRule::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn delete_door_rule(
        &self,
        did: uuid::Uuid,
        rid: uuid::Uuid,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::access_rules::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(access_rules.filter(id.eq(rid)).filter(resource_id.eq(did)))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn insert_door_access_event(
        &self,
        new_event: &crate::models::NewDoorAccessEvent,
    ) -> Result<crate::models::DoorAccessEvent, DatabaseError> {
        use crate::schema::door_access_events;
        let mut conn = self.get_connection()?;
        diesel::insert_into(door_access_events::table)
            .values(new_event)
            .returning(crate::models::DoorAccessEvent::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_door_events(
        &self,
        did: uuid::Uuid,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<crate::models::DoorAccessEvent>, DatabaseError> {
        use crate::schema::door_access_events::dsl::*;
        let mut conn = self.get_connection()?;
        door_access_events
            .filter(door_id.eq(did))
            .order(occurred_at.desc())
            .limit(limit)
            .offset(offset)
            .select(crate::models::DoorAccessEvent::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn insert_door_checkin(
        &self,
        new_checkin: &crate::models::NewDoorCheckin,
    ) -> Result<crate::models::DoorCheckin, DatabaseError> {
        use crate::schema::door_checkins;
        let mut conn = self.get_connection()?;
        diesel::insert_into(door_checkins::table)
            .values(new_checkin)
            .returning(crate::models::DoorCheckin::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // ---------------------------------------------------------------------
    // Home links (admin-curated links on the public home page)
    // ---------------------------------------------------------------------

    pub fn list_home_links(&self) -> Result<Vec<crate::models::HomeLink>, DatabaseError> {
        use crate::schema::home_links::dsl::*;
        let mut conn = self.get_connection()?;
        home_links
            .order((sort_order.asc(), label.asc()))
            .select(crate::models::HomeLink::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_home_link(
        &self,
        link_id: uuid::Uuid,
    ) -> Result<crate::models::HomeLink, DatabaseError> {
        use crate::schema::home_links::dsl::*;
        let mut conn = self.get_connection()?;
        home_links
            .find(link_id)
            .select(crate::models::HomeLink::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn create_home_link(
        &self,
        new_link: &crate::models::NewHomeLink,
    ) -> Result<crate::models::HomeLink, DatabaseError> {
        use crate::schema::home_links;
        let mut conn = self.get_connection()?;
        diesel::insert_into(home_links::table)
            .values(new_link)
            .returning(crate::models::HomeLink::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn update_home_link(
        &self,
        link_id: uuid::Uuid,
        changes: &crate::models::UpdateHomeLink,
    ) -> Result<crate::models::HomeLink, DatabaseError> {
        use crate::schema::home_links::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(home_links.find(link_id))
            .set(changes)
            .returning(crate::models::HomeLink::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn delete_home_link(&self, link_id: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::home_links::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(home_links.find(link_id))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // ---------------------------------------------------------------------
    // Schedules (weekly windows attachable to access rules)
    // ---------------------------------------------------------------------

    pub fn list_schedules(&self) -> Result<Vec<crate::models::Schedule>, DatabaseError> {
        use crate::schema::schedules::dsl::*;
        let mut conn = self.get_connection()?;
        schedules
            .order(name.asc())
            .select(crate::models::Schedule::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_schedule(&self, sid: uuid::Uuid) -> Result<crate::models::Schedule, DatabaseError> {
        use crate::schema::schedules::dsl::*;
        let mut conn = self.get_connection()?;
        schedules
            .find(sid)
            .select(crate::models::Schedule::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn create_schedule(
        &self,
        new_schedule: &crate::models::NewSchedule,
    ) -> Result<crate::models::Schedule, DatabaseError> {
        use crate::schema::schedules;
        let mut conn = self.get_connection()?;
        diesel::insert_into(schedules::table)
            .values(new_schedule)
            .returning(crate::models::Schedule::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn update_schedule(
        &self,
        sid: uuid::Uuid,
        changes: &crate::models::UpdateSchedule,
    ) -> Result<crate::models::Schedule, DatabaseError> {
        use crate::schema::schedules::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(schedules.find(sid))
            .set(changes)
            .returning(crate::models::Schedule::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn delete_schedule(&self, sid: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::schedules::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(schedules.find(sid))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Per user in `users`, the hex wire-digests of every card that identifies
    /// them: their first-class active cards (`user_cards.code_wire_digest`)
    /// unioned with the digests of any legacy profile-field card values.
    ///
    /// #120 (#122/H3+H4): the door pipeline matches on these digests, never on
    /// plaintext card codes, and first-class cards now count for door access
    /// (H4) exactly as they already do for tools. Mirrors the tool-sync union in
    /// `get_toolguard_sync_data`. A user with no cards is simply absent.
    pub fn card_digests_by_user(
        &self,
        users: &[crate::models::User],
        profile_field: &str,
        cipher: Option<&css_lib::card_crypto::CardCipher>,
    ) -> Result<std::collections::HashMap<uuid::Uuid, Vec<String>>, DatabaseError> {
        use crate::schema::user_cards;
        let mut conn = self.get_connection()?;

        let ids: Vec<uuid::Uuid> = users.iter().map(|u| u.id).collect();
        let active_cards = user_cards::table
            .filter(user_cards::status.eq(crate::models::CardStatus::Active))
            .filter(user_cards::user_id.eq_any(&ids))
            .select((user_cards::user_id, user_cards::code_wire_digest))
            .load::<(uuid::Uuid, Option<Vec<u8>>)>(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        let mut by_user: std::collections::HashMap<uuid::Uuid, Vec<String>> =
            std::collections::HashMap::new();
        let push =
            |uid: uuid::Uuid,
             hexd: String,
             map: &mut std::collections::HashMap<uuid::Uuid, Vec<String>>| {
                let e = map.entry(uid).or_default();
                if !e.contains(&hexd) {
                    e.push(hexd);
                }
            };
        for (uid, stored) in active_cards {
            if let Some(d) = stored {
                push(uid, hex::encode(d), &mut by_user);
            }
        }
        // Legacy profile-field card values, digested here (few once first-class
        // cards are in use, mirroring the tool-sync note).
        if let Some(c) = cipher {
            for u in users {
                for v in crate::doors::cards_in_profile(&u.profile, profile_field) {
                    if let Ok(d) = c.wire_digest(&v) {
                        push(u.id, hex::encode(d), &mut by_user);
                    }
                }
            }
        }
        Ok(by_user)
    }

    /// One-time backfill of legacy plaintext `kind='card'` door rule values to
    /// their wire-digests. #120 (#122/H3): the digest is keyed by the device
    /// pepper, so this cannot be a plain-SQL migration -- it runs at boot with
    /// the cipher in hand. Idempotent: a value that is already a 64-char hex
    /// digest is left alone (a real RFID code is far shorter, so the collision
    /// risk is negligible), making it a no-op on a migrated or fresh install.
    /// Returns how many rows were rewritten.
    pub fn backfill_door_card_rule_digests(
        &self,
        cipher: &css_lib::card_crypto::CardCipher,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::access_rules::dsl::*;
        let mut conn = self.get_connection()?;
        let card_rules: Vec<(uuid::Uuid, String)> = access_rules
            .filter(kind.eq("card"))
            .select((id, value))
            .load::<(uuid::Uuid, String)>(&mut conn)
            .map_err(DatabaseError::Diesel)?;

        let mut rewritten = 0usize;
        for (rid, v) in card_rules {
            if v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue; // already a digest
            }
            let digest = hex::encode(
                cipher
                    .wire_digest(&v)
                    .map_err(|e| DatabaseError::Other(format!("digest door card rule: {e}")))?,
            );
            diesel::update(access_rules.filter(id.eq(rid)))
                .set(value.eq(digest))
                .execute(&mut conn)
                .map_err(DatabaseError::Diesel)?;
            rewritten += 1;
        }
        Ok(rewritten)
    }

    /// How many door access rules and tools currently reference this schedule.
    ///
    /// #120 (#122/#7): both FKs are `ON DELETE SET NULL`, so deleting a schedule
    /// silently un-gates everything that pointed at it -- a time-restricted door
    /// rule becomes 24/7, a scheduled tool becomes always-open. The delete
    /// endpoint refuses when this is non-zero rather than widen access by side
    /// effect.
    pub fn schedule_reference_count(&self, sid: uuid::Uuid) -> Result<i64, DatabaseError> {
        use crate::schema::{access_rules, tools};
        let mut conn = self.get_connection()?;
        let door_refs: i64 = access_rules::table
            .filter(access_rules::schedule_id.eq(Some(sid)))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let tool_refs: i64 = tools::table
            .filter(tools::schedule_id.eq(Some(sid)))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(door_refs + tool_refs)
    }

    // ---------------------------------------------------------------------
    // Places (configurable hierarchy)
    // ---------------------------------------------------------------------

    pub fn list_places(&self) -> Result<Vec<crate::models::Place>, DatabaseError> {
        use crate::schema::places::dsl::*;
        let mut conn = self.get_connection()?;
        places
            .order((parent_id.asc().nulls_first(), name.asc()))
            .select(crate::models::Place::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_place(&self, pid: uuid::Uuid) -> Result<crate::models::Place, DatabaseError> {
        use crate::schema::places::dsl::*;
        let mut conn = self.get_connection()?;
        places
            .find(pid)
            .select(crate::models::Place::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_child_places(
        &self,
        parent: uuid::Uuid,
    ) -> Result<Vec<crate::models::Place>, DatabaseError> {
        use crate::schema::places::dsl::*;
        let mut conn = self.get_connection()?;
        places
            .filter(parent_id.eq(Some(parent)))
            .order(name.asc())
            .select(crate::models::Place::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Walk parent links until a root is hit. Returns `[root, …, immediate_parent]`
    /// (i.e. ordered top-down, excluding `pid` itself). Bounded at 32 steps as
    /// a safety net even though the API rejects cycles on every write.
    pub fn place_ancestors(
        &self,
        pid: uuid::Uuid,
    ) -> Result<Vec<crate::models::Place>, DatabaseError> {
        let mut acc = Vec::new();
        let mut current = self.get_place(pid)?.parent_id;
        let mut depth = 0;
        while let Some(parent) = current {
            depth += 1;
            if depth > 32 {
                return Err(DatabaseError::Other(
                    "place ancestor chain exceeded 32 levels".into(),
                ));
            }
            let p = self.get_place(parent)?;
            current = p.parent_id;
            acc.push(p);
        }
        acc.reverse();
        Ok(acc)
    }

    pub fn create_place(
        &self,
        new_place: &crate::models::NewPlace,
    ) -> Result<crate::models::Place, DatabaseError> {
        use crate::schema::places;
        let mut conn = self.get_connection()?;
        diesel::insert_into(places::table)
            .values(new_place)
            .returning(crate::models::Place::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn update_place(
        &self,
        pid: uuid::Uuid,
        changes: &crate::models::UpdatePlace,
    ) -> Result<crate::models::Place, DatabaseError> {
        use crate::schema::places::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(places.find(pid))
            .set(changes)
            .returning(crate::models::Place::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn delete_place(&self, pid: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::places::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(places.find(pid))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Counts of attached entities referencing this place. Used by the API
    /// to render "what's in here" hints.
    pub fn count_place_references(
        &self,
        pid: uuid::Uuid,
    ) -> Result<(i64, i64, i64), DatabaseError> {
        use diesel::dsl::count_star;
        let mut conn = self.get_connection()?;
        let doors_count: i64 = {
            use crate::schema::doors::dsl::*;
            doors
                .filter(place_id_from.eq(Some(pid)).or(place_id_to.eq(Some(pid))))
                .select(count_star())
                .first(&mut conn)
                .map_err(DatabaseError::Diesel)?
        };
        let tools_count: i64 = {
            use crate::schema::tools::dsl::*;
            tools
                .filter(place_id.eq(Some(pid)))
                .select(count_star())
                .first(&mut conn)
                .map_err(DatabaseError::Diesel)?
        };
        let devices_count: i64 = {
            use crate::schema::space_devices::dsl::*;
            space_devices
                .filter(place_id.eq(Some(pid)))
                .filter(deleted_at.is_null())
                .select(count_star())
                .first(&mut conn)
                .map_err(DatabaseError::Diesel)?
        };
        Ok((doors_count, tools_count, devices_count))
    }

    // ── Power topology (#42): circuits / outlets / receptacles ───────────────

    pub fn list_power_circuits(&self) -> Result<Vec<crate::models::PowerCircuit>, DatabaseError> {
        use crate::schema::power_circuits::dsl::*;
        let mut conn = self.get_connection()?;
        power_circuits
            .order((parent_circuit_id.asc().nulls_first(), breaker_label.asc()))
            .select(crate::models::PowerCircuit::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_power_circuit(
        &self,
        cid: uuid::Uuid,
    ) -> Result<crate::models::PowerCircuit, DatabaseError> {
        use crate::schema::power_circuits::dsl::*;
        let mut conn = self.get_connection()?;
        power_circuits
            .find(cid)
            .select(crate::models::PowerCircuit::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Walk `parent_circuit_id` links until a trunk is hit. Returns
    /// `[trunk, ..., immediate_parent]` (top-down, excluding `cid`). Bounded at
    /// 32 steps as a safety net even though the API rejects cycles on every
    /// write. Mirrors `place_ancestors`.
    pub fn power_circuit_ancestors(
        &self,
        cid: uuid::Uuid,
    ) -> Result<Vec<crate::models::PowerCircuit>, DatabaseError> {
        let mut acc = Vec::new();
        let mut current = self.get_power_circuit(cid)?.parent_circuit_id;
        let mut depth = 0;
        while let Some(parent) = current {
            depth += 1;
            if depth > 32 {
                return Err(DatabaseError::Other(
                    "power circuit ancestor chain exceeded 32 levels".into(),
                ));
            }
            let c = self.get_power_circuit(parent)?;
            current = c.parent_circuit_id;
            acc.push(c);
        }
        acc.reverse();
        Ok(acc)
    }

    pub fn create_power_circuit(
        &self,
        new_circuit: &crate::models::NewPowerCircuit,
    ) -> Result<crate::models::PowerCircuit, DatabaseError> {
        use crate::schema::power_circuits;
        let mut conn = self.get_connection()?;
        diesel::insert_into(power_circuits::table)
            .values(new_circuit)
            .returning(crate::models::PowerCircuit::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn update_power_circuit(
        &self,
        cid: uuid::Uuid,
        changes: &crate::models::UpdatePowerCircuit,
    ) -> Result<crate::models::PowerCircuit, DatabaseError> {
        use crate::schema::power_circuits::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(power_circuits.find(cid))
            .set(changes)
            .returning(crate::models::PowerCircuit::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn delete_power_circuit(&self, cid: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::power_circuits::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(power_circuits.find(cid))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_power_outlets(&self) -> Result<Vec<crate::models::PowerOutlet>, DatabaseError> {
        use crate::schema::power_outlets::dsl::*;
        let mut conn = self.get_connection()?;
        power_outlets
            .order(label.asc())
            .select(crate::models::PowerOutlet::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_outlets_for_circuit(
        &self,
        cid: uuid::Uuid,
    ) -> Result<Vec<crate::models::PowerOutlet>, DatabaseError> {
        use crate::schema::power_outlets::dsl::*;
        let mut conn = self.get_connection()?;
        power_outlets
            .filter(circuit_id.eq(cid))
            .order(label.asc())
            .select(crate::models::PowerOutlet::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_power_outlet(
        &self,
        oid: uuid::Uuid,
    ) -> Result<crate::models::PowerOutlet, DatabaseError> {
        use crate::schema::power_outlets::dsl::*;
        let mut conn = self.get_connection()?;
        power_outlets
            .find(oid)
            .select(crate::models::PowerOutlet::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn create_power_outlet(
        &self,
        new_outlet: &crate::models::NewPowerOutlet,
    ) -> Result<crate::models::PowerOutlet, DatabaseError> {
        use crate::schema::power_outlets;
        let mut conn = self.get_connection()?;
        diesel::insert_into(power_outlets::table)
            .values(new_outlet)
            .returning(crate::models::PowerOutlet::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn update_power_outlet(
        &self,
        oid: uuid::Uuid,
        changes: &crate::models::UpdatePowerOutlet,
    ) -> Result<crate::models::PowerOutlet, DatabaseError> {
        use crate::schema::power_outlets::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(power_outlets.find(oid))
            .set(changes)
            .returning(crate::models::PowerOutlet::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn delete_power_outlet(&self, oid: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::power_outlets::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(power_outlets.find(oid))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_receptacles_for_outlet(
        &self,
        oid: uuid::Uuid,
    ) -> Result<Vec<crate::models::PowerReceptacle>, DatabaseError> {
        use crate::schema::power_receptacles::dsl::*;
        let mut conn = self.get_connection()?;
        power_receptacles
            .filter(outlet_id.eq(oid))
            .order(label.asc())
            .select(crate::models::PowerReceptacle::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_power_receptacles(
        &self,
    ) -> Result<Vec<crate::models::PowerReceptacle>, DatabaseError> {
        use crate::schema::power_receptacles::dsl::*;
        let mut conn = self.get_connection()?;
        power_receptacles
            .order(label.asc())
            .select(crate::models::PowerReceptacle::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_power_receptacle(
        &self,
        rid: uuid::Uuid,
    ) -> Result<crate::models::PowerReceptacle, DatabaseError> {
        use crate::schema::power_receptacles::dsl::*;
        let mut conn = self.get_connection()?;
        power_receptacles
            .find(rid)
            .select(crate::models::PowerReceptacle::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn create_power_receptacle(
        &self,
        new_receptacle: &crate::models::NewPowerReceptacle,
    ) -> Result<crate::models::PowerReceptacle, DatabaseError> {
        use crate::schema::power_receptacles;
        let mut conn = self.get_connection()?;
        diesel::insert_into(power_receptacles::table)
            .values(new_receptacle)
            .returning(crate::models::PowerReceptacle::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn update_power_receptacle(
        &self,
        rid: uuid::Uuid,
        changes: &crate::models::UpdatePowerReceptacle,
    ) -> Result<crate::models::PowerReceptacle, DatabaseError> {
        use crate::schema::power_receptacles::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(power_receptacles.find(rid))
            .set(changes)
            .returning(crate::models::PowerReceptacle::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn delete_power_receptacle(&self, rid: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::power_receptacles::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(power_receptacles.find(rid))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Assign a tool to a receptacle, or clear it (`None`). The partial-unique
    /// index on `tools.receptacle_id` makes a second tool claiming a live
    /// receptacle a unique violation (409), not a silent double-binding.
    /// Returns the number of tool rows changed (0 = no such tool).
    pub fn assign_tool_receptacle(
        &self,
        tid: uuid::Uuid,
        rid: Option<uuid::Uuid>,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::tools::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(tools.find(tid))
            .set((receptacle_id.eq(rid), updated_at.eq(chrono::Utc::now())))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // ── Tool power telemetry (#43): latest-per-tool ─────────────────────────

    /// Insert-or-update the latest reading for a tool, keeping exactly one row
    /// per tool (`ON CONFLICT (tool_id)`). Returns the stored row.
    pub fn upsert_tool_power_state(
        &self,
        reading: &crate::models::NewToolPowerState,
    ) -> Result<crate::models::ToolPowerState, DatabaseError> {
        use crate::schema::tool_power_state::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::insert_into(tool_power_state)
            .values(reading)
            .on_conflict(tool_id)
            .do_update()
            .set((
                last_draw_amps.eq(&reading.last_draw_amps),
                last_voltage.eq(&reading.last_voltage),
                reported_max_voltage.eq(&reading.reported_max_voltage),
                reported_amperage_limit.eq(&reading.reported_amperage_limit),
                last_reported_at.eq(&reading.last_reported_at),
                last_relay_on.eq(&reading.last_relay_on),
                power_evidence_since.eq(&reading.power_evidence_since),
                updated_at.eq(chrono::Utc::now()),
            ))
            .returning(crate::models::ToolPowerState::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// When each tool was last reported as drawing unauthorized power.
    ///
    /// Compared against `power_evidence_since` by the caller so a report is made
    /// once per EPISODE rather than once per tool ever: when the tool is
    /// switched off legitimately the evidence clock resets, and a later bypass
    /// starts a new run that deserves its own row. Reporting once per tool
    /// forever would mean the second incident is invisible.
    pub fn latest_unauthorized_power_reports(
        &self,
    ) -> Result<std::collections::HashMap<String, chrono::DateTime<chrono::Utc>>, DatabaseError>
    {
        use diesel::sql_types::{Text, Timestamptz};

        #[derive(diesel::QueryableByName)]
        struct Row {
            #[diesel(sql_type = Text)]
            tool_id: String,
            #[diesel(sql_type = Timestamptz)]
            reported_at: chrono::DateTime<chrono::Utc>,
        }

        let mut conn = self.get_connection()?;
        let rows: Vec<Row> = diesel::sql_query(
            "SELECT DISTINCT ON (event_data->>'tool_id') \
                    event_data->>'tool_id' AS tool_id, created_at AS reported_at \
             FROM audit_logs \
             WHERE event_type = 'unauthorized_power_detected' \
               AND event_data->>'tool_id' IS NOT NULL \
             ORDER BY event_data->>'tool_id', created_at DESC",
        )
        .load(&mut conn)
        .map_err(DatabaseError::Diesel)?;

        Ok(rows
            .into_iter()
            .map(|r| (r.tool_id, r.reported_at))
            .collect())
    }

    /// The most recently recorded isolation state per unbound device, from the
    /// audit trail -- the device-keyed twin of
    /// [`Self::latest_module_liveness_records`], so the unbound sweep is
    /// transition-based across a restart for the same reason.
    pub fn latest_device_isolation_records(
        &self,
    ) -> Result<std::collections::HashMap<String, String>, DatabaseError> {
        use diesel::sql_types::Text;

        #[derive(diesel::QueryableByName)]
        struct Row {
            #[diesel(sql_type = Text)]
            device_id: String,
            #[diesel(sql_type = Text)]
            state: String,
        }

        let mut conn = self.get_connection()?;
        let rows: Vec<Row> = diesel::sql_query(
            "SELECT DISTINCT ON (event_data->>'device_id') \
                    event_data->>'device_id' AS device_id, \
                    COALESCE(event_data->>'state', 'silent') AS state \
             FROM audit_logs \
             WHERE event_type = 'edge_isolation_reported' \
               AND event_data->>'device_id' IS NOT NULL \
             ORDER BY event_data->>'device_id', created_at DESC",
        )
        .load(&mut conn)
        .map_err(DatabaseError::Diesel)?;

        Ok(rows.into_iter().map(|r| (r.device_id, r.state)).collect())
    }

    /// The latest reading for one tool, if it has ever reported.
    pub fn get_tool_power_state(
        &self,
        tid: uuid::Uuid,
    ) -> Result<Option<crate::models::ToolPowerState>, DatabaseError> {
        use crate::schema::tool_power_state::dsl::*;
        let mut conn = self.get_connection()?;
        tool_power_state
            .filter(tool_id.eq(tid))
            .select(crate::models::ToolPowerState::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_tool_power_state(
        &self,
    ) -> Result<Vec<crate::models::ToolPowerState>, DatabaseError> {
        use crate::schema::tool_power_state::dsl::*;
        let mut conn = self.get_connection()?;
        tool_power_state
            .select(crate::models::ToolPowerState::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every tool's `(id, receptacle_id)`, unpaginated -- for resolving which
    /// circuit a tool's draw belongs to when aggregating. `get_tools` paginates,
    /// so it cannot be used for a total that must cover every tool.
    pub fn all_tool_receptacle_links(
        &self,
    ) -> Result<Vec<(uuid::Uuid, Option<uuid::Uuid>)>, DatabaseError> {
        use crate::schema::tools::dsl::*;
        let mut conn = self.get_connection()?;
        tools
            .select((id, receptacle_id))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    // ── Power interrupt / lockout (#44) ──────────────────────────────────────

    /// Summed latest draw per circuit (every circuit present, 0 when idle),
    /// resolving each tool through receptacle -> outlet -> circuit. The one place
    /// this aggregation lives; the telemetry endpoint and the overage evaluator
    /// both read it so they cannot disagree.
    pub fn circuit_draw_totals(
        &self,
    ) -> Result<Vec<(uuid::Uuid, bigdecimal::BigDecimal)>, DatabaseError> {
        use std::collections::HashMap;

        let states = self.list_tool_power_state()?;
        let links = self.all_tool_receptacle_links()?;
        let receptacles = self.list_power_receptacles()?;
        let outlets = self.list_power_outlets()?;
        let circuits = self.list_power_circuits()?;

        let recep_to_outlet: HashMap<uuid::Uuid, uuid::Uuid> =
            receptacles.iter().map(|r| (r.id, r.outlet_id)).collect();
        let outlet_to_circuit: HashMap<uuid::Uuid, uuid::Uuid> =
            outlets.iter().map(|o| (o.id, o.circuit_id)).collect();
        let tool_to_receptacle: HashMap<uuid::Uuid, uuid::Uuid> = links
            .into_iter()
            .filter_map(|(t, r)| r.map(|r| (t, r)))
            .collect();

        // The DB loads are the I/O; the per-circuit summation is pure and
        // unit-tested directly (see `sum_draw_per_circuit`).
        let circuit_ids: Vec<uuid::Uuid> = circuits.iter().map(|c| c.id).collect();
        let tool_draws: Vec<(uuid::Uuid, bigdecimal::BigDecimal)> = states
            .iter()
            .filter_map(|s| s.last_draw_amps.as_ref().map(|d| (s.tool_id, d.clone())))
            .collect();
        Ok(sum_draw_per_circuit(
            &circuit_ids,
            &tool_draws,
            &tool_to_receptacle,
            &recep_to_outlet,
            &outlet_to_circuit,
        ))
    }

    /// True if this tool must be denied for a power reason: its OWN firmware
    /// self-trip lockout, OR its CIRCUIT's lockout. A tool with no receptacle
    /// (battery/unmapped) has no circuit, so only its own lockout applies.
    pub fn tool_is_locked_out(&self, tid: uuid::Uuid) -> Result<bool, DatabaseError> {
        let mut conn = self.get_connection()?;

        // Tool-scoped (firmware self-trip).
        {
            use crate::schema::tool_power_state::dsl as tps;
            let own: Option<bool> = tps::tool_power_state
                .find(tid)
                .select(tps::locked_out)
                .first(&mut conn)
                .optional()
                .map_err(DatabaseError::Diesel)?;
            if own == Some(true) {
                return Ok(true);
            }
        }

        // Circuit-scoped: tool -> receptacle -> outlet -> circuit.
        let receptacle_id: Option<uuid::Uuid> = {
            use crate::schema::tools::dsl as t;
            t::tools
                .find(tid)
                .select(t::receptacle_id)
                .first::<Option<uuid::Uuid>>(&mut conn)
                .optional()
                .map_err(DatabaseError::Diesel)?
                .flatten()
        };
        let Some(rid) = receptacle_id else {
            return Ok(false);
        };
        let outlet_id: Option<uuid::Uuid> = {
            use crate::schema::power_receptacles::dsl as r;
            r::power_receptacles
                .find(rid)
                .select(r::outlet_id)
                .first(&mut conn)
                .optional()
                .map_err(DatabaseError::Diesel)?
        };
        let Some(oid) = outlet_id else {
            return Ok(false);
        };
        let circuit_id: Option<uuid::Uuid> = {
            use crate::schema::power_outlets::dsl as o;
            o::power_outlets
                .find(oid)
                .select(o::circuit_id)
                .first(&mut conn)
                .optional()
                .map_err(DatabaseError::Diesel)?
        };
        let Some(cid) = circuit_id else {
            return Ok(false);
        };
        use crate::schema::power_circuits::dsl as c;
        let locked: Option<bool> = c::power_circuits
            .find(cid)
            .select(c::locked_out)
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;
        Ok(locked == Some(true))
    }

    pub fn engage_circuit_lockout(
        &self,
        cid: uuid::Uuid,
        source: &str,
        reason: &str,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::power_circuits::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(power_circuits.find(cid).filter(locked_out.eq(false)))
            .set((
                locked_out.eq(true),
                lockout_source.eq(Some(source.to_string())),
                lockout_reason.eq(Some(reason.to_string())),
                locked_out_at.eq(Some(chrono::Utc::now())),
                updated_at.eq(chrono::Utc::now()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn clear_circuit_lockout(
        &self,
        cid: uuid::Uuid,
        by: Option<uuid::Uuid>,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::power_circuits::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(power_circuits.find(cid))
            .set((
                locked_out.eq(false),
                lockout_source.eq(None::<String>),
                lockout_reason.eq(None::<String>),
                locked_out_at.eq(None::<chrono::DateTime<chrono::Utc>>),
                locked_out_by.eq(by),
                updated_at.eq(chrono::Utc::now()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Returns the number of rows written (always 1 -- it is an upsert, so a
    /// self-trip that arrives before any reading still records the lockout).
    pub fn engage_tool_lockout(
        &self,
        tid: uuid::Uuid,
        reason: &str,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::tool_power_state::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::insert_into(tool_power_state)
            .values((
                tool_id.eq(tid),
                locked_out.eq(true),
                lockout_reason.eq(Some(reason.to_string())),
                locked_out_at.eq(Some(chrono::Utc::now())),
            ))
            .on_conflict(tool_id)
            .do_update()
            .set((
                locked_out.eq(true),
                lockout_reason.eq(Some(reason.to_string())),
                locked_out_at.eq(Some(chrono::Utc::now())),
                updated_at.eq(chrono::Utc::now()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn clear_tool_lockout(&self, tid: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::tool_power_state::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(tool_power_state.find(tid))
            .set((
                locked_out.eq(false),
                lockout_reason.eq(None::<String>),
                locked_out_at.eq(None::<chrono::DateTime<chrono::Utc>>),
                updated_at.eq(chrono::Utc::now()),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Recompute every circuit's summed draw and engage a `server_aggregate`
    /// lockout on any that now EXCEED their amperage_limit and are not already
    /// locked. Returns the circuits it just tripped as `(id, total, limit)` so
    /// the caller can audit and re-broadcast. Strictly `>`: a circuit at exactly
    /// its rating is at capacity, not overloaded.
    pub fn evaluate_circuit_overages(
        &self,
    ) -> Result<Vec<(uuid::Uuid, bigdecimal::BigDecimal, bigdecimal::BigDecimal)>, DatabaseError>
    {
        let totals = self.circuit_draw_totals()?;
        let circuits = self.list_power_circuits()?;

        // The over-limit selection (strictly `>`, skipping already-locked
        // circuits) is pure and unit-tested directly (see `overloaded_circuits`);
        // only the lockout write below touches the DB.
        let candidates: Vec<(uuid::Uuid, bigdecimal::BigDecimal, bool)> = circuits
            .iter()
            .map(|c| (c.id, c.amperage_limit.clone(), c.locked_out))
            .collect();
        let mut tripped = Vec::new();
        for (id, total, limit) in overloaded_circuits(&candidates, &totals) {
            let n = self.engage_circuit_lockout(
                id,
                "server_aggregate",
                &format!("summed draw {total} A exceeds circuit limit {limit} A"),
            )?;
            if n > 0 {
                tripped.push((id, total, limit));
            }
        }
        Ok(tripped)
    }

    /// Build the power-lockout + topology snapshot the server pushes to the edge
    /// (#48): the currently-locked tool ids (own firmware self-trip OR their
    /// circuit), plus every circuit's amperage limit and every tool's resolved
    /// circuit, so the edge can fail-secure and aggregate draw locally. Computed
    /// from a handful of small loads (no N+1 `tool_is_locked_out` walk).
    pub fn power_state_snapshot(&self) -> Result<css_lib::wire::PowerStatePayload, DatabaseError> {
        use std::collections::{HashMap, HashSet};

        let circuits = self.list_power_circuits()?;
        let receptacles = self.list_power_receptacles()?;
        let outlets = self.list_power_outlets()?;
        let states = self.list_tool_power_state()?;

        let tool_rows: Vec<(uuid::Uuid, Option<String>, Option<uuid::Uuid>)> = {
            use crate::schema::tools::dsl::*;
            let mut conn = self.get_connection()?;
            tools
                .select((id, external_id, receptacle_id))
                .load(&mut conn)
                .map_err(DatabaseError::Diesel)?
        };

        let recep_to_outlet: HashMap<uuid::Uuid, uuid::Uuid> =
            receptacles.iter().map(|r| (r.id, r.outlet_id)).collect();
        let outlet_to_circuit: HashMap<uuid::Uuid, uuid::Uuid> =
            outlets.iter().map(|o| (o.id, o.circuit_id)).collect();
        let locked_circuits: HashSet<uuid::Uuid> = circuits
            .iter()
            .filter(|c| c.locked_out)
            .map(|c| c.id)
            .collect();
        let own_locked: HashSet<uuid::Uuid> = states
            .iter()
            .filter(|s| s.locked_out)
            .map(|s| s.tool_id)
            .collect();

        let tool_circuit = |receptacle_id: Option<uuid::Uuid>| -> Option<uuid::Uuid> {
            let rid = receptacle_id?;
            let oid = recep_to_outlet.get(&rid)?;
            outlet_to_circuit.get(oid).copied()
        };

        let mut locked_tool_ids = Vec::new();
        let mut tools_out = Vec::new();
        for (tid, ext, rid) in tool_rows {
            let circuit = tool_circuit(rid);
            let locked =
                own_locked.contains(&tid) || circuit.is_some_and(|c| locked_circuits.contains(&c));
            if locked {
                locked_tool_ids.push(tid.to_string());
            }
            tools_out.push(css_lib::wire::PowerStateTool {
                id: tid.to_string(),
                external_id: ext,
                circuit_id: circuit.map(|c| c.to_string()),
            });
        }

        Ok(css_lib::wire::PowerStatePayload {
            as_of: chrono::Utc::now().to_rfc3339(),
            locked_tool_ids,
            circuits: circuits
                .iter()
                .map(|c| css_lib::wire::PowerStateCircuit {
                    id: c.id.to_string(),
                    amperage_limit: c.amperage_limit.to_string(),
                })
                .collect(),
            tools: tools_out,
        })
    }

    /// Set / clear the `place_id` on a device.
    pub fn set_space_device_place(
        &self,
        device_id: uuid::Uuid,
        new_place: Option<uuid::Uuid>,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::space_devices::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::update(space_devices.filter(id.eq(device_id)))
            .set((place_id.eq(new_place), updated_at.eq(chrono::Utc::now())))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every active user. Used by the door state compiler to expand role
    /// rules to a flat card allow-list.
    pub fn list_active_users(&self) -> Result<Vec<crate::models::User>, DatabaseError> {
        use crate::schema::users::dsl::*;
        let mut conn = self.get_connection()?;
        users
            .filter(is_active.eq(true))
            .select(crate::models::User::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Recompute `users.mfa_enrolled_at` for a user based on whether any
    /// confirmed method exists. Call after add/remove operations.
    pub fn recompute_user_mfa_enrolled(&self, uid: uuid::Uuid) -> Result<bool, DatabaseError> {
        let has_totp = self
            .list_user_totp(uid)?
            .iter()
            .any(|t| t.confirmed_at.is_some());
        let has_webauthn = !self.list_user_webauthn(uid)?.is_empty();
        let enrolled = has_totp || has_webauthn;
        self.set_user_mfa_enrolled(
            uid,
            if enrolled {
                Some(chrono::Utc::now())
            } else {
                None
            },
        )?;
        Ok(enrolled)
    }
}

// ---------------------------------------------------------------------------
// Profile config version history
// ---------------------------------------------------------------------------

impl DatabaseManager {
    /// Insert a new profile-field-schema version. `version` is one past the
    /// current highest version (starting at 1), computed inside the same
    /// transaction as the insert so concurrent admin edits can't race onto
    /// the same version number.
    pub fn insert_profile_config_version(
        &self,
        fields: serde_json::Value,
        enabled: bool,
        creator: Option<uuid::Uuid>,
    ) -> Result<crate::models::ProfileConfigVersion, DatabaseError> {
        use crate::schema::profile_config_versions::dsl::*;
        let mut conn = self.get_connection()?;

        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let current_max: Option<i64> = profile_config_versions
                .select(diesel::dsl::max(version))
                .first(conn)?;

            let new_version = crate::models::NewProfileConfigVersion {
                version: current_max.unwrap_or(0) + 1,
                profile_fields: fields,
                created_by: creator,
                profiles_enabled: enabled,
            };

            diesel::insert_into(profile_config_versions)
                .values(&new_version)
                .returning(crate::models::ProfileConfigVersion::as_returning())
                .get_result(conn)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// The current (highest-version) profile field schema, if any versions
    /// have ever been saved.
    pub fn get_latest_profile_config_version(
        &self,
    ) -> Result<Option<crate::models::ProfileConfigVersion>, DatabaseError> {
        use crate::schema::profile_config_versions::dsl::*;
        let mut conn = self.get_connection()?;
        profile_config_versions
            .order(version.desc())
            .select(crate::models::ProfileConfigVersion::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// A single version by its version number.
    pub fn get_profile_config_version(
        &self,
        version_number: i64,
    ) -> Result<Option<crate::models::ProfileConfigVersion>, DatabaseError> {
        use crate::schema::profile_config_versions::dsl::*;
        let mut conn = self.get_connection()?;
        profile_config_versions
            .filter(version.eq(version_number))
            .select(crate::models::ProfileConfigVersion::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Version history, newest first.
    pub fn list_profile_config_versions(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<crate::models::ProfileConfigVersion>, DatabaseError> {
        use crate::schema::profile_config_versions::dsl::*;
        let mut conn = self.get_connection()?;
        profile_config_versions
            .order(version.desc())
            .limit(limit)
            .offset(offset)
            .select(crate::models::ProfileConfigVersion::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }
}

// ── Tool module bindings + interlocks (#83) ───────────────────────────────────

impl DatabaseManager {
    pub fn list_tool_modules(&self) -> Result<Vec<crate::models::DeviceBinding>, DatabaseError> {
        use crate::schema::device_bindings::dsl::*;
        let mut conn = self.get_connection()?;
        device_bindings
            .order((resource_id.asc(), role.asc(), name.asc()))
            .select(crate::models::DeviceBinding::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_tool_modules_for_tool(
        &self,
        tid: uuid::Uuid,
    ) -> Result<Vec<crate::models::DeviceBinding>, DatabaseError> {
        use crate::schema::device_bindings::dsl::*;
        let mut conn = self.get_connection()?;
        device_bindings
            .filter(resource_id.eq(tid))
            .order((role.asc(), name.asc()))
            .select(crate::models::DeviceBinding::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn create_tool_module(
        &self,
        new_module: &crate::models::NewDeviceBinding,
    ) -> Result<crate::models::DeviceBinding, DatabaseError> {
        use crate::schema::device_bindings;
        let mut conn = self.get_connection()?;
        diesel::insert_into(device_bindings::table)
            .values(new_module)
            .returning(crate::models::DeviceBinding::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// One binding by id, or `None`. #101: the delete path needs the row *before*
    /// it is removed, so it can tell the device that was bound that the resource
    /// has left its snapshot.
    pub fn get_device_binding(
        &self,
        binding_id: uuid::Uuid,
    ) -> Result<Option<crate::models::DeviceBinding>, DatabaseError> {
        use crate::schema::device_bindings::dsl::*;
        let mut conn = self.get_connection()?;
        device_bindings
            .find(binding_id)
            .select(crate::models::DeviceBinding::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Row count, not `()`: the caller answers 404 rather than 200 for an id
    /// that matched nothing (see `checks/tests/writes_report_what_they_changed.rs`).
    pub fn delete_tool_module(&self, mid: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::device_bindings::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(device_bindings.find(mid))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_tool_interlocks(&self) -> Result<Vec<crate::models::ToolInterlock>, DatabaseError> {
        use crate::schema::tool_interlocks::dsl::*;
        let mut conn = self.get_connection()?;
        tool_interlocks
            .order((tool_id.asc(), kind.asc(), condition.asc()))
            .select(crate::models::ToolInterlock::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn list_tool_interlocks_for_tool(
        &self,
        tid: uuid::Uuid,
    ) -> Result<Vec<crate::models::ToolInterlock>, DatabaseError> {
        use crate::schema::tool_interlocks::dsl::*;
        let mut conn = self.get_connection()?;
        tool_interlocks
            .filter(tool_id.eq(tid))
            .order((kind.asc(), condition.asc()))
            .select(crate::models::ToolInterlock::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn create_tool_interlock(
        &self,
        new_interlock: &crate::models::NewToolInterlock,
    ) -> Result<crate::models::ToolInterlock, DatabaseError> {
        use crate::schema::tool_interlocks;
        let mut conn = self.get_connection()?;
        diesel::insert_into(tool_interlocks::table)
            .values(new_interlock)
            .returning(crate::models::ToolInterlock::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Row count; see `delete_tool_module`.
    pub fn delete_tool_interlock(&self, iid: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::tool_interlocks::dsl::*;
        let mut conn = self.get_connection()?;
        diesel::delete(tool_interlocks.find(iid))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every tool's `external_id`, for stringifying the module-state snapshot.
    pub fn tool_external_ids(&self) -> Result<Vec<(uuid::Uuid, Option<String>)>, DatabaseError> {
        use crate::schema::tools::dsl::*;
        let mut conn = self.get_connection()?;
        tools
            .select((id, external_id))
            .load::<(uuid::Uuid, Option<String>)>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every device bound to a tool through `tool_modules`, with the module's
    /// own id/name and when the device last reported.
    ///
    /// A device bound in more than one role appears once per binding: the
    /// liveness question is asked of the binding, so a reader and a plug that
    /// happen to be the same physical box are still two things to notice.
    #[allow(clippy::type_complexity)]
    pub fn bound_modules_with_liveness(
        &self,
    ) -> Result<
        Vec<(
            uuid::Uuid,
            String,
            String,
            uuid::Uuid,
            Option<chrono::DateTime<chrono::Utc>>,
        )>,
        DatabaseError,
    > {
        use crate::schema::{device_bindings, space_devices};
        let mut conn = self.get_connection()?;
        device_bindings::table
            .inner_join(space_devices::table.on(space_devices::id.eq(device_bindings::device_id)))
            .filter(space_devices::deleted_at.is_null())
            .select((
                device_bindings::id,
                device_bindings::name,
                device_bindings::role,
                device_bindings::device_id,
                space_devices::last_seen_at,
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Devices that are NOT bound to any tool as a module, with their liveness.
    ///
    /// The module sweep only sees devices in `tool_modules`, which leaves the
    /// edge coordinators themselves uncovered -- an edge is not bound to a tool
    /// as a reader or a plug, so a dark edge would have been invisible to a
    /// sweep that only walked bindings. These are the rest.
    pub fn unbound_devices_with_liveness(
        &self,
    ) -> Result<Vec<(uuid::Uuid, String, Option<chrono::DateTime<chrono::Utc>>)>, DatabaseError>
    {
        use crate::schema::{device_bindings, space_devices};
        let mut conn = self.get_connection()?;
        let bound: Vec<uuid::Uuid> = device_bindings::table
            .select(device_bindings::device_id)
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        space_devices::table
            .filter(space_devices::deleted_at.is_null())
            .filter(diesel::dsl::not(space_devices::id.eq_any(bound)))
            .select((
                space_devices::id,
                space_devices::name,
                space_devices::last_seen_at,
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// The most recently *recorded* liveness state per module, read back out of
    /// the audit trail.
    ///
    /// Deriving this from the log rather than from memory is what makes the
    /// sweep transition-based across a restart: a server that came back up would
    /// otherwise have no idea it had already reported a module silent, and would
    /// say so again on its first sweep. The audit log is the record of truth, so
    /// it is also the right place to ask what has already been said.
    pub fn latest_module_liveness_records(
        &self,
    ) -> Result<std::collections::HashMap<String, String>, DatabaseError> {
        use diesel::sql_types::Text;

        #[derive(diesel::QueryableByName)]
        struct Row {
            #[diesel(sql_type = Text)]
            module_id: String,
            #[diesel(sql_type = Text)]
            event_type: String,
        }

        let mut conn = self.get_connection()?;
        let rows: Vec<Row> = diesel::sql_query(
            "SELECT DISTINCT ON (event_data->>'module_id') \
                    event_data->>'module_id' AS module_id, event_type \
             FROM audit_logs \
             WHERE event_type IN ('tool_module_silent', 'tool_module_returned') \
               AND event_data->>'module_id' IS NOT NULL \
             ORDER BY event_data->>'module_id', created_at DESC",
        )
        .load(&mut conn)
        .map_err(DatabaseError::Diesel)?;

        Ok(rows
            .into_iter()
            .map(|r| (r.module_id, r.event_type))
            .collect())
    }

    /// The `module/state` snapshot (#83): every tool that has at least one module
    /// bound or one interlock defined, with its wiring and rules.
    ///
    /// Only wired resources appear. A resource with no bindings has nothing for
    /// the edge to coordinate, and sending an empty entry for every tool in the
    /// space would make the common case (few wired resources) pay for the rare
    /// one.
    ///
    /// #182: every resource with a binding is in it -- a door with a coordinator
    /// and a strike as much as a tool with a plug -- each entry naming its
    /// `kind`. Until #182 doors were skipped here, which left the one actuator a
    /// door has invisible to the device holding it.
    pub fn module_state_snapshot(
        &self,
    ) -> Result<css_lib::wire::ToolModuleStatePayload, DatabaseError> {
        use std::collections::BTreeMap;

        let modules = self.list_tool_modules()?;
        let interlocks = self.list_tool_interlocks()?;
        let external: std::collections::HashMap<uuid::Uuid, Option<String>> =
            self.tool_external_ids()?.into_iter().collect();
        let profiles: std::collections::HashMap<uuid::Uuid, (String, String)> = self
            .resource_profiles()?
            .into_iter()
            .map(|(id, kind, profile)| (id, (kind, profile)))
            .collect();
        // #249: what the coordinator seals, and refuses unsigned.
        let signed = self.signed_resources()?;

        // BTreeMap so the snapshot is ordered and therefore diffable between
        // builds; an unordered snapshot would churn on every rebuild.
        // #190: one "in use" per resource whatever its kind -- a tool's
        // status, a door's open session -- so the coordinator reconciles a
        // room the way it reconciles a tool.
        let in_use: std::collections::HashSet<uuid::Uuid> = self
            .get_inuse_tools()?
            .into_iter()
            .map(|t| t.id)
            .chain(
                self.open_resource_sessions()?
                    .into_iter()
                    .map(|s| s.resource_id),
            )
            .collect();

        let mut by_resource: BTreeMap<uuid::Uuid, css_lib::wire::ToolModuleTool> = BTreeMap::new();
        let entry_for = |id: uuid::Uuid| css_lib::wire::ToolModuleTool {
            tool_id: id.to_string(),
            external_id: external.get(&id).cloned().flatten(),
            in_use: in_use.contains(&id),
            require_signed: signed.contains(&id),
            kind: profiles
                .get(&id)
                .map(|(kind, _)| kind.clone())
                .unwrap_or_else(|| crate::models::ResourceKind::Tool.as_str().to_string()),
            session_profile: profiles
                .get(&id)
                .map(|(_, profile)| profile.clone())
                .unwrap_or_default(),
            modules: Vec::new(),
            interlocks: Vec::new(),
            power_fails_safe: false,
        };

        for m in modules {
            by_resource
                .entry(m.resource_id)
                .or_insert_with(|| entry_for(m.resource_id))
                .modules
                .push(css_lib::wire::DeviceBinding {
                    id: m.id.to_string(),
                    device_id: m.device_id.to_string(),
                    role: m.role,
                    name: m.name,
                    params: m.params,
                    on_disconnect: m.on_disconnect,
                    start_stage: m.start_stage,
                    start_delay_ms: m.start_delay_ms,
                    run_on_ms: m.run_on_ms,
                    pulse_ms: m.pulse_ms,
                    hold_open_access: m.hold_open_access,
                });
        }

        // A disabled rule is not enforced, so it is not sent. The edge decides
        // from what it holds; shipping a rule it must remember not to apply is a
        // second place for the enabled/disabled decision to be got wrong.
        for i in interlocks.into_iter().filter(|i| i.enabled) {
            by_resource
                .entry(i.tool_id)
                .or_insert_with(|| entry_for(i.tool_id))
                .interlocks
                .push(css_lib::wire::ToolInterlockRule {
                    id: i.id.to_string(),
                    kind: i.kind,
                    condition: i.condition,
                    source_module_id: i.source_module_id.map(|s| s.to_string()),
                    debounce_ms: i.debounce_ms,
                    latch: i.latch,
                    reset: i.reset,
                    enforcement: i.enforcement,
                });
        }

        // Derived once the bindings are in place: whether the modules that
        // actually switch this tool can reach a safe state unaided. #101: the
        // enforcement descriptors are a property of the DEVICE now, so read them
        // off each power binding's device rather than the binding's `params`. A
        // device we cannot load contributes nothing -- the deny-biased default --
        // and `power_can_fail_safe` treats an empty set as "not fail-safe".
        let mut tools: Vec<css_lib::wire::ToolModuleTool> = by_resource.into_values().collect();
        for t in tools.iter_mut() {
            let mut power: Vec<css_lib::capabilities::ModuleCapabilities> = Vec::new();
            for m in t
                .modules
                .iter()
                .filter(|m| m.role == crate::models::binding_role::POWER)
            {
                if let Ok(device_id) = uuid::Uuid::parse_str(&m.device_id) {
                    if let Some(v) = self.space_device_capabilities(device_id)? {
                        power
                            .push(css_lib::capabilities::DeviceCapabilities::from_value(&v).module);
                    }
                }
            }
            t.power_fails_safe = css_lib::capabilities::power_can_fail_safe(&power);
        }

        Ok(css_lib::wire::ToolModuleStatePayload {
            as_of: chrono::Utc::now().to_rfc3339(),
            tools,
        })
    }
}

// ── Power aggregation: the pure arithmetic behind the lockout (#44/#53) ───────
//
// These are the safety calculation split out from their DB methods so they can
// be unit-tested directly (the e2e `circuits` stage exercises the same math end
// to end, but a pure test is a cheaper, sharper oracle for the boundary and the
// blast radius). `circuit_draw_totals` and `evaluate_circuit_overages` are the
// only callers.

/// Sum each tool's latest draw onto its circuit via the
/// tool -> receptacle -> outlet -> circuit maps. Every circuit in `circuit_ids`
/// is present in the result (0 when idle); a tool that resolves to no circuit
/// contributes nowhere. Sorted by circuit id.
fn sum_draw_per_circuit(
    circuit_ids: &[uuid::Uuid],
    tool_draws: &[(uuid::Uuid, bigdecimal::BigDecimal)],
    tool_to_receptacle: &std::collections::HashMap<uuid::Uuid, uuid::Uuid>,
    recep_to_outlet: &std::collections::HashMap<uuid::Uuid, uuid::Uuid>,
    outlet_to_circuit: &std::collections::HashMap<uuid::Uuid, uuid::Uuid>,
) -> Vec<(uuid::Uuid, bigdecimal::BigDecimal)> {
    use bigdecimal::BigDecimal;
    use std::collections::HashMap;

    let mut totals: HashMap<uuid::Uuid, BigDecimal> = circuit_ids
        .iter()
        .map(|c| (*c, BigDecimal::from(0)))
        .collect();
    for (tool_id, draw) in tool_draws {
        let Some(rid) = tool_to_receptacle.get(tool_id) else {
            continue;
        };
        let Some(oid) = recep_to_outlet.get(rid) else {
            continue;
        };
        let Some(cid) = outlet_to_circuit.get(oid) else {
            continue;
        };
        let entry = totals.entry(*cid).or_insert_with(|| BigDecimal::from(0));
        *entry = entry.clone() + draw.clone();
    }
    let mut out: Vec<(uuid::Uuid, BigDecimal)> = totals.into_iter().collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Select the circuits that must trip: summed draw strictly greater than the
/// amperage limit and not already locked, as `(id, total, limit)`, preserving
/// the input order. Strictly `>` -- a circuit at exactly its rating is at
/// capacity, not overloaded. A circuit with no reported draw is treated as 0.
fn overloaded_circuits(
    circuits: &[(uuid::Uuid, bigdecimal::BigDecimal, bool)],
    totals: &[(uuid::Uuid, bigdecimal::BigDecimal)],
) -> Vec<(uuid::Uuid, bigdecimal::BigDecimal, bigdecimal::BigDecimal)> {
    use bigdecimal::BigDecimal;

    let mut out = Vec::new();
    for (id, limit, locked) in circuits {
        if *locked {
            continue;
        }
        let total = totals
            .iter()
            .find(|(cid, _)| cid == id)
            .map(|(_, t)| t.clone())
            .unwrap_or_else(|| BigDecimal::from(0));
        if &total > limit {
            out.push((*id, total, limit.clone()));
        }
    }
    out
}

#[cfg(test)]
mod overage_math_tests {
    use super::{overloaded_circuits, sum_draw_per_circuit};
    use bigdecimal::BigDecimal;
    use std::collections::HashMap;
    use uuid::Uuid;

    fn bd(n: i64) -> BigDecimal {
        BigDecimal::from(n)
    }
    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn overloaded_trips_only_the_over_limit_unlocked_circuit() {
        let (c1, c2, c3) = (id(1), id(2), id(3));
        // c1 over (12 > 10); c2 exactly at rating (not over); c3 over but ALREADY
        // locked (must be skipped, not re-tripped).
        let circuits = vec![(c1, bd(10), false), (c2, bd(10), false), (c3, bd(10), true)];
        let totals = vec![(c1, bd(12)), (c2, bd(10)), (c3, bd(99))];
        let trip = overloaded_circuits(&circuits, &totals);
        // Blast radius: only c1.
        assert_eq!(
            trip.iter().map(|(i, _, _)| *i).collect::<Vec<_>>(),
            vec![c1]
        );
        assert_eq!(trip[0].1, bd(12), "surfaces the summed total");
        assert_eq!(trip[0].2, bd(10), "surfaces the limit");
    }

    #[test]
    fn the_strict_greater_than_boundary_holds_from_both_sides() {
        // Self-test the safety boundary: under and AT the rating do not trip;
        // one unit over does. A `>=` regression would fail the "at" case.
        let c = id(1);
        assert!(
            overloaded_circuits(&[(c, bd(10), false)], &[(c, bd(9))]).is_empty(),
            "under the rating"
        );
        assert!(
            overloaded_circuits(&[(c, bd(10), false)], &[(c, bd(10))]).is_empty(),
            "exactly at the rating is at capacity, not overloaded"
        );
        assert_eq!(
            overloaded_circuits(&[(c, bd(10), false)], &[(c, bd(11))]).len(),
            1,
            "one unit over the rating trips"
        );
    }

    #[test]
    fn a_circuit_with_no_reported_draw_defaults_to_zero_and_does_not_trip() {
        let c = id(1);
        assert!(overloaded_circuits(&[(c, bd(10), false)], &[]).is_empty());
    }

    #[test]
    fn draw_sums_onto_the_right_circuit_and_does_not_leak() {
        // Two tools on c1 (6+6=12), one on c2 (4); a tool with no receptacle
        // mapping contributes to nothing.
        let (c1, c2) = (id(1), id(2));
        let (t1, t2, t3, t4) = (id(11), id(12), id(13), id(14));
        let (r1, r2, r3) = (id(21), id(22), id(23));
        let (o1, o2) = (id(31), id(32));
        let tool_to_receptacle: HashMap<Uuid, Uuid> =
            [(t1, r1), (t2, r2), (t3, r3)].into_iter().collect();
        let recep_to_outlet: HashMap<Uuid, Uuid> =
            [(r1, o1), (r2, o1), (r3, o2)].into_iter().collect();
        let outlet_to_circuit: HashMap<Uuid, Uuid> = [(o1, c1), (o2, c2)].into_iter().collect();
        let tool_draws = vec![(t1, bd(6)), (t2, bd(6)), (t3, bd(4)), (t4, bd(99))];

        let totals = sum_draw_per_circuit(
            &[c1, c2],
            &tool_draws,
            &tool_to_receptacle,
            &recep_to_outlet,
            &outlet_to_circuit,
        );
        assert_eq!(totals, vec![(c1, bd(12)), (c2, bd(4))]);
    }

    #[test]
    fn every_circuit_is_present_even_when_idle() {
        let (c1, c2) = (id(1), id(2));
        let totals = sum_draw_per_circuit(
            &[c1, c2],
            &[],
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
        );
        assert_eq!(totals, vec![(c1, bd(0)), (c2, bd(0))]);
    }
}

#[cfg(test)]
mod profile_field_injection_tests {
    use super::{DatabaseError, DatabaseManager};

    #[test]
    fn find_user_by_profile_field_rejects_a_non_identifier() {
        // #120/M12: field_name is interpolated into the SQL, so a value that is
        // not a bare identifier must be refused before it reaches the query. The
        // guard runs before get_connection, so the disconnected fixture proves it
        // without a database: a dead-pool error here would mean the guard let the
        // value through. Mutation check: delete the guard and these hit the pool
        // and fail with the wrong error.
        let db = DatabaseManager::disconnected();
        for bad in [
            "",
            "card'; DROP TABLE users; --",
            "a b",
            "profile->x",
            "id)",
        ] {
            let err = db
                .find_user_by_profile_field(bad, "x")
                .expect_err("a non-identifier field name must be rejected");
            assert!(
                matches!(err, DatabaseError::Other(ref m) if m.contains("invalid profile field name")),
                "expected the identifier-validation error for {bad:?}, got {err:?}"
            );
        }

        // A valid identifier passes the guard and only then reaches the dead pool
        // -- a DIFFERENT error -- proving the guard does not reject a legitimate
        // field name.
        let ok_err = db.find_user_by_profile_field("card_id", "x").unwrap_err();
        assert!(
            !matches!(ok_err, DatabaseError::Other(ref m) if m.contains("invalid profile field name")),
            "a valid identifier was wrongly rejected by the guard: {ok_err:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Alerts (#87): audit rows at a severity, with acknowledgements beside them
// ---------------------------------------------------------------------------

/// Filters for the alert feed. `types` is the set of event types at or above
/// the requested severity (and, optionally, within one category), computed
/// by the caller from the Rust classification -- the database holds no copy.
#[derive(Debug, Clone)]
pub struct AlertFilter {
    pub types: Vec<String>,
    /// `Some(false)` = unacknowledged only, `Some(true)` = acknowledged only.
    pub acknowledged: Option<bool>,
}

impl DatabaseManager {
    /// One page of alerts, newest first, each with its acknowledgement if any.
    pub fn list_alerts(
        &self,
        filter: &AlertFilter,
        limit: i64,
        offset: i64,
    ) -> Result<
        Vec<(
            crate::models::AuditLog,
            Option<crate::models::AlertAcknowledgement>,
        )>,
        DatabaseError,
    > {
        use crate::schema::{alert_acknowledgements, audit_logs};
        let mut conn = self.get_connection()?;
        if filter.types.is_empty() {
            return Ok(Vec::new());
        }
        let mut query = audit_logs::table
            .left_join(alert_acknowledgements::table)
            .filter(audit_logs::event_type.eq_any(&filter.types))
            .into_boxed();
        match filter.acknowledged {
            Some(true) => query = query.filter(alert_acknowledgements::audit_log_id.is_not_null()),
            Some(false) => query = query.filter(alert_acknowledgements::audit_log_id.is_null()),
            None => {}
        }
        query
            .order(audit_logs::created_at.desc())
            .limit(limit)
            .offset(offset)
            .select((
                crate::models::AuditLog::as_select(),
                Option::<crate::models::AlertAcknowledgement>::as_select(),
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// How many alerts match the filter -- a real total for the page envelope.
    pub fn count_alerts(&self, filter: &AlertFilter) -> Result<i64, DatabaseError> {
        use crate::schema::{alert_acknowledgements, audit_logs};
        let mut conn = self.get_connection()?;
        if filter.types.is_empty() {
            return Ok(0);
        }
        let mut query = audit_logs::table
            .left_join(alert_acknowledgements::table)
            .filter(audit_logs::event_type.eq_any(&filter.types))
            .into_boxed();
        match filter.acknowledged {
            Some(true) => query = query.filter(alert_acknowledgements::audit_log_id.is_not_null()),
            Some(false) => query = query.filter(alert_acknowledgements::audit_log_id.is_null()),
            None => {}
        }
        query
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Unacknowledged alerts grouped by event type, for the summary by
    /// severity (the caller folds types into severities).
    pub fn unacknowledged_alert_counts(
        &self,
        types: &[String],
    ) -> Result<Vec<(String, i64)>, DatabaseError> {
        use crate::schema::{alert_acknowledgements, audit_logs};
        use diesel::dsl::count_star;
        let mut conn = self.get_connection()?;
        if types.is_empty() {
            return Ok(Vec::new());
        }
        audit_logs::table
            .left_join(alert_acknowledgements::table)
            .filter(audit_logs::event_type.eq_any(types))
            .filter(alert_acknowledgements::audit_log_id.is_null())
            .group_by(audit_logs::event_type)
            .select((audit_logs::event_type, count_star()))
            .load::<(String, i64)>(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_audit_log(
        &self,
        log_id: uuid::Uuid,
    ) -> Result<Option<crate::models::AuditLog>, DatabaseError> {
        use crate::schema::audit_logs;
        let mut conn = self.get_connection()?;
        audit_logs::table
            .find(log_id)
            .select(crate::models::AuditLog::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    pub fn get_alert_acknowledgement(
        &self,
        log_id: uuid::Uuid,
    ) -> Result<Option<crate::models::AlertAcknowledgement>, DatabaseError> {
        use crate::schema::alert_acknowledgements::dsl::*;
        let mut conn = self.get_connection()?;
        alert_acknowledgements
            .find(log_id)
            .select(crate::models::AlertAcknowledgement::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Acknowledge one alert. Idempotent: a second acknowledgement changes
    /// nothing and reports `false`, so the caller can skip the audit event.
    pub fn acknowledge_alert(
        &self,
        log_id: uuid::Uuid,
        by: uuid::Uuid,
        note_text: Option<&str>,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::alert_acknowledgements::dsl::*;
        let mut conn = self.get_connection()?;
        let inserted = diesel::insert_into(alert_acknowledgements)
            .values(crate::models::NewAlertAcknowledgement {
                audit_log_id: log_id,
                user_id: Some(by),
                note: note_text.map(|n| n.to_string()),
            })
            .on_conflict(audit_log_id)
            .do_nothing()
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(inserted == 1)
    }
}

// ---------------------------------------------------------------------------
// Alert heartbeat runs (#87)
// ---------------------------------------------------------------------------

impl DatabaseManager {
    pub fn latest_alert_heartbeat_run(
        &self,
    ) -> Result<Option<crate::models::AlertHeartbeatRun>, DatabaseError> {
        use crate::schema::alert_heartbeat_runs::dsl::*;
        let mut conn = self.get_connection()?;
        alert_heartbeat_runs
            .order(started_at.desc())
            .select(crate::models::AlertHeartbeatRun::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    pub fn record_alert_heartbeat_run(
        &self,
        run: &crate::models::NewAlertHeartbeatRun,
    ) -> Result<crate::models::AlertHeartbeatRun, DatabaseError> {
        use crate::schema::alert_heartbeat_runs;
        let mut conn = self.get_connection()?;
        diesel::insert_into(alert_heartbeat_runs::table)
            .values(run)
            .returning(crate::models::AlertHeartbeatRun::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Audit rows of the given types created after `since` (all of them when
    /// `since` is `None`).
    pub fn count_audit_rows_since(
        &self,
        types: &[String],
        since: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<i64, DatabaseError> {
        use crate::schema::audit_logs;
        let mut conn = self.get_connection()?;
        if types.is_empty() {
            return Ok(0);
        }
        let mut query = audit_logs::table
            .filter(audit_logs::event_type.eq_any(types))
            .into_boxed();
        if let Some(t) = since {
            query = query.filter(audit_logs::created_at.gt(t));
        }
        query
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Failed webhook delivery attempts after `since` (all when `None`).
    pub fn count_failed_webhook_deliveries_since(
        &self,
        since: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<i64, DatabaseError> {
        use crate::schema::webhook_deliveries;
        let mut conn = self.get_connection()?;
        let mut query = webhook_deliveries::table
            .filter(webhook_deliveries::success.eq(false))
            .into_boxed();
        if let Some(t) = since {
            query = query.filter(webhook_deliveries::created_at.gt(t));
        }
        query
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }
}

// ---------------------------------------------------------------------------
// Visitor documents (#256)
// ---------------------------------------------------------------------------

/// A version about to be published: everything a visitor will be shown and
/// asked, already checked, rendered and digested by the caller.
pub struct VisitorDocumentText {
    pub title: String,
    pub kind: String,
    pub body_markdown: String,
    pub body_html: String,
    pub sha256: String,
}

impl DatabaseManager {
    /// Make a document with its first version, together: a document with no
    /// version would be one the kiosk had nothing to show for.
    pub fn create_visitor_document(
        &self,
        doc: &crate::models::NewVisitorDocument,
        text: VisitorDocumentText,
    ) -> Result<
        (
            crate::models::VisitorDocument,
            crate::models::VisitorDocumentVersion,
        ),
        DatabaseError,
    > {
        use crate::schema::{visitor_document_versions, visitor_documents};
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let made: crate::models::VisitorDocument =
                diesel::insert_into(visitor_documents::table)
                    .values(doc)
                    .returning(crate::models::VisitorDocument::as_returning())
                    .get_result(conn)?;
            let first: crate::models::VisitorDocumentVersion =
                diesel::insert_into(visitor_document_versions::table)
                    .values(&crate::models::NewVisitorDocumentVersion {
                        document_id: made.id,
                        version: 1,
                        title: text.title,
                        kind: text.kind,
                        body_markdown: text.body_markdown,
                        body_html: text.body_html,
                        sha256: text.sha256,
                        created_by: doc.created_by,
                    })
                    .returning(crate::models::VisitorDocumentVersion::as_returning())
                    .get_result(conn)?;
            Ok((made, first))
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Publish a new version of a document: one past its highest. The
    /// document's row is locked first, so two admins saving at once get
    /// consecutive versions rather than one of them a conflict.
    pub fn publish_visitor_document_version(
        &self,
        document: uuid::Uuid,
        text: VisitorDocumentText,
        creator: Option<uuid::Uuid>,
        reopen_signing: bool,
    ) -> Result<(crate::models::VisitorDocumentVersion, usize), DatabaseError> {
        use crate::schema::{
            training_step_documents, user_training_progress, visitor_document_versions,
            visitor_documents,
        };
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            visitor_documents::table
                .find(document)
                .select(visitor_documents::id)
                .for_update()
                .first::<uuid::Uuid>(conn)?;
            let current: Option<i64> = visitor_document_versions::table
                .filter(visitor_document_versions::document_id.eq(document))
                .select(diesel::dsl::max(visitor_document_versions::version))
                .first(conn)?;
            let published = diesel::insert_into(visitor_document_versions::table)
                .values(&crate::models::NewVisitorDocumentVersion {
                    document_id: document,
                    version: current.unwrap_or(0) + 1,
                    title: text.title,
                    kind: text.kind,
                    body_markdown: text.body_markdown,
                    body_html: text.body_html,
                    sha256: text.sha256,
                    created_by: creator,
                })
                .returning(crate::models::VisitorDocumentVersion::as_returning())
                .get_result(conn)?;
            diesel::update(visitor_documents::table.find(document))
                .set(visitor_documents::updated_at.eq(chrono::Utc::now()))
                .execute(conn)?;
            // #296: in the same transaction, so no member is left complete on
            // wording that is no longer the current one.
            let reopened = if reopen_signing {
                let steps = training_step_documents::table
                    .filter(training_step_documents::document_id.eq(document))
                    .select(training_step_documents::training_step_id);
                diesel::update(
                    user_training_progress::table
                        .filter(user_training_progress::training_step_id.eq_any(steps))
                        .filter(
                            user_training_progress::status
                                .eq(crate::models::TrainingStatus::Completed),
                        ),
                )
                .set((
                    user_training_progress::status.eq(crate::models::TrainingStatus::Expired),
                    user_training_progress::updated_at.eq(chrono::Utc::now()),
                ))
                .execute(conn)?
            } else {
                0
            };
            Ok((published, reopened))
        })
        .map_err(DatabaseError::Diesel)
    }

    pub fn get_visitor_document(
        &self,
        document: uuid::Uuid,
    ) -> Result<crate::models::VisitorDocument, DatabaseError> {
        use crate::schema::visitor_documents;
        let mut conn = self.get_connection()?;
        visitor_documents::table
            .find(document)
            .select(crate::models::VisitorDocument::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn update_visitor_document(
        &self,
        document: uuid::Uuid,
        changes: &crate::models::UpdateVisitorDocument,
    ) -> Result<crate::models::VisitorDocument, DatabaseError> {
        use crate::schema::visitor_documents;
        let mut conn = self.get_connection()?;
        diesel::update(visitor_documents::table.find(document))
            .set(changes)
            .returning(crate::models::VisitorDocument::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every document with its current version, in the order the kiosk
    /// shows them: retired ones too when `with_retired`.
    /// `for_visitors`: only the documents a visitor reads (#296: audience
    /// `visitors` or `both`). Every kiosk path asks for that; an admin's list
    /// does not, as the pool now holds members' documents too.
    pub fn list_visitor_documents(
        &self,
        with_retired: bool,
        for_visitors: bool,
    ) -> Result<
        Vec<(
            crate::models::VisitorDocument,
            crate::models::VisitorDocumentVersion,
        )>,
        DatabaseError,
    > {
        use crate::schema::{visitor_document_versions, visitor_documents};
        let mut conn = self.get_connection()?;
        let mut docs = visitor_documents::table
            .select(crate::models::VisitorDocument::as_select())
            .order((
                visitor_documents::position.asc(),
                visitor_documents::slug.asc(),
            ))
            .into_boxed();
        if !with_retired {
            docs = docs.filter(visitor_documents::retired_at.is_null());
        }
        if for_visitors {
            docs = docs.filter(visitor_documents::audience.eq_any([
                crate::models::AUDIENCE_VISITORS,
                crate::models::AUDIENCE_BOTH,
            ]));
        }
        let docs: Vec<crate::models::VisitorDocument> =
            docs.load(&mut conn).map_err(DatabaseError::Diesel)?;
        let current: Vec<crate::models::VisitorDocumentVersion> = visitor_document_versions::table
            .distinct_on(visitor_document_versions::document_id)
            .order((
                visitor_document_versions::document_id,
                visitor_document_versions::version.desc(),
            ))
            .select(crate::models::VisitorDocumentVersion::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let mut by_doc: std::collections::HashMap<
            uuid::Uuid,
            crate::models::VisitorDocumentVersion,
        > = current.into_iter().map(|v| (v.document_id, v)).collect();
        // Every document is made with a version, in one transaction, so none
        // is without; one that were would be left out rather than shown blank.
        Ok(docs
            .into_iter()
            .filter_map(|d| by_doc.remove(&d.id).map(|v| (d, v)))
            .collect())
    }

    /// A document's current version: its highest. Not found, as a 404, for
    /// a document that is not there.
    pub fn current_visitor_document_version(
        &self,
        document: uuid::Uuid,
    ) -> Result<crate::models::VisitorDocumentVersion, DatabaseError> {
        use crate::schema::visitor_document_versions;
        let mut conn = self.get_connection()?;
        visitor_document_versions::table
            .filter(visitor_document_versions::document_id.eq(document))
            .order(visitor_document_versions::version.desc())
            .select(crate::models::VisitorDocumentVersion::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// A document's versions, newest first.
    pub fn list_visitor_document_versions(
        &self,
        document: uuid::Uuid,
    ) -> Result<Vec<crate::models::VisitorDocumentVersion>, DatabaseError> {
        use crate::schema::visitor_document_versions;
        let mut conn = self.get_connection()?;
        visitor_document_versions::table
            .filter(visitor_document_versions::document_id.eq(document))
            .order(visitor_document_versions::version.desc())
            .select(crate::models::VisitorDocumentVersion::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }
}

// ---------------------------------------------------------------------------
// Visitor kiosks and visits (#256, part 2)
// ---------------------------------------------------------------------------

impl DatabaseManager {
    /// Make a kiosk and its `resources` row together (shared id, deferred FK).
    pub fn create_visitor_kiosk(
        &self,
        name: String,
        place_id: Option<uuid::Uuid>,
    ) -> Result<crate::models::VisitorKiosk, DatabaseError> {
        use crate::schema::{resources, visitor_kiosks};
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let id = uuid::Uuid::new_v4();
            let made = diesel::insert_into(visitor_kiosks::table)
                .values(&crate::models::NewVisitorKiosk { id, name, place_id })
                .returning(crate::models::VisitorKiosk::as_returning())
                .get_result(conn)?;
            diesel::insert_into(resources::table)
                .values(crate::models::NewResource::of_kind(
                    id,
                    crate::models::ResourceKind::Kiosk,
                ))
                .execute(conn)?;
            Ok(made)
        })
        .map_err(DatabaseError::Diesel)
    }

    pub fn list_visitor_kiosks(&self) -> Result<Vec<crate::models::VisitorKiosk>, DatabaseError> {
        use crate::schema::visitor_kiosks;
        let mut conn = self.get_connection()?;
        visitor_kiosks::table
            .order(visitor_kiosks::name.asc())
            .select(crate::models::VisitorKiosk::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    pub fn update_visitor_kiosk(
        &self,
        id: uuid::Uuid,
        changes: &crate::models::UpdateVisitorKiosk,
    ) -> Result<crate::models::VisitorKiosk, DatabaseError> {
        use crate::schema::visitor_kiosks;
        let mut conn = self.get_connection()?;
        diesel::update(visitor_kiosks::table.find(id))
            .set(changes)
            .returning(crate::models::VisitorKiosk::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// The kiosks a device is the display of: bound to them in the `kiosk`
    /// role. One, for a display set up as intended.
    pub fn kiosks_displayed_by(
        &self,
        device: uuid::Uuid,
    ) -> Result<Vec<crate::models::VisitorKiosk>, DatabaseError> {
        use crate::schema::{device_bindings, visitor_kiosks};
        let mut conn = self.get_connection()?;
        visitor_kiosks::table
            .inner_join(
                device_bindings::table.on(device_bindings::resource_id.eq(visitor_kiosks::id)),
            )
            .filter(device_bindings::device_id.eq(device))
            .filter(device_bindings::role.eq(crate::models::binding_role::KIOSK))
            .select(crate::models::VisitorKiosk::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Record a visit, what it agreed to, and its sealed media, together: a
    /// visit without its agreements would be a record of nothing.
    pub fn record_visit(
        &self,
        visit: &crate::models::NewVisit,
        agreements: &[crate::models::NewVisitAgreement],
        media: &[crate::models::NewVisitMedia],
    ) -> Result<crate::models::Visit, DatabaseError> {
        use crate::schema::{visit_agreements, visit_media, visits};
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let made = diesel::insert_into(visits::table)
                .values(visit)
                .returning(crate::models::Visit::as_returning())
                .get_result(conn)?;
            diesel::insert_into(visit_agreements::table)
                .values(agreements)
                .execute(conn)?;
            diesel::insert_into(visit_media::table)
                .values(media)
                .execute(conn)?;
            Ok(made)
        })
        .map_err(DatabaseError::Diesel)
    }
}

// ---------------------------------------------------------------------------
// Reading visits (#256, part 6)
// ---------------------------------------------------------------------------

/// A visit as the list shows it: with its kiosk's name.
pub struct VisitRow {
    pub visit: crate::models::Visit,
    pub kiosk_name: String,
}

/// One agreement of a visit, with the version it names.
pub struct AgreementRow {
    pub answer: String,
    pub sha256: String,
    pub carried_from: Option<uuid::Uuid>,
    pub version: crate::models::VisitorDocumentVersion,
    pub slug: String,
}

impl DatabaseManager {
    /// Visits, newest first: up to `limit`, made before `before` when given.
    pub fn list_visits(
        &self,
        limit: i64,
        before: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<Vec<VisitRow>, DatabaseError> {
        use crate::schema::{visitor_kiosks, visits};
        let mut conn = self.get_connection()?;
        let mut q = visits::table
            .inner_join(visitor_kiosks::table)
            .select((crate::models::Visit::as_select(), visitor_kiosks::name))
            .order((visits::created_at.desc(), visits::id.desc()))
            .limit(limit)
            .into_boxed();
        if let Some(b) = before {
            q = q.filter(visits::created_at.lt(b));
        }
        Ok(q.load::<(crate::models::Visit, String)>(&mut conn)
            .map_err(DatabaseError::Diesel)?
            .into_iter()
            .map(|(visit, kiosk_name)| VisitRow { visit, kiosk_name })
            .collect())
    }

    pub fn get_visit(&self, id: uuid::Uuid) -> Result<VisitRow, DatabaseError> {
        use crate::schema::{visitor_kiosks, visits};
        let mut conn = self.get_connection()?;
        let (visit, kiosk_name) = visits::table
            .inner_join(visitor_kiosks::table)
            .filter(visits::id.eq(id))
            .select((crate::models::Visit::as_select(), visitor_kiosks::name))
            .first::<(crate::models::Visit, String)>(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(VisitRow { visit, kiosk_name })
    }

    /// What a visit agreed to, each with the exact version it names, in the
    /// order the kiosk showed them.
    pub fn visit_agreements(&self, id: uuid::Uuid) -> Result<Vec<AgreementRow>, DatabaseError> {
        use crate::schema::{visit_agreements, visitor_document_versions, visitor_documents};
        let mut conn = self.get_connection()?;
        Ok(visit_agreements::table
            .inner_join(visitor_document_versions::table)
            .inner_join(
                visitor_documents::table
                    .on(visitor_documents::id.eq(visit_agreements::document_id)),
            )
            .filter(visit_agreements::visit_id.eq(id))
            .order((
                visitor_documents::position.asc(),
                visitor_documents::slug.asc(),
            ))
            .select((
                visit_agreements::answer,
                visit_agreements::sha256,
                visit_agreements::carried_from,
                crate::models::VisitorDocumentVersion::as_select(),
                visitor_documents::slug,
            ))
            .load::<(
                String,
                String,
                Option<uuid::Uuid>,
                crate::models::VisitorDocumentVersion,
                String,
            )>(&mut conn)
            .map_err(DatabaseError::Diesel)?
            .into_iter()
            .map(
                |(answer, sha256, carried_from, version, slug)| AgreementRow {
                    answer,
                    sha256,
                    carried_from,
                    version,
                    slug,
                },
            )
            .collect())
    }

    /// Which media a visit has: "signature", and "photo" when one was taken.
    pub fn visit_media_kinds(&self, id: uuid::Uuid) -> Result<Vec<String>, DatabaseError> {
        use crate::schema::visit_media;
        let mut conn = self.get_connection()?;
        visit_media::table
            .filter(visit_media::visit_id.eq(id))
            .select(visit_media::kind)
            .order(visit_media::kind.desc())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// One sealed blob of a visit; not found, as a 404, when it has none.
    pub fn visit_media(&self, id: uuid::Uuid, kind: &str) -> Result<Vec<u8>, DatabaseError> {
        use crate::schema::visit_media;
        let mut conn = self.get_connection()?;
        visit_media::table
            .filter(visit_media::visit_id.eq(id))
            .filter(visit_media::kind.eq(kind))
            .select(visit_media::sealed)
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }
}

// ---------------------------------------------------------------------------
// Retention and holds (#256, part 5)
// ---------------------------------------------------------------------------

/// What one sweep removed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct SweepCounts {
    pub visits: usize,
    pub signatures: usize,
    pub photos: usize,
}

impl DatabaseManager {
    /// Hold a visit against retention, or release it (`reason` None). Not
    /// found, as a 404, for a visit that is not there.
    pub fn set_visit_hold(
        &self,
        id: uuid::Uuid,
        hold: Option<(uuid::Uuid, String)>,
    ) -> Result<crate::models::Visit, DatabaseError> {
        use crate::schema::visits;
        let mut conn = self.get_connection()?;
        let (at, by, reason) = match hold {
            Some((by, reason)) => (Some(chrono::Utc::now()), Some(by), Some(reason)),
            None => (None, None, None),
        };
        diesel::update(visits::table.find(id))
            .set((
                visits::held_at.eq(at),
                visits::held_by.eq(by),
                visits::hold_reason.eq(reason),
            ))
            .returning(crate::models::Visit::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// One retention sweep, in one transaction: the signatures and photos of
    /// visits made before their cutoffs go, and the visits made before
    /// theirs go too, leaving a tombstone each. A held visit keeps all of
    /// it. `None` for a cutoff keeps that kind forever.
    pub fn sweep_visits(
        &self,
        visits_before: Option<chrono::DateTime<chrono::Utc>>,
        signatures_before: Option<chrono::DateTime<chrono::Utc>>,
        photos_before: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<SweepCounts, DatabaseError> {
        use crate::schema::{visit_media, visit_tombstones, visits};
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let now = chrono::Utc::now();
            let mut counts = SweepCounts::default();
            for (kind, before, count) in [
                (
                    crate::visits::media_kind::SIGNATURE,
                    signatures_before,
                    &mut counts.signatures,
                ),
                (
                    crate::visits::media_kind::PHOTO,
                    photos_before,
                    &mut counts.photos,
                ),
            ] {
                let Some(before) = before else { continue };
                let gone: Vec<uuid::Uuid> = visits::table
                    .filter(visits::created_at.lt(before))
                    .filter(visits::held_at.is_null())
                    .select(visits::id)
                    .load(conn)?;
                let removed: Vec<uuid::Uuid> = diesel::delete(
                    visit_media::table
                        .filter(visit_media::kind.eq(kind))
                        .filter(visit_media::visit_id.eq_any(&gone)),
                )
                .returning(visit_media::visit_id)
                .get_results(conn)?;
                *count = removed.len();
                diesel::update(visits::table.filter(visits::id.eq_any(&removed)))
                    .set(visits::media_removed_at.eq(Some(now)))
                    .execute(conn)?;
            }
            if let Some(before) = visits_before {
                let gone: Vec<(uuid::Uuid, uuid::Uuid, chrono::DateTime<chrono::Utc>)> =
                    visits::table
                        .filter(visits::created_at.lt(before))
                        .filter(visits::held_at.is_null())
                        .select((visits::id, visits::kiosk_id, visits::created_at))
                        .load(conn)?;
                let stones: Vec<_> = gone
                    .iter()
                    .map(|(id, kiosk, at)| {
                        (
                            visit_tombstones::visit_id.eq(*id),
                            visit_tombstones::kiosk_id.eq(Some(*kiosk)),
                            visit_tombstones::visited_at.eq(*at),
                            visit_tombstones::removed_at.eq(now),
                            visit_tombstones::reason.eq(crate::visits::tombstone_reason::RETENTION),
                        )
                    })
                    .collect();
                diesel::insert_into(visit_tombstones::table)
                    .values(&stones)
                    .execute(conn)?;
                let ids: Vec<uuid::Uuid> = gone.iter().map(|(id, _, _)| *id).collect();
                counts.visits =
                    diesel::delete(visits::table.filter(visits::id.eq_any(&ids))).execute(conn)?;
            }
            Ok(counts)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// The visits removed by retention, newest removal first.
    pub fn list_visit_tombstones(
        &self,
        limit: i64,
    ) -> Result<
        Vec<(
            uuid::Uuid,
            Option<uuid::Uuid>,
            chrono::DateTime<chrono::Utc>,
            chrono::DateTime<chrono::Utc>,
            String,
        )>,
        DatabaseError,
    > {
        use crate::schema::visit_tombstones;
        let mut conn = self.get_connection()?;
        visit_tombstones::table
            .order((
                visit_tombstones::removed_at.desc(),
                visit_tombstones::visited_at.desc(),
            ))
            .limit(limit)
            .select((
                visit_tombstones::visit_id,
                visit_tombstones::kiosk_id,
                visit_tombstones::visited_at,
                visit_tombstones::removed_at,
                visit_tombstones::reason,
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }
}

// ---------------------------------------------------------------------------
// A card at the visitor kiosk (#256, part 4a)
// ---------------------------------------------------------------------------

/// How long a tap waits for its display, and how long after being taken it
/// can still be used for a visit.
pub const TAP_WAITS_SECS: i64 = 60;
pub const TAP_USABLE_SECS: i64 = 15 * 60;

impl DatabaseManager {
    pub fn get_visitor_kiosk(
        &self,
        id: uuid::Uuid,
    ) -> Result<crate::models::VisitorKiosk, DatabaseError> {
        use crate::schema::visitor_kiosks;
        let mut conn = self.get_connection()?;
        visitor_kiosks::table
            .find(id)
            .select(crate::models::VisitorKiosk::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Whether `device` is bound to `resource` in `role`.
    pub fn device_bound_as(
        &self,
        device: uuid::Uuid,
        resource: uuid::Uuid,
        role: &str,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::device_bindings;
        let mut conn = self.get_connection()?;
        diesel::select(diesel::dsl::exists(
            device_bindings::table
                .filter(device_bindings::device_id.eq(device))
                .filter(device_bindings::resource_id.eq(resource))
                .filter(device_bindings::role.eq(role)),
        ))
        .get_result(&mut conn)
        .map_err(DatabaseError::Diesel)
    }

    /// A card tapped at a kiosk's reader; `user` is `None` for a card
    /// nobody holds.
    pub fn record_kiosk_tap(
        &self,
        kiosk: uuid::Uuid,
        user: Option<uuid::Uuid>,
    ) -> Result<crate::models::KioskTap, DatabaseError> {
        use crate::schema::kiosk_taps;
        let mut conn = self.get_connection()?;
        diesel::insert_into(kiosk_taps::table)
            .values((kiosk_taps::kiosk_id.eq(kiosk), kiosk_taps::user_id.eq(user)))
            .returning(crate::models::KioskTap::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// The newest tap at a kiosk not yet taken, made in the last
    /// [`TAP_WAITS_SECS`], marked taken: a tap is used once. Taps an hour old
    /// are cleared on the way.
    pub fn take_kiosk_tap(
        &self,
        kiosk: uuid::Uuid,
    ) -> Result<Option<crate::models::KioskTap>, DatabaseError> {
        use crate::schema::kiosk_taps;
        let mut conn = self.get_connection()?;
        let now = chrono::Utc::now();
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::delete(
                kiosk_taps::table
                    .filter(kiosk_taps::kiosk_id.eq(kiosk))
                    .filter(kiosk_taps::created_at.lt(now - chrono::Duration::hours(1))),
            )
            .execute(conn)?;
            let Some(id) = kiosk_taps::table
                .filter(kiosk_taps::kiosk_id.eq(kiosk))
                .filter(kiosk_taps::taken_at.is_null())
                .filter(kiosk_taps::created_at.gt(now - chrono::Duration::seconds(TAP_WAITS_SECS)))
                .order(kiosk_taps::created_at.desc())
                .select(kiosk_taps::id)
                .for_update()
                .skip_locked()
                .first::<uuid::Uuid>(conn)
                .optional()?
            else {
                return Ok(None);
            };
            diesel::update(kiosk_taps::table.find(id))
                .set(kiosk_taps::taken_at.eq(Some(now)))
                .returning(crate::models::KioskTap::as_returning())
                .get_result(conn)
                .map(Some)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// A tap this kiosk took, recently enough to use for a visit; not found,
    /// as a 404, otherwise.
    pub fn usable_kiosk_tap(
        &self,
        kiosk: uuid::Uuid,
        id: uuid::Uuid,
    ) -> Result<crate::models::KioskTap, DatabaseError> {
        use crate::schema::kiosk_taps;
        let mut conn = self.get_connection()?;
        kiosk_taps::table
            .filter(kiosk_taps::id.eq(id))
            .filter(kiosk_taps::kiosk_id.eq(kiosk))
            .filter(
                kiosk_taps::taken_at
                    .gt(chrono::Utc::now() - chrono::Duration::seconds(TAP_USABLE_SECS)),
            )
            .select(crate::models::KioskTap::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// A member's agreements to these versions, newest first: the answer,
    /// the visit, and when. Carried agreements count, so a run of visits
    /// carries from the visit that first agreed -- a period is from then.
    pub fn prior_agreements(
        &self,
        user: uuid::Uuid,
        versions: &[uuid::Uuid],
    ) -> Result<
        Vec<(
            uuid::Uuid,
            String,
            uuid::Uuid,
            chrono::DateTime<chrono::Utc>,
        )>,
        DatabaseError,
    > {
        use crate::schema::{visit_agreements, visits};
        let mut conn = self.get_connection()?;
        visit_agreements::table
            .inner_join(visits::table)
            .filter(visits::user_id.eq(user))
            .filter(visit_agreements::version_id.eq_any(versions))
            .filter(visit_agreements::carried_from.is_null())
            .order(visits::created_at.desc())
            .select((
                visit_agreements::version_id,
                visit_agreements::answer,
                visits::id,
                visits::created_at,
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }
}

// ---------------------------------------------------------------------------
// Signing up, passes and cards (#256, part 4b)
// ---------------------------------------------------------------------------

impl DatabaseManager {
    /// A sign-up claim for an anonymous visit, by its hash, good until
    /// `expires_at`.
    pub fn create_visit_claim(
        &self,
        visit: uuid::Uuid,
        token_hash: &str,
        expires_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), DatabaseError> {
        use crate::schema::visit_claims;
        let mut conn = self.get_connection()?;
        diesel::insert_into(visit_claims::table)
            .values((
                visit_claims::token_hash.eq(token_hash),
                visit_claims::visit_id.eq(visit),
                visit_claims::expires_at.eq(expires_at),
            ))
            .execute(&mut conn)
            .map(|_| ())
            .map_err(DatabaseError::Diesel)
    }

    /// The visit a live claim is for: unused and unexpired. Not found, as a
    /// 404, otherwise.
    pub fn claimed_visit(&self, token_hash: &str) -> Result<crate::models::Visit, DatabaseError> {
        use crate::schema::{visit_claims, visits};
        let mut conn = self.get_connection()?;
        visit_claims::table
            .inner_join(visits::table)
            .filter(visit_claims::token_hash.eq(token_hash))
            .filter(visit_claims::used_at.is_null())
            .filter(visit_claims::expires_at.gt(chrono::Utc::now()))
            .select(crate::models::Visit::as_select())
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Use a live claim for `user`, once: the visit becomes theirs, unless
    /// it already was somebody's. The visit, when the claim was good.
    pub fn use_visit_claim(
        &self,
        token_hash: &str,
        user: uuid::Uuid,
    ) -> Result<Option<uuid::Uuid>, DatabaseError> {
        use crate::schema::{visit_claims, visits};
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let now = chrono::Utc::now();
            let visit: Option<uuid::Uuid> = diesel::update(
                visit_claims::table
                    .filter(visit_claims::token_hash.eq(token_hash))
                    .filter(visit_claims::used_at.is_null())
                    .filter(visit_claims::expires_at.gt(now)),
            )
            .set((
                visit_claims::used_at.eq(Some(now)),
                visit_claims::user_id.eq(Some(user)),
            ))
            .returning(visit_claims::visit_id)
            .get_result(conn)
            .optional()?;
            if let Some(v) = visit {
                diesel::update(visits::table.find(v).filter(visits::user_id.is_null()))
                    .set(visits::user_id.eq(Some(user)))
                    .execute(conn)?;
            }
            Ok(visit)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// A new pass for `user`, by its hash, revoking any live one: one at a
    /// time.
    pub fn issue_pass(
        &self,
        user: uuid::Uuid,
        token_hash: &str,
    ) -> Result<chrono::DateTime<chrono::Utc>, DatabaseError> {
        use crate::schema::passes;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let now = chrono::Utc::now();
            diesel::update(
                passes::table
                    .filter(passes::user_id.eq(user))
                    .filter(passes::revoked_at.is_null()),
            )
            .set(passes::revoked_at.eq(Some(now)))
            .execute(conn)?;
            diesel::insert_into(passes::table)
                .values((passes::user_id.eq(user), passes::token_hash.eq(token_hash)))
                .returning(passes::issued_at)
                .get_result(conn)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// When `user`'s live pass was issued, if they have one.
    pub fn live_pass_issued(
        &self,
        user: uuid::Uuid,
    ) -> Result<Option<chrono::DateTime<chrono::Utc>>, DatabaseError> {
        use crate::schema::passes;
        let mut conn = self.get_connection()?;
        passes::table
            .filter(passes::user_id.eq(user))
            .filter(passes::revoked_at.is_null())
            .select(passes::issued_at)
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Revoke `user`'s live pass; how many were revoked (0 or 1).
    pub fn revoke_pass(&self, user: uuid::Uuid) -> Result<usize, DatabaseError> {
        use crate::schema::passes;
        let mut conn = self.get_connection()?;
        diesel::update(
            passes::table
                .filter(passes::user_id.eq(user))
                .filter(passes::revoked_at.is_null()),
        )
        .set(passes::revoked_at.eq(Some(chrono::Utc::now())))
        .execute(&mut conn)
        .map_err(DatabaseError::Diesel)
    }

    /// Whose live pass has this hash.
    pub fn pass_holder(&self, token_hash: &str) -> Result<Option<uuid::Uuid>, DatabaseError> {
        use crate::schema::passes;
        let mut conn = self.get_connection()?;
        passes::table
            .filter(passes::token_hash.eq(token_hash))
            .filter(passes::revoked_at.is_null())
            .select(passes::user_id)
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// A tap a pass made: recorded and taken at once, as the display read it
    /// itself.
    pub fn record_taken_tap(
        &self,
        kiosk: uuid::Uuid,
        user: uuid::Uuid,
    ) -> Result<crate::models::KioskTap, DatabaseError> {
        use crate::schema::kiosk_taps;
        let mut conn = self.get_connection()?;
        diesel::insert_into(kiosk_taps::table)
            .values((
                kiosk_taps::kiosk_id.eq(kiosk),
                kiosk_taps::user_id.eq(Some(user)),
                kiosk_taps::taken_at.eq(Some(chrono::Utc::now())),
            ))
            .returning(crate::models::KioskTap::as_returning())
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Set a kiosk to register the next card tapped there to `user`, for a
    /// minute, replacing any earlier wait.
    pub fn await_kiosk_card(
        &self,
        kiosk: uuid::Uuid,
        user: uuid::Uuid,
    ) -> Result<(), DatabaseError> {
        use crate::schema::kiosk_card_registrations as r;
        let mut conn = self.get_connection()?;
        let until = chrono::Utc::now() + chrono::Duration::seconds(60);
        diesel::insert_into(r::table)
            .values((
                r::kiosk_id.eq(kiosk),
                r::user_id.eq(user),
                r::expires_at.eq(until),
            ))
            .on_conflict(r::kiosk_id)
            .do_update()
            .set((
                r::user_id.eq(user),
                r::expires_at.eq(until),
                r::outcome.eq(None::<String>),
            ))
            .execute(&mut conn)
            .map(|_| ())
            .map_err(DatabaseError::Diesel)
    }

    /// Who a kiosk is waiting to register a card for, if it is, still.
    pub fn kiosk_awaiting_card(
        &self,
        kiosk: uuid::Uuid,
    ) -> Result<Option<uuid::Uuid>, DatabaseError> {
        use crate::schema::kiosk_card_registrations as r;
        let mut conn = self.get_connection()?;
        r::table
            .filter(r::kiosk_id.eq(kiosk))
            .filter(r::outcome.is_null())
            .filter(r::expires_at.gt(chrono::Utc::now()))
            .select(r::user_id)
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Say what became of a kiosk's card registration.
    pub fn settle_kiosk_card(&self, kiosk: uuid::Uuid, outcome: &str) -> Result<(), DatabaseError> {
        use crate::schema::kiosk_card_registrations as r;
        let mut conn = self.get_connection()?;
        diesel::update(r::table.find(kiosk))
            .set(r::outcome.eq(Some(outcome)))
            .execute(&mut conn)
            .map(|_| ())
            .map_err(DatabaseError::Diesel)
    }

    /// What became of a kiosk's card registration: the outcome once settled,
    /// "waiting" while it waits, "expired" after. Taken once settled.
    pub fn take_kiosk_card_outcome(
        &self,
        kiosk: uuid::Uuid,
    ) -> Result<&'static str, DatabaseError> {
        use crate::schema::kiosk_card_registrations as r;
        let mut conn = self.get_connection()?;
        let row: Option<(Option<String>, chrono::DateTime<chrono::Utc>)> = r::table
            .find(kiosk)
            .select((r::outcome, r::expires_at))
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)?;
        let answer = match row {
            None => "none",
            Some((Some(o), _)) => crate::visits::card_registration_outcome::ALL
                .into_iter()
                .find(|k| *k == o)
                .unwrap_or("none"),
            Some((None, until)) if until > chrono::Utc::now() => "waiting",
            Some((None, _)) => "expired",
        };
        if answer != "waiting" {
            diesel::delete(r::table.find(kiosk))
                .execute(&mut conn)
                .map_err(DatabaseError::Diesel)?;
        }
        Ok(answer)
    }
}

/// Membership role automation (cutover todo 4): the rules, and the proposals
/// shadow mode records. The decisions are in `membership_automation`.
impl DatabaseManager {
    /// Every automation rule, as stored. A row whose kind or mode the server
    /// does not know is skipped: the CHECK constraints make that impossible.
    pub fn membership_automation_rules(
        &self,
    ) -> Result<Vec<crate::membership_automation::Rule>, DatabaseError> {
        use crate::membership_automation::{ChangeKind, Mode, Rule};
        use crate::schema::membership_automation_rules as r;
        let mut conn = self.get_connection()?;
        let rows: Vec<(String, Option<uuid::Uuid>, String, String)> = r::table
            .select((r::scope_kind, r::scope_id, r::kind, r::mode))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(rows
            .into_iter()
            .filter_map(|(scope_kind, scope_id, kind, mode)| {
                Some(Rule {
                    scope_kind,
                    scope_id,
                    kind: ChangeKind::parse(&kind)?,
                    mode: Mode::parse(&mode)?,
                })
            })
            .collect())
    }

    /// Set or clear the rule for one scope and kind of change: the scope is
    /// `everyone`, `checkout`, `import`, or `user` with the person's id.
    /// `None` removes the rule, so the next scope out decides.
    pub fn set_membership_automation(
        &self,
        scope_kind: &str,
        scope_id: Option<uuid::Uuid>,
        kind: crate::membership_automation::ChangeKind,
        mode: Option<crate::membership_automation::Mode>,
        actor: uuid::Uuid,
    ) -> Result<(), DatabaseError> {
        use crate::schema::membership_automation_rules as r;
        let mut conn = self.get_connection()?;
        conn.transaction::<(), diesel::result::Error, _>(|conn| {
            let scoped = r::table
                .filter(r::scope_kind.eq(scope_kind))
                .filter(r::kind.eq(kind.as_str()));
            match scope_id {
                Some(id) => diesel::delete(scoped.filter(r::scope_id.eq(id))).execute(conn)?,
                None => diesel::delete(scoped.filter(r::scope_id.is_null())).execute(conn)?,
            };
            if let Some(mode) = mode {
                diesel::insert_into(r::table)
                    .values((
                        r::scope_kind.eq(scope_kind),
                        r::scope_id.eq(scope_id),
                        r::kind.eq(kind.as_str()),
                        r::mode.eq(mode.as_str()),
                        r::updated_by.eq(Some(actor)),
                    ))
                    .execute(conn)?;
            }
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// How a member arrived, from the sources of their Stripe links
    /// (`membership_automation::arrival`).
    pub fn member_arrival(&self, uid: uuid::Uuid) -> Result<Option<&'static str>, DatabaseError> {
        use crate::schema::user_stripe_customers as c;
        let mut conn = self.get_connection()?;
        let sources: Vec<String> = c::table
            .filter(c::user_id.eq(uid))
            .select(c::link_source)
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(crate::membership_automation::arrival(
            sources.iter().map(String::as_str),
        ))
    }

    /// The people with a rule of their own, with their name and address.
    pub fn people_with_automation_rules(
        &self,
    ) -> Result<Vec<(uuid::Uuid, String, String)>, DatabaseError> {
        use crate::schema::membership_automation_rules as r;
        use crate::schema::users as u;
        let mut conn = self.get_connection()?;
        r::table
            .inner_join(u::table.on(r::scope_id.eq(u::id.nullable())))
            .filter(r::scope_kind.eq(crate::membership_automation::PERSON))
            .select((u::id, u::full_name, u::email))
            .distinct()
            .order_by((u::full_name, u::id))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// The open proposal for one person and change, if any.
    pub fn open_role_proposal(
        &self,
        user_id: uuid::Uuid,
        key: &str,
    ) -> Result<Option<crate::models::MembershipRoleProposal>, DatabaseError> {
        use crate::schema::membership_role_proposals as p;
        let mut conn = self.get_connection()?;
        p::table
            .filter(p::user_id.eq(user_id))
            .filter(p::change_key.eq(key))
            .filter(p::status.eq("open"))
            .select(crate::models::MembershipRoleProposal::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// The module found this person's plan role changes, other than those
    /// keyed in `wanted`, unwanted: as [`Self::settle_role_change`] for every
    /// other plan role key. Returns how many open proposals were closed.
    pub fn settle_plan_roles_except(
        &self,
        user_id: uuid::Uuid,
        wanted: &[String],
    ) -> Result<usize, DatabaseError> {
        use crate::schema::membership_role_proposals as p;
        let mut conn = self.get_connection()?;
        conn.transaction::<usize, diesel::result::Error, _>(|conn| {
            let others = || {
                p::table
                    .filter(p::user_id.eq(user_id))
                    .filter(p::change_key.like("plan_role:%"))
                    .filter(p::change_key.ne_all(wanted))
            };
            let closed = diesel::update(others().filter(p::status.eq("open")))
                .set((
                    p::status.eq("superseded"),
                    p::resolved_at.eq(Some(chrono::Utc::now())),
                ))
                .execute(conn)?;
            diesel::update(others().filter(p::suppresses.eq(true)))
                .set(p::suppresses.eq(false))
                .execute(conn)?;
            Ok(closed)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// Put a proposal claimed for applying back, when applying it failed.
    /// Returns whether it was reopened.
    pub fn reopen_role_proposal(&self, id: uuid::Uuid) -> Result<bool, DatabaseError> {
        use crate::schema::membership_role_proposals as p;
        let mut conn = self.get_connection()?;
        let n = diesel::update(
            p::table
                .filter(p::id.eq(id))
                .filter(p::status.eq("applied")),
        )
        .set((
            p::status.eq("open"),
            p::resolved_at.eq(None::<chrono::DateTime<chrono::Utc>>),
            p::resolved_by.eq(None::<uuid::Uuid>),
        ))
        .execute(&mut conn)
        .map_err(DatabaseError::Diesel)?;
        Ok(n == 1)
    }

    /// Whether a dismissal of exactly this change still holds.
    pub fn role_dismissal_holds(
        &self,
        user_id: uuid::Uuid,
        change: &crate::membership_automation::Change,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::membership_role_proposals as p;
        let mut conn = self.get_connection()?;
        let rows: Vec<(Option<String>, Option<String>)> = p::table
            .filter(p::user_id.eq(user_id))
            .filter(p::change_key.eq(&change.key))
            .filter(p::kind.eq(change.kind.as_str()))
            .filter(p::status.eq("dismissed"))
            .filter(p::suppresses.eq(true))
            .select((p::from_role, p::to_role))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(rows
            .iter()
            .any(|(from, to)| *from == change.from_role && *to == change.to_role))
    }

    /// Record a proposal. `None` when an open one for the same person and
    /// change was recorded first, by a concurrent pass.
    pub fn insert_role_proposal(
        &self,
        new: &crate::models::NewMembershipRoleProposal,
    ) -> Result<Option<crate::models::MembershipRoleProposal>, DatabaseError> {
        use crate::schema::membership_role_proposals as p;
        let mut conn = self.get_connection()?;
        diesel::insert_into(p::table)
            .values(new)
            .on_conflict_do_nothing()
            .returning(crate::models::MembershipRoleProposal::as_returning())
            .get_result(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Note that an open proposal's change was wanted again. Returns whether
    /// it was still open: an administrator may have closed it a moment ago.
    pub fn touch_role_proposal(&self, id: uuid::Uuid) -> Result<bool, DatabaseError> {
        use crate::schema::membership_role_proposals as p;
        let mut conn = self.get_connection()?;
        let n = diesel::update(p::table.filter(p::id.eq(id)).filter(p::status.eq("open")))
            .set(p::last_seen_at.eq(chrono::Utc::now()))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(n == 1)
    }

    /// Close an open proposal. Returns whether it was open: a proposal is
    /// resolved once, so an Apply racing a Dismiss loses cleanly.
    pub fn resolve_role_proposal(
        &self,
        id: uuid::Uuid,
        status: &str,
        actor: Option<uuid::Uuid>,
    ) -> Result<bool, DatabaseError> {
        use crate::schema::membership_role_proposals as p;
        let mut conn = self.get_connection()?;
        let n = diesel::update(p::table.filter(p::id.eq(id)).filter(p::status.eq("open")))
            .set((
                p::status.eq(status),
                p::suppresses.eq(status == "dismissed"),
                p::resolved_at.eq(Some(chrono::Utc::now())),
                p::resolved_by.eq(actor),
            ))
            .execute(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(n == 1)
    }

    /// The module found this person's change unwanted: an open proposal for
    /// it is superseded, and a dismissal of it no longer holds. Returns how
    /// many open proposals were closed.
    pub fn settle_role_change(
        &self,
        user_id: uuid::Uuid,
        key: &str,
    ) -> Result<usize, DatabaseError> {
        use crate::schema::membership_role_proposals as p;
        let mut conn = self.get_connection()?;
        conn.transaction::<usize, diesel::result::Error, _>(|conn| {
            let mine = || {
                p::table
                    .filter(p::user_id.eq(user_id))
                    .filter(p::change_key.eq(key))
            };
            let closed = diesel::update(mine().filter(p::status.eq("open")))
                .set((
                    p::status.eq("superseded"),
                    p::resolved_at.eq(Some(chrono::Utc::now())),
                ))
                .execute(conn)?;
            diesel::update(mine().filter(p::suppresses.eq(true)))
                .set(p::suppresses.eq(false))
                .execute(conn)?;
            Ok(closed)
        })
        .map_err(DatabaseError::Diesel)
    }

    /// One proposal.
    pub fn role_proposal(
        &self,
        id: uuid::Uuid,
    ) -> Result<Option<crate::models::MembershipRoleProposal>, DatabaseError> {
        use crate::schema::membership_role_proposals as p;
        let mut conn = self.get_connection()?;
        p::table
            .filter(p::id.eq(id))
            .select(crate::models::MembershipRoleProposal::as_select())
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Proposals with this status, each with the person's name and sign-in
    /// address: the open ones oldest first, the rest newest first and at most
    /// `limit` of them.
    pub fn role_proposals(
        &self,
        status: &str,
        limit: i64,
    ) -> Result<Vec<(crate::models::MembershipRoleProposal, String, String)>, DatabaseError> {
        use crate::schema::membership_role_proposals as p;
        use crate::schema::users;
        let mut conn = self.get_connection()?;
        let q = p::table
            .inner_join(users::table.on(users::id.eq(p::user_id)))
            .filter(p::status.eq(status))
            .select((
                crate::models::MembershipRoleProposal::as_select(),
                users::full_name,
                users::email,
            ))
            .limit(limit);
        if status == "open" {
            q.order(p::first_seen_at.asc()).load(&mut conn)
        } else {
            q.order(p::resolved_at.desc()).load(&mut conn)
        }
        .map_err(DatabaseError::Diesel)
    }

    /// The digest's counts: open now, and proposed, applied and dismissed
    /// since `since` (ever, when there was no digest before).
    pub fn role_proposal_counts(
        &self,
        since: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<crate::membership_automation::DigestCounts, DatabaseError> {
        use crate::schema::membership_role_proposals as p;
        let mut conn = self.get_connection()?;
        // "Ever" is the epoch: chrono's MIN_UTC is outside the range of a
        // Postgres timestamp, and the query fails rather than counting.
        let since = since.unwrap_or(chrono::DateTime::<chrono::Utc>::UNIX_EPOCH);
        let open = p::table
            .filter(p::status.eq("open"))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let proposed = p::table
            .filter(p::first_seen_at.gt(since))
            .count()
            .get_result(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let mut resolved = |status: &str| -> Result<i64, DatabaseError> {
            p::table
                .filter(p::status.eq(status))
                .filter(p::resolved_at.gt(since))
                .count()
                .get_result(&mut conn)
                .map_err(DatabaseError::Diesel)
        };
        let applied = resolved("applied")?;
        let dismissed = resolved("dismissed")?;
        Ok(crate::membership_automation::DigestCounts {
            open,
            proposed,
            applied,
            dismissed,
            // Counted by the caller, from the onboarding table (#298).
            onboarding_waiting: 0,
        })
    }

    /// When an audit event of this type was last written, if ever.
    pub fn last_audit_at(
        &self,
        event: crate::models::AuditEventType,
    ) -> Result<Option<chrono::DateTime<chrono::Utc>>, DatabaseError> {
        use crate::schema::audit_logs;
        let mut conn = self.get_connection()?;
        audit_logs::table
            .filter(audit_logs::event_type.eq(event.as_str()))
            .select(diesel::dsl::max(audit_logs::created_at))
            .first(&mut conn)
            .map_err(DatabaseError::Diesel)
    }
}

// ==================== MEMBER SIGNING (#296) ====================

/// A document on a signing step, with its current version, in step order.
pub type StepDocument = (
    crate::models::VisitorDocument,
    crate::models::VisitorDocumentVersion,
);

impl DatabaseManager {
    /// The documents a signing step asks for, each with its current version,
    /// in the step's order. Retired documents are left out: nobody can sign
    /// one, so a step cannot wait on it.
    pub fn step_documents(&self, step: uuid::Uuid) -> Result<Vec<StepDocument>, DatabaseError> {
        use crate::schema::{
            training_step_documents, visitor_document_versions, visitor_documents,
        };
        let mut conn = self.get_connection()?;
        let docs: Vec<crate::models::VisitorDocument> = training_step_documents::table
            .inner_join(visitor_documents::table)
            .filter(training_step_documents::training_step_id.eq(step))
            .filter(visitor_documents::retired_at.is_null())
            .order((
                training_step_documents::position.asc(),
                visitor_documents::slug.asc(),
            ))
            .select(crate::models::VisitorDocument::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        let ids: Vec<uuid::Uuid> = docs.iter().map(|d| d.id).collect();
        let current: Vec<crate::models::VisitorDocumentVersion> = visitor_document_versions::table
            .filter(visitor_document_versions::document_id.eq_any(&ids))
            .distinct_on(visitor_document_versions::document_id)
            .order((
                visitor_document_versions::document_id,
                visitor_document_versions::version.desc(),
            ))
            .select(crate::models::VisitorDocumentVersion::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)?;
        Ok(docs
            .into_iter()
            .filter_map(|d| {
                let v = current.iter().find(|v| v.document_id == d.id)?.clone();
                Some((d, v))
            })
            .collect())
    }

    /// Replace the documents a step asks for, in the order given. Signatures
    /// already made are untouched.
    pub fn set_step_documents(
        &self,
        step: uuid::Uuid,
        documents: &[uuid::Uuid],
    ) -> Result<(), DatabaseError> {
        use crate::schema::training_step_documents;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            diesel::delete(
                training_step_documents::table
                    .filter(training_step_documents::training_step_id.eq(step)),
            )
            .execute(conn)?;
            let rows: Vec<crate::models::TrainingStepDocument> = documents
                .iter()
                .enumerate()
                .map(|(i, d)| crate::models::TrainingStepDocument {
                    training_step_id: step,
                    document_id: *d,
                    position: i as i32,
                })
                .collect();
            diesel::insert_into(training_step_documents::table)
                .values(&rows)
                .execute(conn)?;
            Ok(())
        })
        .map_err(DatabaseError::Diesel)
    }

    /// A member's signatures to these documents, newest first.
    pub fn signatures_for(
        &self,
        user: uuid::Uuid,
        documents: &[uuid::Uuid],
    ) -> Result<Vec<crate::models::MemberSignature>, DatabaseError> {
        use crate::schema::member_signatures;
        let mut conn = self.get_connection()?;
        member_signatures::table
            .filter(member_signatures::user_id.eq(user))
            .filter(member_signatures::document_id.eq_any(documents))
            .order(member_signatures::signed_at.desc())
            .select(crate::models::MemberSignature::as_select())
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// Every signature a member has made, newest first, each with the version
    /// it was made to.
    pub fn signatures_of(
        &self,
        user: uuid::Uuid,
    ) -> Result<
        Vec<(
            crate::models::MemberSignature,
            crate::models::VisitorDocumentVersion,
        )>,
        DatabaseError,
    > {
        use crate::schema::{member_signatures, visitor_document_versions};
        let mut conn = self.get_connection()?;
        member_signatures::table
            .inner_join(visitor_document_versions::table)
            .filter(member_signatures::user_id.eq(user))
            .order(member_signatures::signed_at.desc())
            .select((
                crate::models::MemberSignature::as_select(),
                crate::models::VisitorDocumentVersion::as_select(),
            ))
            .load(&mut conn)
            .map_err(DatabaseError::Diesel)
    }

    /// One signature with the version it was made to.
    pub fn signature(
        &self,
        id: uuid::Uuid,
    ) -> Result<
        Option<(
            crate::models::MemberSignature,
            crate::models::VisitorDocumentVersion,
        )>,
        DatabaseError,
    > {
        use crate::schema::{member_signatures, visitor_document_versions};
        let mut conn = self.get_connection()?;
        member_signatures::table
            .inner_join(visitor_document_versions::table)
            .filter(member_signatures::id.eq(id))
            .select((
                crate::models::MemberSignature::as_select(),
                crate::models::VisitorDocumentVersion::as_select(),
            ))
            .first(&mut conn)
            .optional()
            .map_err(DatabaseError::Diesel)
    }

    /// Record a signature and bring the member's progress on the step up to
    /// date, in one transaction: complete (until the soonest of its
    /// signatures expires) once every document has one that counts, in
    /// progress until then. Returns the signature and whether the step is now
    /// complete.
    pub fn record_signature(
        &self,
        new: &crate::models::NewMemberSignature,
        step: uuid::Uuid,
    ) -> Result<(crate::models::MemberSignature, bool), DatabaseError> {
        use crate::member_signing::{step_complete_until, DocTerms, SignedFact};
        use crate::schema::{member_signatures, user_training_progress};
        let docs = self.step_documents(step)?;
        let mut conn = self.get_connection()?;
        conn.transaction::<_, diesel::result::Error, _>(|conn| {
            let sig = diesel::insert_into(member_signatures::table)
                .values(new)
                .returning(crate::models::MemberSignature::as_returning())
                .get_result(conn)?;
            let ids: Vec<uuid::Uuid> = docs.iter().map(|(d, _)| d.id).collect();
            let facts: Vec<SignedFact> = member_signatures::table
                .filter(member_signatures::user_id.eq(new.user_id))
                .filter(member_signatures::document_id.eq_any(&ids))
                .select((
                    member_signatures::document_id,
                    member_signatures::version_id,
                    member_signatures::signed_at,
                ))
                .load::<(uuid::Uuid, uuid::Uuid, chrono::DateTime<chrono::Utc>)>(conn)?
                .into_iter()
                .map(|(document_id, version_id, signed_at)| SignedFact {
                    document_id,
                    version_id,
                    signed_at,
                })
                .collect();
            let terms: Vec<DocTerms> = docs
                .iter()
                .map(|(d, v)| DocTerms {
                    document_id: d.id,
                    current_version: v.id,
                    members_sign_again: d.members_sign_again,
                    agreement_days: d.agreement_days,
                })
                .collect();
            let now = chrono::Utc::now();
            let done = step_complete_until(&terms, &facts, now);
            let (status, completed_at, expires_at) = match done {
                Some(until) => (crate::models::TrainingStatus::Completed, Some(now), until),
                None => (crate::models::TrainingStatus::InProgress, None, None),
            };
            diesel::insert_into(user_training_progress::table)
                .values((
                    user_training_progress::user_id.eq(new.user_id),
                    user_training_progress::training_step_id.eq(step),
                    user_training_progress::status.eq(status.clone()),
                    user_training_progress::started_at.eq(now),
                    user_training_progress::completed_at.eq(completed_at),
                    user_training_progress::expires_at.eq(expires_at),
                ))
                .on_conflict((
                    user_training_progress::user_id,
                    user_training_progress::training_step_id,
                ))
                .do_update()
                .set((
                    user_training_progress::status.eq(status),
                    user_training_progress::completed_at.eq(completed_at),
                    user_training_progress::expires_at.eq(expires_at),
                    user_training_progress::updated_at.eq(now),
                ))
                .execute(conn)?;
            Ok((sig, done.is_some()))
        })
        .map_err(DatabaseError::Diesel)
    }
}
