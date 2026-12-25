use anyhow::{Context, Result};
pub use css_lib::MqttConfig;
use rand::distributions::Alphanumeric;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

/// Merge two TOML values, with the first taking precedence
/// This is used to merge existing config with defaults for missing fields
fn merge_toml_values(existing: toml::Value, defaults: toml::Value) -> toml::Value {
    use toml::Value;

    match (existing, defaults) {
        (Value::Table(mut existing_table), Value::Table(defaults_table)) => {
            // For tables, merge recursively
            for (key, default_value) in defaults_table {
                if let Some(existing_value) = existing_table.remove(&key) {
                    // Key exists, merge recursively
                    existing_table.insert(key, merge_toml_values(existing_value, default_value));
                } else {
                    // Key missing, use default
                    existing_table.insert(key, default_value);
                }
            }
            Value::Table(existing_table)
        }
        (existing_val, _) => {
            // For non-tables, existing value takes precedence
            existing_val
        }
    }
}

/// Toggles for the built-in home-page action buttons (View My Profile,
/// Browse Tools, Admin Panel, Wiki). Operator-curated entries from the
/// `home_links` admin page are unaffected.
///
/// The `wiki` flag is combined with the existing `[pages]` settings: the
/// button only appears when wiki is configured server-side **and** its
/// `wiki_link` is set to `HomePage` or `Both` **and** this toggle is true.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomepageLinksConfig {
    pub view_my_profile: bool,
    pub browse_tools: bool,
    pub admin_panel: bool,
    pub wiki: bool,
}

impl Default for HomepageLinksConfig {
    fn default() -> Self {
        Self {
            view_my_profile: true,
            browse_tools: true,
            admin_panel: true,
            wiki: true,
        }
    }
}

/// Site-specific configuration settings
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteConfig {
    /// The name of the site
    pub site_name: String,
    /// Short name / abbreviation for the organization (e.g. "CHACK"). Optional;
    /// `#[serde(default)]` so configs predating it still parse. Surfaced to the
    /// SPA so labels are configurable rather than hardcoded.
    #[serde(default)]
    pub site_short_name: String,
    /// The main URL of the site (including protocol)
    pub site_url: String,
    /// URL for the admin panel
    pub admin_url: String,
    /// Default timezone for the site
    pub timezone: String,
    /// Maximum duration for inactive sessions (in minutes)
    pub max_session_age: i32,
    /// Enable debug mode
    pub debug: bool,
    /// Enable HTTPS enforcement
    pub https: bool,
    /// Analytics tracking ID (optional)
    pub analytics_id: Option<String>,
    /// Which built-in homepage buttons are shown. Each defaults to `true`.
    #[serde(default)]
    pub homepage_links: HomepageLinksConfig,
}

impl Default for SiteConfig {
    fn default() -> Self {
        Self {
            site_name: "Cooperative Systems Spaces".to_string(),
            site_short_name: String::new(),
            site_url: "http://localhost:4399".to_string(),
            admin_url: "http://localhost:4399/admin".to_string(),
            timezone: "UTC".to_string(),
            max_session_age: 1440, // 24 hours
            debug: false,
            https: false,
            analytics_id: None,
            homepage_links: HomepageLinksConfig::default(),
        }
    }
}

/// Email server configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmailConfig {
    /// SMTP server hostname
    pub host: String,
    /// SMTP server port
    pub port: u16,
    /// Username for SMTP authentication
    pub username: String,
    /// Password for SMTP authentication
    pub password: String,
    /// Use TLS encryption
    pub use_tls: bool,
    /// Use SSL encryption
    pub use_ssl: bool,
    /// Default from email address
    pub from_email: String,
    /// Display name for the from address
    pub from_name: String,
    /// Enable email functionality
    pub enabled: bool,
}

impl Default for EmailConfig {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 587,
            username: String::new(),
            password: String::new(),
            use_tls: true,
            use_ssl: false,
            from_email: "noreply@example.com".to_string(),
            from_name: "Cooperative Systems Spaces".to_string(),
            enabled: false,
        }
    }
}

/// Theme and UI configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemeConfig {
    /// Primary color for the theme
    pub primary_color: String,
    /// Secondary color for the theme
    pub secondary_color: String,
    /// Accent color for the theme
    pub accent_color: String,
    /// Background color
    pub background_color: String,
    /// Text color
    pub text_color: String,
    /// Custom CSS file path
    pub custom_css_file: Option<String>,
    /// Logo URL or path
    pub logo_url: Option<String>,
    /// Favicon URL or path
    pub favicon_url: Option<String>,
    /// Enable dark mode support
    pub dark_mode_enabled: bool,
    /// The theme anonymous visitors and members who have not chosen one see
    /// (#305): one of the names a member may choose (`VALID_THEMES` in
    /// api/users.rs). Unset, or a name that is not one of those, means each
    /// device's light/dark setting picks css-light or css-dark.
    #[serde(default)]
    pub default_theme: Option<String>,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            primary_color: "#007bff".to_string(),
            secondary_color: "#6c757d".to_string(),
            accent_color: "#28a745".to_string(),
            background_color: "#ffffff".to_string(),
            text_color: "#212529".to_string(),
            custom_css_file: None,
            logo_url: None,
            favicon_url: None,
            dark_mode_enabled: true,
            default_theme: None,
        }
    }
}

/// Who the space is, as data the space supplies (#304).
///
/// The frontend used to carry one space's contact address and social links in
/// its pages. They live here instead, next to `site.site_name`; long-form
/// wording (about, directions, terms...) lives in the site-pages repository.
/// The logo and favicon are `theme.logo_url` / `theme.favicon_url`, which were
/// already in `/config/public`. Every field defaults to empty, and an empty
/// field means the page leaves that part out rather than showing a placeholder.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrandingConfig {
    /// Where people write to the space. Shown on the contact page and in the
    /// neutral fallbacks; empty hides it.
    #[serde(default)]
    pub contact_email: String,
    /// Links the space wants shown (events calendar, social accounts...), in
    /// the order given. A list rather than one field per service, so a space
    /// on a service nobody anticipated needs no code change.
    #[serde(default)]
    pub links: Vec<BrandLink>,
}

/// One link in `[[branding.links]]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrandLink {
    pub label: String,
    pub url: String,
}

/// Stripe payment configuration.
///
/// Online payment on top of the membership module: when enabled, members pay
/// via Stripe-hosted Checkout and manage/cancel via the hosted Billing Portal,
/// so the platform never handles card data (SAQ-A posture). Disabled leaves the
/// membership module fully usable with cash-only payments logged by admins.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StripeConfig {
    /// Stripe publishable key. Not needed by the SPA (the redirect flow mints
    /// hosted URLs server-side), so it is never exposed publicly.
    pub publishable_key: String,
    /// Stripe secret key. Secret; never exposed to the SPA.
    pub secret_key: String,
    /// Webhook endpoint secret used to verify inbound `Stripe-Signature`.
    /// Secret; never exposed to the SPA.
    pub webhook_secret: String,
    /// Enable Stripe integration. Requires `membership.enabled`.
    pub enabled: bool,
    /// Default currency code.
    pub currency: String,
    /// Test mode (use test keys).
    pub test_mode: bool,
    /// The recurring price id for the membership subscription. Must be created in
    /// Stripe to match `membership.due_amount` + `membership.due_period` (the
    /// platform does not configure the Stripe price).
    pub price_id: String,
    /// Base URL of the Stripe API. Overridable so the e2e stack can point the
    /// client at an in-process fake instead of the live API.
    pub base_url: String,
}

impl Default for StripeConfig {
    fn default() -> Self {
        Self {
            publishable_key: String::new(),
            secret_key: String::new(),
            webhook_secret: String::new(),
            enabled: false,
            currency: "USD".to_string(),
            test_mode: true,
            price_id: String::new(),
            base_url: "https://api.stripe.com".to_string(),
        }
    }
}

/// Cadence of membership dues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MembershipPeriod {
    Monthly,
    Quarterly,
    Yearly,
}

impl Default for MembershipPeriod {
    fn default() -> Self {
        MembershipPeriod::Monthly
    }
}

/// Membership dues-ledger configuration.
///
/// The module's core is a non-negative credit ledger; dues of `due_amount` fall
/// due every `due_period` and are deducted only when the balance covers them.
/// Entitlement drives the user's role between `member_role` and `lapsed_role`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MembershipConfig {
    /// Enable the membership-billing module.
    pub enabled: bool,
    /// Dues charged each period, as a decimal string (e.g. "25.00"). Parsed to a
    /// `BigDecimal`; a string keeps TOML round-trips exact and float-free.
    pub due_amount: String,
    /// How often dues fall due.
    pub due_period: MembershipPeriod,
    /// Days after the anniversary before the renewal check runs, so a renewal
    /// payment has time to land ("the next day" = 1).
    pub grace_days: i64,
    /// Tier role granted while a membership is in good standing (a name from the
    /// RBAC taxonomy, e.g. "active"). Validated `<= active` so billing can never
    /// grant staff/admin.
    pub member_role: String,
    /// Tier role a member drops to on lapse (e.g. "historical"). Validated below
    /// `member_role`.
    pub lapsed_role: String,
    /// When true, a member who lapses and later pays starts a fresh membership
    /// anchored to the new payment (no back-charge). False re-anchors to the old
    /// cycle (discouraged). Default true.
    pub restart_on_lapse: bool,
    /// How many periods a one-shot payment buys (amount = due_amount * this).
    pub one_shot_periods: i64,
    /// Display currency for balances/amounts.
    pub currency: String,
    /// How often the renewal-cycle ticker runs, in seconds (default daily).
    pub accrual_interval_secs: u64,
    /// Display label for the subscription/plan (e.g. "CHACK Membership"). Never
    /// hardcoded in the feature; shown on the profile/admin cards and used as the
    /// Stripe checkout product name.
    pub plan_name: String,
    /// Whether a paid-up member must finish the space's course (#295, #297)
    /// before they hold their plan's member role. Off by default, and while
    /// off nothing about onboarding changes anyone's role: a payment grants
    /// the member role exactly as before. Turning it on is the launch (#299).
    #[serde(default)]
    pub onboarding_required: bool,
    /// The tier a paid-up member holds until they finish onboarding: a role
    /// from the roles table, ranked strictly between `lapsed_role` and
    /// `member_role`, so a door whose rule asks for the member role stays shut
    /// to them. Empty by default -- no tier is seeded for it; an administrator
    /// creates one -- and required only when `onboarding_required` is on.
    #[serde(default)]
    pub onboarding_role: String,
    /// Whether onboarding sends mail (#298): the first email to a member the
    /// gate holds, and the reminders after it. Off by default, and separate
    /// from the gate: while off nothing here sends anything, though the
    /// waiting list and the home-page prompt still work. An administrator
    /// previews each email before turning it on.
    #[serde(default)]
    pub onboarding_emails: bool,
    /// Days between reminders after the first email. Default 7.
    #[serde(default = "default_onboarding_reminder_days")]
    pub onboarding_reminder_days: u32,
    /// How many reminders follow the first email, at most. Default 4.
    #[serde(default = "default_onboarding_reminder_max")]
    pub onboarding_reminder_max: u32,
    /// Days of grace the onboarding launch gives existing members (#299):
    /// their access stands until then while they are asked to finish. Fixed
    /// for each member at the launch. Default 120.
    #[serde(default = "default_onboarding_grace_days")]
    pub onboarding_grace_days: u32,
}

fn default_onboarding_grace_days() -> u32 {
    120
}

fn default_onboarding_reminder_days() -> u32 {
    7
}

fn default_onboarding_reminder_max() -> u32 {
    4
}

/// `[alerts]` -- the alert feed (#87).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertsConfig {
    /// How long between heartbeats, in seconds. A heartbeat is an
    /// `alert_heartbeat` audit event (Notice) summarising the interval:
    /// alerts raised, still unacknowledged, webhook deliveries failed. Its
    /// absence is the signal that the detector is dead. 0 disables it.
    /// Default one week.
    pub heartbeat_interval_secs: u64,
}

impl Default for AlertsConfig {
    fn default() -> Self {
        Self {
            heartbeat_interval_secs: 604_800,
        }
    }
}

impl Default for MembershipConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            due_amount: "0.00".to_string(),
            due_period: MembershipPeriod::Monthly,
            grace_days: 1,
            member_role: crate::models::role::ACTIVE.to_string(),
            lapsed_role: crate::models::role::HISTORICAL.to_string(),
            restart_on_lapse: true,
            one_shot_periods: 1,
            currency: "USD".to_string(),
            accrual_interval_secs: 86_400,
            plan_name: "Membership".to_string(),
            onboarding_required: false,
            onboarding_role: String::new(),
            onboarding_emails: false,
            onboarding_reminder_days: default_onboarding_reminder_days(),
            onboarding_reminder_max: default_onboarding_reminder_max(),
            onboarding_grace_days: default_onboarding_grace_days(),
        }
    }
}

/// How a metered tool charges against the balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BillingMode {
    /// Hold the max session cost at activation; settle the actual on stop. The
    /// balance never goes negative.
    Prepaid,
    /// Gate on a minimum balance; charge the actual on stop, which may dip the
    /// balance negative and block the next activation.
    Postpaid,
}

impl Default for BillingMode {
    fn default() -> Self {
        BillingMode::Prepaid
    }
}

/// Where a metered tool's activation is authorized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActuationMode {
    /// The edge calls the server synchronously for metered tools and gates the
    /// energize on its decision (fail-closed if the server is unreachable).
    OnlineSynchronous,
    /// The edge authorizes from its cached allow-list and energizes immediately;
    /// the server places the hold on the forwarded activation and re-broadcasts.
    /// Preserves offline operation; accepts a bounded balance-overshoot race.
    EdgeLocal,
}

impl Default for ActuationMode {
    fn default() -> Self {
        ActuationMode::EdgeLocal
    }
}

/// Metered pay-per-use tool-billing configuration (Phase 2). Requires the
/// membership module (it reuses that credit ledger).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolBillingConfig {
    /// Enable metered tool billing.
    pub enabled: bool,
    /// Prepaid (hold/settle, never negative) or postpaid (bill-after).
    pub billing_mode: BillingMode,
    /// Online-synchronous (server gates before energize) or edge-local.
    pub actuation_mode: ActuationMode,
    /// Whether using a metered tool requires membership in good standing.
    pub require_membership: bool,
    /// Fallback cap on billable minutes + the prepaid hold estimate when a tool
    /// sets no `usage_max_session_minutes`.
    pub default_max_session_minutes: i32,
    /// Postpaid floor: minimum balance to start a metered tool. Decimal string.
    pub min_balance: String,
    /// Display currency for tool charges.
    pub currency: String,
}

impl Default for ToolBillingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            billing_mode: BillingMode::Prepaid,
            actuation_mode: ActuationMode::EdgeLocal,
            require_membership: true,
            default_max_session_minutes: 120,
            min_balance: "0".to_string(),
            currency: "USD".to_string(),
        }
    }
}

/// Reporting and analytics configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportConfig {
    /// Enable usage reports
    pub usage_reports_enabled: bool,
    /// Enable member reports
    pub member_reports_enabled: bool,
    /// Enable financial reports
    pub financial_reports_enabled: bool,
    /// Report generation frequency in hours
    pub generation_frequency_hours: u32,
    /// Maximum number of reports to retain
    pub max_reports_retained: u32,
    /// Export format for reports
    pub default_export_format: String,
    /// Email reports to administrators
    pub email_reports: bool,
}

