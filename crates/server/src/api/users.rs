//! Users, invites and password reset links (#15, #72).
//!
//! Invites and reset links are a link with a secret token (256 random bits)
//! that works once. Only the token's hash is stored, so the full link is
//! shown once, when it is made. Admins act only on users below their own
//! role (`leafshutter_core::permissions`).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use leafshutter_core::accounts::{check_display_name, check_email, check_username};
use leafshutter_core::permissions::{InstanceAction, Role, may_assign, may_invite, may_manage};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::session::{hash_token, random_token};
use crate::auth::{CurrentUser, SessionUser, password};

/// How long a password reset link works.
const RESET_HOURS: i64 = 24;

fn role_of(value: &str) -> Result<Role, ApiError> {
    value
        .parse::<Role>()
        .map_err(|_| ApiError::Invalid(format!("{value} is not a role")))
}

async fn admin(user: &SessionUser) -> Result<Role, ApiError> {
    user.permit(InstanceAction::ManageUsers)?;
    Ok(user.actor()?.role)
}

// --- Users ------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct UserEntry {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub email: String,
    /// `owner`, `admin`, `editor` or `viewer`.
    pub role: String,
    pub deactivated: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_seen_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// The signed-in admin may change this user.
    pub manageable: bool,
    /// The user has an authenticator app.
    pub totp: bool,
    /// How many passkeys the user has.
    pub passkeys: i64,
    /// A second factor is required for the user's role, and missing: they
    /// add one at their next sign-in.
    pub second_factor_missing: bool,
}

