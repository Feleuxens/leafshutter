//! Sign-in, sign-out, the current session and the list of sessions.

use std::time::Instant;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum_extra::extract::CookieJar;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use leafshutter_core::permissions::InstanceAction;

use crate::auth::{self, ClientIp, CurrentUser, MaybeUser, SessionUser, password, session};
use crate::settings::{SESSION_IDLE_MINUTES, SESSION_LIFETIME_DAYS};

/// The signed-in user.
#[derive(Debug, Serialize, ToSchema)]
pub struct UserInfo {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    /// `owner`, `admin`, `editor` or `viewer`.
    pub role: String,
    /// URL of the user's profile picture, if they set one.
    pub avatar: Option<String>,
    /// The user handles removal requests: admins, and album owners while the
    /// site lets them handle requests for their own albums.
    pub handles_removals: bool,
}

impl From<&SessionUser> for UserInfo {
    fn from(s: &SessionUser) -> Self {
        Self {
            id: s.user_id,
            username: s.username.clone(),
            display_name: s.display_name.clone(),
            role: s.role.clone(),
            avatar: s.avatar_path.as_deref().map(crate::avatars::url),
            handles_removals: false,
        }
    }
}

/// Who is signed in, and the token to send in `X-CSRF-Token`.
#[derive(Debug, Serialize, ToSchema)]
pub struct SessionInfo {
    pub user: Option<UserInfo>,
    pub csrf_token: String,
    /// No owner account exists yet: the site shows how to create one.
    pub setup_required: bool,
    /// The language for visitors whose browser prefers none the site has.
    pub site_language: String,
}

/// The current session. Visitors who aren't signed in get a CSRF token for
/// signing in.
#[utoipa::path(
    get,
    path = "/api/v1/auth/session",
    tag = "auth",
    responses((status = OK, body = SessionInfo))
)]
pub async fn current_session(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    jar: CookieJar,
) -> Result<(CookieJar, Json<SessionInfo>), ApiError> {
    let setup_required = state.setup_required().await?;
    let site_language = state.settings.get(&crate::settings::SITE_LANGUAGE).await?;
    Ok(match user {
        Some(user) => (
            jar,
            Json(SessionInfo {
                user: Some(UserInfo {
                    handles_removals: crate::removals::handles(&state, &user).await?,
                    ..UserInfo::from(&user)
                }),
                csrf_token: user.csrf_token,
                setup_required,
                site_language,
            }),
        ),
        None => {
            let token = jar
                .get(auth::CSRF_COOKIE)
                .map(|c| c.value().to_owned())
                .filter(|t| t.len() == 43)
                .unwrap_or_else(session::random_token);
            let jar = jar.add(auth::csrf_cookie(token.clone()));
            (
                jar,
                Json(SessionInfo {
                    user: None,
                    csrf_token: token,
                    setup_required,
                    site_language,
                }),
            )
        }
    })
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SignIn {
    /// Username or email address.
    pub login: String,
    pub password: String,
}

/// The next step of a sign-in, when the password alone doesn't make a
/// session (#19). The browser holds the cookie `__Host-ls_pending` for it.
#[derive(Debug, Serialize, ToSchema)]
pub struct SignInStep {
    /// `second_factor`: send a code (`POST /api/v1/auth/sign-in/second-factor`)
    /// or use a passkey (`/api/v1/auth/sign-in/passkey`). `add_second_factor`:
    /// the account must add one first (`/api/v1/auth/totp`,
    /// `/api/v1/auth/passkeys`); adding it signs in.
    pub step: String,
    /// What the account can use: `totp`, `passkey`, `recovery_code`.
    pub methods: Vec<String>,
    /// Passkeys work on this site (it knows its public address).
    pub passkeys_available: bool,
}

/// Signs in with username or email and password. Accounts with a second
/// factor, and admin accounts that must add one, answer `202` with the
/// next step instead of a session.
#[utoipa::path(
    post,
    path = "/api/v1/auth/sign-in",
    tag = "auth",
    request_body = SignIn,
    params(("X-CSRF-Token" = String, Header, description = "Token from GET /api/v1/auth/session")),
    responses(
        (status = OK, body = SessionInfo, description = "Signed in; the session cookie is set"),
        (status = ACCEPTED, body = SignInStep, description = "The password is right; a second factor comes next"),
        (status = UNAUTHORIZED, body = ErrorBody, description = "Unknown user or wrong password"),
        (status = TOO_MANY_REQUESTS, body = ErrorBody),
    )
)]
pub async fn sign_in(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<SignIn>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let now = Instant::now();
    let auth = &state.auth;
    let account = body.login.trim().to_lowercase();

    state
        .limits
        .hit(&state, crate::limits::Bucket::SignIn, ip)
        .await?;
    // Counted per typed account name, known or not, so the limit doesn't
    // reveal which accounts exist.
    if let Err(retry_after) = auth.account_failures.check(&account, now) {
        tracing::warn!(%ip, "sign-in limit per account reached");
        return Err(ApiError::TooManyRequests { retry_after });
    }

    let user = sqlx::query!(
        "SELECT id, password_hash, deactivated, role FROM users
         WHERE lower(username) = $1 OR lower(email) = $1",
        account
    )
    .fetch_optional(&state.db)
    .await?;

    let stored_hash = user
        .as_ref()
        .filter(|u| !u.deactivated)
        .and_then(|u| u.password_hash.as_deref());
    // Runs the full hash even without a user, so timing reveals nothing.
    let valid = auth.passwords.verify(&body.password, stored_hash).await;
    let Some(user) = user.filter(|_| valid) else {
        auth.account_failures.record(account, now);
        return Err(ApiError::InvalidCredentials);
    };
    auth.account_failures.clear(&account);

    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok());
    let factors = crate::second_factor::factors(&state.db, user.id).await?;
    let step = if factors.any() {
        Some("second_factor")
    } else if crate::second_factor::required(&state.settings, &user.role).await? {
        Some("add_second_factor")
    } else {
        None
    };
    if let Some(step) = step {
        let purpose = if step == "second_factor" {
            "verify"
        } else {
            "enroll"
        };
        let token =
            crate::second_factor::start_pending(&state.db, user.id, purpose, user_agent).await?;
        let mut methods = Vec::new();
        if factors.totp {
            methods.push("totp".to_owned());
        }
        if factors.passkeys > 0 {
            methods.push("passkey".to_owned());
        }
        if factors.recovery_codes > 0 {
            methods.push("recovery_code".to_owned());
        }
        tracing::info!(user = %user.id, step, "password right, second factor next");
        let jar = jar.add(crate::second_factor::pending_cookie(token));
        return Ok((
            StatusCode::ACCEPTED,
            jar,
            Json(SignInStep {
                step: step.to_owned(),
                methods,
                passkeys_available: state.public_url.is_some(),
            }),
        )
            .into_response());
    }
    let (jar, info) = start_session(&state, jar, user.id, user_agent).await?;
    Ok((jar, Json(info)).into_response())
}

