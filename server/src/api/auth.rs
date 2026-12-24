use axum::{
    extract::State,
    http::{header::SET_COOKIE, HeaderValue},
    response::{IntoResponse, Json, Response},
    routing::{get, post},
    Router,
};

use crate::{
    api::{
        errors::ApiError,
        responses::{
            ApiResponse, CurrentUserResponse, EmailVerificationRequest, LoginRequest,
            LoginResponse, PasswordResetConsumeRequest, PasswordResetRequest, RegisterRequest,
            ResendVerificationRequest, UserResponse,
        },
    },
    auth::{session_clear_cookie, session_set_cookie, AuthService, AuthUser, PasswordHashUtil},
    models::{AuditEventType, NewUser, UpdateUser},
    tokens::{generate_token, hash_token, RESET_TOKEN_TTL_MINUTES, VERIFICATION_TOKEN_TTL_HOURS},
    AppState,
};

/// Attach the session cookie (#120/#135) to a response, best-effort.
///
/// A JWT is base64url plus dots, so it is always a valid header value; the
/// `Result` is handled rather than unwrapped so a future token format that is
/// not cannot panic a login. On the (unreachable) error the response goes out
/// without the cookie, and the body still carries the token for Bearer clients.
pub(crate) fn attach_session_cookie(resp: &mut Response, cookie: String) {
    match HeaderValue::from_str(&cookie) {
        Ok(value) => {
            resp.headers_mut().insert(SET_COOKIE, value);
        }
        Err(e) => tracing::error!("session cookie was not a valid header value: {e}"),
    }
}

pub fn auth_routes() -> Router<AppState> {
    Router::new()
        .route("/register", post(register))
        .route("/login", post(login))
        .route("/me", get(me))
        .route("/logout", post(logout))
        .route("/password-reset/request", post(password_reset_request))
        .route("/password-reset/consume", post(password_reset_consume))
        .route("/email/verify", post(verify_email))
        .route("/email/resend", post(resend_verification))
        .nest("/mfa", crate::api::mfa::mfa_routes())
}