impl Default for ReportConfig {
    fn default() -> Self {
        Self {
            usage_reports_enabled: true,
            member_reports_enabled: true,
            financial_reports_enabled: false,
            generation_frequency_hours: 24,
            max_reports_retained: 30,
            default_export_format: "csv".to_string(),
            email_reports: false,
        }
    }
}

/// Sentry error tracking configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SentryConfig {
    /// Sentry DSN for error tracking
    pub dsn: Option<String>,
    /// Environment name for Sentry
    pub environment: String,
    /// Sample rate for performance monitoring
    pub traces_sample_rate: f64,
    /// Enable Sentry integration
    pub enabled: bool,
    /// Enable performance monitoring
    pub performance_monitoring: bool,
    /// Release version for Sentry
    pub release: Option<String>,
}

impl Default for SentryConfig {
    fn default() -> Self {
        Self {
            dsn: None,
            environment: "development".to_string(),
            traces_sample_rate: 0.1,
            enabled: false,
            performance_monitoring: false,
            release: None,
        }
    }
}

/// Database connection configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseConfig {
    /// Database host
    pub host: String,
    /// Database port
    pub port: u16,
    /// Database name
    pub database: String,
    /// Database username
    pub username: String,
    /// Database password
    pub password: String,
    /// Full database connection URL (will be constructed if not provided)
    pub url: Option<String>,
    /// Maximum number of connections in the pool
    pub max_connections: u32,
    /// Minimum number of connections in the pool
    pub min_connections: u32,
    /// Connection timeout in seconds
    pub connect_timeout_seconds: u64,
    /// Idle timeout in seconds
    pub idle_timeout_seconds: u64,
    /// Enable connection pool logging
    pub log_statements: bool,
    /// Enable database migrations on startup
    pub auto_migrate: bool,
}

/// Authentication configuration
/// Registration challenge configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistrationChallengeConfig {
    /// Enable the registration challenge requirement
    pub enabled: bool,
    /// Hint to display to users about what the challenge might be
    pub hint: String,
    /// The exact phrase users must enter (case-sensitive)
    pub phrase: String,
    /// Enable throttling of failed attempts
    pub throttle_enabled: bool,
    /// The number of attempts allowed before the user is locked out
    pub throttle_attempts: u32,
    /// The number of seconds before the user is allowed to retry,
    pub throttle_seconds: u32,
    /// Enable the terms of service checkbox
    pub terms_of_service_checkbox: bool,
    /// Text shown beside the terms checkbox, as plain text: the form escapes
    /// it (#120) and adds its own link to /terms, so HTML or markdown here
    /// shows literally. The `_md` name is historical.
    pub terms_of_service_md: String,
    /// Enable ReCaptcha-Style Challenges
    pub recaptcha_enabled: bool,
    /// reCAPTCHA site key
    pub recaptcha_site_key: String,
    /// reCAPTCHA secret key
    pub recaptcha_secret_key: String,
}

impl Default for RegistrationChallengeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            hint: "Ask a current member for the registration phrase".to_string(),
            phrase: "makers welcome here".to_string(),
            throttle_enabled: true,
            throttle_attempts: 5,
            throttle_seconds: 300,
            terms_of_service_checkbox: true,
            terms_of_service_md: "By registering, you agree to the terms of service.".to_string(),
            recaptcha_enabled: false,
            recaptcha_site_key: String::new(),
            recaptcha_secret_key: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthConfig {
    /// JWT secret key for signing tokens.
    ///
    /// Optional in the file. `config.sample.toml` deliberately ships without
    /// it -- writing a real secret into a sample is how a public one ends up
    /// signing production tokens -- so this has to deserialize from its
    /// absence or the shipped sample does not parse at all.
    ///
    /// Absence means the empty string here, not a generated secret, and that
    /// is deliberate: `load_config` fills it in *and writes it back*.
    /// Generating in the serde default would mint a fresh secret on every
    /// boot without persisting any of them, so every restart would invalidate
    /// every session -- a symptom that looks like broken token expiry and
    /// would not lead anyone here. `validate_config` refuses an empty secret,
    /// so the unfilled value can never reach `EncodingKey`.
    #[serde(default)]
    pub jwt_secret: String,
    /// JWT token expiration time in hours
    pub jwt_expiration_hours: u32,
    /// Enable user registration
    pub allow_registration: bool,
    /// Require email verification
    pub require_email_verification: bool,
    /// Password minimum length
    pub password_min_length: usize,
    /// Session timeout in minutes
    pub session_timeout_minutes: u32,
    /// Enable password reset functionality
    pub password_reset_enabled: bool,
    /// Login / MFA-verify brute-force throttle (#120/#8). After
    /// `login_throttle_attempts` failures for one identity -- the submitted
    /// username on login, the user id on verify -- that identity is locked for
    /// `login_throttle_seconds`. Kept short so it slows password spraying and
    /// TOTP brute force without being a victim-lockout DoS. serde-default so a
    /// config written before these keys existed still loads; a bulk-login test
    /// tier can disable it.
    #[serde(default = "default_login_throttle_enabled")]
    pub login_throttle_enabled: bool,
    #[serde(default = "default_login_throttle_attempts")]
    pub login_throttle_attempts: u32,
    #[serde(default = "default_login_throttle_seconds")]
    pub login_throttle_seconds: u32,
    /// Whether the session cookie carries the `Secure` attribute (#120/#135).
    /// The browser session JWT rides an httpOnly cookie; `Secure` keeps it off
    /// plain-HTTP connections, which is what production wants. Defaults to true
    /// and serde-defaults so a config written before this key existed still
    /// loads. Set false ONLY for a plain-HTTP dev/test deployment (the e2e stack
    /// runs over http on loopback, so a Secure cookie would never be sent back).
    #[serde(default = "default_cookie_secure")]
    pub cookie_secure: bool,
    /// Multi-factor authentication settings
    #[serde(default)]
    pub mfa: AuthMfaConfig,
}

fn default_cookie_secure() -> bool {
    true
}

fn default_login_throttle_enabled() -> bool {
    true
}
fn default_login_throttle_attempts() -> u32 {
    10
}
fn default_login_throttle_seconds() -> u32 {
    60
}

/// Who is required to enroll in MFA before they can use the system fully.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MfaEnforcement {
    /// Users may opt in; never blocks unenrolled users.
    OptIn,
    /// Staff and admin must enroll. Lower tiers remain opt-in.
    RequiredForStaff,
    /// All users must enroll on next login.
    RequiredForAll,
}

impl Default for MfaEnforcement {
    fn default() -> Self {
        Self::OptIn
    }
}

/// Multi-factor authentication configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthMfaConfig {
    /// Master toggle. When false, MFA is unavailable regardless of other fields.
    pub enabled: bool,
    /// Who must enroll.
    pub enforcement: MfaEnforcement,
    /// Whether TOTP (authenticator app) is offered.
    pub allow_totp: bool,
    /// Whether WebAuthn (Yubikey / Touch ID / passkey) is offered.
    pub allow_webauthn: bool,
    /// Issuer shown in TOTP app entries (and in the otpauth URI).
    pub issuer: String,
    /// How many recovery codes to generate per user.
    pub recovery_code_count: u32,
    /// WebAuthn Relying Party ID (host, no scheme/port). Example: "example.org".
    pub relying_party_id: String,
    /// Human-readable Relying Party name shown by the authenticator.
    pub relying_party_name: String,
    /// Full origin (scheme + host + optional port) the browser will report.
    /// Example: "https://example.org".
    pub relying_party_origin: String,
}

impl Default for AuthMfaConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            enforcement: MfaEnforcement::OptIn,
            allow_totp: true,
            allow_webauthn: true,
            issuer: "Cooperative Systems Spaces".to_string(),
            recovery_code_count: 10,
            relying_party_id: "localhost".to_string(),
            relying_party_name: "Cooperative Systems Spaces".to_string(),
            relying_party_origin: "http://localhost:3000".to_string(),
        }
    }
}

impl AuthMfaConfig {
    /// True when a user must enroll under this enforcement setting. `is_staff`
    /// is whether the user holds staff-level access (resolved by the caller via
    /// the RBAC graph, e.g. `role_has_permission(role, "staff.access")`) --
    /// replacing the old `matches!(role, Staff | Admin)` on the enum.
    pub fn is_required_for(&self, is_staff: bool) -> bool {
        if !self.enabled {
            return false;
        }
        match self.enforcement {
            MfaEnforcement::OptIn => false,
            MfaEnforcement::RequiredForStaff => is_staff,
            MfaEnforcement::RequiredForAll => true,
        }
    }
}

/// The old, publicly-known placeholder JWT secret. Any config carrying this
/// exact value (rather than a generated one) signing tokens is a full auth
/// bypass, so it's rejected at load time rather than just warned about.
const LEGACY_DEFAULT_JWT_SECRET: &str = "your-super-secret-jwt-key-change-this-in-production";

/// A fresh, unguessable JWT secret for new installs: a recognizable prefix
/// (so it's still obvious in a config file that it was auto-generated,
/// not a deliberately chosen production secret) plus 32 random
/// alphanumeric characters, which is enough entropy for an HMAC key.
fn generate_default_jwt_secret() -> String {
    let suffix: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect();
    format!("{}-{}", LEGACY_DEFAULT_JWT_SECRET, suffix)
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            jwt_secret: generate_default_jwt_secret(),
            jwt_expiration_hours: 24,
            allow_registration: true,
            require_email_verification: false,
            password_min_length: 8,
            session_timeout_minutes: 1440, // 24 hours
            password_reset_enabled: true,
            login_throttle_enabled: default_login_throttle_enabled(),
            login_throttle_attempts: default_login_throttle_attempts(),
            login_throttle_seconds: default_login_throttle_seconds(),
            cookie_secure: default_cookie_secure(),
            mfa: AuthMfaConfig::default(),
        }
    }
}

/// Initial setup configuration for first-time deployment
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitialSetupConfig {
    /// Enable initial setup mode - first user with matching email gets admin role
    pub setup_enabled: bool,
    /// Email address of the intended first admin user
    pub setup_admin_email: String,
}

impl Default for InitialSetupConfig {
    fn default() -> Self {
        Self {
            setup_enabled: true,
            setup_admin_email: "admin@example.com".to_string(),
        }
    }
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 5432,
            database: "css".to_string(),
            username: "css_user".to_string(),
            password: "css_pass".to_string(),
            url: None,
            max_connections: 10,
            min_connections: 1,
            connect_timeout_seconds: 30,
            idle_timeout_seconds: 600,
            log_statements: false,
            auto_migrate: true,
        }
    }
}

impl DatabaseConfig {
    /// Get the database URL, either from the configured URL or construct it from components
    pub fn get_url(&self) -> String {
        match &self.url {
            Some(url) => url.clone(),
            None => format!(
                "postgresql://{}:{}@{}:{}/{}",
                self.username, self.password, self.host, self.port, self.database
            ),
        }
    }
}

/// Server configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    /// Server bind address
    pub bind_address: String,
    /// Enable request logging
    pub log_requests: bool,
    /// Request timeout in seconds
    pub request_timeout_seconds: u64,
    /// Maximum request body size in bytes
    pub max_request_body_size: usize,
    /// Enable CORS
    pub cors_enabled: bool,
    /// Allowed CORS origins
    pub cors_origins: Vec<String>,
    /// #120 (#139): address the Prometheus `/metrics` endpoint binds to, on a
    /// SEPARATE listener from `bind_address`. Defaults to loopback so the
    /// request/user/tool gauges are never exposed on the public interface;
    /// point it at a WireGuard interface address (e.g. `10.x.x.x:9090`) to
    /// scrape over the mesh.
    #[serde(default = "default_metrics_bind_address")]
    pub metrics_bind_address: String,
}

fn default_metrics_bind_address() -> String {
    "127.0.0.1:9090".to_string()
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_address: "0.0.0.0:4399".to_string(),
            log_requests: true,
            request_timeout_seconds: 30,
            max_request_body_size: 16 * 1024 * 1024, // 16MB
            cors_enabled: true,
            cors_origins: vec!["http://localhost:3000".to_string()],
            metrics_bind_address: default_metrics_bind_address(),
        }
    }
}

/// Profile field configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileField {
    /// Field name/key
    pub key: String,
    /// Human readable label
    pub label: String,
    /// Field type
    pub field_type: ProfileFieldType,
    /// Is this field required
    pub required: bool,
    /// Help text for the field
    pub help_text: Option<String>,
}

/// User profile field configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserConfig {
    /// Initial profile field definitions, used only to seed the database's
    /// versioned `profile_config_versions` table on first boot. Once any
    /// version exists there, the database is authoritative and this value
    /// is ignored — editing it in config.toml after first boot has no
    /// effect. See `api::profiles::current_profile_config`.
    pub profile_fields_seed: Vec<ProfileField>,
    /// Initial profiles-enabled toggle, used only to seed the database on
    /// first boot. Same caveat as `profile_fields_seed`.
    pub profiles_enabled_seed: bool,
}

/// Profile field type specification
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ProfileFieldType {
    Text,
    /// An ordered list of free-form text values (e.g. multiple RFID card IDs
    /// per user). Stored as a JSON array of strings in `profile`.
    TextArray,
    Email,
    Phone,
    Number,
    Date,
    Boolean,
    Select {
        options: Vec<String>,
    },
}

impl Default for UserConfig {
    fn default() -> Self {
        Self {
            profile_fields_seed: vec![
                ProfileField {
                    key: "bio".to_string(),
                    label: "Bio".to_string(),
                    field_type: ProfileFieldType::Text,
                    required: false,
                    help_text: Some("Tell us about yourself".to_string()),
                },
                ProfileField {
                    key: "phone".to_string(),
                    label: "Phone Number".to_string(),
                    field_type: ProfileFieldType::Phone,
                    required: false,
                    help_text: Some("Your contact phone number".to_string()),
                },
                ProfileField {
                    key: "emergency_contact".to_string(),
                    label: "Emergency Contact".to_string(),
                    field_type: ProfileFieldType::Text,
                    required: false,
                    help_text: Some("Emergency contact information".to_string()),
                },
            ],
            profiles_enabled_seed: true,
        }
    }
}

/// ToolGuard Configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolGuardConfig {
    /// is it enabled?
    pub enabled: bool,
    /// what profile field we should pull this out of
    pub profile_field: String,
}

/// Card encryption at rest (#108).
///
/// All three keys are 32 bytes, hex-encoded, and belong in configuration or the
/// environment -- **never in the database**, which is the entire point: a dump
/// without them discloses nothing. They are now required: the plaintext
/// `user_cards.code` column has been dropped, so [`cipher`](Self::cipher) still
/// tolerates absence for the config-validation paths, but `main` calls
/// [`require_cipher`](Self::require_cipher) and refuses to start without a full,
/// valid set -- a keyless server could resolve no card at all.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CardsConfig {
    /// Hex-encoded 32-byte key for the sealed card value.
    #[serde(default)]
    pub encryption_key: Option<String>,
    /// Hex-encoded 32-byte key for the deterministic lookup index.
    ///
    /// Separate from `encryption_key` so the two *can* be split across custody
    /// boundaries later. Today they sit in the same file, so the blind index is
    /// a lookup mechanism rather than an independent defence -- see the note in
    /// `css_lib::card_crypto`.
    #[serde(default)]
    pub index_key: Option<String>,
    /// Hex-encoded 32-byte pepper for the device-facing digest (#109).
    ///
    /// This one is *distributed*: every edge that authorizes offline holds it,
    /// so it must differ from `index_key`, which must never leave the server.
    /// Setting them equal is refused at startup.
    #[serde(default)]
    pub device_pepper: Option<String>,
}

