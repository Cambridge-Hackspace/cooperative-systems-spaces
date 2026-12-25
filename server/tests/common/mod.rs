//! The route table the contract tier asserts against.
//!
//! **Hand-maintained, deliberately.** It is a committed statement of what the
//! API surface ought to be, kept separate from the router that implements it.
//! A table derived from the router at test time would agree with the router no
//! matter what the router said — delete a route by accident and it would vanish
//! from both sides at once, and the suite would stay green.
//!
//! What keeps it honest is the pairing: `checks/tests/route_table_matches.rs`
//! derives the inventory from `server/src/api/**` and asserts the two sets are
//! equal. That check may *report* drift; it may never absorb it. Adding a route
//! without adding a row here fails; removing one without removing its row
//! fails.
//!
//! Path parameters are substituted with a fixed UUID that matches nothing. That
//! is correct for this tier: every case here is rejected before the parameter
//! is ever looked up, and a row that got as far as needing a real row in the
//! database belongs to the live-database tier instead.

/// How a route is allowed to authenticate its caller.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Guard {
    Admin,
    Staff,
    Member,
    Auth,
    Device,
    /// Authenticates inside the handler from a bare `HeaderMap` rather than via
    /// an extractor — the ToolGuard device endpoints. Behaves as guarded; the
    /// divergence is recorded by `checks/tests/toolguard_auth.rs`. Also the
    /// notification relay's `RelayApp` (#226), which reads the same header the
    /// same way but as an extractor, so it refuses before the body is read.
    InlineAuth,
    /// The cmi5 LRS routes, authenticated by `Cmi5SessionAuth` — an opaque
    /// session credential resolved from the database, like a device token. Its
    /// contents can only be rejected by a lookup, so like the device surface
    /// only its shape checks are reachable in the offline matrix.
    Cmi5Session,
    /// Reachable without a credential by design.
    Public,
}

pub struct R(pub &'static str, pub &'static str, pub Guard);

impl R {
    pub fn method(&self) -> &'static str {
        self.0
    }
    pub fn path(&self) -> &'static str {
        self.1
    }
    pub fn guard(&self) -> Guard {
        self.2
    }
    /// True when the route must refuse a request carrying no valid credential.
    pub fn is_guarded(&self) -> bool {
        !matches!(self.guard(), Guard::Public)
    }
}