// User registration endpoint
async fn register(
    State(state): State<AppState>,
    Json(payload): Json<RegisterRequest>,
) -> Result<Json<ApiResponse<UserResponse>>, ApiError> {
    // Check if registration is allowed
    let config = state.config_manager.get_config();
    if !config.auth.allow_registration {
        return Err(ApiError::Forbidden(
            "User registration is disabled".to_string(),
        ));
    }

    // Get client identifier for throttling (using email as identifier)
    let throttle_identifier = payload.email.to_lowercase();

    // Check registration challenge if enabled
    if config.registration_challenge.enabled {
        let challenge_phrase = payload.challenge_phrase.as_deref().unwrap_or("");

        // Check throttling before processing the challenge
        if config.registration_challenge.throttle_enabled {
            if let Err(remaining_seconds) = state.throttle_service.check_attempt(
                &throttle_identifier,
                config.registration_challenge.throttle_attempts,
                config.registration_challenge.throttle_seconds,
            ) {
                return Err(ApiError::TooManyRequests(format!(
                    "Too many failed registration attempts. Try again in {} seconds",
                    remaining_seconds
                )));
            }
        }

        // Validate the challenge phrase
        if challenge_phrase != config.registration_challenge.phrase {
            // Record failed attempt if throttling is enabled
            if config.registration_challenge.throttle_enabled {
                state.throttle_service.record_failed_attempt(
                    &throttle_identifier,
                    config.registration_challenge.throttle_attempts,
                    config.registration_challenge.throttle_seconds,
                );
            }
            return Err(ApiError::BadRequest(
                "Invalid registration phrase".to_string(),
            ));
        }
    }

    // Check terms of service acceptance if required
    if config.registration_challenge.terms_of_service_checkbox {
        if !payload.terms_of_service_accepted.unwrap_or(false) {
            return Err(ApiError::BadRequest(
                "You must accept the terms of service to register".to_string(),
            ));
        }
    }

    // Check reCAPTCHA if enabled
    if config.registration_challenge.recaptcha_enabled {
        let recaptcha_token = payload.recaptcha_token.as_deref().unwrap_or("");

        if recaptcha_token.is_empty() {
            return Err(ApiError::BadRequest(
                "reCAPTCHA verification is required".to_string(),
            ));
        }

        // Verify reCAPTCHA token
        match state
            .recaptcha_service
            .verify_token(recaptcha_token, None)
            .await
        {
            Ok(true) => {
                tracing::debug!("reCAPTCHA verification successful for registration");
            }
            Ok(false) => {
                tracing::warn!("reCAPTCHA verification failed for registration");
                // Record failed attempt if throttling is enabled
                if config.registration_challenge.throttle_enabled {
                    state.throttle_service.record_failed_attempt(
                        &throttle_identifier,
                        config.registration_challenge.throttle_attempts,
                        config.registration_challenge.throttle_seconds,
                    );
                }
                return Err(ApiError::BadRequest(
                    "reCAPTCHA verification failed. Please try again.".to_string(),
                ));
            }
            Err(e) => {
                tracing::error!("reCAPTCHA verification error: {}", e);
                return Err(ApiError::InternalServerError(
                    "reCAPTCHA verification service unavailable".to_string(),
                ));
            }
        }
    }

    // Basic validation
    if payload.username.is_empty() || payload.email.is_empty() || payload.password.is_empty() {
        return Err(ApiError::BadRequest(
            "Username, email, and password are required".to_string(),
        ));
    }

    if payload.password.len() < config.auth.password_min_length {
        return Err(ApiError::BadRequest(format!(
            "Password must be at least {} characters long",
            config.auth.password_min_length
        )));
    }

    if !payload.email.contains('@') {
        return Err(ApiError::BadRequest("Invalid email format".to_string()));
    }

    // Check if username already exists
    if let Ok(Some(_)) = state.db.find_user_by_username(&payload.username) {
        return Err(ApiError::Conflict("Username already exists".to_string()));
    }

    // Check if email already exists
    if let Ok(Some(_)) = state.db.find_user_by_email(&payload.email) {
        return Err(ApiError::Conflict("Email already exists".to_string()));
    }

    // Hash password
    let password_hash = PasswordHashUtil::hash(&payload.password)
        .map_err(|_| ApiError::InternalServerError("Failed to hash password".to_string()))?;

    // Check if this should be the first admin user.
    //
    // #120/#3: the initial-setup grant is one-shot -- it may mint an admin only
    // while none exists. setup_enabled defaulted true and was never auto-
    // disabled, so whoever registered the setup address first became admin; and
    // because the grant matched case-insensitively while the address was a
    // case-sensitive unique, a second ADMIN@... could register and also be
    // granted. Gating on zero existing admins closes both -- once the first
    // admin exists the grant never fires again. Case-variant duplicate accounts
    // are separately prevented by the lower(email) uniqueness migration and the
    // now case-insensitive find_user_by_email.
    let config = state.config_manager.get_config();
    let should_be_admin = config.should_grant_admin_role(&payload.email)
        && state.db.count_active_admins().map_err(ApiError::from)? == 0;

    // New users get the lowest tier; the setup admin address gets the lowest
    // tier carrying "admin.access". Both are found in the roles table, not by
    // name (#301).
    let graph = state.db.rbac();
    let assigned_role = if should_be_admin {
        graph.lowest_tier_with("admin.access")
    } else {
        graph.lowest_tier()
    }
    .ok_or_else(|| {
        ApiError::InternalServerError(
            "no tier role is configured to give a new account".to_string(),
        )
    })?;
    let new_user = NewUser::new(
        payload.username,
        payload.email,
        password_hash,
        payload.full_name,
    );

    let created_user = state
        .db
        .create_user(&new_user, &assigned_role)
        .map_err(ApiError::from)?;

    // Clear throttle on successful registration
    if config.registration_challenge.enabled && config.registration_challenge.throttle_enabled {
        state
            .throttle_service
            .record_successful_attempt(&throttle_identifier);
    }

    // Log the registration event
    if let Err(e) = state
        .audit_logger
        .log_user_registration(
            created_user.id,
            &created_user.username,
            &created_user.email,
            &assigned_role, // role assigned to the new user
            None,           // No IP tracking for now
            None,           // No User-Agent tracking for now
        )
        .await
    {
        tracing::warn!("Failed to log user registration: {}", e);
    }

    // Always issued, whether or not require_email_verification is on. Turning
    // the flag on later then needs no second backfill, and an operator who
    // turns it on has a membership that has already had the chance to confirm.
    // A deployment with the mailer off does nothing here and does not fail the
    // registration over a message it was never going to send.
    issue_verification_mail(&state, &created_user).await;

    // #256 part 4b: signed up from the visitor kiosk's link. A claim that is
    // no good does not undo the account; the visit just stays anonymous.
    if let Some(claim) = payload.visit_claim.as_deref() {
        crate::api::visitors::claim_visit(&state, claim, created_user.id);
    }

    let message = if should_be_admin {
        "Admin user registered successfully".to_string()
    } else {
        "User registered successfully".to_string()
    };

    Ok(Json(ApiResponse::success_with_message(
        UserResponse::from_user(created_user, assigned_role.clone()),
        message,
    )))
}

