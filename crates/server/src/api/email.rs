//! Email in the API (#104, #17): whether it is set up, the test email, and
//! "Forgot password" on the sign-in page.

use std::time::Instant;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use leafshutter_core::permissions::InstanceAction;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::session::{hash_token, random_token};
use crate::auth::{ClientIp, CurrentUser};
use crate::mail::{self, Smtp, templates};
use crate::settings::SITE_NAME;

/// How long a reset link sent by email works.
pub const EMAIL_RESET_MINUTES: i64 = 60;

/// Whether email works, for the admin area.
#[derive(Debug, Serialize, ToSchema)]
pub struct EmailStatus {
    /// A mail server and sender are set.
    pub configured: bool,
    /// `LEAFSHUTTER_PUBLIC_URL`: where links in emails lead. Email needs it.
    pub public_url: Option<String>,
    /// Both: invites and password resets can be sent by email.
    pub ready: bool,
}

/// Whether email is set up and ready.
#[utoipa::path(
    get,
    path = "/api/v1/admin/email",
    tag = "admin",
    responses((status = OK, body = EmailStatus), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn email_status(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<EmailStatus>, ApiError> {
    user.permit(InstanceAction::ManageUsers)?;
    let configured = Smtp::load(&state.settings).await?.is_some();
    let public_url = state.public_url.as_deref().map(str::to_owned);
    Ok(Json(EmailStatus {
        configured,
        ready: configured && public_url.is_some(),
        public_url,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TestEmail {
    /// `en` or `de`: the language of the email.
    pub language: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TestResult {
    pub sent: bool,
    /// The address it went to: the signed-in admin's.
    pub to: String,
    /// Why it failed, with the mail server's answer.
    pub error: Option<String>,
}

/// Sends a test email to the signed-in admin, right away, and reports the
/// mail server's answer. The only email not sent by the worker: its purpose
/// is the answer.
#[utoipa::path(
    post,
    path = "/api/v1/admin/email/test",
    tag = "admin",
    request_body = TestEmail,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = TestResult),
        (status = CONFLICT, body = ErrorBody, description = "No mail server is set up"),
        (status = FORBIDDEN, body = ErrorBody),
    )
)]
pub async fn send_test(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<TestEmail>,
) -> Result<Json<TestResult>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let smtp = Smtp::load(&state.settings)
        .await?
        .ok_or_else(|| ApiError::Conflict("enter a mail server and sender address first".into()))?;
    let to: String = sqlx::query_scalar!("SELECT email FROM users WHERE id = $1", user.user_id)
        .fetch_one(&state.db)
        .await?;
    let site = state.settings.get(&SITE_NAME).await?;
    let email = templates::test(body.language.as_deref().unwrap_or("en"), &to, &site);
    let error = smtp.send(&email).await.err().map(|e| format!("{e:#}"));
    match &error {
        None => tracing::info!(by = %user.user_id, "test email sent"),
        Some(error) => tracing::warn!(by = %user.user_id, "test email failed: {error}"),
    }
    Ok(Json(TestResult {
        sent: error.is_none(),
        to,
        error,
    }))
}

/// Whether the sign-in page offers "Forgot password".
#[derive(Debug, Serialize, ToSchema)]
pub struct ResetByEmail {
    pub available: bool,
}

/// Whether a forgotten password can be reset by email.
#[utoipa::path(
    get,
    path = "/api/v1/auth/forgot-password",
    tag = "auth",
    responses((status = OK, body = ResetByEmail))
)]
pub async fn reset_by_email(State(state): State<AppState>) -> Result<Json<ResetByEmail>, ApiError> {
    Ok(Json(ResetByEmail {
        available: mail::ready(&state.settings, state.public_url.as_deref()).await?,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ForgotPassword {
    /// The account's email address.
    pub email: String,
    /// `en` or `de`: the language of the page, and so of the email.
    pub language: Option<String>,
}

/// Sends a link to set a new password, if an active account has this
/// address. The answer is the same either way, so it reveals no accounts.
/// The link works once, for an hour.
#[utoipa::path(
    post,
    path = "/api/v1/auth/forgot-password",
    tag = "auth",
    request_body = ForgotPassword,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = ACCEPTED, description = "Sent if the address belongs to an account"),
        (status = TOO_MANY_REQUESTS, body = ErrorBody),
    )
)]
pub async fn forgot_password(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(body): Json<ForgotPassword>,
) -> Result<StatusCode, ApiError> {
    let now = Instant::now();
    let auth = &state.auth;
    let address = body.email.trim().to_lowercase();
    // Counted for every address, known or not, so limits reveal nothing.
    if let Err(retry_after) = auth.reset_ip_requests.check(&ip, now) {
        return Err(ApiError::TooManyRequests { retry_after });
    }
    auth.reset_ip_requests.record(ip, now);
    if let Err(retry_after) = auth.reset_address_requests.check(&address, now) {
        return Err(ApiError::TooManyRequests { retry_after });
    }
    auth.reset_address_requests.record(address.clone(), now);

    // The rest happens after the answer, so its timing reveals nothing
    // about which addresses have an account.
    tokio::spawn(async move {
        if let Err(error) = send_reset(&state, &address, body.language.as_deref()).await {
            tracing::error!("cannot send a password reset email: {error:#}");
        }
    });
    Ok(StatusCode::ACCEPTED)
}

/// Makes a reset link for the account with this address, if there is an
/// active one, and queues the email.
pub(crate) async fn send_reset(
    state: &AppState,
    address: &str,
    language: Option<&str>,
) -> anyhow::Result<()> {
    let Some(public_url) = state.public_url.as_deref() else {
        return Ok(());
    };
    if Smtp::load(&state.settings).await?.is_none() {
        return Ok(());
    }
    let user = sqlx::query!(
        "SELECT id, email, display_name FROM users WHERE lower(email) = $1 AND NOT deactivated",
        address
    )
    .fetch_optional(&state.db)
    .await?;
    let Some(user) = user else {
        return Ok(());
    };

    let token = random_token();
    let expires_at = OffsetDateTime::now_utc() + time::Duration::minutes(EMAIL_RESET_MINUTES);
    let site = state.settings.get(&SITE_NAME).await?;
    let email = templates::password_reset(
        language.unwrap_or("en"),
        &user.email,
        &site,
        &user.display_name,
        &format!("{public_url}/reset-password/{token}"),
    );
    let mut tx = state.db.begin().await?;
    // Only the newest link works.
    sqlx::query!(
        "DELETE FROM password_resets WHERE user_id = $1 AND used_at IS NULL",
        user.id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO password_resets (id, user_id, token_hash, created_by, expires_at) VALUES ($1, $2, $3, NULL, $4)",
        crate::db::new_id(),
        user.id,
        hash_token(&token),
        expires_at,
    )
    .execute(&mut *tx)
    .await?;
    mail::enqueue(&mut *tx, &state.settings, &email).await?;
    tx.commit().await?;
    tracing::info!(user = %user.id, "password reset link sent by email");
    Ok(())
}

#[cfg(test)]
mod tests;