impl CardsConfig {
    /// The cipher, or `None` when this deployment has not been given keys yet.
    ///
    /// Returns an error only when keys are present and wrong, so a deployment
    /// that has not started the migration starts normally while one that has
    /// fat-fingered a key is refused rather than silently writing rows nobody
    /// can decrypt afterwards.
    pub fn cipher(&self) -> Result<Option<css_lib::card_crypto::CardCipher>, String> {
        match (&self.encryption_key, &self.index_key, &self.device_pepper) {
            (None, None, None) => Ok(None),
            (Some(enc), Some(idx), Some(pep)) => {
                css_lib::card_crypto::CardCipher::from_hex(enc, idx, pep)
                    .map(Some)
                    .map_err(|e| e.to_string())
            }
            // All or nothing. A partial set is always a mistake and always a
            // silent one: sealed-but-unfindable, findable-but-unopenable, or
            // sealed rows whose device digests nobody can produce.
            _ => Err(
                "cards.encryption_key, cards.index_key and cards.device_pepper must \
                 all be set together or all be absent"
                    .to_string(),
            ),
        }
    }

    /// The cipher, treating absence as an error rather than "not configured".
    ///
    /// [`cipher`](Self::cipher) lets a keyless deployment start, which was
    /// right while `user_cards.code` still carried the plaintext. That column
    /// is gone (#108): with no keys a card can be neither sealed at issue nor
    /// resolved on a swipe, so absence must stop the boot loudly rather than
    /// pass silently into a server that denies every member. `main` calls this;
    /// `cipher` stays for the config-validation paths that must tolerate the
    /// keyless default.
    pub fn require_cipher(&self) -> Result<css_lib::card_crypto::CardCipher, String> {
        self.cipher()?.ok_or_else(|| {
            "card encryption keys are required: cards.encryption_key, \
             cards.index_key and cards.device_pepper must all be set. The \
             plaintext user_cards.code column has been removed (#108), so a \
             card cannot be issued or resolved without them."
                .to_string()
        })
    }
}

impl Default for ToolGuardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            profile_field: "card_id".to_string(),
        }
    }
}

/// Configurable hierarchy of physical places (`Building → Floor → Room → …`).
/// The level vocabulary is operator-defined; children must use a level
/// strictly deeper than their parent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaceConfig {
    /// Master toggle. When false, the places admin/UI is hidden and the
    /// optional `place_id` columns on doors / tools / devices are ignored.
    pub enabled: bool,
    /// Ordered list of place-type names, from most-containing to least.
    /// Index in this list = depth.
    pub types: Vec<String>,
}

impl Default for PlaceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            // Two-element default so the out-of-the-box experience
            // demonstrates the parent → child relationship (a Room
            // containing a Spot) rather than a degenerate single-level
            // setup.
            types: vec!["Room".to_string(), "Spot".to_string()],
        }
    }
}

impl PlaceConfig {
    /// Depth of a given place type, or `None` if it isn't configured.
    pub fn index_of(&self, place_type: &str) -> Option<usize> {
        self.types.iter().position(|t| t == place_type)
    }

    /// `Ok(())` iff `child_type` is deeper than `parent_type`. Both types
    /// must appear in [`Self::types`].
    pub fn validate_parent_child(&self, parent_type: &str, child_type: &str) -> Result<(), String> {
        let parent_idx = self
            .index_of(parent_type)
            .ok_or_else(|| format!("Unknown parent place_type '{parent_type}'"))?;
        let child_idx = self
            .index_of(child_type)
            .ok_or_else(|| format!("Unknown place_type '{child_type}'"))?;
        if child_idx <= parent_idx {
            return Err(format!(
                "Child place_type '{child_type}' must be deeper than parent '{parent_type}'"
            ));
        }
        Ok(())
    }
}

/// Bypass detection (#84): how patient the detector is before it records
/// something.
///
/// Both values are configuration rather than constants because the right
/// numbers depend on the link. A marginal wifi bridge wants a longer silence
/// threshold than a wired edge, and a plug whose relay settles slowly wants a
/// longer debounce -- and getting either wrong produces noise in a table nothing
/// prunes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BypassConfig {
    /// How long a bound module may go without reporting before that is recorded.
    /// Default 90s: three missed 30s MQTT keep-alives, so a single dropped
    /// packet is not an incident.
    #[serde(default = "default_module_silence_secs")]
    pub module_silence_secs: i64,
    /// How often the liveness sweep runs.
    #[serde(default = "default_liveness_sweep_secs")]
    pub liveness_sweep_secs: u64,
    /// How long a tool must look powered-without-authorization before it is
    /// recorded, so a relay still closed a moment after a legitimate switch-off
    /// is not logged as a bypass.
    #[serde(default = "default_unauthorized_power_debounce_secs")]
    pub unauthorized_power_debounce_secs: i64,
    /// Draw at or above which a tool counts as running, for the second oracle.
    /// Above a trickle so a controller's own standby consumption is not read as
    /// the machine being used.
    #[serde(default = "default_unauthorized_power_draw_amps")]
    pub unauthorized_power_draw_amps: f64,
}

fn default_module_silence_secs() -> i64 {
    90
}
fn default_liveness_sweep_secs() -> u64 {
    30
}
fn default_unauthorized_power_debounce_secs() -> i64 {
    5
}
fn default_unauthorized_power_draw_amps() -> f64 {
    0.5
}

impl Default for BypassConfig {
    fn default() -> Self {
        Self {
            module_silence_secs: default_module_silence_secs(),
            liveness_sweep_secs: default_liveness_sweep_secs(),
            unauthorized_power_debounce_secs: default_unauthorized_power_debounce_secs(),
            unauthorized_power_draw_amps: default_unauthorized_power_draw_amps(),
        }
    }
}

/// Physical power topology module (#41): circuits, outlets, receptacles, and a
/// tool's receptacle assignment. When disabled, the power admin/UI is hidden.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerConfig {
    /// Master toggle. When false, the power admin endpoints reject.
    pub enabled: bool,
    /// Optional draw/voltage history submodule (#49): expose per-tool power
    /// readings as Prometheus gauges. Independent of `enabled` (readings flow
    /// regardless of the topology admin).
    #[serde(default)]
    pub timeseries: PowerTimeseriesConfig,
}

impl Default for PowerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            timeseries: PowerTimeseriesConfig::default(),
        }
    }
}

/// Draw/voltage history submodule (#49). Default off; when on, each power report
/// updates per-tool Prometheus gauges on the existing `/metrics` registry (no
/// new time-series database).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerTimeseriesConfig {
    pub enabled: bool,
}

impl Default for PowerTimeseriesConfig {
    fn default() -> Self {
        Self { enabled: false }
    }
}

/// CS:S as an OpenID Connect provider (#225): other programs sign members in
/// through CS:S. Off unless enabled.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OidcConfig {
    pub enabled: bool,
    /// The issuer: the URL apps are told CS:S is at, and the `iss` of every
    /// token. Empty means `site.site_url`. Discovery is served at
    /// `{issuer}/.well-known/openid-configuration`.
    pub issuer: String,
    /// Hex-encoded 32-byte key that seals the signing keys' private halves at
    /// rest. Empty means one is derived from `auth.jwt_secret`, so changing
    /// that secret also ends every token signed before it changed.
    pub key_encryption_key: String,
    pub id_token_ttl_secs: i64,
    pub access_token_ttl_secs: i64,
    pub refresh_token_ttl_days: i64,
    /// How long an authorization code is good for. Short: an app redeems it
    /// within a second of receiving it.
    pub code_ttl_secs: i64,
    /// How long a sign-in or consent may be left half-finished.
    pub request_ttl_secs: i64,
    /// How often a new signing key replaces the current one.
    pub key_rotation_days: i64,
    /// Messages one app may send one member in an hour, through the relay (#226).
    pub notify_per_member_per_hour: i64,
    /// Messages one app may send in an hour, to everyone (#226).
    pub notify_per_app_per_hour: i64,
}

impl Default for OidcConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            issuer: String::new(),
            key_encryption_key: String::new(),
            id_token_ttl_secs: 3600,
            access_token_ttl_secs: 3600,
            refresh_token_ttl_days: 30,
            code_ttl_secs: 60,
            request_ttl_secs: 600,
            key_rotation_days: 90,
            notify_per_member_per_hour: 30,
            notify_per_app_per_hour: 1000,
        }
    }
}

impl OidcConfig {
    /// The issuer, falling back to the site's URL, without a trailing slash.
    pub fn issuer_or(&self, site_url: &str) -> String {
        let issuer = if self.issuer.trim().is_empty() {
            site_url
        } else {
            self.issuer.trim()
        };
        issuer.trim_end_matches('/').to_string()
    }

    /// The longest a token signed by a key can still be presented: how long a
    /// retired key stays published.
    pub fn longest_token_secs(&self) -> i64 {
        self.id_token_ttl_secs.max(self.access_token_ttl_secs)
    }
}

/// Door access module configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoorConfig {
    /// Master toggle. When false, all door endpoints reject and no MQTT
    /// state is published.
    pub enabled: bool,
    /// Default unlock pulse length (ms) for newly-created doors.
    pub default_unlock_duration_ms: i32,
    /// Public URL placed onto door signage. `{site_url}` and `{door_id}` are
    /// interpolated when an admin requests the QR.
    pub qr_url_template: String,
}

impl Default for DoorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            default_unlock_duration_ms: 5000,
            qr_url_template: "{site_url}/door/{door_id}/checkin".to_string(),
        }
    }
}

/// Calendar aggregation configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalendarConfig {
    /// Enable calendar display on home page
    pub enabled: bool,
    /// List of calendar sources
    pub calendars: Vec<CalendarSource>,
    /// Cache duration in minutes
    pub cache_duration_minutes: u64,
    /// Maximum number of events to display
    pub max_events_display: usize,
    /// Number of days to look ahead for events
    pub lookahead_days: i64,
}

/// Individual calendar source
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalendarSource {
    /// iCal/ICS feed URL
    pub ical_link: String,
    /// Display name for this calendar
    pub name: String,
    /// Color for calendar events (hex format, e.g., "#FF5733")
    pub color: String,
    /// Whether this calendar is enabled
    pub enabled: bool,
}

impl Default for CalendarConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            calendars: vec![CalendarSource {
                ical_link: "https://example.com/calendar.ics".to_string(),
                name: "Example Calendar".to_string(),
                color: "#3788d8".to_string(),
                enabled: false,
            }],
            cache_duration_minutes: 15,
            max_events_display: 10,
            lookahead_days: 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LinkLocation {
    Navigation,
    HomePage,
    Both,
}

/// Configuration for git-pages
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PagesConfig {
    /// Path to the Wiki Git Repository
    pub wiki_repo: Option<String>,
    /// Link on the ...
    pub wiki_link: LinkLocation,
    /// Do we run the wiki update & polling system
    pub wiki_auto_enabled: bool,
    /// How often to poll the wiki repo for changes
    pub wiki_period: usize,
    /// Include the README.md in the wiki
    pub wiki_readme: bool,

    /// Path to the Site Git Repository
    pub site_repo: Option<String>,
    /// Link on the...
    pub site_link: LinkLocation,
    /// Do we run the site update & polling system
    pub site_auto_enabled: bool,
    /// How often to poll the site repo for changes
    pub site_period: usize,
    /// Which file to embed in your index
    pub site_embed_index: String,
    /// Include the README.md in the site
    pub site_readme: bool,

    /// User Pages
    pub users_pages_enabled: bool,
    /// User Profile Fields
    pub user_profile_field: String,
    /// User Period
    pub user_period: usize,
    /// User README
    pub user_readme: bool,

    /// Where the wiki and site repositories are checked out.
    ///
    /// Configurable because it used to not be: `PagesService::new` cloned into
    /// a hardcoded `/tmp/css-wiki-repo`, which meant two processes on one host
    /// raced over the same working tree. That hazard is documented in five
    /// places across this repository as something to be avoided -- the stack
    /// config names no repository, `test_support` asserts none is set -- and
    /// the cost was that the pages pipeline could not be exercised end to end
    /// at all (#81). A per-deployment directory removes the race instead of
    /// routing around it.
    #[serde(default = "default_checkout_dir")]
    pub checkout_dir: String,

    /// How long any single git invocation may run before the refresh gives up,
    /// in seconds.
    ///
    /// An unreachable remote must fail a refresh, not hold the pages service
    /// open until the transport decides to stop trying (#94). Defaulted rather
    /// than required so an existing configuration keeps parsing; raise it where
    /// the repository is large or the link is slow.
    #[serde(default = "default_git_timeout_secs")]
    pub git_timeout_secs: u64,
}

fn default_git_timeout_secs() -> u64 {
    120
}

fn default_checkout_dir() -> String {
    "/tmp".to_string()
}

