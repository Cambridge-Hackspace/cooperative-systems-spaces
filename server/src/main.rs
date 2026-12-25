use axum::routing::get;
use axum::Router;
use clap::Parser;
use css_server::devices_inbound::DeviceInbound;
use css_server::{api, config, root, AppState};
use dr_metrix_axum::{metrics_handler, PrometheusMetrics};
use dr_metrix_core::collector::CollectorConfig;
use dr_metrix_postgres::PostgresMetrics;
use std::sync::Arc;
use tower_http::services::{ServeDir, ServeFile};
use tracing::{error, info, warn};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use css_server::calendar::CalendarService;
use css_server::config::{load_config, ConfigManager};
use css_server::database::{initialize_database, DatabaseManager};
use css_server::devices_transport::{DeviceChannelRegistry, DeviceTransport};
use css_server::doors::DoorService;
use css_server::groupsio::GroupsioClient;
use css_server::groupsio_sync::GroupsIoService;
use css_server::mail::MailService;
use css_server::membership::MembershipService;
use css_server::mfa::MfaService;
use css_server::mqtt::MqttService;
use css_server::pages::PagesService;
use css_server::profile::AuditLogger;
use css_server::profile_fields;
use css_server::recaptcha::RecaptchaService;
use css_server::stripe::StripeClient;
use css_server::throttle::RegistrationThrottleService;
use css_server::tool_billing::ToolBillingService;
use css_server::webhooks::WebhookDispatcher;

#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
struct Args {
    /// Path to the configuration file
    #[arg(long, env = "CONFIG_PATH", default_value = "config.toml")]
    config_path: String,

    /// Generate a sample configuration file and exit
    #[arg(long)]
    generate_config: bool,

    /// FRONTEND_PATH environment variable
    #[arg(long, env = "FRONTEND_PATH", default_value = "./frontend/dist")]
    frontend_path: String,
}