// User login endpoint. Returns either a JWT directly, or — if the user has
// MFA enrolled — an MFA challenge envelope the client trades back to
// `/api/auth/mfa/verify` for a JWT.
async fn login(
    State(state): State<AppState>,
    Json(payload): Json<LoginRequest>,
) -> Result<Response, ApiError> {
    if payload.username_or_email.is_empty() || payload.password.is_empty() {
        return Err(ApiError::BadRequest(
            "Username/email and password are required".to_string(),
        ));
    }

    let config = state.config_manager.get_config();
    let auth_service = AuthService::new(&state.db, &config.auth.jwt_secret);

    // #120/#8 (H6): throttle password spraying. Keyed on the submitted identity
    // (lowercased, so case cannot dodge it); a short lockout bounds the spray
    // rate without the victim-lockout DoS a long one would enable. IP-based
    // limiting waits on trustworthy client-IP resolution (#13) -- the leftmost
    // X-Forwarded-For is spoofable. Checked before authenticate, recorded on
    // failure, cleared on success.
    let throttle_id = format!("login:{}", payload.username_or_email.trim().to_lowercase());
    if config.auth.login_throttle_enabled {
        if let Err(remaining) = state.throttle_service.check_attempt(
            &throttle_id,
            config.auth.login_throttle_attempts,
            config.auth.login_throttle_seconds,
        ) {
            return Err(ApiError::TooManyRequests(format!(
                "Too many login attempts. Try again in {remaining} seconds."
            )));
        }
    }

    let user = match auth_service.authenticate_user(&payload.username_or_email, &payload.password) {
        Ok(user) => {
            if config.auth.login_throttle_enabled {
                state
                    .throttle_service
                    .record_successful_attempt(&throttle_id);
            }
            user
        }
        Err(e) => {
            if config.auth.login_throttle_enabled {
                state.throttle_service.record_failed_attempt(
                    &throttle_id,
                    config.auth.login_throttle_attempts,
                    config.auth.login_throttle_seconds,
                );
            }
            // Recorded (#87). `failed_login_attempt` had been in the event
            // vocabulary since the first migration and nothing ever wrote it:
            // the alert feed's first Notice-level producer is the one every
            // deployment has. Never the password; the identifier is what was
            // typed, not a confirmed account, so no user_id either.
            if let Err(log_err) = state
                .audit_logger
                .log_event(
                    AuditEventType::FailedLoginAttempt,
                    None,
                    None,
                    serde_json::json!({ "username_or_email": payload.username_or_email }),
                    None,
                    None,
                )
                .await
            {
                tracing::warn!("Failed to log failed login attempt: {log_err}");
            }
            return Err(ApiError::from(e));
        }
    };

    // Confirmed address required, if the operator asked for that.
    //
    // In the handler rather than inside `authenticate_user`, deliberately.
    // `authenticate_user` takes no config, and moving a policy decision into it
    // would apply it to every caller -- including the MFA verify path, which
    // completes a login that already passed this gate.
    //
    // 403 rather than 401 for two reasons: a 401 trips the frontend's logout
    // interceptor, and a distinct status lets the login view offer "resend the
    // confirmation" instead of "wrong password". The mild disclosure -- a 403
    // proves the account exists -- is reachable only by somebody who already
    // supplied the correct password, so it tells them nothing they did not have.
    if config.auth.require_email_verification && user.email_verified_at.is_none() {
        return Err(ApiError::Forbidden(
            "Your email address has not been confirmed. Check your inbox for the \
             confirmation link, or ask for a new one."
                .to_string(),
        ));
    }

    // If the user has confirmed any MFA method, issue a challenge instead of
    // a token. They complete login via /api/auth/mfa/verify.
    if user.mfa_enrolled_at.is_some() && config.auth.mfa.enabled {
        let challenge = crate::api::mfa::build_login_challenge(&state, &user)?;
        // No token issued yet -- and so no session cookie. The cookie is set when
        // the challenge is completed at /api/auth/mfa/verify.
        return Ok(Json(ApiResponse::success_with_message(
            challenge,
            "MFA challenge required".to_string(),
        ))
        .into_response());
    }

    let token = auth_service
        .create_token(&user, config.auth.jwt_expiration_hours)
        .map_err(ApiError::from)?;

    // Flag users whose role requires enrollment under the current policy so
    // the frontend can route them to the enrollment page on first sight.
    let is_staff = state
        .db
        .user_has_permission(user.id, "staff.access")
        .map_err(ApiError::from)?;
    let must_enroll = config.auth.mfa.is_required_for(is_staff) && user.mfa_enrolled_at.is_none();

    let primary_role = state
        .db
        .user_primary_role(user.id)
        .map_err(ApiError::from)?;
    let response = LoginResponse {
        token,
        user: UserResponse::from_user(user.clone(), primary_role),
        expires_in: (config.auth.jwt_expiration_hours as i64) * 60 * 60,
        must_enroll_mfa: if must_enroll { Some(true) } else { None },
    };

    // Log the successful login
    if let Err(e) = state
        .audit_logger
        .log_event(
            crate::models::AuditEventType::UserLogin,
            Some(user.id),
            None,
            serde_json::json!({"username": user.username, "action": "User logged in successfully"}),
            None,
            None,
        )
        .await
    {
        tracing::warn!("Failed to log user login: {}", e);
    }

    let value = serde_json::to_value(&response).map_err(|e| {
        ApiError::InternalServerError(format!("Failed to serialize login response: {e}"))
    })?;
    // The token still travels in the body for Bearer clients (API, CLI, tests);
    // the SPA ignores it and rides the httpOnly cookie set here (#120/#135).
    let mut resp = Json(ApiResponse::success_with_message(
        value,
        "Login successful".to_string(),
    ))
    .into_response();
    attach_session_cookie(
        &mut resp,
        session_set_cookie(
            &response.token,
            (config.auth.jwt_expiration_hours as i64) * 60 * 60,
            config.auth.cookie_secure,
        ),
    );
    Ok(resp)
}