impl Default for PagesConfig {
    fn default() -> Self {
        Self {
            wiki_repo: Some("https://github.com/neiam/css-wiki-example".to_string()),
            wiki_auto_enabled: false,
            wiki_link: LinkLocation::Both,
            wiki_period: 600,
            wiki_readme: false,
            site_repo: Some("https://github.com/neiam/css-site-example".to_string()),
            site_auto_enabled: false,
            site_link: LinkLocation::Both,
            site_period: 600,
            site_readme: false,
            site_embed_index: "INDEX.md".to_string(),
            users_pages_enabled: false,
            user_profile_field: "user_page_repository".to_string(),
            user_period: 900,
            user_readme: true,
            checkout_dir: default_checkout_dir(),
            git_timeout_secs: default_git_timeout_secs(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeConfig {
    pub edge_enabled: bool,
    pub edge_mqtt_config: Option<MqttConfig>,
}

impl Default for EdgeConfig {
    fn default() -> Self {
        Self {
            edge_enabled: false,
            edge_mqtt_config: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCategoryMapping {
    /// The internal enum value (e.g., "saw", "powertool", "hand_tools")
    pub value: String,
    /// The display label (e.g., "Saw", "Power Tools", "Hand Tools")
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolConfig {
    /// List of tool categories with their internal values and display labels
    pub tool_categories: Vec<ToolCategoryMapping>,
    /// How often the session sweep runs (#171, #173). It returns a tool nobody
    /// released to `idle` once its session has run past its cap plus the grace
    /// below, and settles any open billing session on the way. Runs whether or
    /// not billing is enabled: the default configuration has billing off, and
    /// that is exactly where an unmetered tool would otherwise stay `in_use`
    /// forever.
    #[serde(default = "default_session_sweep_secs")]
    pub session_sweep_secs: u64,
    /// How long past a tool's own session cap a session may run before the
    /// sweep calls it abandoned. The cap is the tool's
    /// `usage_max_session_minutes`, or `[tool_billing].default_max_session_minutes`
    /// when it sets none -- never the global figure for a tool that has its own.
    #[serde(default = "default_session_grace_minutes")]
    pub session_grace_minutes: i64,
}

fn default_session_sweep_secs() -> u64 {
    3600
}
fn default_session_grace_minutes() -> i64 {
    60
}

impl Default for ToolConfig {
    fn default() -> Self {
        Self {
            session_sweep_secs: default_session_sweep_secs(),
            session_grace_minutes: default_session_grace_minutes(),
            tool_categories: vec![
                ToolCategoryMapping {
                    value: "saw".to_string(),
                    label: "Saw".to_string(),
                },
                ToolCategoryMapping {
                    value: "powertool".to_string(),
                    label: "Power Tools".to_string(),
                },
                ToolCategoryMapping {
                    value: "hand_tools".to_string(),
                    label: "Hand Tools".to_string(),
                },
                ToolCategoryMapping {
                    value: "measuring".to_string(),
                    label: "Measuring".to_string(),
                },
                ToolCategoryMapping {
                    value: "safety".to_string(),
                    label: "Safety".to_string(),
                },
                ToolCategoryMapping {
                    value: "electronics".to_string(),
                    label: "Electronics".to_string(),
                },
                ToolCategoryMapping {
                    value: "woodworking".to_string(),
                    label: "Woodworking".to_string(),
                },
                ToolCategoryMapping {
                    value: "metalworking".to_string(),
                    label: "Metalworking".to_string(),
                },
                ToolCategoryMapping {
                    value: "3d_printing".to_string(),
                    label: "3D Printing".to_string(),
                },
                ToolCategoryMapping {
                    value: "laser_cutting".to_string(),
                    label: "Laser Cutting".to_string(),
                },
                ToolCategoryMapping {
                    value: "welding".to_string(),
                    label: "Welding".to_string(),
                },
                ToolCategoryMapping {
                    value: "other".to_string(),
                    label: "Other".to_string(),
                },
            ],
        }
    }
}

/// cmi5 (xAPI) training-module settings.
///
/// Disabled by default: enabling it stands up the launch/LRS surface and the
/// filesystem content store, which an instance that does not use cmi5 has no
/// reason to expose. `content_dir` is where imported packages are extracted and
/// served from; `max_package_bytes` caps an upload; the TTLs bound the launch
/// handshake (a short-lived one-time fetch token, a longer session credential).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cmi5Config {
    /// Whether the cmi5 subsystem is active.
    pub enabled: bool,
    /// Directory imported packages are extracted to and served from.
    pub content_dir: String,
    /// Maximum accepted size of an uploaded package, in bytes.
    pub max_package_bytes: usize,
    /// Lifetime of the one-time launch `fetch` token, in seconds.
    pub fetch_ttl_secs: u64,
    /// Lifetime of an issued session credential, in seconds.
    pub session_ttl_secs: u64,
    /// #120 (#134): origin to serve cmi5 package content from, instead of the
    /// app's own origin.
    ///
    /// cmi5 packages are staff-uploaded HTML/JS. Served from the app origin
    /// (`None`, the default), a malicious package runs there and can ride the
    /// session cookie (#135 stops it *reading* the token, not *using* it) and
    /// touch app-origin storage. Set this to a DISTINCT origin (a subdomain,
    /// scheme+host+optional port, no path, e.g. `https://cmi5.example.org`) and
    /// the launch URL points content there while the LRS and fetch endpoints stay
    /// on the app origin; that origin is CORS-admitted for the (uncredentialed,
    /// fetch-token-authenticated) LRS calls but cannot use the session cookie.
    ///
    /// Left `None` by default deliberately: turning it on requires actually
    /// deploying that origin to serve the same `content_dir`, so it is opt-in for
    /// operators who serve untrusted packages. `validate_config` refuses it when
    /// CORS is disabled (the cross-origin LRS fetch would have no headers) or when
    /// it is not a bare origin.
    #[serde(default)]
    pub content_origin: Option<String>,
}

impl Default for Cmi5Config {
    fn default() -> Self {
        Self {
            enabled: false,
            content_dir: "./cmi5-content".to_string(),
            max_package_bytes: 100 * 1024 * 1024,
            fetch_ttl_secs: 300,
            session_ttl_secs: 4 * 60 * 60,
            content_origin: None,
        }
    }
}

/// Groups.io mailing-list integration module configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupsioConfig {
    /// Master toggle. When false, all Groups.io endpoints reject, no sync
    /// runs, and no membership is pushed or pulled.
    pub enabled: bool,
    /// Groups.io API key, sent as a bearer token. Secret; never exposed to the
    /// SPA.
    pub api_key: String,
    /// Base URL of the Groups.io API.
    pub base_url: String,
    /// Identifier of the target group whose roster we mirror. The exact form
    /// (numeric id vs subdomain/name) is settled against the live account.
    pub group_id: String,
    /// How often the reconciliation loop diffs our intended roster against the
    /// group, in seconds.
    pub sync_interval_secs: u64,
    /// Shared secret used to verify inbound Groups.io membership webhooks.
    /// Secret; never exposed to the SPA. Empty means no inbound webhook is
    /// trusted (the reconciliation poll still catches every opt-out).
    pub webhook_secret: String,
    /// Addresses reconciliation must never remove even though the platform did
    /// not add them -- the group owner, moderators, and any service accounts.
    /// Because the platform owns the whole list, without this allowlist the
    /// first sync would remove the group's own managers.
    pub protected_addresses: Vec<String>,
}

impl Default for GroupsioConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_key: String::new(),
            base_url: "https://groups.io/api/v1".to_string(),
            group_id: String::new(),
            sync_interval_secs: 300,
            webhook_secret: String::new(),
            protected_addresses: Vec::new(),
        }
    }
}

/// Main application configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Site-specific settings
    pub site: SiteConfig,
    /// Email configuration
    pub email: EmailConfig,
    /// Theme and UI settings
    pub theme: ThemeConfig,
    /// Who the space is (#304). `#[serde(default)]` so configs predating it
    /// still parse.
    #[serde(default)]
    pub branding: BrandingConfig,
    /// Stripe payment settings. `#[serde(default)]` so a config omitting the
    /// block still parses -- the module is optional and off by default.
    #[serde(default)]
    pub stripe: StripeConfig,
    /// Reporting configuration
    pub reports: ReportConfig,
    /// Sentry error tracking
    pub sentry: SentryConfig,
    /// Database configuration
    pub database: DatabaseConfig,
    /// Server configuration
    pub server: ServerConfig,
    /// Authentication configuration
    pub auth: AuthConfig,
    /// Registration challenge configuration
    pub registration_challenge: RegistrationChallengeConfig,
    /// Initial setup configuration
    pub initial_setup: InitialSetupConfig,
    /// User profile configuration
    pub user: UserConfig,
    /// Tool Configs
    pub tools: ToolConfig,
    /// ToolGuard Configuration
    pub toolguard: ToolGuardConfig,
    /// Card encryption at rest (#108)
    #[serde(default)]
    pub cards: CardsConfig,
    /// Calendar configuration
    pub calendar: CalendarConfig,
    /// Pages Configuration
    pub pages: PagesConfig,
    /// Edge Config
    pub edge: EdgeConfig,
    /// Door access module configuration
    #[serde(default)]
    pub door: DoorConfig,
    /// Configurable hierarchy of places
    #[serde(default)]
    pub place: PlaceConfig,
    /// Physical power topology module (#41)
    #[serde(default)]
    pub power: PowerConfig,
    /// Bypass detection thresholds (#84)
    #[serde(default)]
    pub bypass: BypassConfig,
    /// Alert feed settings (#87). `#[serde(default)]` so a config predating
    /// the section still parses with a weekly heartbeat.
    #[serde(default)]
    pub alerts: AlertsConfig,
    /// cmi5 training-module configuration
    #[serde(default)]
    pub cmi5: Cmi5Config,
    /// Groups.io mailing-list integration
    #[serde(default)]
    pub groupsio: GroupsioConfig,
    /// Membership dues-ledger + billing module
    #[serde(default)]
    pub membership: MembershipConfig,
    /// Metered pay-per-use tool-billing module (Phase 2)
    #[serde(default)]
    pub tool_billing: ToolBillingConfig,
    /// CS:S as an OpenID Connect provider (#225)
    #[serde(default)]
    pub oidc: OidcConfig,
    /// The visitor kiosk (#256)
    #[serde(default)]
    pub visitors: VisitorsConfig,
}

/// The visitor kiosk (#256): guests read and agree to the space's documents,
/// sign, and get a name label. Off unless enabled.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VisitorsConfig {
    pub enabled: bool,
    /// Hex-encoded 32-byte key that seals what visitors draw (and, from part
    /// 3, the security photo) at rest. Required when the kiosk is on: the
    /// server will not start without it, rather than store signatures it
    /// cannot seal.
    pub media_key: String,
    /// Asking for a visitor's email and phone: "off", "optional" or
    /// "required".
    pub ask_email: String,
    pub ask_phone: String,
    /// What happens when a visitor says they are under 18: "guardian" (a
    /// parent or guardian signs for them) or "refuse".
    pub minors: String,
    /// The question the kiosk asks, and what it says when minors are refused.
    pub minor_question: String,
    pub minor_refusal: String,
    /// The visitor document (by its name) that tells visitors a security
    /// photo is taken. A kiosk takes photos only while it is current.
    pub photo_notice: String,
    /// How long visits, their signatures and their photos are kept (part 5):
    /// `365d`, `12h`, `30m` or `45s`; empty keeps them forever. A daily sweep
    /// removes what is older, except visits an admin has held.
    pub keep_visits: String,
    pub keep_signatures: String,
    pub keep_photos: String,
    /// A name label for each visitor, printed through BAM! (part 7).
    pub label: VisitorLabelConfig,
}

/// Printing a visitor's name label through BAM!'s print-from-values API
/// (BAM! v0.21.0). Off unless enabled. The template, designed in BAM!, binds
/// `{{value.<key>}}` for exactly the keys in `values`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VisitorLabelConfig {
    pub enabled: bool,
    /// Where BAM! is, e.g. `https://bam.example.org`.
    pub bam_url: String,
    /// A BAM! API token holding `labels.print`.
    pub bam_token: String,
    pub printer_id: String,
    pub template_id: String,
    /// The template for a label that carries the member's pass as a QR code
    /// (part 4b), binding `{{value.pass}}` too; empty, and the kiosk offers
    /// no pass to print.
    pub pass_template_id: String,
    /// Which values to send: any of name, first_name, kiosk, date, time.
    pub values: Vec<String>,
    /// How long to wait for BAM! before telling the visitor to ask a member.
    pub timeout_secs: u64,
}

impl Default for VisitorLabelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bam_url: String::new(),
            bam_token: String::new(),
            printer_id: String::new(),
            template_id: String::new(),
            pass_template_id: String::new(),
            values: vec!["name".to_string()],
            timeout_secs: 5,
        }
    }
}

impl Default for VisitorsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            media_key: String::new(),
            ask_email: "optional".to_string(),
            ask_phone: "off".to_string(),
            minors: "guardian".to_string(),
            minor_question: "Are you under 18?".to_string(),
            minor_refusal: "Visitors under 18 need to come with a member. Please ask one."
                .to_string(),
            photo_notice: "photo-notice".to_string(),
            keep_visits: String::new(),
            keep_signatures: String::new(),
            keep_photos: String::new(),
            label: VisitorLabelConfig::default(),
        }
    }
}

/// How a contact field is asked for at the kiosk.
pub mod ask {
    pub const OFF: &str = "off";
    pub const OPTIONAL: &str = "optional";
    pub const REQUIRED: &str = "required";
    pub const ALL: [&str; 3] = [OFF, OPTIONAL, REQUIRED];
}

impl VisitorsConfig {
    /// The sealing key, and every other setting checked: `None` while the
    /// kiosk is off. `main` calls this at boot, so a kiosk that is on with a
    /// missing or malformed key -- or a setting that names nothing -- stops
    /// the server, instead of failing each visit.
    pub fn require_key(&self) -> Result<Option<[u8; 32]>, String> {
        if !self.enabled {
            return Ok(None);
        }
        for (name, value) in [
            ("ask_email", &self.ask_email),
            ("ask_phone", &self.ask_phone),
        ] {
            if !ask::ALL.contains(&value.as_str()) {
                return Err(format!(
                    "visitors.{name} must be \"off\", \"optional\" or \"required\", not {value:?}"
                ));
            }
        }
        for (name, value) in [
            ("keep_visits", &self.keep_visits),
            ("keep_signatures", &self.keep_signatures),
            ("keep_photos", &self.keep_photos),
        ] {
            crate::visits::parse_retention(value).map_err(|e| format!("visitors.{name}: {e}"))?;
        }
        if self.label.enabled {
            let l = &self.label;
            if !(l.bam_url.starts_with("http://") || l.bam_url.starts_with("https://")) {
                return Err(
                    "visitors.label.bam_url must be BAM!'s http:// or https:// address".to_string(),
                );
            }
            for (name, value) in [
                ("bam_token", &l.bam_token),
                ("printer_id", &l.printer_id),
                ("template_id", &l.template_id),
            ] {
                if value.trim().is_empty() {
                    return Err(format!(
                        "visitors.label.{name} is required when labels are enabled"
                    ));
                }
            }
            if l.values.is_empty() {
                return Err("visitors.label.values must name at least one value".to_string());
            }
            if let Some(bad) = l
                .values
                .iter()
                .find(|v| !crate::visits::label_value::ALL.contains(&v.as_str()))
            {
                return Err(format!(
                    "visitors.label.values: {bad:?} is not one of {:?}",
                    crate::visits::label_value::ALL
                ));
            }
            if l.timeout_secs == 0 || l.timeout_secs > 60 {
                return Err("visitors.label.timeout_secs must be 1-60".to_string());
            }
        }
        if crate::visits::Minors::parse(&self.minors).is_none() {
            return Err(format!(
                "visitors.minors must be \"guardian\" or \"refuse\", not {:?}",
                self.minors
            ));
        }
        if self.media_key.trim().is_empty() {
            return Err(
                "visitors.media_key is required when the visitor kiosk is enabled: \
                 64 hex digits, e.g. from `openssl rand -hex 32`"
                    .to_string(),
            );
        }
        crate::visits::parse_key(&self.media_key).map(Some)
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            site: SiteConfig::default(),
            email: EmailConfig::default(),
            theme: ThemeConfig::default(),
            branding: BrandingConfig::default(),
            stripe: StripeConfig::default(),
            reports: ReportConfig::default(),
            sentry: SentryConfig::default(),
            database: DatabaseConfig::default(),
            server: ServerConfig::default(),
            auth: AuthConfig::default(),
            registration_challenge: RegistrationChallengeConfig::default(),
            initial_setup: InitialSetupConfig::default(),
            user: UserConfig::default(),
            tools: ToolConfig::default(),
            toolguard: ToolGuardConfig::default(),
            cards: CardsConfig::default(),
            calendar: CalendarConfig::default(),
            pages: PagesConfig::default(),
            edge: EdgeConfig::default(),
            door: DoorConfig::default(),
            place: PlaceConfig::default(),
            power: PowerConfig::default(),
            bypass: BypassConfig::default(),
            alerts: AlertsConfig::default(),
            cmi5: Cmi5Config::default(),
            groupsio: GroupsioConfig::default(),
            membership: MembershipConfig::default(),
            tool_billing: ToolBillingConfig::default(),
            oidc: OidcConfig::default(),
            visitors: VisitorsConfig::default(),
        }
    }
}

/// Returned when `from_file` filled in fields a configuration was missing and
/// rewrote it. The operator has to review the result before the server runs.
///
/// This is an error type rather than a `std::process::exit` inside the loader,
/// and the distinction is the whole point of it existing.
///
/// `from_file` used to call `std::process::exit(0)` here. Zero is what a
/// program returns when it did what it was asked, so systemd saw a clean stop
/// and did not restart, `docker run` reported success, and any orchestrator
/// watching exit codes was told the server had finished normally — while the
/// server had in fact refused to start and rewritten its own configuration on
/// the way out. A deployment could sit down for the length of a config upgrade
/// and every automated signal would say it was fine.
///
/// The second reason is testability, and it is not a minor one: a test calling
/// `from_file` would have terminated the whole test binary reporting success,
/// taking every test scheduled after it with it, silently.
#[derive(Debug)]
pub struct ConfigRewritten {
    /// The configuration file, now containing defaults for what was missing.
    pub path: PathBuf,
    /// The copy of the file as it was before the rewrite.
    pub backup: PathBuf,
}

impl fmt::Display for ConfigRewritten {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the configuration at {} was missing required fields; defaults were \
             written in and the original was backed up to {}. Review the result \
             and start the server again.",
            self.path.display(),
            self.backup.display()
        )
    }
}