/// Every user, for admins.
#[utoipa::path(
    get,
    path = "/api/v1/admin/users",
    tag = "users",
    responses((status = OK, body = Vec<UserEntry>), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn list_users(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<UserEntry>>, ApiError> {
    let actor = admin(&user).await?;
    let required = state
        .settings
        .get(&crate::settings::REQUIRE_SECOND_FACTOR)
        .await?;
    let rows = sqlx::query!(
        r#"SELECT u.id, u.username, u.display_name, u.email, u.role, u.deactivated, u.last_seen_at,
                  u.created_at,
                  EXISTS (SELECT 1 FROM user_totp t
                          WHERE t.user_id = u.id AND t.confirmed_at IS NOT NULL) AS "totp!",
                  (SELECT count(*) FROM user_passkeys p WHERE p.user_id = u.id) AS "passkeys!"
           FROM users u ORDER BY u.deactivated, lower(u.display_name), u.id"#
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| {
                let admin_role = r.role.parse::<Role>().is_ok_and(Role::is_admin);
                let manageable = r.id != user.user_id
                    && r.role
                        .parse::<Role>()
                        .is_ok_and(|role| may_manage(actor, role));
                UserEntry {
                    id: r.id,
                    username: r.username,
                    display_name: r.display_name,
                    email: r.email,
                    role: r.role,
                    deactivated: r.deactivated,
                    last_seen_at: r.last_seen_at,
                    created_at: r.created_at,
                    manageable,
                    second_factor_missing: required && admin_role && !r.totp && r.passkeys == 0,
                    totp: r.totp,
                    passkeys: r.passkeys,
                }
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UserChanges {
    /// A role below the admin's own.
    pub role: Option<String>,
    /// Deactivated users can't sign in, and their sessions end at once.
    pub deactivated: Option<bool>,
}

/// The target user, if the admin may change them.
async fn managed(state: &AppState, user: &SessionUser, id: Uuid) -> Result<(Role, Role), ApiError> {
    let actor = admin(user).await?;
    let role: String = sqlx::query_scalar!("SELECT role FROM users WHERE id = $1", id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let target = role_of(&role)?;
    if id == user.user_id || !may_manage(actor, target) {
        return Err(ApiError::Forbidden);
    }
    Ok((actor, target))
}

/// Changes a user's role or deactivates them. Admins change only users below
/// their own role, and only to roles below it.
#[utoipa::path(
    patch,
    path = "/api/v1/admin/users/{id}",
    tag = "users",
    request_body = UserChanges,
    params(("id" = Uuid, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    )
)]
pub async fn change_user(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Json(changes): Json<UserChanges>,
) -> Result<StatusCode, ApiError> {
    let (actor, _) = managed(&state, &user, id).await?;
    let mut tx = state.db.begin().await?;
    if let Some(role) = &changes.role {
        if !may_assign(actor, role_of(role)?) {
            return Err(ApiError::Forbidden);
        }
        sqlx::query!("UPDATE users SET role = $2 WHERE id = $1", id, role)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(deactivated) = changes.deactivated {
        sqlx::query!(
            "UPDATE users SET deactivated = $2 WHERE id = $1",
            id,
            deactivated
        )
        .execute(&mut *tx)
        .await?;
        if deactivated {
            // Signed out everywhere, at once.
            sqlx::query!("DELETE FROM sessions WHERE user_id = $1", id)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    tracing::info!(user = %id, by = %user.user_id, role = ?changes.role, deactivated = ?changes.deactivated, "user changed");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SecretLink {
    /// The page to open, with the token: `/invite/…` or `/reset-password/…`.
    /// Shown only now; only its hash is stored.
    pub path: String,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    /// The link was also sent by email.
    pub emailed: bool,
}

/// Makes a password reset link for a user below the admin's own role. It
/// works once, for 24 hours. Earlier links for the user stop working.
#[utoipa::path(
    post,
    path = "/api/v1/admin/users/{id}/password-reset",
    tag = "users",
    params(("id" = Uuid, Path), ("X-CSRF-Token" = String, Header)),
    responses((status = OK, body = SecretLink), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn reset_link(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<SecretLink>, ApiError> {
    managed(&state, &user, id).await?;
    let expires_at = OffsetDateTime::now_utc() + time::Duration::hours(RESET_HOURS);
    let mut tx = state.db.begin().await?;
    let token = issue_reset(&mut tx, id, Some(user.user_id), expires_at).await?;
    tx.commit().await?;
    tracing::info!(user = %id, by = %user.user_id, "password reset link made");
    Ok(Json(SecretLink {
        path: format!("/reset-password/{token}"),
        expires_at,
        emailed: false,
    }))
}

/// Makes a reset link for a user; only the newest link works. Returns the
/// token, which exists only here: the database keeps its hash.
pub(crate) async fn issue_reset(
    tx: &mut sqlx::PgConnection,
    user: Uuid,
    created_by: Option<Uuid>,
    expires_at: OffsetDateTime,
) -> sqlx::Result<String> {
    let token = random_token();
    sqlx::query!(
        "DELETE FROM password_resets WHERE user_id = $1 AND used_at IS NULL",
        user
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO password_resets (id, user_id, token_hash, created_by, expires_at) VALUES ($1, $2, $3, $4, $5)",
        crate::db::new_id(),
        user,
        hash_token(&token),
        created_by,
        expires_at,
    )
    .execute(&mut *tx)
    .await?;
    Ok(token)
}

// --- Invites ------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct InviteEntry {
    pub id: Uuid,
    pub role: String,
    /// Display name of the admin who made it.
    pub created_by: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

/// Open invites: not used, revoked or expired.
#[utoipa::path(
    get,
    path = "/api/v1/admin/invites",
    tag = "users",
    responses((status = OK, body = Vec<InviteEntry>), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn list_invites(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<InviteEntry>>, ApiError> {
    admin(&user).await?;
    let invites = sqlx::query_as!(
        InviteEntry,
        r#"SELECT i.id, i.role, u.display_name AS "created_by?", i.created_at, i.expires_at
           FROM invites i LEFT JOIN users u ON u.id = i.created_by
           WHERE i.used_at IS NULL AND i.revoked_at IS NULL AND i.expires_at > now()
           ORDER BY i.created_at DESC"#
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(invites))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewInvite {
    /// `admin`, `editor` or `viewer`; at most the admin's own role.
    pub role: String,
    /// Days the link works, 1 to 30. Default 7.
    pub expires_in_days: Option<u32>,
    /// Also send the link to this address. Needs email to be set up.
    pub email: Option<String>,
    /// `en` or `de`: the email's language. Default: the site's language.
    pub language: Option<String>,
}

/// Makes an invite link. It works once; the link is shown only in this answer.
#[utoipa::path(
    post,
    path = "/api/v1/admin/invites",
    tag = "users",
    request_body = NewInvite,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = CREATED, body = SecretLink),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "An email address was given, but email isn't set up"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    )
)]
pub async fn create_invite(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(invite): Json<NewInvite>,
) -> Result<(StatusCode, Json<SecretLink>), ApiError> {
    let actor = admin(&user).await?;
    let role = role_of(&invite.role)?;
    if !may_invite(actor, role) {
        return Err(ApiError::Forbidden);
    }
    let days = invite.expires_in_days.unwrap_or(7);
    if !(1..=30).contains(&days) {
        return Err(ApiError::Invalid("expires_in_days: use 1 to 30".into()));
    }
    let to = invite
        .email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(|e| {
            check_email(e)
                .map(|()| e.to_owned())
                .map_err(|m| ApiError::Invalid(format!("email: {m}")))
        })
        .transpose()?;
    let email_to = match to {
        Some(to) => {
            let base = crate::mail::link_base(&state.settings, state.public_url.as_deref())
                .await?
                .ok_or_else(|| {
                    ApiError::Conflict(
                        "email isn't set up: copy the link and send it yourself".into(),
                    )
                })?;
            Some((to, base.to_owned()))
        }
        None => None,
    };
    let token = random_token();
    let path = format!("/invite/{token}");
    let expires_at = OffsetDateTime::now_utc() + time::Duration::days(i64::from(days));
    let mut tx = state.db.begin().await?;
    sqlx::query!(
        "INSERT INTO invites (id, token_hash, role, created_by, expires_at) VALUES ($1, $2, $3, $4, $5)",
        crate::db::new_id(),
        hash_token(&token),
        role.as_str(),
        user.user_id,
        expires_at,
    )
    .execute(&mut *tx)
    .await?;
    if let Some((to, public_url)) = &email_to {
        let language = match invite.language {
            Some(language) => language,
            None => state.settings.get(&crate::settings::SITE_LANGUAGE).await?,
        };
        let site = state.settings.get(&crate::settings::SITE_NAME).await?;
        let email = crate::mail::templates::invite(
            &language,
            to,
            &site,
            &user.display_name,
            &format!("{public_url}{path}"),
            &crate::mail::templates::date(&language, expires_at),
        );
        crate::mail::enqueue(&mut *tx, &state.settings, &email).await?;
    }
    tx.commit().await?;
    tracing::info!(role = role.as_str(), by = %user.user_id, emailed = email_to.is_some(), "invite made");
    Ok((
        StatusCode::CREATED,
        Json(SecretLink {
            path,
            expires_at,
            emailed: email_to.is_some(),
        }),
    ))
}

/// Revokes an open invite: its link stops working.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/invites/{id}",
    tag = "users",
    params(("id" = Uuid, Path), ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn revoke_invite(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    admin(&user).await?;
    let revoked = sqlx::query!(
        "UPDATE invites SET revoked_at = now() WHERE id = $1 AND used_at IS NULL AND revoked_at IS NULL",
        id
    )
    .execute(&state.db)
    .await?
    .rows_affected();
    if revoked == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

// --- Using a link -------------------------------------------------------------------

/// What a link is good for.
#[derive(Debug, Serialize, ToSchema)]
pub struct LinkState {
    /// `open`, `used`, `revoked` or `expired`.
    pub state: String,
    /// For an invite: the role it gives.
    pub role: Option<String>,
    /// For a reset link: whose password it resets.
    pub username: Option<String>,
}

fn state_of(used: bool, revoked: bool, expires_at: OffsetDateTime) -> &'static str {
    if used {
        "used"
    } else if revoked {
        "revoked"
    } else if expires_at <= OffsetDateTime::now_utc() {
        "expired"
    } else {
        "open"
    }
}

/// What an invite link is good for. Answers 404 for unknown tokens.
#[utoipa::path(
    get,
    path = "/api/v1/invites/{token}",
    tag = "users",
    params(("token" = String, Path)),
    responses((status = OK, body = LinkState), (status = NOT_FOUND, body = ErrorBody))
)]
pub async fn invite_state(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<LinkState>, ApiError> {
    let row = sqlx::query!(
        r#"SELECT role, used_at IS NOT NULL AS "used!", revoked_at IS NOT NULL AS "revoked!", expires_at
           FROM invites WHERE token_hash = $1"#,
        hash_token(&token)
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(Json(LinkState {
        state: state_of(row.used, row.revoked, row.expires_at).into(),
        role: Some(row.role),
        username: None,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AcceptInvite {
    pub display_name: String,
    pub username: String,
    pub email: String,
    pub password: String,
}

/// Creates the account an invite was made for; the link stops working.
#[utoipa::path(
    post,
    path = "/api/v1/invites/{token}",
    tag = "users",
    request_body = AcceptInvite,
    params(("token" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = CREATED),
        (status = NOT_FOUND, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "Used, revoked, expired, or the username or email is taken"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    )
)]
pub async fn accept_invite(
    State(state): State<AppState>,
    Path(token): Path<String>,
    Json(body): Json<AcceptInvite>,
) -> Result<StatusCode, ApiError> {
    let username = body.username.trim().to_lowercase();
    let email = body.email.trim().to_owned();
    check_display_name(&body.display_name).map_err(|m| ApiError::Invalid(format!("name: {m}")))?;
    check_username(&username).map_err(|m| ApiError::Invalid(format!("username: {m}")))?;
    check_email(&email).map_err(|m| ApiError::Invalid(format!("email: {m}")))?;
    password::check_new(&body.password).map_err(|m| ApiError::Invalid(format!("password: {m}")))?;
    let hash = state.auth.passwords.hash(&body.password).await?;

    let mut tx = state.db.begin().await?;
    let invite = sqlx::query!(
        r#"SELECT id, role, used_at IS NOT NULL AS "used!", revoked_at IS NOT NULL AS "revoked!", expires_at
           FROM invites WHERE token_hash = $1 FOR UPDATE"#,
        hash_token(&token)
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    match state_of(invite.used, invite.revoked, invite.expires_at) {
        "open" => {}
        other => return Err(ApiError::Conflict(format!("this invite is {other}"))),
    }
    let id = crate::db::new_id();
    let created = sqlx::query!(
        "INSERT INTO users (id, username, display_name, email, password_hash, role) VALUES ($1, $2, $3, $4, $5, $6)",
        id,
        username,
        body.display_name.trim(),
        email,
        hash,
        invite.role,
    )
    .execute(&mut *tx)
    .await;
    if let Err(sqlx::Error::Database(error)) = &created {
        match error.constraint() {
            Some("users_username_key") => {
                return Err(ApiError::Conflict("this username is taken".into()));
            }
            Some("users_email_key") => {
                return Err(ApiError::Conflict(
                    "this email address is already used".into(),
                ));
            }
            _ => {}
        }
    }
    created?;
    sqlx::query!(
        "UPDATE invites SET used_at = now(), used_by = $2 WHERE id = $1",
        invite.id,
        id
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    tracing::info!(user = %id, role = invite.role, "invite accepted");
    Ok(StatusCode::CREATED)
}

/// What a password reset link is good for. Answers 404 for unknown tokens.
#[utoipa::path(
    get,
    path = "/api/v1/password-resets/{token}",
    tag = "users",
    params(("token" = String, Path)),
    responses((status = OK, body = LinkState), (status = NOT_FOUND, body = ErrorBody))
)]
pub async fn reset_state(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<LinkState>, ApiError> {
    let row = sqlx::query!(
        r#"SELECT u.username, r.used_at IS NOT NULL AS "used!", r.expires_at
           FROM password_resets r JOIN users u ON u.id = r.user_id WHERE r.token_hash = $1"#,
        hash_token(&token)
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(Json(LinkState {
        state: state_of(row.used, false, row.expires_at).into(),
        role: None,
        username: Some(row.username),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewPassword {
    pub password: String,
}

/// Sets a new password with a reset link. Every session of the user ends.
#[utoipa::path(
    post,
    path = "/api/v1/password-resets/{token}",
    tag = "users",
    request_body = NewPassword,
    params(("token" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = NOT_FOUND, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "Used or expired"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    )
)]
pub async fn use_reset(
    State(state): State<AppState>,
    Path(token): Path<String>,
    Json(body): Json<NewPassword>,
) -> Result<StatusCode, ApiError> {
    password::check_new(&body.password).map_err(|m| ApiError::Invalid(format!("password: {m}")))?;
    let hash = state.auth.passwords.hash(&body.password).await?;
    let mut tx = state.db.begin().await?;
    let reset = sqlx::query!(
        r#"SELECT id, user_id, used_at IS NOT NULL AS "used!", expires_at
           FROM password_resets WHERE token_hash = $1 FOR UPDATE"#,
        hash_token(&token)
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    match state_of(reset.used, false, reset.expires_at) {
        "open" => {}
        other => return Err(ApiError::Conflict(format!("this link is {other}"))),
    }
    sqlx::query!(
        "UPDATE users SET password_hash = $2 WHERE id = $1",
        reset.user_id,
        hash
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE password_resets SET used_at = now() WHERE id = $1",
        reset.id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!("DELETE FROM sessions WHERE user_id = $1", reset.user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    tracing::info!(user = %reset.user_id, "password reset");
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;