// Get current user info (protected endpoint)
async fn me(
    auth_user: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<CurrentUserResponse>>, ApiError> {
    // Resolve the caller's assigned roles and effective permissions through the
    // RBAC graph, from the same `user_roles` set the gates enforce on -- so what
    // `me` reports matches what the extractors allow. Both come back sorted.
    let (roles, permissions) = state
        .db
        .user_roles_and_permissions(auth_user.0.id)
        .map_err(ApiError::from)?;
    let primary_role = state
        .db
        .user_primary_role(auth_user.0.id)
        .map_err(ApiError::from)?;

    Ok(Json(ApiResponse::success(CurrentUserResponse {
        user: UserResponse::from_user(auth_user.0, primary_role),
        roles,
        permissions,
    })))
}

// Logout endpoint. The JWT is stateless, so this cannot invalidate a Bearer
// token server-side -- but the browser session lives in an httpOnly cookie the
// SPA cannot clear from JS (#120/#135), so logout MUST expire it here.
async fn logout(State(state): State<AppState>) -> Result<Response, ApiError> {
    let config = state.config_manager.get_config();
    let mut resp = Json(ApiResponse::success_with_message(
        (),
        "Logout successful.".to_string(),
    ))
    .into_response();
    attach_session_cookie(&mut resp, session_clear_cookie(config.auth.cookie_secure));
    Ok(resp)
}

// ---------------------------------------------------------------------------
// Password reset
// ---------------------------------------------------------------------------

/// Attempts allowed before a reset address is locked out, and for how long.
///
/// Constants rather than config: no operator has asked to tune them, and every
/// config field costs two tracked files, a check, and a `PublicConfig`
/// question.
const RESET_THROTTLE_ATTEMPTS: u32 = 3;
const RESET_THROTTLE_SECONDS: u32 = 900;

/// The one thing `/password-reset/request` ever says.
///
/// A single constant, referenced twice, so the two branches cannot drift into
/// saying subtly different things -- which is how an enumeration oracle gets
/// built out of a helpful error message.
const RESET_REQUESTED_MESSAGE: &str =
    "If an account exists for that address, a password reset link has been sent.";

/// The one thing `/email/resend` ever says, for the same reason.
const VERIFICATION_REQUESTED_MESSAGE: &str =
    "If that address needs confirming, a new link has been sent.";

/// Is account recovery available at all on this deployment?
///
/// Both halves matter. `password_reset_enabled` is the operator's intent;
/// `email.enabled` is whether the intent can be carried out. The flag defaults
/// to true and the mailer defaults to off, so the shipped pair is "wanted but
/// impossible" -- and offering a form that cannot work is the same broken
/// promise this whole feature exists to stop making.
fn reset_available(config: &crate::config::AppConfig) -> bool {
    config.auth.password_reset_enabled && config.email.enabled
}

/// `POST /api/auth/password-reset/request`
///
/// Answers identically whether or not the address belongs to an account. That
/// is the entire security design of this endpoint, and it constrains
/// everything else in it:
///
///   - the status, body and message are the same on both branches;
///   - a failed send does **not** become a 5xx, because a 500 that is only
///     reachable when the account exists is a perfect enumeration oracle built
///     out of good intentions. The operator learns about it from the
///     `email_send_failed` audit row instead, which is a better channel anyway;
///   - the throttle records an attempt whether or not the account was found,
///     because a 429 that only ever appears for real addresses is the same
///     oracle wearing a different hat.
///
/// What it does **not** close is timing: the found branch hashes, writes twice
/// and opens an SMTP connection. Closing that needs either a fixed-delay
/// response or a background send, and a background send would reintroduce
/// exactly the fire-and-forget pattern the mailer was written to avoid. It is
/// recorded as a known limit rather than papered over.
async fn password_reset_request(
    State(state): State<AppState>,
    Json(payload): Json<PasswordResetRequest>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    let config = state.config_manager.get_config();
    if !reset_available(&config) {
        return Err(ApiError::Forbidden(
            "Password reset is not available on this instance".to_string(),
        ));
    }

    let address = payload.email.trim().to_lowercase();
    let throttle_identifier = format!("password-reset:{address}");

    if let Err(remaining_seconds) = state.throttle_service.check_attempt(
        &throttle_identifier,
        RESET_THROTTLE_ATTEMPTS,
        RESET_THROTTLE_SECONDS,
    ) {
        return Err(ApiError::TooManyRequests(format!(
            "Too many password reset requests. Try again in {remaining_seconds} seconds"
        )));
    }
    // Unconditionally, before the lookup: see the doc comment.
    state.throttle_service.record_failed_attempt(
        &throttle_identifier,
        RESET_THROTTLE_ATTEMPTS,
        RESET_THROTTLE_SECONDS,
    );

    // #118: the lookup is the address row, not the account. A reset link goes
    // to the address that asked for it, and only if that address is the
    // primary or a CONFIRMED secondary -- an unconfirmed secondary is a claim
    // nobody has proven, and mailing a credential there would hand the
    // account to whoever typed the address in. Same uniform response either
    // way, as for an unknown address.
    let found = state
        .db
        .find_user_email(&address)
        .map_err(|e| ApiError::from_db("Failed to look up a reset address", e))?
        .filter(|row| row.is_primary || row.verified_at.is_some());

    // An address row whose account vanished between the two reads is simply
    // "not found": the uniform response must not change for it.
    let found = match found {
        Some(row) => state
            .db
            .find_user_by_id(row.user_id)
            .map_err(|e| ApiError::from_db("Failed to load the reset account", e))?
            .map(|user| (user, row)),
        None => None,
    };

    if let Some((user, row)) = found {
        let (plaintext, digest) = generate_token();
        let expires_at = chrono::Utc::now() + chrono::Duration::minutes(RESET_TOKEN_TTL_MINUTES);

        state
            .db
            .create_password_reset_token(user.id, digest, expires_at)
            .map_err(|e| ApiError::from_db("Failed to store a reset token", e))?;

        let link = format!(
            "{}/reset-password?token={}",
            config.site.site_url.trim_end_matches('/'),
            plaintext
        );
        let body = reset_email_body(&config.site.site_name, &link);

        // The send result is used, never discarded -- but it is used to inform
        // the operator, not the requester.
        match state
            .mail_service
            .send(&row.email, "Reset your password", &body)
            .await
        {
            Ok(()) => {
                let _ = state
                    .audit_logger
                    .log_event(
                        AuditEventType::PasswordResetRequested,
                        Some(user.id),
                        Some(user.id),
                        serde_json::json!({ "found": true }),
                        None,
                        None,
                    )
                    .await;
            }
            Err(e) => {
                tracing::error!("password reset mail failed: {e}");
                let _ = state
                    .audit_logger
                    .log_event(
                        AuditEventType::EmailSendFailed,
                        Some(user.id),
                        Some(user.id),
                        serde_json::json!({
                            "purpose": "password_reset",
                            // Named `detail` rather than `error`: this is an audit payload,
                            // not a response body, and an object with an `error` key reads
                            // as an error envelope to a reader and to
                            // checks/tests/one_error_envelope.rs alike. The cause belongs
                            // here -- an operator asking why a member never received their
                            // reset has nowhere else to look -- it just should not wear the
                            // envelope's clothes.
                            "detail": e.to_string(),
                        }),
                        None,
                        None,
                    )
                    .await;
            }
        }
    } else {
        // Recorded with no subject, because there is none. This row is the only
        // place the answer the requester is denied gets written down.
        let _ = state
            .audit_logger
            .log_event(
                AuditEventType::PasswordResetRequested,
                None,
                None,
                serde_json::json!({ "found": false }),
                None,
                None,
            )
            .await;
    }

    Ok(Json(ApiResponse::success_with_message(
        (),
        RESET_REQUESTED_MESSAGE.to_string(),
    )))
}

/// `POST /api/auth/password-reset/consume`
///
/// Deliberately returns **no** token. The user is sent to the login form.
///
/// That is not a usability oversight, it is what preserves MFA. If this issued
/// a session, anyone controlling a mailbox would obtain full account access
/// without ever passing a second factor -- a password reset would be a silent
/// MFA bypass. Sending the user through `POST /api/auth/login` means
/// `mfa_enrolled_at` is honored by construction rather than by somebody
/// remembering to check it here. For the same reason this must never clear
/// `mfa_enrolled_at` or delete an MFA row.
///
/// Every token failure is **400, never 401**. Two reasons, and the first is
/// concrete: `frontend/src/utils/api.ts` calls `authStore.logout()` on any 401
/// from any endpoint, so a signed-in user who pastes a stale link would be
/// signed out, and would experience it as a mysterious session expiry rather
/// than as a stale link. The second is that the token is a parameter of the
/// request, not a credential authenticating the caller.
async fn password_reset_consume(
    State(state): State<AppState>,
    Json(payload): Json<PasswordResetConsumeRequest>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    let config = state.config_manager.get_config();
    if !reset_available(&config) {
        return Err(ApiError::Forbidden(
            "Password reset is not available on this instance".to_string(),
        ));
    }

    // Validated before the lookup: it costs nothing, needs no database, and
    // putting it first is what makes it assertable in the offline contract
    // tier, where every query reaches a dead pool.
    if payload.new_password.len() < config.auth.password_min_length {
        return Err(ApiError::ValidationError(format!(
            "Password must be at least {} characters long",
            config.auth.password_min_length
        )));
    }

    let claimed = state
        .db
        .claim_password_reset_token(&hash_token(payload.token.trim()))
        .map_err(|e| ApiError::from_db("Failed to claim a reset token", e))?;

    let Some(user_id) = claimed else {
        let _ = state
            .audit_logger
            .log_event(
                AuditEventType::PasswordResetFailed,
                None,
                None,
                serde_json::json!({ "reason": "unknown, expired, or already used" }),
                None,
                None,
            )
            .await;
        // One message for all three causes. Telling the requester which of them
        // applied would say whether the token ever existed.
        return Err(ApiError::BadRequest(
            "This password reset link is invalid or has expired. Request a new one.".to_string(),
        ));
    };

    let password_hash = PasswordHashUtil::hash(&payload.new_password)
        .map_err(|_| ApiError::InternalServerError("Failed to hash password".to_string()))?;

    state
        .db
        .update_user(
            user_id,
            &UpdateUser {
                username: None,
                email: None,
                password_hash: Some(password_hash),
                full_name: None,
                is_active: None,
                profile: None,
                meta: None,
                updated_at: Some(chrono::Utc::now().naive_utc()),
            },
        )
        .map_err(|e| ApiError::from_db("Failed to set a password from a reset token", e))?;

    let _ = state
        .audit_logger
        .log_event(
            AuditEventType::PasswordResetCompleted,
            Some(user_id),
            Some(user_id),
            serde_json::json!({
                "note": "password changed without the previous one being presented",
            }),
            None,
            None,
        )
        .await;

    Ok(Json(ApiResponse::success_with_message(
        (),
        "Your password has been changed. You can now sign in with it.".to_string(),
    )))
}

// ---------------------------------------------------------------------------
// Email confirmation
// ---------------------------------------------------------------------------

/// Issue a confirmation token and mail it.
///
/// Shared by registration and by `/email/resend`, so the two cannot drift into
/// sending different links with different lifetimes.
///
/// Returns `Ok(())` when there was nothing to do -- a deployment with the
/// mailer switched off does not fail a registration over a message it was
/// never going to send. Any real failure is audited as `EmailSendFailed`, which
/// is how an operator finds out, since neither caller may vary its response.
pub(crate) async fn issue_verification_mail(state: &AppState, user: &crate::models::User) {
    issue_verification_mail_for(state, user.id, None, &user.email).await;
}

/// How long an unconfirmed address claim may stand before a competing add or
/// registration may evict it (#118). The same number as the token lifetime:
/// once the only link that could confirm the claim has expired, the claim is
/// not protecting anyone.
pub(crate) fn stale_claim_cutoff() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now() - chrono::Duration::hours(VERIFICATION_TOKEN_TTL_HOURS)
}