impl std::error::Error for ConfigRewritten {}

impl AppConfig {
    /// Load configuration from a TOML file at boot. If the file is missing
    /// fields added since it was written, self-heals by merging in
    /// defaults, backing up the old file, and exiting the process so the
    /// operator restarts against the corrected file — safe here because
    /// nothing is serving traffic yet.
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self> {
        Self::from_file_impl(path, true)
    }

    /// Load configuration from a TOML file for a live reload. Never exits
    /// the process: an admin editing config.toml on a running server and
    /// triggering a reload with a mistake in it (e.g. a section copied in
    /// without every required field) must get an error back, not have the
    /// self-heal-and-restart behavior above take down the whole server for
    /// every connected user.
    pub fn from_file_for_reload<P: AsRef<Path>>(path: P) -> Result<Self> {
        Self::from_file_impl(path, false)
    }

    fn from_file_impl<P: AsRef<Path>>(path: P, allow_recovery: bool) -> Result<Self> {
        let content = fs::read_to_string(&path)
            .with_context(|| format!("Failed to read config file: {}", path.as_ref().display()))?;

        // Try to parse the configuration
        let config_result: Result<AppConfig, toml::de::Error> = toml::from_str(&content);

        let mut config = match config_result {
            Ok(cfg) => cfg,
            Err(e) => {
                // Check if error is about missing fields
                let error_msg = e.to_string();
                if error_msg.contains("missing field") && allow_recovery {
                    eprintln!("\n⚠️  Configuration file is missing required fields!");
                    eprintln!("Error: {}\n", e);

                    // Create a backup of the old config with unix timestamp
                    let timestamp = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();
                    let backup_path = format!("{}.{}.backup", path.as_ref().display(), timestamp);
                    fs::copy(&path, &backup_path)
                        .with_context(|| format!("Failed to create backup at: {}", backup_path))?;
                    eprintln!("📦 Backed up old config to: {}\n", backup_path);

                    // Generate updated config with defaults for missing fields
                    let default_config = AppConfig::default();

                    // Try to parse as a partial config to preserve existing values
                    // We'll use toml::Value to merge configs
                    let existing_value: toml::Value = toml::from_str(&content)
                        .unwrap_or(toml::Value::Table(toml::map::Map::new()));
                    let default_value: toml::Value = match toml::to_string(&default_config) {
                        Ok(s) => {
                            toml::from_str(&s).unwrap_or(toml::Value::Table(toml::map::Map::new()))
                        }
                        Err(_) => toml::Value::Table(toml::map::Map::new()),
                    };

                    // Merge: existing values take precedence, defaults fill in missing fields
                    let merged_value = merge_toml_values(existing_value, default_value);

                    // Parse the merged config
                    let merged_text = toml::to_string(&merged_value)
                        .with_context(|| "Failed to serialize the merged configuration")?;
                    let merged_config: AppConfig = toml::from_str(&merged_text)
                        .with_context(|| "Failed to parse merged configuration")?;

                    // Write the updated config back to file
                    merged_config
                        .to_file(&path)
                        .with_context(|| "Failed to write updated configuration")?;

                    return Err(anyhow::Error::new(ConfigRewritten {
                        path: path.as_ref().to_path_buf(),
                        backup: PathBuf::from(&backup_path),
                    }));
                } else {
                    // Some other parsing error
                    return Err(e).with_context(|| "Failed to parse TOML configuration");
                }
            }
        };

        // Apply environment variable overrides
        config.apply_env_overrides()?;

        Ok(config)
    }

    /// Apply environment variable overrides to configuration
    /// Supports nested configuration using double underscore separator
    /// Example: DATABASE__URL, DATABASE__HOST, AUTH__JWT_SECRET
    fn apply_env_overrides(&mut self) -> Result<()> {
        use std::env;

        // Database overrides
        if let Ok(val) = env::var("DATABASE__URL") {
            info!("Overriding database.url from environment");
            self.database.url = Some(val);
        }

        if let Ok(val) = env::var("SERVER__BIND_ADDRESS") {
            info!("Overriding server.bind_address from environment");
            self.server.bind_address = val;
        }

        Ok(())
    }

    /// Save configuration to a TOML file
    pub fn to_file<P: AsRef<Path>>(&self, path: P) -> Result<()> {
        let content = toml::to_string_pretty(self)
            .with_context(|| "Failed to serialize configuration to TOML")?;

        // Create parent directories if they don't exist
        if let Some(parent) = path.as_ref().parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create config directory: {}", parent.display())
            })?;
        }

        fs::write(&path, content)
            .with_context(|| format!("Failed to write config file: {}", path.as_ref().display()))?;
        // #120/M3: config holds the JWT secret, DB password, Stripe and card
        // encryption/index keys, and MQTT passwords; it must not stay
        // world-readable (umask leaves a fresh file 0644). Restrict to owner-only
        // on Unix; Windows has no POSIX mode (its ACLs govern), so the chmod is
        // skipped there -- the server ships as a cross-platform release binary.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path.as_ref(), std::fs::Permissions::from_mode(0o600))
                .with_context(|| {
                    format!("Failed to secure config file: {}", path.as_ref().display())
                })?;
        }

        Ok(())
    }

    /// Check if initial setup is enabled and this email should get admin role
    pub fn should_grant_admin_role(&self, email: &str) -> bool {
        self.initial_setup.setup_enabled
            && email.to_lowercase() == self.initial_setup.setup_admin_email.to_lowercase()
    }
}

/// Configuration manager for runtime reloading
pub struct ConfigManager {
    config: Arc<RwLock<AppConfig>>,
    config_path: Option<std::path::PathBuf>,
}

impl ConfigManager {
    /// Create a new configuration manager
    pub fn new(config: AppConfig, config_path: Option<std::path::PathBuf>) -> Self {
        Self {
            config: Arc::new(RwLock::new(config)),
            config_path,
        }
    }

    /// Get the current configuration (read-only)
    pub fn get_config(&self) -> AppConfig {
        // #120 (low): recover a poisoned lock rather than panic. One panic while
        // the write guard was held would otherwise poison this RwLock, and every
        // request thereafter -- each auth extractor calls get_config -- would
        // panic on the lock, an auth-wide outage. (The whole-config clone this
        // still performs per call is a separate perf item; #120 tracks it.)
        self.config
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Reload configuration from disk
    pub fn reload_config(&self) -> Result<()> {
        self.reload_config_checked(|_| Ok(()))
    }

    /// Reload, refusing the new configuration if `check` does: for checks
    /// that need more than the file, such as the roles table (#301). The
    /// running configuration is untouched unless every check passes.
    pub fn reload_config_checked(
        &self,
        check: impl FnOnce(&AppConfig) -> Result<()>,
    ) -> Result<()> {
        let config_path = self
            .config_path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("No config path available for reloading"))?;

        info!("Reloading configuration from: {}", config_path.display());

        let new_config = AppConfig::from_file_for_reload(config_path)
            .with_context(|| "Failed to reload configuration")?;

        // Validate the new configuration
        validate_config(&new_config)?;
        check(&new_config)?;

        // Update the configuration atomically
        {
            let mut config_guard = self.config.write().unwrap();
            *config_guard = new_config;
        }

        info!("Configuration reloaded successfully");
        Ok(())
    }

    /// Get a thread-safe reference to the configuration
    pub fn get_config_ref(&self) -> Arc<RwLock<AppConfig>> {
        Arc::clone(&self.config)
    }

    /// Overwrite the in-memory profile field schema without touching the
    /// config file. The version-history table in the database is the
    /// source of truth; this only keeps the seed slot in sync as a
    /// fallback for the (post-bootstrap, shouldn't normally happen) case
    /// where nothing has read a DB version yet.
    pub fn set_profile_fields(&self, profile_fields: Vec<ProfileField>) {
        self.config.write().unwrap().user.profile_fields_seed = profile_fields;
    }

    /// Apply an in-place mutation to the shared configuration and persist
    /// the result to the config file, if one is known.
    pub fn update_config<F>(&self, mutator: F) -> Result<()>
    where
        F: FnOnce(&mut AppConfig),
    {
        let updated = {
            let mut config_guard = self.config.write().unwrap();
            mutator(&mut config_guard);
            config_guard.clone()
        };

        if let Some(config_path) = &self.config_path {
            updated
                .to_file(config_path)
                .with_context(|| "Failed to persist updated configuration")?;
        } else {
            warn!("No config path available; configuration change was not persisted to disk");
        }

        Ok(())
    }

    /// Overwrite the in-memory `profiles_enabled` seed without touching
    /// the config file. Same caveat as `set_profile_fields`: the
    /// `profile_config_versions` table is authoritative, this is just the
    /// fallback slot.
    pub fn set_profiles_enabled(&self, enabled: bool) {
        self.config.write().unwrap().user.profiles_enabled_seed = enabled;
    }
}