/// Starts a session for a user who signed in, sets its cookie and returns
/// what the web app needs to know.
pub(super) async fn start_session(
    state: &AppState,
    jar: CookieJar,
    user_id: Uuid,
    user_agent: Option<&str>,
) -> Result<(CookieJar, SessionInfo), ApiError> {
    let idle = state.settings.get(&SESSION_IDLE_MINUTES).await?;
    let lifetime = state.settings.get(&SESSION_LIFETIME_DAYS).await?;
    session::delete_expired(&state.db, user_id, idle).await?;
    let new = session::create(&state.db, user_id, user_agent, lifetime).await?;
    sqlx::query!(
        "UPDATE users SET last_seen_at = now() WHERE id = $1",
        user_id
    )
    .execute(&state.db)
    .await?;
    tracing::info!(user = %user_id, "signed in");

    let session = session::lookup(&state.db, &new.token, idle)
        .await?
        .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("new session not found")))?;
    let jar = jar
        .add(auth::session_cookie(new.token, lifetime))
        .remove(auth::CSRF_COOKIE)
        .add(crate::second_factor::pending_removal_cookie());
    Ok((
        jar,
        SessionInfo {
            user: Some(UserInfo {
                handles_removals: crate::removals::handles(state, &session).await?,
                ..UserInfo::from(&session)
            }),
            csrf_token: new.csrf_token,
            setup_required: false,
            site_language: state.settings.get(&crate::settings::SITE_LANGUAGE).await?,
        },
    ))
}

/// Ends the current session.
#[utoipa::path(
    post,
    path = "/api/v1/auth/sign-out",
    tag = "auth",
    params(("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = UNAUTHORIZED, body = ErrorBody))
)]
pub async fn sign_out(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    jar: CookieJar,
) -> Result<(CookieJar, StatusCode), ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    session::end(&state.db, user.user_id, user.session_id).await?;
    Ok((jar.add(auth::removal_cookie()), StatusCode::NO_CONTENT))
}