/// Send a confirmation link for ONE address (#118). `email_id` of `None` is
/// the primary; a secondary names its `user_emails` row so the claim confirms
/// that row and no other. The audit payload names the address either way.
pub(crate) async fn issue_verification_mail_for(
    state: &AppState,
    user_id: uuid::Uuid,
    email_id: Option<uuid::Uuid>,
    address: &str,
) {
    let config = state.config_manager.get_config();
    if !config.email.enabled {
        return;
    }

    let (plaintext, digest) = generate_token();
    let expires_at = chrono::Utc::now() + chrono::Duration::hours(VERIFICATION_TOKEN_TTL_HOURS);

    if let Err(e) = state
        .db
        .create_email_verification_token(user_id, email_id, digest, expires_at)
    {
        tracing::error!("could not store an email verification token: {e}");
        return;
    }

    let link = format!(
        "{}/verify-email?token={}",
        config.site.site_url.trim_end_matches('/'),
        plaintext
    );
    let body = verification_email_body(&config.site.site_name, &link);

    match state
        .mail_service
        .send(address, "Confirm your email address", &body)
        .await
    {
        Ok(()) => {
            let _ = state
                .audit_logger
                .log_event(
                    AuditEventType::EmailVerificationSent,
                    Some(user_id),
                    Some(user_id),
                    serde_json::json!({ "address": address }),
                    None,
                    None,
                )
                .await;
        }
        Err(e) => {
            tracing::error!("email verification mail failed: {e}");
            let _ = state
                .audit_logger
                .log_event(
                    AuditEventType::EmailSendFailed,
                    Some(user_id),
                    Some(user_id),
                    serde_json::json!({
                        "purpose": "email_verification",
                        // Named `detail` rather than `error`: this is an audit payload,
                        // not a response body, and an object with an `error` key reads
                        // as an error envelope to a reader and to
                        // checks/tests/one_error_envelope.rs alike. The cause belongs
                        // here -- an operator asking why a member never received their
                        // reset has nowhere else to look -- it just should not wear the
                        // envelope's clothes.
                        "detail": e.to_string(),
                    }),
                    None,
                    None,
                )
                .await;
        }
    }
}

