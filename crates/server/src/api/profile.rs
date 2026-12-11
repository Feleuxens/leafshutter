//! The signed-in user's profile, and public profile pages (#18).
//!
//! A public profile shows the name, bio, links, avatar and public albums of
//! a user with at least one public album. The email address is never part of
//! it. Old usernames keep the profile address working.

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use leafshutter_core::accounts::{check_display_name, check_email, check_username};
use leafshutter_core::links::{mail_address, web_address};
use leafshutter_core::permissions::InstanceAction;
use serde::{Deserialize, Serialize};
use sqlx::types::Json as Jsonb;
use utoipa::ToSchema;

use super::AppState;
use super::albums::{Album, public_album_list};
use super::error::{ApiError, ErrorBody};
use crate::auth::{CurrentUser, MaybeUser};
use crate::links::ProfileLink;
use crate::{avatars, redirects};

const MAX_BIO: usize = 500;
const MAX_LINKS: usize = 10;
const MAX_LINK_URL: usize = 300;
const MAX_LINK_LABEL: usize = 60;

#[derive(Debug, Serialize, ToSchema)]
pub struct Profile {
    pub username: String,
    pub display_name: String,
    pub email: String,
    pub bio: String,
    pub links: Vec<ProfileLink>,
    /// The processed avatar, if any.
    pub avatar: Option<String>,
    /// An uploaded avatar is waiting for the worker.
    pub avatar_processing: bool,
    /// Why the last avatar upload couldn't be used.
    pub avatar_error: Option<String>,
}

async fn load(state: &AppState, user: uuid::Uuid) -> Result<Profile, ApiError> {
    let row = sqlx::query!(
        r#"SELECT username, display_name, email, bio, links AS "links: Jsonb<Vec<ProfileLink>>",
                avatar_storage_path, avatar_upload_path, avatar_error
         FROM users WHERE id = $1"#,
        user
    )
    .fetch_one(&state.db)
    .await?;
    Ok(Profile {
        username: row.username,
        display_name: row.display_name,
        email: row.email,
        bio: row.bio,
        links: row.links.0,
        avatar: row.avatar_storage_path.as_deref().map(avatars::url),
        avatar_processing: row.avatar_upload_path.is_some(),
        avatar_error: row.avatar_error,
    })
}

/// The signed-in user's own profile.
#[utoipa::path(
    get,
    path = "/api/v1/profile",
    tag = "profile",
    responses((status = OK, body = Profile), (status = UNAUTHORIZED, body = ErrorBody))
)]
pub async fn own_profile(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Profile>, ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    Ok(Json(load(&state, user.user_id).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ProfileChanges {
    pub display_name: Option<String>,
    /// The old profile address redirects to the new one.
    pub username: Option<String>,
    /// Needs `current_password`.
    pub email: Option<String>,
    pub current_password: Option<String>,
    /// Up to 500 characters.
    pub bio: Option<String>,
    /// Replaces all links, in order. Up to 10; an empty list removes them.
    pub links: Option<Vec<ProfileLink>>,
}

fn invalid(field: &str) -> impl Fn(String) -> ApiError + '_ {
    move |message| ApiError::Invalid(format!("{field}: {message}"))
}

/// Checks the links and returns them trimmed.
fn check_links(links: Vec<ProfileLink>) -> Result<Vec<ProfileLink>, ApiError> {
    if links.len() > MAX_LINKS {
        return Err(ApiError::Invalid(format!(
            "links: use at most {MAX_LINKS} links"
        )));
    }
    links
        .into_iter()
        .map(|link| {
            // Shown with rel="nofollow ugc", so a plain address is enough.
            let url = web_address(&link.url, MAX_LINK_URL)
                .or_else(|| mail_address(&link.url, MAX_LINK_URL))
                .ok_or_else(|| {
                    ApiError::Invalid(
                        "links: use a full address that starts with https://, or mailto: and an email address"
                            .into(),
                    )
                })?
                .to_owned();
            let label = link.label.trim().to_owned();
            if label.chars().count() > MAX_LINK_LABEL || label.chars().any(char::is_control) {
                return Err(ApiError::Invalid(format!(
                    "links: use labels of at most {MAX_LINK_LABEL} characters on one line"
                )));
            }
            if link.icon_only && link.icon.is_none() {
                return Err(ApiError::Invalid(
                    "links: a link that shows only its icon needs one".into(),
                ));
            }
            Ok(ProfileLink {
                url,
                label,
                icon: link.icon,
                icon_only: link.icon_only,
            })
        })
        .collect()
}

/// Changes the signed-in user's profile. Only the fields given change.
#[utoipa::path(
    patch,
    path = "/api/v1/profile",
    tag = "profile",
    request_body = ProfileChanges,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = Profile),
        (status = UNAUTHORIZED, body = ErrorBody, description = "Changing the email needs the current password"),
        (status = CONFLICT, body = ErrorBody, description = "The username or email is taken"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
        (status = TOO_MANY_REQUESTS, body = ErrorBody),
    )
)]
pub async fn change_profile(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(changes): Json<ProfileChanges>,
) -> Result<Json<Profile>, ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    let display_name = changes.display_name.as_deref().map(str::trim);
    if let Some(name) = display_name {
        check_display_name(name).map_err(invalid("name"))?;
    }
    let username = changes.username.as_deref().map(|u| u.trim().to_lowercase());
    if let Some(name) = &username {
        check_username(name).map_err(invalid("username"))?;
    }
    let email = changes.email.as_deref().map(str::trim);
    if let Some(email) = email {
        check_email(email).map_err(invalid("email"))?;
    }
    if let Some(bio) = &changes.bio
        && bio.chars().count() > MAX_BIO
    {
        return Err(ApiError::Invalid(format!(
            "bio: use at most {MAX_BIO} characters"
        )));
    }
    let links = changes.links.map(check_links).transpose()?;

    let current = sqlx::query!(
        "SELECT username, email FROM users WHERE id = $1",
        user.user_id
    )
    .fetch_one(&state.db)
    .await?;
    let email = email.filter(|e| !e.eq_ignore_ascii_case(&current.email));
    if email.is_some() {
        // The same guard as a password change: a left-open session can't
        // take over the account by changing where it signs in.
        let now = std::time::Instant::now();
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
        let given = changes.current_password.as_deref().unwrap_or_default();
        if !state.auth.passwords.verify(given, stored.as_deref()).await {
            state.auth.account_failures.record(account, now);
            return Err(ApiError::InvalidCredentials);
        }
    }
    let username = username.filter(|u| *u != current.username);

    let mut tx = state.db.begin().await?;
    let updated = sqlx::query!(
        "UPDATE users SET display_name = coalesce($2, display_name), username = coalesce($3, username),
                email = coalesce($4, email), bio = coalesce($5, bio),
                links = coalesce($6, links)
         WHERE id = $1",
        user.user_id,
        display_name,
        username,
        email,
        changes.bio.as_deref().map(str::trim),
        links.map(Jsonb) as _,
    )
    .execute(&mut *tx)
    .await;
    if let Err(sqlx::Error::Database(error)) = &updated {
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
    updated?;
    if let Some(new) = &username {
        // The new name is this user's now, even if it once redirected to
        // someone else; the old one leads here.
        redirects::remove_user_name(&mut *tx, new).await?;
        redirects::add_user(&mut tx, &current.username, user.user_id).await?;
        tracing::info!(user = %user.user_id, "username changed");
    }
    tx.commit().await?;
    Ok(Json(load(&state, user.user_id).await?))
}