/// One of the user's active sessions.
#[derive(Debug, Serialize, ToSchema)]
pub struct SessionEntry {
    pub id: Uuid,
    /// Browser and system in English, such as "Safari on iPhone".
    pub device: String,
    /// The browser, such as "Safari", when recognised.
    pub browser: Option<&'static str>,
    /// The system, such as "iPhone", when recognised.
    pub system: Option<&'static str>,
    #[serde(with = "time::serde::rfc3339")]
    pub signed_in_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub last_used_at: OffsetDateTime,
    /// This is the session making the request.
    pub current: bool,
}

/// The signed-in user's active sessions.
#[utoipa::path(
    get,
    path = "/api/v1/auth/sessions",
    tag = "auth",
    responses((status = OK, body = Vec<SessionEntry>), (status = UNAUTHORIZED, body = ErrorBody))
)]
pub async fn list_sessions(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<SessionEntry>>, ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    let idle = state.settings.get(&SESSION_IDLE_MINUTES).await?;
    let rows = session::list(&state.db, user.user_id, idle).await?;
    Ok(Json(
        rows.into_iter()
            .map(|row| {
                let device = session::Device::from_user_agent(row.user_agent.as_deref());
                SessionEntry {
                    id: row.id,
                    device: device.describe(),
                    browser: device.browser,
                    system: device.system,
                    signed_in_at: row.created_at,
                    last_used_at: row.last_used_at,
                    current: row.id == user.session_id,
                }
            })
            .collect(),
    ))
}

/// Ends one of the signed-in user's sessions.
#[utoipa::path(
    delete,
    path = "/api/v1/auth/sessions/{id}",
    tag = "auth",
    params(("id" = Uuid, Path), ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody))
)]
pub async fn end_session(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    jar: CookieJar,
) -> Result<(CookieJar, StatusCode), ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    if !session::end(&state.db, user.user_id, id).await? {
        return Err(ApiError::NotFound);
    }
    let jar = if id == user.session_id {
        jar.add(auth::removal_cookie())
    } else {
        jar
    };
    Ok((jar, StatusCode::NO_CONTENT))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct EndedSessions {
    pub ended: u64,
}

/// Ends every session of the signed-in user except the current one.
#[utoipa::path(
    post,
    path = "/api/v1/auth/sessions/end-others",
    tag = "auth",
    params(("X-CSRF-Token" = String, Header)),
    responses((status = OK, body = EndedSessions))
)]
pub async fn end_other_sessions(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<EndedSessions>, ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    let ended = session::end_others(&state.db, user.user_id, user.session_id).await?;
    Ok(Json(EndedSessions { ended }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ChangePassword {
    pub current_password: String,
    pub new_password: String,
}

/// Changes the signed-in user's password and ends all their other sessions.
#[utoipa::path(
    put,
    path = "/api/v1/auth/password",
    tag = "auth",
    request_body = ChangePassword,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = UNAUTHORIZED, body = ErrorBody, description = "The current password is wrong"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "The new password isn't allowed"),
        (status = TOO_MANY_REQUESTS, body = ErrorBody),
    )
)]
pub async fn change_password(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<ChangePassword>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    let now = Instant::now();
    let account = user.username.to_lowercase();
    if let Err(retry_after) = state.auth.account_failures.check(&account, now) {
        return Err(ApiError::TooManyRequests { retry_after });
    }
    let stored = sqlx::query_scalar!(
        "SELECT password_hash FROM users WHERE id = $1",
        user.user_id
    )
    .fetch_one(&state.db)
    .await?;
    if !state
        .auth
        .passwords
        .verify(&body.current_password, stored.as_deref())
        .await
    {
        state.auth.account_failures.record(account, now);
        return Err(ApiError::InvalidCredentials);
    }
    password::check_new(&body.new_password)
        .map_err(|message| ApiError::Invalid(format!("new password: {message}")))?;

    let hash = state.auth.passwords.hash(&body.new_password).await?;
    let mut tx = state.db.begin().await?;
    sqlx::query!(
        "UPDATE users SET password_hash = $2 WHERE id = $1",
        user.user_id,
        hash
    )
    .execute(&mut *tx)
    .await?;
    session::end_others(&mut *tx, user.user_id, user.session_id).await?;
    tx.commit().await?;
    tracing::info!(user = %user.user_id, "password changed; other sessions ended");
    Ok(StatusCode::NO_CONTENT)
}
