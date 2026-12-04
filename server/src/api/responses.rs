use axum::{response::IntoResponse, Json};
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// Standard API response wrapper
#[derive(Serialize, Deserialize)]
pub struct ApiResponse<T> {
    pub success: bool,
    pub data: Option<T>,
    pub message: Option<String>,
    pub error: Option<String>,
}

impl<T> ApiResponse<T> {
    pub fn success(data: T) -> Self {
        Self {
            success: true,
            data: Some(data),
            message: None,
            error: None,
        }
    }

    pub fn success_with_message(data: T, message: String) -> Self {
        Self {
            success: true,
            data: Some(data),
            message: Some(message),
            error: None,
        }
    }

    pub fn error(error: String) -> ApiResponse<()> {
        ApiResponse {
            success: false,
            data: None,
            message: None,
            error: Some(error),
        }
    }
}

impl<T> IntoResponse for ApiResponse<T>
where
    T: Serialize,
{
    fn into_response(self) -> axum::response::Response {
        Json(self).into_response()
    }
}

// Login request/response models
#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username_or_email: String,
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct LoginResponse {
    pub token: String,
    pub user: UserResponse,
    pub expires_in: i64, // seconds
    /// `Some(true)` when MFA enforcement requires this user to enroll but they
    /// haven't yet. Frontend should route them to the enrollment page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub must_enroll_mfa: Option<bool>,
}

// Account recovery and email confirmation.
//
// Four request bodies for four public endpoints. None of them carries a
// credential -- the token *is* the credential, and it arrives in the body
// rather than a header precisely so it is never a session.
#[derive(Debug, Deserialize)]
pub struct PasswordResetRequest {
    pub email: String,
}

#[derive(Debug, Deserialize)]
pub struct PasswordResetConsumeRequest {
    pub token: String,
    pub new_password: String,
}

#[derive(Debug, Deserialize)]
pub struct EmailVerificationRequest {
    pub token: String,
}

#[derive(Debug, Deserialize)]
pub struct ResendVerificationRequest {
    pub email: String,
}

// Register request model
#[derive(Debug, Deserialize)]
pub struct RegisterRequest {
    pub username: String,
    pub email: String,
    pub password: String,
    pub full_name: String,
    pub challenge_phrase: Option<String>,
    pub terms_of_service_accepted: Option<bool>,
    pub recaptcha_token: Option<String>,
    /// The claim from the visitor kiosk's sign-up link (#256 part 4b): the
    /// visit it was shown after becomes the new account's.
    #[serde(default)]
    pub visit_claim: Option<String>,
}

// User response model (public user data - no password hash)
#[derive(Debug, Serialize)]
pub struct UserResponse {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub full_name: String,
    pub is_active: bool,
    /// The user's primary (display) role name -- their highest-level assignment,
    /// derived from `user_roles` (the `users.role` enum is retired). Callers pass
    /// it in via `from_user`, since resolving it needs a database read.
    pub role: String,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
    pub meta: serde_json::Value,
    /// Whether the address has been confirmed. Exposed so the profile page can
    /// show the state and offer a resend, rather than the frontend having to
    /// infer it from a login failure.
    pub email_verified: bool,
}

impl UserResponse {
    /// Build from a user plus their resolved primary role (see
    /// `DatabaseManager::user_primary_role`).
    pub fn from_user(user: crate::models::User, primary_role: String) -> Self {
        Self {
            id: user.id,
            username: user.username,
            email: user.email,
            full_name: user.full_name,
            is_active: user.is_active,
            email_verified: user.email_verified_at.is_some(),
            role: primary_role,
            created_at: user.created_at,
            updated_at: user.updated_at,
            meta: user.meta,
        }
    }
}

/// The `/auth/me` payload: the user plus their RBAC roles and *effective*
/// permissions (resolved through role inheritance). The frontend gates on
/// `permissions` rather than on a hardcoded role hierarchy. `UserResponse` is
/// flattened in, so existing consumers that read `role`/`id`/etc. off the top
/// level keep working. `roles` is the user's role names -- currently the single
/// primary role, and the multi-role set once assignment lands.
#[derive(Debug, Serialize)]
pub struct CurrentUserResponse {
    #[serde(flatten)]
    pub user: UserResponse,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
}

// Update user request model
#[derive(Debug, Deserialize)]
pub struct UpdateUserRequest {
    pub username: Option<String>,
    pub email: Option<String>,
    pub full_name: Option<String>,
    pub password: Option<String>,
    /// The caller's current password. Required only when a user changes their
    /// OWN password or email through this endpoint (#120/#2), so a stolen token
    /// cannot silently re-key the account. A manager resetting someone else's
    /// account is the admin-reset path and supplies none.
    pub current_password: Option<String>,
    pub is_active: Option<bool>,
    /// A tier role name (guest/historical/active/staff/admin) to set as the
    /// user's primary role; validated by the handler.
    pub role: Option<String>,
}

// Pagination parameters
#[derive(Debug, Deserialize)]
pub struct PaginationParams {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

impl Default for PaginationParams {
    fn default() -> Self {
        Self {
            page: Some(1),
            per_page: Some(20),
        }
    }
}

// Paginated response
#[derive(Debug, Serialize)]
pub struct PaginatedResponse<T> {
    pub items: Vec<T>,
    pub page: u32,
    pub per_page: u32,
    pub total: u32,
    pub total_pages: u32,
}

impl<T> PaginatedResponse<T> {
    pub fn new(items: Vec<T>, page: u32, per_page: u32, total: u32) -> Self {
        let total_pages = (total + per_page - 1) / per_page; // Ceiling division
        Self {
            items,
            page,
            per_page,
            total,
            total_pages,
        }
    }
}