/// Uploads a new avatar, up to 10 MB, as the raw request body. The worker
/// re-encodes it and removes its metadata; until then the old one stays.
#[utoipa::path(
    put,
    path = "/api/v1/profile/avatar",
    tag = "profile",
    params(("X-CSRF-Token" = String, Header)),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = ACCEPTED),
        (status = PAYLOAD_TOO_LARGE, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "Not an image"),
    )
)]
pub async fn upload_avatar(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    body: Body,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    let bytes = axum::body::to_bytes(body, avatars::MAX_UPLOAD)
        .await
        .map_err(|_| ApiError::TooLarge("the file is larger than 10 MB".into()))?;
    if let Err(message) = avatars::recognize(&bytes[..bytes.len().min(8192)]) {
        return Err(ApiError::Invalid(message.into()));
    }
    avatars::accept(&state, user.user_id, &bytes)
        .await
        .map_err(ApiError::from)?;
    Ok(StatusCode::ACCEPTED)
}

/// Removes the avatar.
#[utoipa::path(
    delete,
    path = "/api/v1/profile/avatar",
    tag = "profile",
    params(("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT))
)]
pub async fn remove_avatar(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    avatars::remove(&state, user.user_id)
        .await
        .map_err(ApiError::from)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PublicProfile {
    pub username: String,
    /// Set when the address used an old username: go to this one.
    pub redirect: bool,
    pub display_name: String,
    pub bio: String,
    pub links: Vec<ProfileLink>,
    pub avatar: Option<String>,
    /// Public albums only.
    pub albums: Vec<Album>,
}

/// A public profile: users with at least one public album. Everyone else,
/// and deactivated users, answer 404. Never includes the email address.
#[utoipa::path(
    get,
    path = "/api/v1/users/{username}",
    tag = "profile",
    params(("username" = String, Path)),
    responses((status = OK, body = PublicProfile), (status = NOT_FOUND, body = ErrorBody)),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn public_profile(
    State(state): State<AppState>,
    MaybeUser(visitor): MaybeUser,
    Path(username): Path<String>,
) -> Result<Json<PublicProfile>, ApiError> {
    let name = username.to_lowercase();
    let current: Option<uuid::Uuid> =
        sqlx::query_scalar!("SELECT id FROM users WHERE lower(username) = $1", name)
            .fetch_optional(&state.db)
            .await?;
    let (id, redirect) = match current {
        Some(id) => (id, false),
        None => {
            let id = redirects::user_for_name(&state.db, &name)
                .await?
                .ok_or(ApiError::NotFound)?;
            redirects::mark_user_name_used(&state.db, &name).await?;
            (id, true)
        }
    };
    let row = sqlx::query!(
        r#"SELECT id, username, display_name, bio, links AS "links: Jsonb<Vec<ProfileLink>>",
                avatar_storage_path
         FROM users WHERE id = $1 AND NOT deactivated"#,
        id
    )
    .fetch_optional(&state.db)
    .await?;
    let row = row.ok_or(ApiError::NotFound)?;
    let albums =
        public_album_list(&state, visitor.as_ref(), Some(row.id), None, None, None).await?;
    if albums.is_empty() {
        return Err(ApiError::NotFound);
    }
    Ok(Json(PublicProfile {
        username: row.username,
        redirect,
        display_name: row.display_name,
        bio: row.bio,
        links: row.links.0,
        avatar: row.avatar_storage_path.as_deref().map(avatars::url),
        albums,
    }))
}

#[cfg(test)]
mod tests;