/// Validate configuration before applying it, whether at startup or reload.
fn validate_config(config: &AppConfig) -> Result<()> {
    // Reject the well-known placeholder JWT secret outright: it's public
    // (it's the code default, and has shipped in tracked config files), so
    // a server signing tokens with it is a full auth bypass, not just an
    // insecure setting to warn about.
    // Card keys, if present, must actually work. Refusing at startup is the
    // only cheap moment: a malformed key discovered later means rows already
    // sealed with something nobody can reproduce, and there is no plaintext to
    // re-derive them from once the settling period has passed and `code` is
    // dropped.
    if let Err(e) = config.cards.cipher() {
        return Err(anyhow::anyhow!("{e}"));
    }

    // #225: a bad sealing key found later would strand every signing key, so
    // it is refused here, as card keys are. Lifetimes must be positive.
    if config.oidc.enabled {
        let o = &config.oidc;
        let key =
            (!o.key_encryption_key.trim().is_empty()).then_some(o.key_encryption_key.as_str());
        if let Err(e) = crate::oidc::keys::sealing_key(key, &config.auth.jwt_secret) {
            return Err(anyhow::anyhow!("{e}"));
        }
        for (name, v) in [
            ("oidc.id_token_ttl_secs", o.id_token_ttl_secs),
            ("oidc.access_token_ttl_secs", o.access_token_ttl_secs),
            ("oidc.refresh_token_ttl_days", o.refresh_token_ttl_days),
            ("oidc.code_ttl_secs", o.code_ttl_secs),
            ("oidc.request_ttl_secs", o.request_ttl_secs),
            ("oidc.key_rotation_days", o.key_rotation_days),
            (
                "oidc.notify_per_member_per_hour",
                o.notify_per_member_per_hour,
            ),
            ("oidc.notify_per_app_per_hour", o.notify_per_app_per_hour),
        ] {
            if v <= 0 {
                return Err(anyhow::anyhow!("{name} must be greater than zero, not {v}"));
            }
        }
        let issuer = o.issuer_or(&config.site.site_url);
        if !issuer.starts_with("https://") && !issuer.starts_with("http://") {
            return Err(anyhow::anyhow!(
                "oidc.issuer (or site.site_url) must be an absolute http(s) URL, not {issuer:?}"
            ));
        }
    }

    if config.auth.jwt_secret == LEGACY_DEFAULT_JWT_SECRET {
        return Err(anyhow::anyhow!(
            "auth.jwt_secret is still set to the default placeholder value. \
             Set a real, random secret before starting (or delete the [auth] \
             section and restart to have one generated automatically)."
        ));
    }

    // An empty secret is worse than the placeholder: HMAC accepts a zero-length
    // key, so the server would sign and verify tokens with a key an attacker
    // does not even have to look up. `load_config` fills an absent secret in
    // before it gets here, so reaching this means either a config that set it
    // to "" explicitly, or a live reload of one -- and the reload path is why
    // this lives in `validate_config` rather than next to the generation.
    if config.auth.jwt_secret.is_empty() {
        return Err(anyhow::anyhow!(
            "auth.jwt_secret is empty. Remove the key entirely to have a \
             secret generated and written back, or set a real random value; \
             an empty secret signs tokens with a zero-length HMAC key."
        ));
    }

    // Validate database connection string
    if config.database.get_url().is_empty() {
        return Err(anyhow::anyhow!("Database URL cannot be empty"));
    }

    // Validate server bind address
    if config.server.bind_address.is_empty() {
        return Err(anyhow::anyhow!("Server bind address cannot be empty"));
    }

    // A mailer that is switched on and cannot possibly send is worse than one
    // that is switched off: the first reports "check your email" to a member
    // who will never receive one. Refused at load and at reload, so an operator
    // who breaks it while editing finds out immediately rather than at the
    // first password reset.
    //
    // An empty `password` is deliberately NOT refused -- submission relays that
    // permit unauthenticated senders are legitimate, and `MailService` only
    // offers AUTH when a username is set.
    if config.email.enabled {
        if config.email.host.trim().is_empty() {
            return Err(anyhow::anyhow!(
                "email.enabled is true but email.host is empty, so no message \
                 could ever be delivered. Set a host, or set email.enabled = false."
            ));
        }
        if !config.email.from_email.contains('@') {
            return Err(anyhow::anyhow!(
                "email.enabled is true but email.from_email ({:?}) is not an \
                 email address. Every message would be rejected by the relay.",
                config.email.from_email
            ));
        }
    }

    // The lockout guard.
    //
    // require_email_verification with no mailer means nobody can confirm an
    // address, so nobody who registers after the flag is set can ever log in,
    // and the operator has no way to tell that is why. Refused at boot and at
    // reload rather than warned about: a server that will not start with a
    // message naming both settings is a far better outcome than one that
    // starts and quietly refuses everyone.
    if config.auth.require_email_verification && !config.email.enabled {
        return Err(anyhow::anyhow!(
            "auth.require_email_verification is true but email.enabled is false. \
             Nobody could confirm an address, so no account created after this \
             point could ever sign in. Configure [email] and enable it, or turn \
             require_email_verification off."
        ));
    }

    // A Groups.io sync switched on but unable to authenticate, or not told
    // which group to mirror, can only fail every cycle -- and because the
    // platform owns the whole list, a group id left blank (or pointed at the
    // wrong group) would try to reshape a roster that is not ours. Refused at
    // boot and at reload, like the email guard above, so a misconfiguration is
    // caught before the first destructive reconciliation rather than after it.
    if config.groupsio.enabled {
        if config.groupsio.api_key.trim().is_empty() {
            return Err(anyhow::anyhow!(
                "groupsio.enabled is true but groupsio.api_key is empty, so no \
                 request to Groups.io could authenticate. Set an API key, or set \
                 groupsio.enabled = false."
            ));
        }
        if config.groupsio.group_id.trim().is_empty() {
            return Err(anyhow::anyhow!(
                "groupsio.enabled is true but groupsio.group_id is empty, so the \
                 sync would not know which group to mirror. Set the target group, \
                 or set groupsio.enabled = false."
            ));
        }
    }

    // The membership module governs money and role changes, so a switched-on but
    // incoherent configuration is refused at boot and reload rather than left to
    // misbehave. due_amount must parse to a positive decimal (dues that are zero
    // or unparseable make "balance covers dues" meaningless). The billing roles
    // -- the hard stop that keeps billing from ever granting or restoring
    // staff or admin -- are checked against the roles table where it exists.
    if config.membership.enabled {
        use std::str::FromStr;
        match bigdecimal::BigDecimal::from_str(config.membership.due_amount.trim()) {
            Ok(amount) if amount > bigdecimal::BigDecimal::from(0) => {}
            Ok(_) => {
                return Err(anyhow::anyhow!(
                    "membership.enabled is true but membership.due_amount ({:?}) is \
                     not greater than zero. Set a positive dues amount, or set \
                     membership.enabled = false.",
                    config.membership.due_amount
                ));
            }
            Err(_) => {
                return Err(anyhow::anyhow!(
                    "membership.due_amount ({:?}) is not a valid decimal amount \
                     (e.g. \"25.00\").",
                    config.membership.due_amount
                ));
            }
        }
        // Which roles these may be depends on the roles table (#301): checked
        // against it at boot and on reload by
        // `membership_plans::membership_roles_error`. Here, only that they are
        // set.
        for (key, value) in [
            ("member_role", &config.membership.member_role),
            ("lapsed_role", &config.membership.lapsed_role),
        ] {
            if value.trim().is_empty() {
                return Err(anyhow::anyhow!(
                    "membership.enabled is true but membership.{key} is empty."
                ));
            }
        }
        if config.membership.onboarding_required
            && config.membership.onboarding_role.trim().is_empty()
        {
            return Err(anyhow::anyhow!(
                "membership.onboarding_required is true but membership.onboarding_role is \
                 empty: name the tier a paid-up member holds until they finish onboarding."
            ));
        }
    }
    // A reminder every zero days would be one per cycle, which is every hour
    // on a busy ticker; refused rather than read as "as often as possible".
    if config.membership.onboarding_reminder_days == 0 {
        return Err(anyhow::anyhow!(
            "membership.onboarding_reminder_days is 0: give the days between reminders \
             (default 7), or set onboarding_reminder_max = 0 for no reminders."
        ));
    }
    // Onboarding gates what membership grants (#297); without the module it
    // would gate nothing, and a switch that does nothing is a mistake to say so.
    if config.membership.onboarding_required && !config.membership.enabled {
        return Err(anyhow::anyhow!(
            "membership.onboarding_required is true but membership.enabled is false: \
             onboarding gates the role membership grants."
        ));
    }

    // Stripe is the online-payment layer on top of the membership module. It
    // cannot function without the module, and switched on but unable to
    // authenticate or verify webhooks it can only fail -- refused here like the
    // email and groups.io guards above.
    if config.stripe.enabled {
        if !config.membership.enabled {
            return Err(anyhow::anyhow!(
                "stripe.enabled is true but membership.enabled is false. Stripe is \
                 the payment layer for the membership module; enable membership, or \
                 set stripe.enabled = false."
            ));
        }
        if config.stripe.secret_key.trim().is_empty() {
            return Err(anyhow::anyhow!(
                "stripe.enabled is true but stripe.secret_key is empty, so no \
                 request to Stripe could authenticate. Set a secret key, or set \
                 stripe.enabled = false."
            ));
        }
        if config.stripe.webhook_secret.trim().is_empty() {
            return Err(anyhow::anyhow!(
                "stripe.enabled is true but stripe.webhook_secret is empty, so no \
                 inbound webhook could be verified. Set the webhook signing secret, \
                 or set stripe.enabled = false."
            ));
        }
        if config.stripe.price_id.trim().is_empty() {
            return Err(anyhow::anyhow!(
                "stripe.enabled is true but stripe.price_id is empty, so a recurring \
                 checkout has no price to sell. Set the membership price id, or set \
                 stripe.enabled = false."
            ));
        }
    }

    // Metered tool billing charges against the membership credit ledger, so it
    // cannot run without the membership module, and a zero max-session makes the
    // prepaid hold estimate and the billable-time cap meaningless. Refused at
    // boot and reload like the guards above.
    if config.tool_billing.enabled {
        use std::str::FromStr;
        if !config.membership.enabled {
            return Err(anyhow::anyhow!(
                "tool_billing.enabled is true but membership.enabled is false. Tool \
                 billing charges against the membership credit ledger; enable \
                 membership, or set tool_billing.enabled = false."
            ));
        }
        if config.tool_billing.default_max_session_minutes <= 0 {
            return Err(anyhow::anyhow!(
                "tool_billing.default_max_session_minutes must be positive; it bounds \
                 billable time and the prepaid hold estimate."
            ));
        }
        if let Err(e) = bigdecimal::BigDecimal::from_str(config.tool_billing.min_balance.trim()) {
            return Err(anyhow::anyhow!(
                "tool_billing.min_balance ({:?}) is not a valid decimal amount: {e}",
                config.tool_billing.min_balance
            ));
        }
    }

    // #120/M12: the toolguard profile field is interpolated into the card-lookup
    // SQL (find_user_by_profile_field binds only the value, not the field name),
    // so it must be a bare identifier. Refused at boot and reload rather than at
    // the first card scan; the query itself has its own guard as defense in depth.
    {
        let f = &config.toolguard.profile_field;
        if f.is_empty() || !f.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(anyhow::anyhow!(
                "toolguard.profile_field must be a bare identifier ([A-Za-z0-9_]+); \
                 it is interpolated into the card-lookup query. Got {f:?}."
            ));
        }
    }

    // CORS switched on with nothing to allow. The same failure the email guard
    // above refuses, in a different subsystem: a capability turned on that
    // cannot do anything except mislead. Refused here rather than defaulted to
    // a wildcard, because '*' on a bearer-token API is a data exposure, not a
    // permissive convenience. See `cors::build_layer`.
    crate::cors::validate(&config.server, config.cmi5.content_origin.as_deref())?;

    // #120 (#134): a cmi5 content origin only works with CORS on -- the package's
    // cross-origin LRS fetch needs the Access-Control headers the layer emits --
    // and it must be a bare origin, since it is concatenated with `/cmi5-content/`
    // to form the launch URL and admitted as a CORS origin (both of which a path
    // or trailing slash would corrupt). Refused here rather than surfacing later
    // as content that will not load or a launch URL with a doubled slash.
    if let Some(origin) = config
        .cmi5
        .content_origin
        .as_deref()
        .map(str::trim)
        .filter(|o| !o.is_empty())
    {
        if !config.server.cors_enabled {
            return Err(anyhow::anyhow!(
                "cmi5.content_origin is set ({origin:?}) but server.cors_enabled is \
                 false. The package runs on that origin and posts xAPI statements \
                 back to the app's LRS cross-origin, which needs CORS. Enable CORS, \
                 or unset cmi5.content_origin to serve content same-origin."
            ));
        }
        // A bare origin is `scheme://host[:port]` with nothing after the host:
        // the only "/" are the two in "://". Split on "://" and refuse a scheme
        // that is absent or a remainder that carries a path or trailing slash.
        let bare = match origin.split_once("://") {
            Some((scheme, rest)) => !scheme.is_empty() && !rest.is_empty() && !rest.contains('/'),
            None => false,
        };
        if !bare || origin.parse::<axum::http::HeaderValue>().is_err() {
            return Err(anyhow::anyhow!(
                "cmi5.content_origin ({origin:?}) is not a bare origin. It must be \
                 scheme, host and optional port with no path or trailing slash, \
                 e.g. \"https://cmi5.example.org\"."
            ));
        }
    }

    // Validate initial setup admin email format
    if config.initial_setup.setup_enabled && !config.initial_setup.setup_admin_email.contains('@') {
        return Err(anyhow::anyhow!(
            "Initial setup admin email must be a valid email address"
        ));
    }

    Ok(())
}

/// Load configuration from file or create default configuration
pub fn load_config<P: AsRef<Path>>(config_path: P) -> Result<AppConfig> {
    let path = config_path.as_ref();

    let mut config = if path.exists() {
        println!("Loading configuration from: {}", path.display());
        AppConfig::from_file(path)?
    } else {
        println!(
            "Config file not found. Creating default configuration at: {}",
            path.display()
        );
        let default_config = AppConfig::default();

        // Save default configuration to file
        default_config
            .to_file(path)
            .with_context(|| "Failed to create default configuration file")?;

        println!("Default configuration file created. Please review and modify as needed.");
        default_config
    };

    // An existing file that omits auth.jwt_secret gets one generated here and
    // written straight back. Persisting is the whole point: an in-memory-only
    // secret would be different on every boot, so every restart would silently
    // sign out every user, and the config file would still look fine.
    //
    // The file-did-not-exist branch above already persisted, via `to_file` on a
    // fresh `AppConfig::default()`; this covers the branch that read a file.
    if config.auth.jwt_secret.is_empty() {
        println!("auth.jwt_secret is not set; generating one and writing it to the config file.");
        config.auth.jwt_secret = generate_default_jwt_secret();
        config
            .to_file(path)
            .with_context(|| "Failed to persist the generated auth.jwt_secret")?;
    }

    validate_config(&config)?;

    Ok(config)
}