#[tokio::main]
async fn main() -> Result<(), anyhow::Error> {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                format!("{}=debug,tower_http=debug", env!("CARGO_CRATE_NAME")).into()
            }),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    info!("Booting CS-Spaces");

    // Parse command line arguments
    let args = Args::parse();

    // Handle config generation
    if args.generate_config {
        config::generate_sample_config(&args.config_path)?;
        return Ok(());
    }

    // Load configuration
    // A configuration that had to be rewritten is not a crash and it is not a
    // success. It gets its own exit code -- 78, sysexits.h's EX_CONFIG -- so a
    // supervisor can tell "this needs a human to look at the config" apart from
    // both "the server stopped normally" and "the server fell over". The loader
    // used to exit(0) here, which told every one of them the opposite.
    let app_config = match load_config(&args.config_path) {
        Ok(config) => config,
        Err(e) => {
            if let Some(rewritten) = e.downcast_ref::<css_server::config::ConfigRewritten>() {
                eprintln!("\n{rewritten}\n");
                std::process::exit(78);
            }
            return Err(e);
        }
    };
    info!("Configuration loaded from: {}", args.config_path);
    info!(
        "Site: {} running in {} mode",
        app_config.site.site_name,
        if app_config.site.debug {
            "debug"
        } else {
            "production"
        }
    );

    // Create configuration manager
    let config_manager = Arc::new(ConfigManager::new(
        app_config.clone(),
        Some(std::path::PathBuf::from(&args.config_path)),
    ));

    // Initialize database
    info!("Initializing database connection pool...");
    let db_manager = Arc::new(initialize_database(&app_config.database).await?);
    db_manager.set_config_manager(config_manager.clone());
    info!("Database connection pool initialized successfully");

    // Test basic database operations
    info!("Testing basic database operations...");
    test_database_operations(&db_manager).await?;
    info!("Database operations test completed successfully");

    // Bootstrap the versioned profile-field schema: the DB is authoritative
    // once any version exists; on a fresh install, seed version 1 from the
    // config file so existing deployments carry their fields forward.
    match db_manager.get_latest_profile_config_version()? {
        Some(latest) => {
            let fields: Vec<config::ProfileField> = serde_json::from_value(latest.profile_fields)?;
            config_manager.set_profile_fields(fields);
            let profiles_enabled = latest.profiles_enabled.unwrap_or_else(|| {
                warn!(
                    "profile_config_versions version {} predates the profiles_enabled column; \
                     falling back to config file's profiles_enabled_seed",
                    latest.version
                );
                app_config.user.profiles_enabled_seed
            });
            config_manager.set_profiles_enabled(profiles_enabled);
            info!(
                "Loaded profile field schema from database (version {})",
                latest.version
            );
        }
        None => {
            profile_fields::validate_profile_fields(&app_config.user.profile_fields_seed).map_err(
                |e| anyhow::anyhow!("Invalid profile_fields_seed in config file: {}", e),
            )?;
            let seed = serde_json::to_value(&app_config.user.profile_fields_seed)?;
            db_manager.insert_profile_config_version(
                seed,
                app_config.user.profiles_enabled_seed,
                None,
            )?;
            info!("Seeded profile field schema version 1 from config file");
        }
    }

    // Setup Prometheus metrics
    let prom = Arc::new(
        PrometheusMetrics::builder("css")
            .with_process_collector()
            .build()?,
    );
    let pg_config = CollectorConfig {
        namespace: "css".into(),
        ..Default::default()
    };
    let pg_metrics = PostgresMetrics::new(db_manager.pool().clone(), pg_config.clone())?;
    prom.add_collector(pg_metrics, pg_config.collect_interval)?;

    // Optional per-tool power history (#49): register the draw/voltage gauges
    // onto the same registry /metrics serves, when the submodule is enabled.
    css_server::power_metrics::init(&prom.registry, app_config.power.timeseries.enabled)?;

    let audit_logger = AuditLogger::new(db_manager.clone());
    let throttle_service = Arc::new(RegistrationThrottleService::new());
    let mail_service = Arc::new(MailService::new(config_manager.clone()));
    let recaptcha_service = Arc::new(RecaptchaService::new(
        app_config
            .registration_challenge
            .recaptcha_secret_key
            .clone(),
    ));

    // Initialize calendar service
    info!("Initializing calendar service...");
    let calendar_service = Arc::new(tokio::sync::RwLock::new(CalendarService::new(
        config_manager.clone(),
    )));
    info!("Calendar service initialized");

    // Created before anything that spawns, because everything that spawns needs
    // it: background loops take a cancellation handle, and work that must
    // finish is tracked so the stop path can wait for it (#102).
    let shutdown = css_server::shutdown::Shutdown::new();

    // Alert heartbeat (#87): hourly check, beats when the last recorded beat
    // is older than the configured interval. Persisted schedule, so restarts
    // neither skip nor duplicate a beat.
    let alert_heartbeat = Arc::new(css_server::alerts::HeartbeatService::new(
        db_manager.clone(),
        audit_logger.clone(),
        app_config.alerts.heartbeat_interval_secs,
    ));
    tokio::spawn(alert_heartbeat.clone().ticker(shutdown.clone()));
    info!(
        "Alert heartbeat configured (every {}s; 0 = off)",
        app_config.alerts.heartbeat_interval_secs
    );

    // Initialize pages service
    info!("Initializing pages service...");
    let pages_service = Arc::new(tokio::sync::RwLock::new(
        PagesService::new(app_config.pages.clone(), shutdown.clone()).await?,
    ));
    info!("Pages service initialized");

    // Shared transport-agnostic inbound dispatcher and per-device session
    // registry. Created before MQTT so MqttService can take a reference.
    // Unwrapped rather than defaulted: validate_config already refused to start
    // on unusable keys, so an error here cannot happen without the config being
    // swapped underneath us, and silently continuing in plaintext is the one
    // outcome nobody would notice.
    // Keys are mandatory now that the plaintext `user_cards.code` column is
    // gone (#108): without a cipher no card can be sealed at issue or resolved
    // on a swipe, so a keyless server would accept startup and then silently
    // deny every member. `require_cipher` refuses loudly at the one moment it
    // is cheap; it also surfaces a malformed key, which `cipher` would too.
    let card_cipher = Some(std::sync::Arc::new(
        app_config
            .cards
            .require_cipher()
            .map_err(|e| anyhow::anyhow!(e))?,
    ));

    // #256: a visitor kiosk that is on must have its media key, and settings
    // that name something; checked now, so the server does not start and then
    // refuse every visit.
    app_config
        .visitors
        .require_key()
        .map_err(|e| anyhow::anyhow!(e))?;

    // #120 (#122/H3): digest any legacy plaintext card values in door rules at
    // rest. Keyed by the device pepper, so it runs here (cipher in hand) rather
    // than in a SQL migration; idempotent, so a no-op on migrated/fresh installs.
    // A failure leaves those specific card rules unmatched (fail-closed) and is
    // retried next boot, so it warns rather than blocking startup.
    if let Some(cipher) = card_cipher.as_deref() {
        match db_manager.backfill_door_card_rule_digests(cipher) {
            Ok(0) => {}
            Ok(n) => info!("Digested {n} legacy plaintext door card rule value(s) at rest"),
            Err(e) => warn!("Failed to backfill door card rule digests: {e}"),
        }
    }

    let device_inbound = Arc::new(DeviceInbound::new(
        db_manager.clone(),
        app_config.toolguard.profile_field.clone(),
        card_cipher.clone(),
    ));
    let device_registry = DeviceChannelRegistry::new();

    // Initialize MQTT service if edge is enabled
    let mqtt_service_arc = if app_config.edge.edge_enabled {
        if let Some(mqtt_config) = &app_config.edge.edge_mqtt_config {
            info!("Initializing MQTT service...");
            let (mqtt_service, rx) = MqttService::new(mqtt_config, device_inbound.clone())
                .await
                .map_err(|e| anyhow::anyhow!("Failed to initialize MQTT service: {}", e))?;

            let mqtt_service_arc = Arc::new(mqtt_service);
            let mqtt_service_for_task = mqtt_service_arc.as_ref().clone();

            info!("MQTT service initialized, starting event loop...");

            // Spawn MQTT service in background
            tokio::spawn(async move {
                if let Err(e) = mqtt_service_for_task.start(rx).await {
                    error!("MQTT service error: {}", e);
                }
            });

            info!("MQTT service started");
            Some(mqtt_service_arc)
        } else {
            warn!("edge apparatuss enabled but no MQTT configuration provided");
            None
        }
    } else {
        info!("edge apparatuss disabled, MQTT service not started");
        None
    };

    // Initialize webhook dispatcher and wire it to audit-log creation.
    info!("Initializing webhook dispatcher...");
    let (webhook_dispatcher, webhook_tx) =
        WebhookDispatcher::start(db_manager.clone(), config_manager.clone(), shutdown.clone());
    db_manager.set_webhook_sender(webhook_tx);
    info!("Webhook dispatcher initialized");

    // Initialize MFA service (TOTP + WebAuthn).
    info!("Initializing MFA service...");
    let mfa_service = MfaService::new(app_config.auth.mfa.clone());
    info!(
        "MFA service initialized (enabled={}, webauthn_built={})",
        mfa_service.config().enabled,
        mfa_service.webauthn().is_some(),
    );

    // Outbound transport: prefers WS, falls back to MQTT.
    let device_transport = Arc::new(DeviceTransport::new(
        device_registry.clone(),
        mqtt_service_arc.clone(),
    ));

    // Initialize door access service.
    info!("Initializing door access service...");
    let door_service = Arc::new(DoorService::new(
        db_manager.clone(),
        device_transport.clone(),
        app_config.toolguard.profile_field.clone(),
        config_manager.clone(),
        card_cipher.clone(),
    ));
    // Push a fresh state snapshot to every device on startup so an edge
    // restart picks up the current allow-lists.
    if app_config.door.enabled {
        door_service.republish_all();
    }
    info!(
        "Door access service initialized (enabled={})",
        app_config.door.enabled
    );

    // Bypass detection (#84): sweep bound module liveness and record the
    // transitions. Cheap and quiet -- it writes only when a module's reported
    // state differs from what was last recorded, so a healthy space produces no
    // rows at all.
    {
        let svc =
            css_server::bypass::BypassService::new(db_manager.clone(), app_config.bypass.clone());
        let interval = app_config.bypass.liveness_sweep_secs;
        tokio::spawn(svc.run(shutdown.clone()));
        info!("Bypass liveness sweep started ({}s interval)", interval);
    }

    // Schedule ticker: re-evaluate every rule's schedule each minute and
    // republish any device whose compiled snapshot changed. Quiet during
    // steady state; fires only on window open/close.
    if app_config.door.enabled {
        let svc = door_service.clone();
        let daemon_shutdown = shutdown.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = daemon_shutdown.cancelled() => break,
                    _ = ticker.tick() => {}
                }
                svc.republish_changed();
            }
        });
        info!("Door schedule ticker started (1 minute interval)");
    }

    // cmi5 training-module service. Holds the content-store settings and a
    // database handle; the `enabled` gate is checked live by the handlers.
    let cmi5_service = Arc::new(css_server::cmi5::Cmi5Service::new(
        db_manager.clone(),
        &app_config.cmi5,
    ));
    info!(
        "cmi5 service initialized (enabled={})",
        app_config.cmi5.enabled
    );

    // Groups.io mailing-list sync. Only wired when the module is enabled: build
    // the client and service, register its sender as a second consumer of the
    // audit-event fan-out (alongside the webhook dispatcher), and spawn the
    // reconciliation ticker -- the same idiom as the door ticker above.
    let groupsio_sync = if app_config.groupsio.enabled {
        info!("Initializing Groups.io mailing-list sync...");
        let client = GroupsioClient::new(config_manager.clone());
        let (svc, groupsio_tx) = GroupsIoService::start(
            db_manager.clone(),
            config_manager.clone(),
            client,
            shutdown.clone(),
        );
        db_manager.set_groupsio_sender(groupsio_tx);

        let interval_secs = app_config.groupsio.sync_interval_secs.max(1);
        let recon = svc.clone();
        let daemon_shutdown = shutdown.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(interval_secs));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = daemon_shutdown.cancelled() => break,
                    _ = ticker.tick() => {}
                }
                let outcome = recon.reconcile_once().await;
                if !outcome.ok {
                    if let Some(err) = &outcome.error {
                        warn!("Groups.io reconciliation did not complete: {err}");
                    }
                } else if outcome.added + outcome.removed + outcome.opted_out > 0 {
                    info!(
                        "Groups.io reconciled: +{} -{} opt-out {}",
                        outcome.added, outcome.removed, outcome.opted_out
                    );
                }
            }
        });
        info!(
            "Groups.io mailing-list sync started (reconcile every {}s)",
            interval_secs
        );
        Some(svc)
    } else {
        info!("Groups.io integration disabled, mailing-list sync not started");
        None
    };

    // Membership dues-ledger service. Built when the module is enabled (Stripe is
    // an optional payment layer on top -- absent it, the ledger runs cash-only).
    // The daily renewal ticker follows the same interval idiom as the door and
    // groups.io tickers above.
    let membership = if app_config.membership.enabled {
        info!("Initializing membership billing...");
        // Which roles billing may give is a fact about the roles table, so it
        // is checked here rather than in validate_config (#301).
        // So is whether the onboarding gate (#297) has a role and a course.
        if let Some(why) = css_server::membership_plans::membership_config_error(
            &db_manager.rbac(),
            &app_config.membership,
            db_manager.space_course_has_steps()?,
        ) {
            return Err(anyhow::anyhow!(
                "[membership] {why}. Fix [membership] (member_role, lapsed_role, \
                 onboarding_role, onboarding_required), the roles, or the space's course."
            ));
        }
        let stripe = if app_config.stripe.enabled {
            Some(StripeClient::new(config_manager.clone()))
        } else {
            None
        };
        let svc = MembershipService::new(
            db_manager.clone(),
            config_manager.clone(),
            door_service.clone(),
            stripe,
            mail_service.clone(),
        );

        let interval_secs = app_config.membership.accrual_interval_secs.max(1);
        // The first tick is immediate, so a cycle runs at boot, and with it
        // the plan-role check (#271): a plan naming a role above `active` is
        // reported and that role is refused, and taken back where it was.
        let cycle = svc.clone();
        let daemon_shutdown = shutdown.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(interval_secs));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = daemon_shutdown.cancelled() => break,
                    _ = ticker.tick() => {}
                }
                let outcome = cycle.run_cycle().await;
                if !outcome.ok {
                    if let Some(err) = &outcome.error {
                        warn!("Membership renewal cycle did not complete: {err}");
                    }
                } else if outcome.dues_charged + outcome.lapsed + outcome.credited > 0 {
                    info!(
                        "Membership cycle: {} checked, {} dues, {} lapsed, {} credited",
                        outcome.users_checked,
                        outcome.dues_charged,
                        outcome.lapsed,
                        outcome.credited
                    );
                }
            }
        });
        info!(
            "Membership billing started (renewal cycle every {}s, stripe {})",
            interval_secs,
            if app_config.stripe.enabled {
                "enabled"
            } else {
                "disabled (cash-only)"
            }
        );
        Some(svc)
    } else {
        info!("Membership module disabled, billing not started");
        None
    };

    // Metered tool-billing service (Phase 2). Reuses the membership ledger; the
    // abandoned-session sweep ticker is spawned after AppState is built because
    // its re-broadcast needs the whole state.
    let tool_billing = if app_config.tool_billing.enabled {
        info!("Initializing metered tool billing...");
        Some(ToolBillingService::new(
            db_manager.clone(),
            config_manager.clone(),
        ))
    } else {
        info!("Tool billing disabled, metered tool billing not started");
        None
    };

    let toolguard_broadcast = Arc::new(css_server::api::toolguard::Broadcaster::new());
    let app_state = AppState {
        card_cipher: card_cipher.clone(),
        shutdown: shutdown.clone(),
        config_manager,
        db: db_manager,
        audit_logger,
        alert_heartbeat,
        throttle_service,
        recaptcha_service,
        mail_service,
        calendar_service,
        pages_service,
        mqtt_service: mqtt_service_arc,
        webhook_dispatcher,
        mfa_service,
        door_service,
        device_transport,
        device_registry,
        device_inbound,
        cmi5_service,
        groupsio_sync,
        membership,
        tool_billing,
        toolguard_broadcast: toolguard_broadcast.clone(),
    };

    // The allow-list fan-out (#180): one task drains the requests every
    // handler files, a bounded time after the first of a burst, and publishes
    // to the devices the batch concerns. Tracked, so a publish in flight at
    // shutdown completes and a request pending at shutdown still goes out.
    {
        let fan_out_state = app_state.clone();
        let broadcaster = toolguard_broadcast.clone();
        shutdown.spawn(async move {
            broadcaster.run(fan_out_state).await;
        });
    }
    // #225: drop OpenID Connect sign-in requests nobody finished and codes
    // long past their use, hourly, and rotate the signing key when it is due.
    // Neither matters to correctness -- an expired request or code is refused
    // on its own -- this only keeps the tables from growing.
    if app_config.oidc.enabled {
        let oidc_state = app_state.clone();
        let daemon_shutdown = shutdown.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(3600));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = daemon_shutdown.cancelled() => break,
                    _ = ticker.tick() => {}
                }
                match oidc_state.db.oauth_sweep_expired() {
                    Ok(0) => {}
                    Ok(n) => {
                        info!("OpenID Connect sweep removed {n} expired request(s) and code(s)")
                    }
                    Err(e) => warn!("OpenID Connect sweep failed: {e}"),
                }
                if let Err(e) = css_server::oidc::current_key(&oidc_state) {
                    warn!("OpenID Connect signing key check failed: {e:?}");
                }
            }
        });
    }

    // The visitor kiosk's retention sweep (#256 part 5): once a day, removing
    // what [visitors] keep_* says is kept no longer. The first tick is
    // skipped, as below, so a restart does not sweep before anything else.
    {
        let sweep = css_server::visit_sweep::VisitSweep::new(
            app_state.db.clone(),
            app_state.config_manager.clone(),
        );
        let daemon_shutdown = shutdown.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(24 * 60 * 60));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = daemon_shutdown.cancelled() => break,
                    _ = ticker.tick() => {}
                }
                match sweep.sweep_once(None) {
                    Ok(c) if c.visits + c.signatures + c.photos > 0 => info!(
                        "Visitor retention removed {} visit(s), {} signature(s), {} photo(s)",
                        c.visits, c.signatures, c.photos
                    ),
                    Ok(_) => {}
                    Err(e) => warn!("Visitor retention sweep failed: {e}"),
                }
            }
        });
    }

    // The session sweep (#173): returns a tool nobody released to `idle` once
    // its session has run past its own cap plus a grace, settling any open
    // billing session on the way (#171). Not gated on billing -- the default
    // configuration has billing off, and that is exactly where an unmetered
    // tool would otherwise stay `in_use` forever. Spawned after AppState
    // because a release can change a member's affordable set, which the
    // toolguard allow-list broadcast carries.
    {
        let sweep = css_server::session_sweep::SessionSweep::new(
            app_state.db.clone(),
            app_state.config_manager.clone(),
            app_state.tool_billing.clone(),
        );
        let sweep_state = app_state.clone();
        let daemon_shutdown = shutdown.clone();
        let interval = app_config.tools.session_sweep_secs.max(1);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(interval));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            // The first tick completes at once; skipping it keeps a restart
            // from judging every tool before anything has had a chance to
            // report in.
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = daemon_shutdown.cancelled() => break,
                    _ = ticker.tick() => {}
                }
                match sweep.sweep_once() {
                    Ok(0) => {}
                    Ok(n) => {
                        info!("Session sweep released {n} tool(s) nobody had released");
                        css_server::api::toolguard::broadcast_toolguard_state(&sweep_state).await;
                        // #190: a released room is an `in_use` that changed in the
                        // wiring snapshot, which is how the coordinator learns it.
                        css_server::api::toolguard::broadcast_module_state(&sweep_state).await;
                    }
                    Err(e) => warn!("Session sweep failed: {e}"),
                }
            }
        });
        info!("Session sweep started ({interval}s interval)");
    }

    // Serve frontend static files
    let frontend_path = args.frontend_path.clone();
    // `fallback`, not `not_found_service`. They differ in exactly one way and it
    // is the one that matters here: tower-http's `not_found_service` is
    // documented as "set the fallback service **and override the fallback's
    // status code to 404 Not Found**". So every client-side route -- /tools,
    // /profile, /door/{id}/checkin -- was served the correct index.html with a
    // 404 status.
    //
    // In a browser that is invisible: the body arrives, Vue Router takes over,
    // the page works. Everywhere else it is not. Uptime monitoring reports
    // every deep link as missing. Anything checking `res.ok` treats the page as
    // an error. Link previews and crawlers see a dead URL. And the concrete
    // one for this product: /door/{id}/checkin is a QR code on a door, opened
    // cold by a phone camera, and some in-app browsers and link scanners refuse
    // or warn on a 404 before a person ever sees the page.
    //
    // Found by the stack battery probing the fallback at three depths rather
    // than one. / was 200 because ServeDir found index.html for itself and the
    // fallback never ran.
    let serve_dir = ServeDir::new(&frontend_path)
        .fallback(ServeFile::new(format!("{}/index.html", frontend_path)));

    // #225: OpenID Connect discovery lives at the issuer's root, by spec, so
    // it is outside the /api nest.
    let general_route = Router::new().route("/status", get(root)).route(
        "/.well-known/openid-configuration",
        get(css_server::api::oidc::discovery),
    );
    // .route("/profile", get(handlers::show_profile))
    // .layer(axum::middleware::from_fn_with_state(
    //     app_state.db.clone(),
    //     web_auth_middleware
    // ));

    // CORS applies to the /api nest and nowhere else: it is the only
    // cross-origin surface a browser calls, and the SPA and /status are served
    // same-origin (/metrics now lives on its own internal listener, #139).
    // `build_layer` returns None when cors_enabled is
    // false -- the honest form of the pre-existing default, no layer and no
    // headers -- and `option_layer` makes that None a no-op. It is layered
    // inline rather than through a `let api = ...` so the nest stays literally
    // `.nest("/api", api::api_routes()...)`, which the contract-tier parity
    // check pins (main_composes_the_same_router). An invalid configuration was
    // already refused by validate_config at load; the `?` here covers the
    // reload path and keeps this total. See css_server::cors.
    let cors = css_server::cors::build_layer(
        &app_config.server,
        app_config.cmi5.content_origin.as_deref(),
    )?;

    // The SPA fallback below catches everything the router did not match --
    // including, without care, unmatched /api paths. `api::api_routes()` owns
    // its own 404 for exactly that reason; the note is there.
    // cmi5 package content is served statically, like the SPA: the files are
    // plain assets the launched content fetches for itself, and the security
    // boundary is the LRS session credential, not per-file auth. Mounted
    // unconditionally; when cmi5 is disabled the directory is absent and
    // ServeDir simply 404s.
    let cmi5_content = ServeDir::new(app_config.cmi5.content_dir.clone());

    let app = Router::new()
        .merge(general_route)
        .nest(
            "/api",
            api::api_routes()
                .layer(prom.http_layer())
                .layer(tower::util::option_layer(cors)),
        )
        .nest_service("/cmi5-content", cmi5_content)
        .fallback_service(serve_dir)
        .with_state(app_state);

    // #120 (#139): serve /metrics on a SEPARATE, internal listener, not the
    // public router. Unauthenticated on the public interface it handed the
    // request/user/tool gauges to anyone who could reach it. It now binds
    // server.metrics_bind_address (loopback by default; point it at a WireGuard
    // interface to scrape over the mesh). The prom.http_layer() instrumentation
    // on /api is unaffected. A bind failure disables /metrics with a warning
    // rather than taking down the server -- observability must not gate serving.
    let metrics_app = Router::new()
        .route("/metrics", get(metrics_handler))
        .with_state(prom.clone());
    let metrics_addr = app_config.server.metrics_bind_address.clone();
    match tokio::net::TcpListener::bind(&metrics_addr).await {
        Ok(metrics_listener) => {
            info!("Metrics listener on {} (/metrics)", metrics_addr);
            tokio::spawn(async move {
                if let Err(e) = axum::serve(metrics_listener, metrics_app)
                    .with_graceful_shutdown(shutdown_signal())
                    .await
                {
                    warn!("Metrics listener error: {}", e);
                }
            });
        }
        Err(e) => warn!(
            "Could not bind metrics listener on {}: {}; /metrics is disabled",
            metrics_addr, e
        ),
    }

    let listener = tokio::net::TcpListener::bind(&app_config.server.bind_address).await?;
    info!("Server starting on {}", app_config.server.bind_address);
    info!("Site URL: {}", app_config.site.site_url);

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    info!("Server stopped accepting connections; draining background work");
    if shutdown.finish().await {
        info!("Background work drained cleanly");
    } else {
        // Named rather than shrugged at: "we stopped cleanly" and "we gave up
        // waiting and some deliveries were lost" are different events, and a
        // log that renders them identically is a log that hides the second.
        warn!(
            "Background work did not finish within {:?}; some in-flight work was abandoned",
            css_server::shutdown::DRAIN_DEADLINE
        );
    }
    Ok(())
}