/// `POST /api/auth/email/verify`
///
/// Public, because an unconfirmed user cannot log in to obtain a credential --
/// which is the whole situation this endpoint exists to resolve.
///
/// 400 for every token failure, for the reason recorded on
/// `password_reset_consume`: the frontend logs out on any 401.
async fn verify_email(
    State(state): State<AppState>,
    Json(payload): Json<EmailVerificationRequest>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    let claimed = state
        .db
        .claim_email_verification_token(&hash_token(payload.token.trim()))
        .map_err(|e| ApiError::from_db("Failed to claim a verification token", e))?;

    let Some((user_id, email_id)) = claimed else {
        return Err(ApiError::BadRequest(
            "This confirmation link is invalid or has expired. Ask for a new one.".to_string(),
        ));
    };

    state
        .db
        .mark_email_verified(user_id, email_id)
        .map_err(|e| ApiError::from_db("Failed to record a confirmed address", e))?;

    let _ = state
        .audit_logger
        .log_event(
            AuditEventType::EmailVerified,
            Some(user_id),
            Some(user_id),
            serde_json::json!({}),
            None,
            None,
        )
        .await;

    Ok(Json(ApiResponse::success_with_message(
        (),
        "Your email address is confirmed. You can now sign in.".to_string(),
    )))
}