/// Generate a sample configuration file with comments
pub fn generate_sample_config<P: AsRef<Path>>(path: P) -> Result<()> {
    let default_config = AppConfig::default();

    default_config
        .to_file(&path)
        .with_context(|| "Failed to write sample configuration file")?;

    println!(
        "Sample configuration file generated at: {}",
        path.as_ref().display()
    );
    println!("Please review and modify the configuration as needed.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::NamedTempFile;

    #[test]
    fn test_default_config_serialization() {
        let config = AppConfig::default();
        let toml_str = toml::to_string_pretty(&config).unwrap();

        // Verify we can deserialize it back
        let _: AppConfig = toml::from_str(&toml_str).unwrap();
    }

    // Well-formed test key triple: 32 bytes of hex each, with the pepper
    // distinct from the index key (the cipher refuses them equal).
    const CARDS_ENC: &str = "0101010101010101010101010101010101010101010101010101010101010101";
    const CARDS_IDX: &str = "0202020202020202020202020202020202020202020202020202020202020202";
    const CARDS_PEP: &str = "0404040404040404040404040404040404040404040404040404040404040404";

    #[test]
    fn visitors_need_a_key_only_when_on() {
        let mut v = VisitorsConfig::default();
        assert_eq!(v.require_key(), Ok(None), "off, nothing is needed");
        v.enabled = true;
        assert!(v
            .require_key()
            .unwrap_err()
            .contains("media_key is required"));
        v.media_key = "ab".repeat(31);
        assert!(v.require_key().unwrap_err().contains("32 bytes"));
        v.media_key = "ab".repeat(32);
        assert_eq!(v.require_key(), Ok(Some([0xab; 32])));
        v.minors = "sometimes".to_string();
        assert!(v.require_key().unwrap_err().contains("visitors.minors"));
        v.minors = "refuse".to_string();
        v.ask_phone = "please".to_string();
        assert!(v.require_key().unwrap_err().contains("visitors.ask_phone"));
        v.ask_phone = "off".to_string();
        v.keep_photos = "a year".to_string();
        assert!(v
            .require_key()
            .unwrap_err()
            .contains("visitors.keep_photos"));
        v.keep_photos = "30d".to_string();
        assert!(v.require_key().is_ok());
        v.label.enabled = true;
        assert!(v.require_key().unwrap_err().contains("bam_url"));
        v.label.bam_url = "https://bam.example".to_string();
        assert!(v.require_key().unwrap_err().contains("bam_token"));
        v.label.bam_token = "t".to_string();
        v.label.printer_id = "p".to_string();
        v.label.template_id = "t".to_string();
        v.label.values = vec!["name".to_string(), "shoe_size".to_string()];
        assert!(v.require_key().unwrap_err().contains("shoe_size"));
        v.label.values = vec!["first_name".to_string()];
        assert!(v.require_key().is_ok());
    }

    #[test]
    fn require_cipher_refuses_absent_keys() {
        // The default is keyless. `cipher` tolerates that (returns Ok(None));
        // `require_cipher` must not, because the plaintext column is gone (#108)
        // and a keyless server would deny every swipe. If this ever returns Ok,
        // a deployment that forgot its keys boots and silently locks everyone
        // out instead of failing at bring-up.
        let cards = CardsConfig::default();
        assert!(cards.cipher().expect("keyless default parses").is_none());
        assert!(
            cards.require_cipher().is_err(),
            "require_cipher accepted a keyless config; a keyless server cannot \
             resolve a single card once the plaintext column is dropped"
        );
    }

    #[test]
    fn require_cipher_accepts_a_full_valid_set() {
        let cards = CardsConfig {
            encryption_key: Some(CARDS_ENC.to_string()),
            index_key: Some(CARDS_IDX.to_string()),
            device_pepper: Some(CARDS_PEP.to_string()),
        };
        assert!(
            cards.require_cipher().is_ok(),
            "require_cipher rejected a complete, well-formed key set"
        );
    }

    #[test]
    fn require_cipher_still_refuses_a_partial_set() {
        // A partial set is the one mistake `cipher` already refuses; the
        // required form must not accidentally soften that into "absent, so
        // fine". Index key present, the other two absent.
        let cards = CardsConfig {
            encryption_key: None,
            index_key: Some(CARDS_IDX.to_string()),
            device_pepper: None,
        };
        assert!(cards.require_cipher().is_err());
    }

    #[test]
    fn test_config_file_roundtrip() {
        let temp_file = NamedTempFile::new().unwrap();
        let config = AppConfig::default();

        // Save to file
        config.to_file(temp_file.path()).unwrap();

        // Load from file
        let loaded_config = AppConfig::from_file(temp_file.path()).unwrap();

        // Compare (using debug format since we don't implement PartialEq)
        assert_eq!(format!("{:?}", config), format!("{:?}", loaded_config));
    }

    // -----------------------------------------------------------------------
    // The live reload path
    // -----------------------------------------------------------------------
    // `ConfigManager::reload_config` is wired to `POST /api/admin/reload-config`
    // and runs against a server that is already serving traffic. That is a
    // different situation from boot and it needs a different loader.
    //
    // `from_file` responds to a missing field by merging in defaults, backing
    // the old file up, and rewriting the original in place. At boot that is a
    // service: nothing is serving yet, and the alternative is a deployment that
    // will not start. On a live reload it is a surprise -- the admin edited the
    // file by hand thirty seconds ago, and the endpoint answers "failed to
    // reload" while their edit has been replaced by a wall of defaults and
    // survives only in a timestamped backup they have no reason to look for.
    //
    // `from_file_for_reload` exists for exactly this and says so in its own doc
    // comment. It was introduced *and wired up* in one commit; a later merge
    // kept the function and dropped the call site, leaving a reload-safety
    // helper with no callers anywhere in the tree. See issue #9.

    /// A valid configuration on disk, and a manager pointed at it.
    fn manager_on_disk(dir: &std::path::Path) -> (ConfigManager, std::path::PathBuf) {
        let path = dir.join("config.toml");
        let config = AppConfig::default();
        config.to_file(&path).expect("write the fixture config");
        let manager = ConfigManager::new(config, Some(path.clone()));
        (manager, path)
    }

    /// Every `*.backup` sibling, which is what the boot loader's recovery path
    /// leaves behind and the reload path must not.
    fn backups_beside(path: &std::path::Path) -> Vec<std::path::PathBuf> {
        let dir = path.parent().expect("the config has a parent directory");
        std::fs::read_dir(dir)
            .expect("read the config directory")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|p| p.to_string_lossy().contains(".backup"))
            .collect()
    }

    /// Remove a required field from a serialized configuration.
    ///
    /// The assertion that the removal changed something is not decoration; it
    /// is the same guard the boot-loader tests above carry. A fixture that
    /// removes a line the serializer never emits parses cleanly, and the test
    /// then passes for the wrong reason while looking like it proves something.
    fn without_a_required_field(text: &str) -> String {
        let broken: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("lookahead_days"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_ne!(
            text.lines().count(),
            broken.lines().count(),
            "the fixture removed nothing; AppConfig no longer serializes lookahead_days"
        );
        broken
    }

    /// **The regression test for issue #9.**
    ///
    /// Mutation check: change `from_file_for_reload` back to `from_file` in
    /// `reload_config` and this fails on the file-contents assertion, naming
    /// the rewrite.
    #[test]
    fn a_failed_reload_does_not_rewrite_the_operators_file() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (manager, path) = manager_on_disk(dir.path());

        // Anti-vacuity: the untouched fixture reloads cleanly, so a failure
        // below is attributable to the field this test removes rather than to a
        // fixture that never validated in the first place.
        manager
            .reload_config()
            .expect("the untouched fixture must reload");

        let broken =
            without_a_required_field(&std::fs::read_to_string(&path).expect("read the fixture"));
        std::fs::write(&path, &broken).expect("write the broken config");

        let err = manager
            .reload_config()
            .expect_err("a reload of a config missing a required field must fail");

        assert_eq!(
            std::fs::read_to_string(&path).expect("read back"),
            broken,
            "the reload rewrote the operator's config file in place"
        );
        assert!(
            backups_beside(&path).is_empty(),
            "the reload took the boot-time recovery path and left {:?}",
            backups_beside(&path)
        );
        assert!(
            err.downcast_ref::<ConfigRewritten>().is_none(),
            "a live reload returned ConfigRewritten, which only the boot loader \
             should ever produce"
        );
    }

    /// A failed reload leaves the server running on what it already had.
    ///
    /// The in-memory configuration is still valid -- it is what the process
    /// booted with -- so a bad edit must not be able to degrade a running
    /// server, only to be rejected.
    #[test]
    fn a_failed_reload_leaves_the_running_configuration_in_place() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (manager, path) = manager_on_disk(dir.path());

        let before = manager.get_config();
        let broken =
            without_a_required_field(&std::fs::read_to_string(&path).expect("read the fixture"));
        std::fs::write(&path, &broken).expect("write the broken config");

        manager
            .reload_config()
            .expect_err("a config missing a required field must not load");

        assert_eq!(
            format!("{:?}", manager.get_config()),
            format!("{:?}", before),
            "a rejected reload changed the running configuration"
        );
    }

    /// A file that is not TOML at all is rejected without a rewrite.
    ///
    /// Distinct from the missing-field case: that one is a config a version
    /// upgrade left incomplete, and merging defaults into it is defensible at
    /// boot. This one is a typo, and rewriting it would replace whatever the
    /// operator meant to write.
    #[test]
    fn a_reload_of_invalid_toml_does_not_rewrite_it() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (manager, path) = manager_on_disk(dir.path());

        manager
            .reload_config()
            .expect("the untouched fixture must reload");

        std::fs::write(&path, "this is not toml = = =").expect("write");

        manager
            .reload_config()
            .expect_err("invalid TOML must not load");

        assert_eq!(
            std::fs::read_to_string(&path).expect("read back"),
            "this is not toml = = =",
            "the reload modified a file it could not parse"
        );
        assert!(
            backups_beside(&path).is_empty(),
            "invalid TOML was treated as a missing-field migration"
        );
    }

    /// The other half: a valid edit has to actually take effect.
    ///
    /// Without this, `reload_config` could satisfy every assertion above by
    /// never reading the file at all.
    #[test]
    fn a_successful_reload_replaces_the_running_configuration() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (manager, path) = manager_on_disk(dir.path());

        assert_ne!(
            manager.get_config().site.site_name,
            "Renamed By Reload",
            "the fixture already carries the value this test writes"
        );

        let mut edited = manager.get_config();
        edited.site.site_name = "Renamed By Reload".to_string();
        edited.to_file(&path).expect("write the edited config");

        manager
            .reload_config()
            .expect("a valid edit must reload cleanly");

        assert_eq!(
            manager.get_config().site.site_name,
            "Renamed By Reload",
            "the reload reported success without picking up the edit"
        );
        assert!(
            backups_beside(&path).is_empty(),
            "a successful reload should not back anything up"
        );
    }

    /// The structural companion, and the one that survives a merge.
    ///
    /// Issue #9 was not a mistake in either loader -- both behave correctly for
    /// what they were written to do. It was a merge that kept one branch's
    /// function split alongside the other branch's call site, and no warning
    /// fires for a `pub fn` with no callers in a library crate. The behavioral
    /// tests above catch the defect; this one catches the shape of it, in the
    /// place a future merge would reintroduce it.
    #[test]
    fn the_reload_path_calls_the_reload_loader() {
        const SOURCE: &str = include_str!("config.rs");

        // #301: reload_config delegates to reload_config_checked, which does
        // the loading; the wrapper must stay a pure delegation, and the body
        // checked below is the one that loads.
        let wrapper = SOURCE
            .split_once("pub fn reload_config(")
            .expect("config.rs no longer defines reload_config; rewrite this check")
            .1
            .split_once("\n    }\n")
            .expect("reload_config's body is not delimited as expected; rewrite this check")
            .0;
        assert!(
            wrapper.contains("self.reload_config_checked("),
            "reload_config no longer delegates to reload_config_checked; rewrite this check"
        );
        let after = SOURCE
            .split_once("pub fn reload_config_checked(")
            .expect("config.rs no longer defines reload_config_checked; rewrite this check")
            .1;
        let body = after
            .split_once("\n    }\n")
            .expect("reload_config's body is not delimited as expected; rewrite this check")
            .0;

        // Anti-vacuity: a body located incorrectly would be empty, and an empty
        // body satisfies the negative assertion below while proving nothing.
        assert!(
            body.contains("config_path"),
            "reload_config's body was not located correctly; this check needs \
             rewriting rather than deleting"
        );
        assert!(
            body.contains("from_file_for_reload("),
            "reload_config does not use the reload loader -- see issue #9"
        );
        assert!(
            !body.contains("from_file("),
            "reload_config calls the boot loader `from_file`, which rewrites a \
             config missing a field in place. Correct at boot, wrong for a live \
             reload against a server that is serving traffic. See issue #9."
        );
    }

    /// A configuration missing a required field must come back as an error.
    ///
    /// **This test could not have existed before the change it covers.**
    /// `from_file` responded to a missing field by calling
    /// `std::process::exit(0)`, so running this would have terminated the whole
    /// test binary — reporting success — and silently taken every test
    /// scheduled after it. That is not a hypothetical: the stack battery's
    /// first successful bring-up found the same code path in production, where
    /// it told the container runtime the server had finished normally after
    /// refusing to start.
    #[test]
    fn requiring_confirmed_addresses_without_a_mailer_is_refused() {
        // The lockout guard, and the reason it is an error rather than a
        // warning. With no mailer nobody can confirm an address, so nobody who
        // registers after the flag is set could ever sign in -- and the
        // operator would have nothing to tell them why. Refusing to start names
        // both settings.
        //
        // Mutation check: change the condition in `validate_config` to `false`
        // and this fails.
        let mut config = AppConfig::default();
        config.auth.require_email_verification = true;
        config.email.enabled = false;

        let err = validate_config(&config)
            .expect_err("requiring confirmation with no way to confirm is unusable");
        let text = err.to_string();
        assert!(
            text.contains("require_email_verification") && text.contains("email.enabled"),
            "the refusal must name both settings, since either one is a valid \
             thing to change: {text}"
        );
    }

    #[test]
    fn requiring_confirmed_addresses_with_a_mailer_is_fine() {
        // Anti-vacuity for the test above: if `validate_config` started
        // refusing `require_email_verification` outright, that test would still
        // pass while the feature had become unusable.
        let mut config = AppConfig::default();
        config.auth.require_email_verification = true;
        config.email.enabled = true;
        config.email.host = "smtp.example.invalid".to_string();
        config.email.from_email = "noreply@example.invalid".to_string();

        validate_config(&config)
            .expect("a configured mailer is exactly what makes the flag usable");
    }

    #[test]
    fn a_disabled_mailer_is_never_refused_however_empty_it_is() {
        // Anti-vacuity for the two tests below. The shipped default has
        // `enabled = false` with a `localhost` host and an example.com sender;
        // if validation ever started rejecting that, every existing deployment
        // would fail to boot on upgrade.
        let mut config = AppConfig::default();
        config.email.enabled = false;
        config.email.host = String::new();
        config.email.from_email = String::new();

        validate_config(&config).expect("a disabled mailer imposes no requirements");
    }

    #[test]
    fn an_enabled_mailer_with_no_host_is_refused() {
        // Mutation check: delete the `email.host` arm in `validate_config` and
        // this fails. The defect it guards is a deployment that reports "check
        // your email" to a member who will never receive one.
        let mut config = AppConfig::default();
        config.email.enabled = true;
        config.email.host = "   ".to_string();

        let err = validate_config(&config)
            .expect_err("an enabled mailer with no host cannot deliver anything");
        assert!(
            err.to_string().contains("email.host"),
            "the refusal should name the field an operator has to fix, got: {err}"
        );
    }

    #[test]
    fn an_enabled_mailer_with_a_nonsense_sender_is_refused() {
        let mut config = AppConfig::default();
        config.email.enabled = true;
        config.email.from_email = "not an address".to_string();

        let err = validate_config(&config)
            .expect_err("a sender that is not an address is refused by every relay");
        assert!(
            err.to_string().contains("from_email"),
            "the refusal should name the field an operator has to fix, got: {err}"
        );
    }

    #[test]
    fn no_cmi5_content_origin_imposes_nothing() {
        // #120 (#134): anti-vacuity. The default leaves content_origin unset
        // (same-origin), and that must never be refused -- otherwise every
        // existing deployment fails to boot on upgrade.
        let config = AppConfig::default();
        assert!(config.cmi5.content_origin.is_none());
        validate_config(&config).expect("the same-origin default imposes no cmi5 requirement");
    }

    #[test]
    fn a_valid_cmi5_content_origin_with_cors_on_is_accepted() {
        // The default has CORS enabled with a usable origin, so this isolates the
        // content_origin acceptance.
        let mut config = AppConfig::default();
        config.cmi5.content_origin = Some("https://cmi5.example.org".to_string());
        validate_config(&config).expect("a bare content origin with CORS on is valid");
    }

    #[test]
    fn a_cmi5_content_origin_without_cors_is_refused() {
        // Mutation check: delete the cors_enabled arm and this fails. The defect
        // it guards is content served cross-origin whose LRS fetch has no CORS
        // headers and silently cannot report completion.
        let mut config = AppConfig::default();
        config.server.cors_enabled = false;
        config.cmi5.content_origin = Some("https://cmi5.example.org".to_string());
        let err = validate_config(&config)
            .expect_err("a content origin needs CORS for its cross-origin LRS calls");
        assert!(
            err.to_string().contains("cmi5.content_origin"),
            "the refusal should name the field, got: {err}"
        );
    }

    #[test]
    fn a_cmi5_content_origin_that_is_not_a_bare_origin_is_refused() {
        // A path or trailing slash corrupts both the launch URL concatenation and
        // the CORS origin match. Two shapes, both refused.
        for bad in [
            "https://cmi5.example.org/content", // a path
            "https://cmi5.example.org/",        // a trailing slash
            "cmi5.example.org",                 // no scheme
        ] {
            let mut config = AppConfig::default();
            config.cmi5.content_origin = Some(bad.to_string());
            let err = validate_config(&config)
                .expect_err(&format!("{bad:?} is not a bare origin"))
                .to_string();
            assert!(
                err.contains("bare origin"),
                "the refusal should say it must be a bare origin, got: {err}"
            );
        }
    }

    // --- onboarding (#297) ---------------------------------------------------

    fn membership_on() -> AppConfig {
        let mut config = AppConfig::default();
        config.membership.enabled = true;
        config.membership.due_amount = "10.00".to_string();
        config
    }

    #[test]
    fn onboarding_is_off_and_names_no_role_by_default() {
        // The deploy-is-a-no-op guarantee starts here: nothing gates until an
        // operator turns it on, and no seed role name is assumed.
        let m = MembershipConfig::default();
        assert!(!m.onboarding_required);
        assert!(m.onboarding_role.is_empty());
    }

    #[test]
    fn a_membership_table_from_before_onboarding_still_loads() {
        // An existing config has no onboarding keys. Without a default on each,
        // the loader would take it for an incomplete file, back it up, rewrite
        // it and refuse to start -- on every server, at the deploy.
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("config.toml");
        let text = toml::to_string_pretty(&membership_on()).expect("serialize");
        let old: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("onboarding_"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            text.lines().count() - 6,
            old.lines().count(),
            "the fixture must remove exactly the six onboarding keys (#297, #298, #299)"
        );
        std::fs::write(&path, &old).expect("write the config");
        let loaded = AppConfig::from_file(&path).expect("a pre-onboarding config loads as it is");
        assert!(!loaded.membership.onboarding_required);
        assert!(loaded.membership.onboarding_role.is_empty());
        // #298: no mail, and the documented cadence, without being asked.
        assert!(!loaded.membership.onboarding_emails);
        assert_eq!(loaded.membership.onboarding_reminder_days, 7);
        assert_eq!(loaded.membership.onboarding_reminder_max, 4);
        assert_eq!(loaded.membership.onboarding_grace_days, 120);
    }

    #[test]
    fn onboarding_mail_is_off_by_default_with_a_weekly_cadence() {
        let m = MembershipConfig::default();
        assert!(!m.onboarding_emails);
        assert_eq!(
            (m.onboarding_reminder_days, m.onboarding_reminder_max),
            (7, 4)
        );
    }

    #[test]
    fn a_reminder_every_zero_days_is_refused() {
        let mut config = AppConfig::default();
        config.membership.onboarding_reminder_days = 0;
        let err = validate_config(&config).expect_err("every cycle is not an interval");
        assert!(
            err.to_string().contains("onboarding_reminder_days"),
            "{err}"
        );
        // No reminders at all is a choice, said with the maximum.
        config.membership.onboarding_reminder_days = 7;
        config.membership.onboarding_reminder_max = 0;
        validate_config(&config).expect("no reminders is fine");
    }

    #[test]
    fn requiring_onboarding_without_naming_its_role_is_refused() {
        let mut config = membership_on();
        config.membership.onboarding_required = true;
        let err = validate_config(&config).expect_err("a gate with nowhere to hold anyone");
        assert!(err.to_string().contains("onboarding_role"), "{err}");

        config.membership.onboarding_role = "onboarding".to_string();
        validate_config(&config)
            .expect("named, the shape is fine; the roles table decides the rest");
    }

    #[test]
    fn requiring_onboarding_without_membership_is_refused() {
        let mut config = AppConfig::default();
        config.membership.onboarding_required = true;
        config.membership.onboarding_role = "onboarding".to_string();
        let err = validate_config(&config).expect_err("onboarding gates what membership grants");
        assert!(err.to_string().contains("membership.enabled"), "{err}");
    }

    #[test]
    fn an_onboarding_role_with_the_gate_off_is_not_required_to_be_anything() {
        // Naming the tier ahead of the launch is allowed; only switching the
        // gate on asks anything of it.
        let mut config = AppConfig::default();
        config.membership.onboarding_role = "onboarding".to_string();
        validate_config(&config).expect("an unused setting imposes nothing");
    }

    #[test]
    fn a_config_missing_a_field_is_an_error_and_not_an_exit() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("config.toml");

        // A real configuration with one field removed. `lookahead_days` has no
        // `#[serde(default)]`, so omitting it is a missing-field error -- the
        // same shape that stopped the stack battery booting on its first run.
        //
        // The assertion that the removal changed something is not decoration.
        // The first version of this test removed a line the serializer does not
        // emit, so the config parsed cleanly, `from_file` succeeded, and the
        // test failed with a wall of Debug output rather than saying the
        // fixture was wrong. A mutation that does not mutate is a test that
        // proves nothing while looking like it proves something.
        let text = toml::to_string_pretty(&AppConfig::default()).expect("serialize");
        let broken: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("lookahead_days"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_ne!(
            text.lines().count(),
            broken.lines().count(),
            "the fixture removed nothing; AppConfig no longer serializes lookahead_days"
        );
        std::fs::write(&path, &broken).expect("write the config");

        let err = AppConfig::from_file(&path)
            .expect_err("a config missing a required field must not load silently");

        let rewritten = err
            .downcast_ref::<ConfigRewritten>()
            .expect("the caller has to be able to tell this apart from a parse failure");

        assert_eq!(rewritten.path, path, "the error names the file it rewrote");
        assert!(
            rewritten.backup.exists(),
            "the original was not backed up to {}, so the operator's file is gone",
            rewritten.backup.display()
        );

        // And the rewrite happened: the file now loads.
        AppConfig::from_file(&path)
            .expect("the rewritten configuration should load on the second attempt");
    }

    /// A file that is not TOML at all is a plain parse failure, not a rewrite.
    ///
    /// The two are different: one is a configuration a version upgrade left
    /// incomplete, and rewriting it is a service. The other is a typo, and
    /// rewriting *that* would replace whatever the operator meant to write with
    /// a wall of defaults.
    #[test]
    fn a_config_that_is_not_toml_is_not_rewritten() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "this is not toml = = =").expect("write");

        let err = AppConfig::from_file(&path).expect_err("invalid TOML must not load");
        assert!(
            err.downcast_ref::<ConfigRewritten>().is_none(),
            "invalid TOML was treated as a missing-field migration and the file was rewritten"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("read back"),
            "this is not toml = = =",
            "the file was modified"
        );
    }

    /// The shipped sample must be loadable.
    ///
    /// It is the first thing a new deployment copies, and a sample that does
    /// not parse turns the very first boot into the rewrite path above — which
    /// then hands the operator `PagesConfig::default()`'s live GitHub URLs and
    /// starts cloning them.
    ///
    /// Asserted with `toml::from_str` rather than `from_file`, deliberately:
    /// `from_file` would repair the file in place, so a broken sample would
    /// make this test pass and quietly edit a tracked file in the working tree.
    #[test]
    fn the_shipped_sample_config_parses() {
        let sample = concat!(env!("CARGO_MANIFEST_DIR"), "/../config.sample.toml");
        let text = std::fs::read_to_string(sample)
            .unwrap_or_else(|e| panic!("config.sample.toml must exist and be readable: {e}"));
        let config: AppConfig = toml::from_str(&text)
            .unwrap_or_else(|e| panic!("config.sample.toml does not parse as an AppConfig: {e}"));

        // And it must not ship pointing at somebody's repositories. PagesService
        // git-clones these at boot into a hardcoded /tmp path.
        assert!(
            config.pages.wiki_repo.is_none() && config.pages.site_repo.is_none(),
            "the sample names a wiki or site repository; a fresh deployment would \
             clone it on first boot without anybody asking for it"
        );
    }

    /// The sample deliberately ships no `auth.jwt_secret`, because a real one
    /// written into a tracked sample is a public secret the moment anybody
    /// copies the file. That only works if absence is a valid parse.
    ///
    /// Pinned separately from the parse test above so the reason survives: if
    /// somebody "fixes" a future parse failure by putting a value back into the
    /// sample, this fails and says why.
    #[test]
    fn the_sample_ships_no_jwt_secret() {
        let sample = concat!(env!("CARGO_MANIFEST_DIR"), "/../config.sample.toml");
        let text = std::fs::read_to_string(sample).expect("config.sample.toml");

        let raw: toml::Value = toml::from_str(&text).expect("sample is valid TOML");
        let present = raw.get("auth").and_then(|a| a.get("jwt_secret")).is_some();

        assert!(
            !present,
            "config.sample.toml sets auth.jwt_secret. Whatever value is there \
             is now public, and every deployment that copies this file signs \
             its tokens with it. Remove the key: load_config generates one and \
             writes it back on first boot."
        );

        // And the absence really does deserialize, rather than only being
        // tolerated by a `from_file` repair that would edit a tracked file.
        let config: AppConfig = toml::from_str(&text).expect("sample parses");
        assert!(config.auth.jwt_secret.is_empty());
    }

    /// An absent secret must come back *generated and persisted*, not
    /// generated per boot. The persistence half is the one that fails
    /// silently: sessions would die on every restart and the config file
    /// would still look correct.
    #[test]
    fn an_absent_jwt_secret_is_generated_and_written_back() {
        // Absence, not `jwt_secret = ""`. The sample's shape is a missing key,
        // and a test that wrote an empty string would pass even if serde still
        // required the field.
        let temp_file = NamedTempFile::new().unwrap();
        let mut seed = AppConfig::default();
        seed.auth.jwt_secret = "placeholder-to-be-stripped".to_string();
        seed.to_file(temp_file.path()).unwrap();

        let text = std::fs::read_to_string(temp_file.path()).unwrap();
        let stripped: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("jwt_secret"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !stripped.contains("jwt_secret"),
            "the key was not actually removed, so this test proves nothing"
        );
        std::fs::write(temp_file.path(), &stripped).unwrap();

        let first = load_config(temp_file.path()).expect("load generates a secret");
        assert!(
            !first.auth.jwt_secret.is_empty(),
            "an absent secret was left empty; validate_config should have refused \
             it, and if it did not the server signs with a zero-length HMAC key"
        );
        assert_ne!(first.auth.jwt_secret, LEGACY_DEFAULT_JWT_SECRET);

        // The persistence claim, and the whole reason this is not a serde
        // default: a second load must find the same secret, not mint another.
        let second = load_config(temp_file.path()).expect("second load");
        assert_eq!(
            first.auth.jwt_secret, second.auth.jwt_secret,
            "the generated secret was not written back, so every restart mints a \
             new one and signs out every user"
        );
    }

    /// An explicitly empty secret is refused rather than used. This is the
    /// path a live `admin_config_reload` takes, which never goes through
    /// `load_config` and so is never filled in for.
    #[test]
    fn an_empty_jwt_secret_is_refused() {
        let mut config = AppConfig::default();
        config.database.url = Some("postgres://localhost/x".to_string());
        config.auth.jwt_secret = String::new();

        let err = validate_config(&config).expect_err("an empty secret must be refused");
        assert!(
            err.to_string().contains("jwt_secret"),
            "the refusal must name the field: {err}"
        );
    }

    /// A finding, recorded rather than changed.
    ///
    /// `PagesConfig::default()` names two live GitHub repositories, and
    /// `PagesService::new` git-clones whatever is there into a hardcoded
    /// /tmp/css-{wiki,site}-repo during boot. So a deployment that starts with
    /// no config file at all -- which `load_config` handles by writing the
    /// defaults and carrying on -- clones two repositories belonging to
    /// somebody else on its first boot, and fails closed the moment the
    /// network or those repositories do.
    ///
    /// Whether the shipped default should be a working demo or an empty one is
    /// a product decision, not a test's. What a test can do is make the current
    /// answer visible and stop it changing silently in either direction, which
    /// is what this is. The tracked sample has both commented out, asserted by
    /// `the_shipped_sample_config_parses` above, so the path a real operator
    /// takes is already clean; this covers the path taken by a first boot with
    /// no file.
    #[test]
    fn the_default_config_still_names_two_live_repositories() {
        let defaults = AppConfig::default();
        assert_eq!(
            defaults.pages.wiki_repo.as_deref(),
            Some("https://github.com/neiam/css-wiki-example"),
            "the default wiki repository changed. If it became None, delete this \
             test -- the finding is fixed. If it became a different URL, a first \
             boot now clones that one instead."
        );
        assert_eq!(
            defaults.pages.site_repo.as_deref(),
            Some("https://github.com/neiam/css-site-example"),
        );
        // The one thing that keeps it survivable: neither is polled, so the
        // clone happens once at boot rather than every ten minutes.
        assert!(!defaults.pages.wiki_auto_enabled);
        assert!(!defaults.pages.site_auto_enabled);
    }

    #[test]
    fn test_load_config_creates_default_if_missing() {
        let temp_file = NamedTempFile::new().unwrap();
        let path = temp_file.path();

        // Delete the file so it doesn't exist
        std::fs::remove_file(path).unwrap();

        // load_config should create a default config
        let _config = load_config(path).unwrap();

        // File should now exist
        assert!(path.exists());
    }

    #[test]
    fn test_load_config_rejects_legacy_default_jwt_secret() {
        let temp_file = NamedTempFile::new().unwrap();
        let mut config = AppConfig::default();
        config.auth.jwt_secret = LEGACY_DEFAULT_JWT_SECRET.to_string();
        config.to_file(temp_file.path()).unwrap();

        let err = load_config(temp_file.path()).unwrap_err();
        assert!(err.to_string().contains("jwt_secret"));
    }
}

