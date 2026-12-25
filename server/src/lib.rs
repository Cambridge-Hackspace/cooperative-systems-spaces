//! `css-server` — the CSS instance: HTTP API, database, MQTT, doors, training.
//!
//! Everything lives in the library and `main.rs` is a thin shim over it. That
//! is not cosmetic. Until this split all eighteen modules were declared
//! privately in `main.rs`, which meant:
//!
//! * `server/tests/` could reach nothing at all, so the entire server-contract
//!   tier — the authorization matrix over every route × every credential
//!   state — was structurally impossible to write;
//! * a large amount of live code was reported as dead, because a binary's
//!   private items are dead unless the binary itself calls them.
//!
//! Every module is `pub`, and that is deliberate rather than lazy. [`AppState`]
//! is `pub` with fifteen `pub` fields whose types come from thirteen of these
//! modules; a `pub` field of a `pub(crate)` type trips the `private_interfaces`
//! lint, which is a hard error under `-D warnings`. `schema` in particular must
//! be public because `models/*.rs` names `crate::schema::sql_types::*` inside
//! `#[diesel(...)]` attributes. This library is never published, and pretending
//! to a narrow surface while every field is reachable through `AppState` would
//! be theatre.
//!
//! What stays in the binary: argument parsing, tracing setup, the boot
//! sequence, and the Prometheus wiring. The `dr-metrix` crates are Linux-only
//! (they call `prometheus::process_collector`, which is gated on
//! `target_os = "linux"`), and keeping them out of the library keeps that
//! constraint in one place.

use std::sync::Arc;

pub mod access_engine;
pub mod alerts;
pub mod api;
pub mod auth;
pub mod bypass;
pub mod calendar;
pub mod cmi5;
pub mod config;
pub mod cors;
pub mod database;
pub mod devices_inbound;
pub mod devices_transport;
pub mod doors;
pub mod duplicates;
pub mod groupsio;
pub mod groupsio_sync;
pub mod mail;
pub mod member_signing;
pub mod membership;
pub mod membership_automation;
pub mod membership_dues;
pub mod membership_plans;
pub mod membership_prices;
pub mod mfa;
pub mod models;
pub mod mqtt;
pub mod oidc;
pub mod onboarding;
pub mod pages;
pub mod power_metrics;
pub mod profile;
pub mod profile_fields;
pub mod rbac;
pub mod recaptcha;
pub mod schedules;
pub mod schema;
pub mod session_sweep;
pub mod shutdown;
pub mod stripe;
pub mod stripe_link;
pub mod tool_billing;
pub mod toolguard_broadcast;
pub mod user_merge;
pub mod visit_sweep;
pub mod visitor_documents;
pub mod visits;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod throttle;
pub mod tokens;
pub mod webhooks;

use crate::calendar::CalendarService;
use crate::cmi5::Cmi5Service;
use crate::config::ConfigManager;
use crate::database::DatabaseManager;
use crate::devices_inbound::DeviceInbound;
use crate::devices_transport::{DeviceChannelRegistry, DeviceTransport};
use crate::doors::DoorService;
use crate::groupsio_sync::GroupsIoService;
use crate::mail::MailService;
use crate::membership::MembershipService;
use crate::mfa::MfaService;
use crate::mqtt::MqttService;
use crate::pages::PagesService;
use crate::profile::AuditLogger;
use crate::recaptcha::RecaptchaService;
use crate::throttle::RegistrationThrottleService;
use crate::tool_billing::ToolBillingService;
use crate::webhooks::WebhookDispatcher;

#[derive(Clone)]
pub struct AppState {
    pub config_manager: Arc<ConfigManager>,
    /// Orderly-shutdown handle (#102). Background loops select on
    /// `shutdown.cancelled()`; work that must finish is spawned with
    /// `shutdown.spawn()` so the stop path waits for it.
    pub shutdown: crate::shutdown::Shutdown,
    pub db: Arc<DatabaseManager>,
    /// Card encryption at rest (#108), resolved once at startup.
    ///
    /// Held rather than rebuilt per request for two reasons: a swipe should not
    /// pay a hex decode and a key schedule, and building it per call invents a
    /// runtime failure mode for something `validate_config` already refused to
    /// start without. `None` means this deployment has no card keys and stores
    /// plaintext, which is the pre-migration state.
    pub card_cipher: Option<Arc<css_lib::card_crypto::CardCipher>>,
    pub audit_logger: AuditLogger,
    pub throttle_service: Arc<RegistrationThrottleService>,
    pub recaptcha_service: Arc<RecaptchaService>,
    /// Outbound SMTP. Reads `[email]` live, so a reloaded config takes effect
    /// on the next send rather than at the next restart.
    pub mail_service: Arc<MailService>,
    pub calendar_service: Arc<tokio::sync::RwLock<CalendarService>>,
    pub pages_service: Arc<tokio::sync::RwLock<PagesService>>,
    pub mqtt_service: Option<Arc<MqttService>>,
    pub webhook_dispatcher: Arc<WebhookDispatcher>,
    pub mfa_service: MfaService,
    pub door_service: Arc<DoorService>,
    /// Transport-agnostic outbound router (WS → MQTT fallback).
    pub device_transport: Arc<DeviceTransport>,
    /// Per-device WS session registry; the WS handler inserts/removes itself.
    pub device_registry: Arc<DeviceChannelRegistry>,
    /// Shared inbound dispatcher used by both transports.
    pub device_inbound: Arc<DeviceInbound>,
    /// cmi5 training-module service: package import, content store, admin ops,
    /// launch, and the embedded LRS.
    pub cmi5_service: Arc<Cmi5Service>,
    /// Groups.io mailing-list sync. `None` when the module is disabled; the
    /// admin "reconcile now" endpoint checks for it before running.
    pub groupsio_sync: Option<Arc<GroupsIoService>>,
    /// Membership dues-ledger service. `None` when the module is disabled; the
    /// membership and admin endpoints check for it before running.
    pub membership: Option<Arc<MembershipService>>,
    /// Metered tool-billing service (Phase 2). `None` when the module is
    /// disabled; the toolguard and admin paths check for it before running.
    pub tool_billing: Option<Arc<ToolBillingService>>,
    /// The one task that republishes ToolGuard allow-lists (#180): every
    /// caller files a request here and returns; see `api::toolguard::Broadcaster`.
    pub toolguard_broadcast: Arc<crate::api::toolguard::Broadcaster>,
    /// The alert heartbeat (#87): always present; a zero interval only stops
    /// the ticker, the admin "beat now" still works.
    pub alert_heartbeat: Arc<crate::alerts::HeartbeatService>,
}

/// `GET /status` — the JSON liveness handler.
///
/// Lives here rather than in the binary because it is the one route a client
/// can rely on without authenticating, and `css-cli health` and `css-cli info`
/// both call it. (They used to call `/`, which the static-file fallback serves
/// as `index.html` — so `info` was parsing HTML as JSON.)
pub async fn root(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> Result<axum::Json<serde_json::Value>, axum::http::StatusCode> {
    let config = state.config_manager.get_config();
    Ok(axum::Json(serde_json::json!({
        "status": "ok",
        "site_name": config.site.site_name,
        "version": env!("CARGO_PKG_VERSION")
    })))
}