/// Resolve when the process is asked to stop.
///
/// Installing this handler is not optional decoration, and not only about
/// draining connections politely (#102). The container runs this binary
/// directly as PID 1, and **the kernel does not deliver a signal to PID 1
/// unless PID 1 has installed a handler for it**. With no handler, SIGTERM was
/// discarded outright: podman waited out its ten-second stop timeout on every
/// single stop and then SIGKILLed us. `css-update.timer` checks for a new
/// `:dev` build every fifteen minutes, so that was the normal deployment path,
/// not an occasional manual restart.
///
/// SIGINT as well, so that Ctrl-C in a terminal takes the same path as a
/// deployment rather than a different one -- a shutdown route that only
/// production exercises is a shutdown route nobody has tested.
///
/// Resolving this future is only the trigger. What happens next is
/// [`css_server::shutdown`]: background loops are cancelled between iterations,
/// and detached work that must finish is waited for, bounded by a deadline.
async fn shutdown_signal() {
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            // Failing to install the handler is worth saying out loud: it is the
            // difference between a clean stop and being killed, and it would
            // otherwise present as "deploys are slow" months later.
            Err(e) => {
                error!(
                    "Could not install SIGTERM handler, stops will be abrupt: {}",
                    e
                );
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = terminate => info!("SIGTERM received"),
        result = tokio::signal::ctrl_c() => match result {
            Ok(()) => info!("SIGINT received"),
            Err(e) => error!("Could not listen for SIGINT: {}", e),
        },
    }
}