// ---------------------------------------------------------------------------
// Tier 1: MFA enrollment enforcement.
// ---------------------------------------------------------------------------
// `is_required_for` is the whole of the enrollment policy. It decides the
// `must_enroll_mfa` flag on the login response and the `must_enroll` field the
// settings page reads, and it is fifteen (enforcement x role) answers behind
// one `match` with a short-circuit in front of it.
//
// A partial table here would be worse than none: the enforcement variants are
// exactly the kind of thing that gets extended -- "required for staff, but not
// on the kiosk" -- and the failure mode of getting one cell wrong is either a
// role that is silently never asked to enroll, or a role locked out of a system
// it was never meant to be locked out of. So the table is exhaustive, and the
// two `match`es below are wildcard-free so that adding a variant to either enum
// fails to compile here rather than defaulting quietly to someone's guess.
#[cfg(test)]
mod mfa_enforcement_tests {
    use super::{AuthMfaConfig, MfaEnforcement};
    // The seeded tier roles, plus the two that predate a login: an anonymous
    // request resolves to no role (its staffness is simply false), and a
    // logged-in user with no assignment sits at `guest`. Both are the "easy to
    // forget" rows the exhaustive table below exists to pin. Written out: the
    // code no longer keeps a list of tier names (#301).
    const ALL_ROLES: [&str; 5] = ["guest", "historical", "active", "staff", "admin"];

    const ALL_ENFORCEMENTS: [MfaEnforcement; 3] = [
        MfaEnforcement::OptIn,
        MfaEnforcement::RequiredForStaff,
        MfaEnforcement::RequiredForAll,
    ];

    /// Whether a tier role holds staff-level access, mirroring the RBAC seed
    /// (staff.access grants). `is_required_for` now takes this bool; the callers
    /// compute it from the graph via `user_has_permission`.
    fn is_staff_of(role: &str) -> bool {
        matches!(role, "staff" | "admin")
    }

    /// Likewise for the enforcement setting.
    fn enforcement_name(e: &MfaEnforcement) -> &'static str {
        match e {
            MfaEnforcement::OptIn => "OptIn",
            MfaEnforcement::RequiredForStaff => "RequiredForStaff",
            MfaEnforcement::RequiredForAll => "RequiredForAll",
        }
    }

    fn config(enabled: bool, enforcement: MfaEnforcement) -> AuthMfaConfig {
        AuthMfaConfig {
            enabled,
            enforcement,
            ..AuthMfaConfig::default()
        }
    }

    /// The whole policy, written out rather than derived. A table computed from
    /// `is_required_for` would agree with it however it changed.
    fn expected(enforcement: MfaEnforcement, role: &str) -> bool {
        match (enforcement, role) {
            (MfaEnforcement::OptIn, _) => false,
            (MfaEnforcement::RequiredForStaff, "staff" | "admin") => true,
            (MfaEnforcement::RequiredForStaff, _) => false,
            (MfaEnforcement::RequiredForAll, _) => true,
        }
    }

    #[test]
    fn the_enrollment_policy_is_exactly_this_table() {
        for enforcement in ALL_ENFORCEMENTS {
            for role in ALL_ROLES {
                let cfg = config(true, enforcement);
                assert_eq!(
                    cfg.is_required_for(is_staff_of(role)),
                    expected(enforcement, role),
                    "{} + {} answered the wrong way",
                    enforcement_name(&enforcement),
                    role,
                );
            }
        }
    }

    #[test]
    fn opt_in_never_requires_anybody() {
        // The default, and the one that must never start demanding enrollment
        // by accident: `MfaEnforcement::default()` is `OptIn`, so this is what
        // every deployment that has not thought about MFA gets.
        assert_eq!(MfaEnforcement::default(), MfaEnforcement::OptIn);
        let cfg = config(true, MfaEnforcement::OptIn);
        for role in ALL_ROLES {
            assert!(
                !cfg.is_required_for(is_staff_of(role)),
                "OptIn required enrollment of {}",
                role
            );
        }
    }

    #[test]
    fn required_for_staff_means_staff_and_admin_and_nobody_else() {
        let cfg = config(true, MfaEnforcement::RequiredForStaff);
        assert!(cfg.is_required_for(is_staff_of("staff")));
        assert!(cfg.is_required_for(is_staff_of("admin")));
        for role in ["guest", "historical", "active"] {
            assert!(
                !cfg.is_required_for(is_staff_of(role)),
                "RequiredForStaff required enrollment of {}",
                role
            );
        }
    }

    #[test]
    fn required_for_all_includes_the_roles_that_are_easy_to_forget() {
        // `guest` is the role a self-registration lands in and the fallback for
        // a logged-in user with no assignment, and `historical` is a lapsed
        // member. Both are easy to leave out of a "required for all" and neither
        // should be.
        let cfg = config(true, MfaEnforcement::RequiredForAll);
        for role in ALL_ROLES {
            assert!(
                cfg.is_required_for(is_staff_of(role)),
                "RequiredForAll exempted {}",
                role
            );
        }
    }

    #[test]
    fn the_master_toggle_beats_every_enforcement_setting() {
        // The short-circuit, and the reason it matters: with MFA switched off,
        // every enrollment route answers 403. A deployment that left
        // `enforcement = "RequiredForAll"` behind while turning `enabled` off
        // would otherwise tell every user they must enroll, through the only
        // door that is bolted shut. That is a total lockout of the settings
        // page, delivered by a configuration change that reads like a
        // switch-off.
        for enforcement in ALL_ENFORCEMENTS {
            let cfg = config(false, enforcement);
            for role in ALL_ROLES {
                assert!(
                    !cfg.is_required_for(is_staff_of(role)),
                    "MFA is disabled but {} + {} still demanded enrollment",
                    enforcement_name(&enforcement),
                    role
                );
            }
        }
    }

    #[test]
    fn the_default_config_demands_nothing_of_anybody() {
        // What a fresh install gets: disabled, opt-in. Both halves matter, and
        // a change to either is a change to what every existing deployment does
        // on its next restart.
        let cfg = AuthMfaConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.enforcement, MfaEnforcement::OptIn);
        assert!(
            cfg.allow_totp,
            "TOTP is the fallback when there is no passkey"
        );
        assert_eq!(
            cfg.recovery_code_count, 10,
            "the count is what a user is handed once and never shown again"
        );
        for role in ALL_ROLES {
            assert!(!cfg.is_required_for(is_staff_of(role)));
        }
    }

    #[test]
    fn the_enforcement_setting_survives_a_config_round_trip() {
        // The variants are serialized into config.toml by name. A rename would
        // silently fall back to the serde default on the next load, quietly
        // downgrading a deployment from RequiredForAll to OptIn.
        for enforcement in ALL_ENFORCEMENTS {
            let cfg = config(true, enforcement);
            let text = toml::to_string(&cfg).expect("serializes");
            let back: AuthMfaConfig = toml::from_str(&text).expect("deserializes");
            assert_eq!(
                back.enforcement,
                enforcement,
                "{} did not survive a round trip through TOML",
                enforcement_name(&enforcement)
            );
        }
    }
}