/// `POST /api/auth/email/resend`
///
/// Required for the feature to be usable at all: without it, a confirmation
/// mail that never arrived leaves a permanently dead account with no remedy
/// short of an administrator editing the database.
///
/// Same uniform answer as the reset request, for the same reason, and the same
/// unconditional throttle so a 429 cannot become the oracle the response is not.
async fn resend_verification(
    State(state): State<AppState>,
    Json(payload): Json<ResendVerificationRequest>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    let config = state.config_manager.get_config();
    if !config.email.enabled {
        return Err(ApiError::Forbidden(
            "Email confirmation is not available on this instance".to_string(),
        ));
    }

    let address = payload.email.trim().to_lowercase();
    let throttle_identifier = format!("email-verify:{address}");

    if let Err(remaining_seconds) = state.throttle_service.check_attempt(
        &throttle_identifier,
        RESET_THROTTLE_ATTEMPTS,
        RESET_THROTTLE_SECONDS,
    ) {
        return Err(ApiError::TooManyRequests(format!(
            "Too many confirmation requests. Try again in {remaining_seconds} seconds"
        )));
    }
    state.throttle_service.record_failed_attempt(
        &throttle_identifier,
        RESET_THROTTLE_ATTEMPTS,
        RESET_THROTTLE_SECONDS,
    );

    let found = state
        .db
        .find_user_email(&address)
        .map_err(|e| ApiError::from_db("Failed to look up an address for confirmation", e))?;

    // An already-confirmed address is deliberately not told apart from an
    // unknown one, and neither is told apart from a fresh send. #118: the
    // lookup is the address row, so a resend for a secondary confirms that
    // secondary, not the account's primary.
    if let Some(row) = found {
        if row.verified_at.is_none() {
            let email_id = if row.is_primary { None } else { Some(row.id) };
            issue_verification_mail_for(&state, row.user_id, email_id, &row.email).await;
        }
    }

    Ok(Json(ApiResponse::success_with_message(
        (),
        VERIFICATION_REQUESTED_MESSAGE.to_string(),
    )))
}