/// Test basic database operations
async fn test_database_operations(db_manager: &DatabaseManager) -> Result<(), anyhow::Error> {
    use css_server::auth::PasswordHashUtil;
    use css_server::models::NewUser;

    // Test database health check
    db_manager.health_check()?;
    info!("Database health check passed");

    // Test user creation
    let hashed_password = PasswordHashUtil::hash("test_password")?;
    let new_user = NewUser::new(
        "test_user".to_string(),
        "test@example.com".to_string(),
        hashed_password,
        "Test User".to_string(),
    );

    // Check if user already exists and clean up if needed
    if let Ok(Some(existing_user)) = db_manager.find_user_by_username("test_user") {
        info!("Cleaning up existing test user");
        db_manager.delete_user(existing_user.id)?;
    }

    // Create test user
    let member_tier = db_manager
        .rbac()
        .lowest_tier_with("member.access")
        .ok_or_else(|| anyhow::anyhow!("no tier carries member.access"))?;
    let created_user = db_manager.create_user(&new_user, &member_tier)?;
    info!("Test user created with ID: {}", created_user.id);

    // Test user retrieval
    let found_user = db_manager.find_user_by_id(created_user.id)?;
    assert!(found_user.is_some(), "User should be found");
    info!("Test user found by ID");

    let found_user_by_username = db_manager.find_user_by_username("test_user")?;
    assert!(
        found_user_by_username.is_some(),
        "User should be found by username"
    );
    info!("Test user found by username");

    // Test user count
    let user_count = db_manager.count_users()?;
    info!("Total users in database: {}", user_count);

    let active_user_count = db_manager.count_active_users()?;
    info!("Active users in database: {}", active_user_count);

    // Clean up test user
    db_manager.delete_user(created_user.id)?;
    info!("Test user cleaned up");

    Ok(())
}