/// Every method × path the API router registers.
pub const ROUTES: &[R] = &[
    R("GET", "/api/admin/audit-logs", Guard::Admin), // admin::get_audit_logs
    R("GET", "/api/roles/tiers", Guard::Auth), // rbac_admin::list_tiers (#301)
    R("GET", "/api/admin/rbac", Guard::Admin), // rbac_admin::get_rbac
    R("POST", "/api/admin/rbac/roles", Guard::Admin), // rbac_admin::create_role
    R("PATCH", "/api/admin/rbac/roles/00000000-0000-4000-8000-000000000001", Guard::Admin), // rbac_admin::update_role
    R("DELETE", "/api/admin/rbac/roles/00000000-0000-4000-8000-000000000001", Guard::Admin), // rbac_admin::delete_role
    R("PUT", "/api/admin/rbac/roles/00000000-0000-4000-8000-000000000001/permissions", Guard::Admin), // rbac_admin::set_role_permissions
    R("PUT", "/api/admin/rbac/roles/00000000-0000-4000-8000-000000000001/inheritance", Guard::Admin), // rbac_admin::set_role_inheritance
    R("GET", "/api/admin/devices", Guard::Admin), // devices::list_devices
    R("DELETE", "/api/admin/devices/00000000-0000-4000-8000-000000000001", Guard::Admin), // devices::delete_device
    R("PATCH", "/api/admin/devices/00000000-0000-4000-8000-000000000001/name", Guard::Admin), // devices::rename_device
    R("PATCH", "/api/admin/devices/00000000-0000-4000-8000-000000000001/place", Guard::Admin), // devices::set_device_place
    R("POST", "/api/admin/devices/invite", Guard::Admin), // devices::create_device_invite
    R("GET", "/api/admin/devices/invites", Guard::Admin), // devices::list_device_invites
    R("DELETE", "/api/admin/devices/invites/00000000-0000-4000-8000-000000000001", Guard::Admin), // devices::expire_device_invite
    R("GET", "/api/admin/doors", Guard::Admin), // doors::list_doors
    R("POST", "/api/admin/doors", Guard::Admin), // doors::create_door
    R("DELETE", "/api/admin/doors/00000000-0000-4000-8000-000000000001", Guard::Admin), // doors::delete_door
    R("GET", "/api/admin/doors/00000000-0000-4000-8000-000000000001", Guard::Admin), // doors::get_door
    R("PATCH", "/api/admin/doors/00000000-0000-4000-8000-000000000001", Guard::Admin), // doors::update_door
    R("GET", "/api/admin/doors/00000000-0000-4000-8000-000000000001/events", Guard::Admin), // doors::list_events
    R("GET", "/api/admin/doors/00000000-0000-4000-8000-000000000001/qr", Guard::Admin), // doors::get_qr_url
    R("POST", "/api/admin/doors/00000000-0000-4000-8000-000000000001/republish", Guard::Admin), // doors::admin_republish
    R("GET", "/api/admin/doors/00000000-0000-4000-8000-000000000001/rules", Guard::Admin), // doors::list_rules
    R("POST", "/api/admin/doors/00000000-0000-4000-8000-000000000001/rules", Guard::Admin), // doors::add_rule
    R("DELETE", "/api/admin/doors/00000000-0000-4000-8000-000000000001/rules/00000000-0000-4000-8000-000000000001", Guard::Admin), // doors::remove_rule
    R("POST", "/api/admin/doors/00000000-0000-4000-8000-000000000001/unlock", Guard::Admin), // doors::admin_unlock
    R("POST", "/api/admin/groupsio/reconcile", Guard::Admin), // groupsio::admin_reconcile
    R("GET", "/api/admin/groupsio/status", Guard::Admin), // groupsio::admin_status
    R("GET", "/api/admin/membership/status", Guard::Admin), // membership::admin_status
    R("POST", "/api/admin/membership/reconcile", Guard::Admin), // membership::admin_reconcile
    R("POST", "/api/admin/membership/payments", Guard::Admin), // membership::admin_log_payment
    R("GET", "/api/admin/membership/users/00000000-0000-4000-8000-000000000001/ledger", Guard::Admin), // membership::admin_user_ledger
    R("POST", "/api/admin/membership/users/00000000-0000-4000-8000-000000000001/next-due", Guard::Admin), // membership::admin_set_next_due
    R("PUT", "/api/admin/membership/users/00000000-0000-4000-8000-000000000001/plan", Guard::Admin), // membership::admin_set_user_plan
    R("GET", "/api/admin/membership/users/00000000-0000-4000-8000-000000000001/dues-override", Guard::Admin), // membership::admin_get_dues_override
    R("PUT", "/api/admin/membership/users/00000000-0000-4000-8000-000000000001/dues-override", Guard::Admin), // membership::admin_set_dues_override
    R("DELETE", "/api/admin/membership/users/00000000-0000-4000-8000-000000000001/dues-override", Guard::Admin), // membership::admin_remove_dues_override
    R("GET", "/api/admin/membership/plans", Guard::Admin), // membership::admin_list_plans
    R("POST", "/api/admin/membership/plans", Guard::Admin), // membership::admin_create_plan
    R("PUT", "/api/admin/membership/plans/00000000-0000-4000-8000-000000000001", Guard::Admin), // membership::admin_update_plan
    R("DELETE", "/api/admin/membership/plans/00000000-0000-4000-8000-000000000001", Guard::Admin), // membership::admin_delete_plan
    R("POST", "/api/admin/membership/plans/00000000-0000-4000-8000-000000000001/archive", Guard::Admin), // membership::admin_archive_plan
    R("PUT", "/api/admin/membership/plans/00000000-0000-4000-8000-000000000001/prices", Guard::Admin), // membership::admin_set_plan_prices
    R("PUT", "/api/admin/membership/plans/00000000-0000-4000-8000-000000000001/roles", Guard::Admin), // membership::admin_set_plan_roles
    R("GET", "/api/admin/membership/onboarding", Guard::Admin), // membership::admin_onboarding
    R("GET", "/api/admin/membership/onboarding/preview", Guard::Admin), // membership::admin_onboarding_preview
    R("POST", "/api/admin/membership/onboarding/launch", Guard::Admin), // membership::admin_onboarding_launch
    R("GET", "/api/admin/membership/proposals", Guard::Admin), // membership::admin_list_proposals
    R("POST", "/api/admin/membership/proposals/00000000-0000-4000-8000-000000000001/apply", Guard::Admin), // membership::admin_apply_proposal
    R("POST", "/api/admin/membership/proposals/00000000-0000-4000-8000-000000000001/dismiss", Guard::Admin), // membership::admin_dismiss_proposal
    R("GET", "/api/admin/membership/automation", Guard::Admin), // membership::admin_get_automation
    R("PUT", "/api/admin/membership/automation", Guard::Admin), // membership::admin_set_automation
    R("GET", "/api/admin/membership/users/00000000-0000-4000-8000-000000000001/automation", Guard::Admin), // membership::admin_get_user_automation
    R("PUT", "/api/admin/membership/users/00000000-0000-4000-8000-000000000001/automation", Guard::Admin), // membership::admin_set_user_automation
    R("GET", "/api/admin/tool-billing/status", Guard::Admin), // tool_billing::admin_status
    R("GET", "/api/admin/tool-billing/users/00000000-0000-4000-8000-000000000001/sessions", Guard::Admin), // tool_billing::admin_user_sessions
    R("GET", "/api/admin/device-bindings", Guard::Admin), // tool_modules::list_modules
    R("POST", "/api/admin/device-bindings", Guard::Admin), // tool_modules::create_module
    R("GET", "/api/admin/device-bindings/state", Guard::Admin), // tool_modules::get_module_state
    R("DELETE", "/api/admin/device-bindings/00000000-0000-4000-8000-000000000001", Guard::Admin), // tool_modules::delete_module
    R("GET", "/api/admin/tool-interlocks", Guard::Admin), // tool_modules::list_interlocks
    R("POST", "/api/admin/tool-interlocks", Guard::Admin), // tool_modules::create_interlock
    R("DELETE", "/api/admin/tool-interlocks/00000000-0000-4000-8000-000000000001", Guard::Admin), // tool_modules::delete_interlock
    R("DELETE", "/api/admin/tool-tiers/tiers/00000000-0000-4000-8000-000000000001", Guard::Admin), // tool_tiers::delete_tier
    R("PATCH", "/api/admin/tool-tiers/tiers/00000000-0000-4000-8000-000000000001", Guard::Admin), // tool_tiers::update_tier
    R("GET", "/api/admin/tool-tiers/tools/00000000-0000-4000-8000-000000000001/assignments", Guard::Admin), // tool_tiers::list_assignments
    R("GET", "/api/admin/tool-tiers/tools/00000000-0000-4000-8000-000000000001/tiers", Guard::Admin), // tool_tiers::list_tiers
    R("POST", "/api/admin/tool-tiers/tools/00000000-0000-4000-8000-000000000001/tiers", Guard::Admin), // tool_tiers::create_tier
    R("DELETE", "/api/admin/tool-tiers/users/00000000-0000-4000-8000-000000000001/tools/00000000-0000-4000-8000-000000000001", Guard::Admin), // tool_tiers::clear_tier
    R("PUT", "/api/admin/tool-tiers/users/00000000-0000-4000-8000-000000000001/tools/00000000-0000-4000-8000-000000000001", Guard::Admin), // tool_tiers::assign_tier
    R("GET", "/api/admin/home-links", Guard::Admin), // home_links::list_links_admin
    R("POST", "/api/admin/home-links", Guard::Admin), // home_links::create_link
    R("DELETE", "/api/admin/home-links/00000000-0000-4000-8000-000000000001", Guard::Admin), // home_links::delete_link
    R("GET", "/api/admin/home-links/00000000-0000-4000-8000-000000000001", Guard::Admin), // home_links::get_link_admin
    R("PATCH", "/api/admin/home-links/00000000-0000-4000-8000-000000000001", Guard::Admin), // home_links::update_link
    R("POST", "/api/admin/pages/site/refresh", Guard::Admin), // admin::refresh_site_pages
    R("POST", "/api/admin/pages/wiki/refresh", Guard::Admin), // admin::refresh_wiki_pages
    R("GET", "/api/admin/places", Guard::Admin), // places::list_places_admin
    R("POST", "/api/admin/places", Guard::Admin), // places::create_place
    R("DELETE", "/api/admin/places/00000000-0000-4000-8000-000000000001", Guard::Admin), // places::delete_place
    R("GET", "/api/admin/places/00000000-0000-4000-8000-000000000001", Guard::Admin), // places::get_place_admin
    R("PATCH", "/api/admin/places/00000000-0000-4000-8000-000000000001", Guard::Admin), // places::update_place
    R("GET", "/api/admin/places/config", Guard::Admin), // places::get_config
    R("GET", "/api/admin/power/circuits", Guard::Admin), // power::list_circuits
    R("POST", "/api/admin/power/circuits", Guard::Admin), // power::create_circuit
    R("DELETE", "/api/admin/power/circuits/00000000-0000-4000-8000-000000000001", Guard::Admin), // power::delete_circuit
    R("GET", "/api/admin/power/circuits/00000000-0000-4000-8000-000000000001", Guard::Admin), // power::get_circuit
    R("PATCH", "/api/admin/power/circuits/00000000-0000-4000-8000-000000000001", Guard::Admin), // power::update_circuit
    R("POST", "/api/admin/power/circuits/00000000-0000-4000-8000-000000000001/reenable", Guard::Staff), // power::reenable_circuit
    R("GET", "/api/admin/power/config", Guard::Admin), // power::get_config
    R("GET", "/api/admin/power/outlets", Guard::Admin), // power::list_outlets
    R("POST", "/api/admin/power/outlets", Guard::Admin), // power::create_outlet
    R("DELETE", "/api/admin/power/outlets/00000000-0000-4000-8000-000000000001", Guard::Admin), // power::delete_outlet
    R("GET", "/api/admin/power/outlets/00000000-0000-4000-8000-000000000001", Guard::Admin), // power::get_outlet
    R("PATCH", "/api/admin/power/outlets/00000000-0000-4000-8000-000000000001", Guard::Admin), // power::update_outlet
    R("GET", "/api/admin/power/receptacles", Guard::Admin), // power::list_receptacles
    R("POST", "/api/admin/power/receptacles", Guard::Admin), // power::create_receptacle
    R("DELETE", "/api/admin/power/receptacles/00000000-0000-4000-8000-000000000001", Guard::Admin), // power::delete_receptacle
    R("GET", "/api/admin/power/receptacles/00000000-0000-4000-8000-000000000001", Guard::Admin), // power::get_receptacle
    R("PATCH", "/api/admin/power/receptacles/00000000-0000-4000-8000-000000000001", Guard::Admin), // power::update_receptacle
    R("GET", "/api/admin/power/telemetry", Guard::Admin), // power::get_telemetry
    R("PUT", "/api/admin/power/tools/00000000-0000-4000-8000-000000000001/receptacle", Guard::Admin), // power::assign_tool_receptacle
    R("POST", "/api/admin/power/tools/00000000-0000-4000-8000-000000000001/reenable", Guard::Staff), // power::reenable_tool
    R("POST", "/api/admin/reload-config", Guard::Admin), // admin::reload_config
    R("GET", "/api/admin/roster", Guard::Admin), // admin::get_roster
    R("GET", "/api/admin/schedules", Guard::Admin), // schedules::list_schedules_admin
    R("POST", "/api/admin/schedules", Guard::Admin), // schedules::create_schedule
    R("DELETE", "/api/admin/schedules/00000000-0000-4000-8000-000000000001", Guard::Admin), // schedules::delete_schedule
    R("GET", "/api/admin/schedules/00000000-0000-4000-8000-000000000001", Guard::Admin), // schedules::get_schedule_admin
    R("PATCH", "/api/admin/schedules/00000000-0000-4000-8000-000000000001", Guard::Admin), // schedules::update_schedule
    R("PUT", "/api/admin/users/00000000-0000-4000-8000-000000000001/activate", Guard::Admin), // admin::activate_user
    R("PUT", "/api/admin/users/00000000-0000-4000-8000-000000000001/deactivate", Guard::Admin), // admin::deactivate_user
    R("DELETE", "/api/admin/users/00000000-0000-4000-8000-000000000001/mfa", Guard::Admin), // admin::reset_user_mfa
    R("GET", "/api/admin/users/00000000-0000-4000-8000-000000000001/mfa", Guard::Admin), // admin::list_user_mfa
    R("DELETE", "/api/admin/users/00000000-0000-4000-8000-000000000001/mfa/totp/00000000-0000-4000-8000-000000000001", Guard::Admin), // admin::remove_user_totp
    R("DELETE", "/api/admin/users/00000000-0000-4000-8000-000000000001/mfa/webauthn/00000000-0000-4000-8000-000000000001", Guard::Admin), // admin::remove_user_webauthn
    R("PUT", "/api/admin/users/00000000-0000-4000-8000-000000000001/role", Guard::Admin), // admin::update_user_role
    R("GET", "/api/admin/users/00000000-0000-4000-8000-000000000001/roles", Guard::Admin), // admin::list_user_roles
    R("POST", "/api/admin/users/00000000-0000-4000-8000-000000000001/roles", Guard::Admin), // admin::assign_user_role
    R("DELETE", "/api/admin/users/00000000-0000-4000-8000-000000000001/roles/00000000-0000-4000-8000-000000000001", Guard::Admin), // admin::unassign_user_role
    R("GET", "/api/admin/users/duplicates", Guard::Admin), // admin::list_duplicate_candidates
    R("POST", "/api/admin/alerts/heartbeat", Guard::Admin), // admin::run_alert_heartbeat
    R("GET", "/api/alerts", Guard::Auth), // alerts::list_alerts
    R("GET", "/api/alerts/classification", Guard::Auth), // alerts::classification
    R("GET", "/api/alerts/summary", Guard::Auth), // alerts::summary
    R("POST", "/api/alerts/00000000-0000-4000-8000-000000000001/acknowledge", Guard::Auth), // alerts::acknowledge
    R("POST", "/api/admin/users/00000000-0000-4000-8000-000000000001/merge", Guard::Admin), // admin::merge_users
    R("POST", "/api/admin/users/00000000-0000-4000-8000-000000000001/merge/preview", Guard::Admin), // admin::merge_preview
    R("GET", "/api/admin/webhooks", Guard::Admin), // webhooks::list_webhooks
    R("POST", "/api/admin/webhooks", Guard::Admin), // webhooks::create_webhook
    R("DELETE", "/api/admin/webhooks/00000000-0000-4000-8000-000000000001", Guard::Admin), // webhooks::delete_webhook
    R("GET", "/api/admin/webhooks/00000000-0000-4000-8000-000000000001", Guard::Admin), // webhooks::get_webhook
    R("PATCH", "/api/admin/webhooks/00000000-0000-4000-8000-000000000001", Guard::Admin), // webhooks::update_webhook
    R("POST", "/api/admin/webhooks/00000000-0000-4000-8000-000000000001/test", Guard::Admin), // webhooks::test_webhook
    R("GET", "/api/admin/webhooks/auth-headers", Guard::Admin), // webhooks::list_auth_headers
    R("POST", "/api/admin/webhooks/auth-headers", Guard::Admin), // webhooks::create_auth_header
    R("DELETE", "/api/admin/webhooks/auth-headers/00000000-0000-4000-8000-000000000001", Guard::Admin), // webhooks::delete_auth_header
    R("PATCH", "/api/admin/webhooks/auth-headers/00000000-0000-4000-8000-000000000001", Guard::Admin), // webhooks::update_auth_header
    R("GET", "/api/admin/webhooks/deliveries", Guard::Admin), // webhooks::list_deliveries
    R("GET", "/api/admin/webhooks/event-types", Guard::Admin), // webhooks::list_event_types
    R("POST", "/api/auth/email/resend", Guard::Public), // auth::resend_verification
    R("POST", "/api/auth/email/verify", Guard::Public), // auth::verify_email
    R("POST", "/api/auth/login", Guard::Public), // auth::login
    R("POST", "/api/auth/logout", Guard::Public), // auth::logout
    R("GET", "/api/auth/me", Guard::Auth), // auth::me
    R("POST", "/api/auth/mfa/recovery-codes/regenerate", Guard::Auth), // mfa::recovery_regenerate
    R("GET", "/api/auth/mfa/status", Guard::Auth), // mfa::status
    R("DELETE", "/api/auth/mfa/totp/00000000-0000-4000-8000-000000000001", Guard::Auth), // mfa::totp_disable
    R("POST", "/api/auth/mfa/totp/confirm", Guard::Auth), // mfa::totp_confirm
    R("POST", "/api/auth/mfa/totp/setup", Guard::Auth), // mfa::totp_setup
    R("POST", "/api/auth/mfa/verify", Guard::Public), // mfa::verify_login
    R("GET", "/api/auth/mfa/webauthn", Guard::Auth), // mfa::webauthn_list
    R("DELETE", "/api/auth/mfa/webauthn/00000000-0000-4000-8000-000000000001", Guard::Auth), // mfa::webauthn_remove
    R("POST", "/api/auth/mfa/webauthn/register/begin", Guard::Auth), // mfa::webauthn_register_begin
    R("POST", "/api/auth/mfa/webauthn/register/finish", Guard::Auth), // mfa::webauthn_register_finish
    R("POST", "/api/auth/password-reset/consume", Guard::Public), // auth::password_reset_consume
    R("POST", "/api/auth/password-reset/request", Guard::Public), // auth::password_reset_request
    R("POST", "/api/auth/register", Guard::Public), // auth::register
    R("GET", "/api/calendar/events", Guard::Public), // calendar::get_calendar_events
    R("GET", "/api/calendar/events/refresh", Guard::Public), // calendar::refresh_calendar_events
    R("POST", "/api/cmi5/aus/00000000-0000-4000-8000-000000000001/launch", Guard::Member), // cmi5::launch_au
    R("GET", "/api/cmi5/modules", Guard::Member), // cmi5::list_my_modules
    R("POST", "/api/cmi5/fetch", Guard::Public), // cmi5::fetch_credential
    R("GET", "/api/cmi5/lrs/activities/state", Guard::Cmi5Session), // cmi5::lrs_get_state
    R("PUT", "/api/cmi5/lrs/activities/state", Guard::Cmi5Session), // cmi5::lrs_put_state
    R("DELETE", "/api/cmi5/lrs/activities/state", Guard::Cmi5Session), // cmi5::lrs_delete_state
    R("GET", "/api/cmi5/lrs/statements", Guard::Cmi5Session), // cmi5::lrs_get_statements
    R("PUT", "/api/cmi5/lrs/statements", Guard::Cmi5Session), // cmi5::lrs_put_statement
    R("POST", "/api/cmi5/lrs/statements", Guard::Cmi5Session), // cmi5::lrs_post_statement
    R("GET", "/api/cmi5/courses", Guard::Staff), // cmi5::list_courses
    R("POST", "/api/cmi5/courses", Guard::Staff), // cmi5::import_course
    R("DELETE", "/api/cmi5/courses/00000000-0000-4000-8000-000000000001", Guard::Staff), // cmi5::delete_course
    R("GET", "/api/cmi5/courses/00000000-0000-4000-8000-000000000001", Guard::Staff), // cmi5::get_course
    R("GET", "/api/cmi5/courses/00000000-0000-4000-8000-000000000001/export", Guard::Staff), // cmi5::export_course
    R("POST", "/api/cmi5/courses/00000000-0000-4000-8000-000000000001/aus/00000000-0000-4000-8000-000000000001/assign", Guard::Admin), // cmi5::assign_au_step
    R("GET", "/api/config/public", Guard::Public), // config::get_public_config
    R("GET", "/api/config/registration", Guard::Public), // config::get_registration_config
    R("GET", "/api/config/tools", Guard::Public), // config::get_tools_config
    R("POST", "/api/devices/register", Guard::Public), // devices::register_device
    R("GET", "/api/devices/ws", Guard::Device), // devices::device_ws
    R("GET", "/api/cards/user/00000000-0000-4000-8000-000000000001", Guard::Admin), // cards::list_user_cards
    R("POST", "/api/cards/user/00000000-0000-4000-8000-000000000001", Guard::Admin), // cards::issue_card
    R("POST", "/api/cards/00000000-0000-4000-8000-000000000001/disable", Guard::Admin), // cards::disable_card
    R("POST", "/api/cards/00000000-0000-4000-8000-000000000001/release", Guard::Admin), // cards::release_card
    R("GET", "/api/waivers/user/00000000-0000-4000-8000-000000000001", Guard::Admin), // waivers::list_user_waivers
    R("POST", "/api/waivers/user/00000000-0000-4000-8000-000000000001/tool/00000000-0000-4000-8000-000000000001", Guard::Admin), // waivers::grant_waiver
    R("DELETE", "/api/waivers/00000000-0000-4000-8000-000000000001", Guard::Admin), // waivers::revoke_waiver
    R("GET", "/api/member-documents/steps/00000000-0000-4000-8000-000000000001", Guard::Auth), // member_documents::step_view
    R("POST", "/api/member-documents/steps/00000000-0000-4000-8000-000000000001/sign", Guard::Auth), // member_documents::sign
    R("PUT", "/api/member-documents/steps/00000000-0000-4000-8000-000000000001/documents", Guard::Staff), // member_documents::set_documents
    R("GET", "/api/member-documents/signatures/me", Guard::Auth), // member_documents::my_signatures
    R("GET", "/api/member-documents/signatures/00000000-0000-4000-8000-000000000001", Guard::Auth), // member_documents::signed_copy
    R("GET", "/api/member-documents/signatures/00000000-0000-4000-8000-000000000001/drawing", Guard::Auth), // member_documents::drawing
    R("GET", "/api/member-documents/users/00000000-0000-4000-8000-000000000001/signatures", Guard::Auth), // member_documents::member_signatures
    R("POST", "/api/doors/00000000-0000-4000-8000-000000000001/checkin", Guard::Auth), // doors::door_checkin
    R("GET", "/api/doors/00000000-0000-4000-8000-000000000001/info", Guard::Auth), // doors::door_info
    R("GET", "/api/groupsio/subscription", Guard::Auth), // groupsio::get_subscription
    R("PUT", "/api/groupsio/subscription", Guard::Auth), // groupsio::set_subscription
    R("POST", "/api/groupsio/webhook", Guard::Public), // groupsio::receive_webhook
    R("GET", "/api/membership", Guard::Auth), // membership::get_membership
    R("GET", "/api/membership/plans", Guard::Auth), // membership::list_member_plans
    R("POST", "/api/stripe/checkout", Guard::Auth), // stripe::create_checkout
    R("POST", "/api/stripe/portal", Guard::Auth), // stripe::create_portal
    R("POST", "/api/stripe/webhook", Guard::Public), // stripe::receive_webhook
    R("GET", "/api/tool-billing", Guard::Auth), // tool_billing::get_my_tool_billing
    R("GET", "/api/instance/qr", Guard::Auth), // instance::get_instance_qr
    R("GET", "/api/pages/navigation", Guard::Public), // pages::get_navigation
    R("GET", "/api/pages/page", Guard::Public), // pages::list_site_pages
    R("GET", "/api/pages/page/index", Guard::Public), // pages::get_site_index
    R("GET", "/api/pages/page/some/slug", Guard::Public), // pages::get_site_page
    R("GET", "/api/pages/page-asset/some/slug", Guard::Public), // pages::get_site_asset (#304)
    R("GET", "/api/pages/wiki", Guard::Public), // pages::list_wiki_pages
    R("GET", "/api/pages/wiki/some/slug", Guard::Public), // pages::get_wiki_page
    R("GET", "/api/places", Guard::Auth), // places::list_places_member
    R("GET", "/api/places/00000000-0000-4000-8000-000000000001", Guard::Auth), // places::get_place_member
    R("GET", "/api/profiles/00000000-0000-4000-8000-000000000001", Guard::Auth), // profiles::get_user_profile
    R("PUT", "/api/profiles/00000000-0000-4000-8000-000000000001", Guard::Auth), // profiles::update_user_profile
    R("GET", "/api/profiles/config", Guard::Auth), // profiles::get_profile_config
    R("PUT", "/api/profiles/config", Guard::Admin), // profiles::update_profile_config
    R("POST", "/api/profiles/config/rollback/00000000-0000-4000-8000-000000000001", Guard::Admin), // profiles::rollback_profile_config
    R("GET", "/api/profiles/config/versions", Guard::Admin), // profiles::list_profile_config_versions
    R("GET", "/api/public/home-links", Guard::Public), // home_links::list_links_public
    R("GET", "/api/public/visitor-documents", Guard::Public), // visitors::current_documents (#256): what guests agree to, public on purpose
    R("GET", "/api/public/visitor-claims/00000000-0000-4000-8000-000000000001", Guard::Public), // visitors::get_claim (#256 part 4b): the claim in the path is the credential
    R("GET", "/api/public/schedules", Guard::Public), // schedules::list_schedules_public
    R("GET", "/api/schedules", Guard::Auth), // schedules::list_schedules_member
    R("GET", "/api/schedules/00000000-0000-4000-8000-000000000001", Guard::Auth), // schedules::get_schedule_member
    R("GET", "/api/toolguard", Guard::Public), // toolguard::api_status
    R("POST", "/api/toolguard/alive", Guard::InlineAuth), // toolguard::alive
    R("POST", "/api/toolguard/boot-reset", Guard::InlineAuth), // toolguard::boot_reset
    R("POST", "/api/toolguard/power-report", Guard::InlineAuth), // toolguard::power_report
    R("GET", "/api/toolguard/module-state", Guard::InlineAuth), // toolguard::module_state
    R("GET", "/api/toolguard/module-keys", Guard::InlineAuth), // toolguard::module_keys (#249)
    R("GET", "/api/toolguard/power-state", Guard::InlineAuth), // toolguard::power_state
    R("POST", "/api/toolguard/power-trip", Guard::InlineAuth), // toolguard::power_trip
    R("GET", "/api/toolguard/sync", Guard::InlineAuth), // toolguard::sync
    // #182: the resource-shaped device path; one path for a badge at any resource.
    R("GET", "/api/admin/resources", Guard::Admin), // resources::list_resources (#228)
    R("PATCH", "/api/admin/resources/00000000-0000-4000-8000-000000000001", Guard::Admin), // resources::update_resource
    R("GET", "/api/admin/resources/00000000-0000-4000-8000-000000000001/rules", Guard::Admin), // resources::list_rules (#271)
    R("POST", "/api/admin/resources/00000000-0000-4000-8000-000000000001/rules", Guard::Admin), // resources::add_rule (#271)
    R("DELETE", "/api/admin/resources/00000000-0000-4000-8000-000000000001/rules/00000000-0000-4000-8000-000000000001", Guard::Admin), // resources::remove_rule (#271)
    R("GET", "/api/admin/resources/sessions", Guard::Admin), // resources::list_open_sessions
    R("GET", "/api/admin/oauth/clients", Guard::Auth), // oidc::list_clients (#225): AuthUser + oauth.clients.manage in the handler
    R("POST", "/api/admin/oauth/clients", Guard::Auth), // oidc::create_client
    R("GET", "/api/admin/oauth/clients/00000000-0000-4000-8000-000000000001", Guard::Auth), // oidc::get_client
    R("PATCH", "/api/admin/oauth/clients/00000000-0000-4000-8000-000000000001", Guard::Auth), // oidc::update_client
    R("DELETE", "/api/admin/oauth/clients/00000000-0000-4000-8000-000000000001", Guard::Auth), // oidc::delete_client
    R("POST", "/api/admin/oauth/clients/00000000-0000-4000-8000-000000000001/secret", Guard::Auth), // oidc::rotate_secret
    R("POST", "/api/admin/oauth/keys/rotate", Guard::Auth), // oidc::rotate_keys
    // #256: the documents visitors agree to at the visitor kiosk.
    R("GET", "/api/admin/visitors/documents", Guard::Auth), // visitors::list_documents: AuthUser + visitor_documents.manage in the handler
    R("POST", "/api/admin/visitors/documents", Guard::Auth), // visitors::create_document
    R("POST", "/api/admin/visitors/documents/preview", Guard::Auth), // visitors::preview_document
    R("PATCH", "/api/admin/visitors/documents/00000000-0000-4000-8000-000000000001", Guard::Auth), // visitors::update_document
    R("GET", "/api/admin/visitors/documents/00000000-0000-4000-8000-000000000001/versions", Guard::Auth), // visitors::list_versions
    R("POST", "/api/admin/visitors/documents/00000000-0000-4000-8000-000000000001/versions", Guard::Auth), // visitors::publish_version
    R("GET", "/api/admin/visitors/kiosks", Guard::Auth), // visitors::list_kiosks: AuthUser + visitor_kiosks.manage in the handler
    R("POST", "/api/admin/visitors/kiosks", Guard::Auth), // visitors::create_kiosk
    R("PATCH", "/api/admin/visitors/kiosks/00000000-0000-4000-8000-000000000001", Guard::Auth), // visitors::update_kiosk
    R("GET", "/api/admin/visitors/visits", Guard::Auth), // visitors::list_visits: AuthUser + visitors.read in the handler
    R("GET", "/api/admin/visitors/visits/00000000-0000-4000-8000-000000000001", Guard::Auth), // visitors::visit_record
    R("GET", "/api/admin/visitors/visits/00000000-0000-4000-8000-000000000001/media/00000000-0000-4000-8000-000000000001", Guard::Auth), // visitors::visit_media: + visitors.media, audited
    R("POST", "/api/admin/visitors/visits/00000000-0000-4000-8000-000000000001/hold", Guard::Auth), // visitors::hold_visit: + visitors.hold
    R("DELETE", "/api/admin/visitors/visits/00000000-0000-4000-8000-000000000001/hold", Guard::Auth), // visitors::release_visit
    R("GET", "/api/admin/visitors/removed", Guard::Auth), // visitors::list_removed: + visitors.read
    R("POST", "/api/admin/visitors/sweep", Guard::Auth), // visitors::run_sweep: + visitors.hold
    R("GET", "/api/visitors/kiosk", Guard::Device), // visitors::kiosk_view: a kiosk's display, on its device token
    R("POST", "/api/visitors/kiosk/visits", Guard::Device), // visitors::record_visit
    R("GET", "/api/visitors/kiosk/tap", Guard::Device), // visitors::take_tap (#256 part 4a)
    R("POST", "/api/visitors/kiosk/pass", Guard::Device), // visitors::kiosk_pass (#256 part 4b)
    R("POST", "/api/visitors/kiosk/register-card", Guard::Device), // visitors::register_card
    R("GET", "/api/visitors/kiosk/register-card", Guard::Device), // visitors::register_card_outcome
    R("POST", "/api/visitors/kiosk/print-pass", Guard::Device), // visitors::kiosk_print_pass
    R("GET", "/api/visitors/passes/mine", Guard::Auth), // visitors::my_pass
    R("POST", "/api/visitors/passes/mine", Guard::Auth), // visitors::issue_my_pass: a verified email required in the handler
    R("DELETE", "/api/visitors/passes/mine", Guard::Auth), // visitors::revoke_my_pass
    R("GET", "/api/oauth/jwks", Guard::Public), // oidc::jwks (#225)
    R("GET", "/api/oauth/authorize", Guard::Public), // oidc::authorize
    R("GET", "/api/oauth/requests/00000000-0000-4000-8000-000000000001", Guard::Auth), // oidc::request_info
    R("POST", "/api/oauth/requests/00000000-0000-4000-8000-000000000001/decision", Guard::Auth), // oidc::decide
    R("POST", "/api/oauth/token", Guard::Public), // oidc::token: the app authenticates in the body or Basic
    R("GET", "/api/oauth/userinfo", Guard::InlineAuth), // oidc::userinfo: an OAuth access token
    R("POST", "/api/oauth/userinfo", Guard::InlineAuth), // oidc::userinfo
    R("GET", "/api/oauth/logout", Guard::Public), // oidc::logout
    R("POST", "/api/oauth/end-session", Guard::Public), // oidc::end_session
    R("GET", "/api/oauth/me/tools", Guard::InlineAuth), // oidc::my_tools: an OAuth access token
    R("GET", "/api/oauth/members/00000000-0000-4000-8000-000000000001/tools", Guard::InlineAuth), // oidc::member_tools: an app token (training:members)
    R("GET", "/api/notify/kinds", Guard::InlineAuth), // notify::list_kinds (#226): an app token
    R("PUT", "/api/notify/kinds", Guard::InlineAuth), // notify::declare_kinds: an app token
    R("POST", "/api/notify/members/00000000-0000-4000-8000-000000000001", Guard::InlineAuth), // notify::notify_member: an app token
    R("GET", "/api/notify/preferences", Guard::Auth), // notify::my_preferences
    R("PUT", "/api/notify/preferences/00000000-0000-4000-8000-000000000001", Guard::Auth), // notify::set_preferences
    R("POST", "/api/admin/resources/00000000-0000-4000-8000-000000000001/stop", Guard::Admin), // resources::admin_stop
    R("POST", "/api/resources/00000000-0000-4000-8000-000000000001/scan", Guard::InlineAuth), // resources::scan
    R("POST", "/api/resources/00000000-0000-4000-8000-000000000001/stop", Guard::InlineAuth), // resources::stop
    R("POST", "/api/resources/00000000-0000-4000-8000-000000000001/usage", Guard::InlineAuth), // resources::usage
    R("GET", "/api/resources/policy", Guard::InlineAuth), // resources::policy
    R("GET", "/api/tools", Guard::Staff), // tools::list_tools
    R("POST", "/api/tools", Guard::Staff), // tools::create_tool
    R("DELETE", "/api/tools/00000000-0000-4000-8000-000000000001", Guard::Staff), // tools::delete_tool
    R("GET", "/api/tools/00000000-0000-4000-8000-000000000001", Guard::Staff), // tools::get_tool
    R("PUT", "/api/tools/00000000-0000-4000-8000-000000000001", Guard::Staff), // tools::update_tool
    R("GET", "/api/tools/00000000-0000-4000-8000-000000000001/can-use", Guard::Auth), // tools::can_user_use_tool
    R("GET", "/api/tools/00000000-0000-4000-8000-000000000001/events", Guard::Staff), // tools::get_tool_events
    R("POST", "/api/tools/00000000-0000-4000-8000-000000000001/events", Guard::Staff), // tools::add_tool_event
    R("PUT", "/api/tools/00000000-0000-4000-8000-000000000001/status", Guard::Staff), // tools::change_tool_status
    R("GET", "/api/tools/00000000-0000-4000-8000-000000000001/training-types", Guard::Staff), // tools::get_tool_training_types
    R("POST", "/api/tools/00000000-0000-4000-8000-000000000001/training-types", Guard::Staff), // tools::create_training_type
    R("GET", "/api/tools/00000000-0000-4000-8000-000000000001/user-training", Guard::Auth), // tools::get_user_training_for_tool
    R("GET", "/api/tools/available", Guard::Auth), // tools::list_available_tools
    R("GET", "/api/tools/user-training", Guard::Auth), // tools::get_user_training
    R("DELETE", "/api/tools/user-training/00000000-0000-4000-8000-000000000001", Guard::Staff), // tools::revoke_training
    R("POST", "/api/tools/user-training/00000000-0000-4000-8000-000000000001", Guard::Staff), // tools::complete_training
    R("GET", "/api/tools/visible", Guard::Auth), // tools::list_visible_tools
    R("GET", "/api/training/access/00000000-0000-4000-8000-000000000001", Guard::Auth), // training::check_my_tool_access
    R("GET", "/api/training/access/00000000-0000-4000-8000-000000000001/00000000-0000-4000-8000-000000000001", Guard::Staff), // training::check_tool_access
    R("GET", "/api/training/history/00000000-0000-4000-8000-000000000001", Guard::Auth), // training::get_training_history_for_tool
    R("GET", "/api/training/instructors", Guard::Auth), // training::get_instructors
    R("POST", "/api/training/instructors", Guard::Staff), // training::certify_instructor
    R("DELETE", "/api/training/instructors/00000000-0000-4000-8000-000000000001", Guard::Staff), // training::revoke_instructor_certification
    R("DELETE", "/api/training/prerequisites/00000000-0000-4000-8000-000000000001", Guard::Staff), // training::remove_prerequisite
    R("GET", "/api/training/progress", Guard::Auth), // training::get_user_training_progress
    R("GET", "/api/training/progress/00000000-0000-4000-8000-000000000001", Guard::Auth), // training::get_user_training_progress_by_user
    R("GET", "/api/training/progress/00000000-0000-4000-8000-000000000001/00000000-0000-4000-8000-000000000001", Guard::Auth), // training::get_specific_progress
    R("PUT", "/api/training/progress/00000000-0000-4000-8000-000000000001/00000000-0000-4000-8000-000000000001", Guard::Auth), // training::update_training_progress
    R("GET", "/api/training/roster", Guard::Auth), // training::get_training_roster
    R("GET", "/api/training/roster/00000000-0000-4000-8000-000000000001", Guard::Auth), // training::get_training_roster_for_tool
    // The session endpoints moved under /progress/{user_id}/ so an instructor
    // can start or complete a session for somebody else; the handlers now take
    // the subject from the path and check `can_access_staff` when it is not the
    // caller. The frontend was already calling these paths -- they were on the
    // route-parity unresolved list until the server caught up.
    R("POST", "/api/training/progress/00000000-0000-4000-8000-000000000001/complete", Guard::Auth), // training::complete_training_session
    R("POST", "/api/training/progress/00000000-0000-4000-8000-000000000001/start", Guard::Auth), // training::start_training_session
    R("GET", "/api/training/steps", Guard::Auth), // training::get_training_steps
    R("POST", "/api/training/steps", Guard::Staff), // training::create_training_step
    R("DELETE", "/api/training/steps/00000000-0000-4000-8000-000000000001", Guard::Staff), // training::delete_training_step
    R("GET", "/api/training/steps/00000000-0000-4000-8000-000000000001", Guard::Auth), // training::get_training_step
    R("PUT", "/api/training/steps/00000000-0000-4000-8000-000000000001", Guard::Staff), // training::update_training_step
    R("PUT", "/api/training/steps/00000000-0000-4000-8000-000000000001/position", Guard::Staff), // training::update_training_step_position
    R("GET", "/api/training/steps/00000000-0000-4000-8000-000000000001/prerequisites", Guard::Auth), // training::get_prerequisites
    R("POST", "/api/training/steps/00000000-0000-4000-8000-000000000001/prerequisites", Guard::Staff), // training::add_prerequisite
    R("GET", "/api/training/tools/00000000-0000-4000-8000-000000000001/overview", Guard::Auth), // training::get_tool_training_overview
    R("GET", "/api/training/tools/00000000-0000-4000-8000-000000000001/overview/00000000-0000-4000-8000-000000000001", Guard::Auth), // training::get_user_tool_training_overview
    R("GET", "/api/training/tools/00000000-0000-4000-8000-000000000001/overview/me", Guard::Auth), // training::get_my_tool_training_overview
    R("GET", "/api/training/tools/00000000-0000-4000-8000-000000000001/steps", Guard::Auth), // training::get_tool_training_steps
    R("GET", "/api/training/space/overview/me", Guard::Auth), // training::get_my_space_course_overview
    R("GET", "/api/training/space/overview/00000000-0000-4000-8000-000000000001", Guard::Auth), // training::get_user_space_course_overview
    R("GET", "/api/users", Guard::Admin), // users::list_users
    R("DELETE", "/api/users/00000000-0000-4000-8000-000000000001", Guard::Admin), // users::delete_user
    R("GET", "/api/users/00000000-0000-4000-8000-000000000001", Guard::Auth), // users::get_user_by_id
    R("PUT", "/api/users/00000000-0000-4000-8000-000000000001", Guard::Auth), // users::update_user
    R("PUT", "/api/users/me/password", Guard::Auth), // users::change_own_password
    R("PATCH", "/api/users/00000000-0000-4000-8000-000000000001/theme", Guard::Auth), // users::update_user_theme
    R("GET", "/api/users/00000000-0000-4000-8000-000000000001/emails", Guard::Auth), // users::list_user_emails
    R("POST", "/api/users/00000000-0000-4000-8000-000000000001/emails", Guard::Auth), // users::add_user_email
    R("DELETE", "/api/users/00000000-0000-4000-8000-000000000001/emails/00000000-0000-4000-8000-000000000001", Guard::Auth), // users::remove_user_email
    R("PUT", "/api/users/00000000-0000-4000-8000-000000000001/emails/00000000-0000-4000-8000-000000000001/primary", Guard::Auth), // users::set_primary_user_email
    R("POST", "/api/users/00000000-0000-4000-8000-000000000001/emails/00000000-0000-4000-8000-000000000001/resend", Guard::Auth), // users::resend_user_email
    R("GET", "/api/users/00000000-0000-4000-8000-000000000001/stripe-customers", Guard::Auth), // users::list_user_stripe_customers
];