/// The body of a password reset message.
///
/// Built by joining lines rather than from one multi-line string literal, and
/// that is not a style preference. The first version used `\n` escapes with
/// backslash continuations inside an indented `format!`, and the continuation
/// lines' own source indentation ended up *in the message*: members received
/// paragraphs indented thirteen spaces, mid-sentence. Nothing in the type
/// system or the formatter objects to that, and it is invisible in the source
/// unless you already know to look. Joining lines makes the leading whitespace
/// of each line something you have to write on purpose.
fn reset_email_body(site_name: &str, link: &str) -> String {
    [
        format!("Somebody asked to reset the password for your {site_name} account."),
        String::new(),
        "To choose a new one, open this link:".to_string(),
        String::new(),
        link.to_string(),
        String::new(),
        format!("The link works once and expires in {RESET_TOKEN_TTL_MINUTES} minutes."),
        "If you did not ask for this you can ignore this message; your password".to_string(),
        "has not changed.".to_string(),
    ]
    .join("\n")
}

/// The body of an address confirmation message. Same construction, same reason.
fn verification_email_body(site_name: &str, link: &str) -> String {
    [
        format!("Welcome to {site_name}."),
        String::new(),
        "Please confirm this address by opening this link:".to_string(),
        String::new(),
        link.to_string(),
        String::new(),
        format!("The link works once and expires in {VERIFICATION_TOKEN_TTL_HOURS} hours."),
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The defect this file's message builders were rewritten for.
    ///
    /// The first version of the reset body was one multi-line string literal
    /// inside an indented `format!`, and each continuation line carried its own
    /// source indentation into the message. Members received paragraphs
    /// indented thirteen spaces mid-sentence, and it was invisible until a
    /// message was read out of an SMTP sink rather than out of the source.
    #[test]
    fn no_message_line_begins_with_whitespace() {
        for (what, body) in [
            (
                "reset",
                reset_email_body("Test Space", "https://example.invalid/r?token=abc"),
            ),
            (
                "verification",
                verification_email_body("Test Space", "https://example.invalid/v?token=abc"),
            ),
        ] {
            for (n, line) in body.lines().enumerate() {
                assert!(
                    line.is_empty() || !line.starts_with(char::is_whitespace),
                    "{what} message line {} is indented, which reaches the member \
                     exactly as written: {line:?}\n\nfull body:\n{body}",
                    n + 1
                );
            }
        }
    }

    #[test]
    fn the_link_survives_intact_and_alone_on_its_line() {
        // On its own line because a mail client's autolinker stops at
        // whitespace, and a URL with anything appended to it is a link the
        // member has to repair by hand.
        let link = "https://example.invalid/reset-password?token=deadbeef";
        let body = reset_email_body("Test Space", link);

        assert!(
            body.lines().any(|l| l == link),
            "the reset link is not alone on any line:\n{body}"
        );
    }

    #[test]
    fn the_body_says_how_long_the_link_lasts() {
        // Anti-vacuity for the two tests above: both would pass over an empty
        // string, and a builder that returned one would be worse than either
        // defect they guard.
        let body = reset_email_body("Test Space", "https://example.invalid/x");
        assert!(body.contains(&RESET_TOKEN_TTL_MINUTES.to_string()));
        assert!(
            body.len() > 120,
            "the reset body is too short to be a message: {body:?}"
        );
    }
}
