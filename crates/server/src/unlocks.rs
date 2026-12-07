//! Albums a visitor unlocked with their password (#27).
//!
//! Typing an album's password right sets the cookie `__Host-ls_visit`: a
//! random token that lasts until the browser is closed. The table
//! `album_unlocks` holds its SHA-256 and the unlocked album, for at most
//! [`LIFETIME`]. The visibility rules (`leafshutter_core::visibility`) take
//! the unlocked albums as `unlocked_passwords`: an unlocked album covers its
//! child albums and their photos, unless they have a password of their own.
//! Changing or removing a password deletes its unlocks ([`end`]).

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use sqlx::PgExecutor;
use uuid::Uuid;

use crate::api::AppState;
use crate::auth::session::{hash_token, random_token};

pub const VISIT_COOKIE: &str = "__Host-ls_visit";

/// How long an unlock lasts at most, also when the browser stays open.
pub const LIFETIME_HOURS: i32 = 24;

/// The request's visit token, hashed, if it carries one.
#[derive(Debug, Clone, Default)]
pub struct Visit(pub Option<Vec<u8>>);

impl Visit {
    pub fn from_headers(headers: &axum::http::HeaderMap) -> Self {
        Self(
            CookieJar::from_headers(headers)
                .get(VISIT_COOKIE)
                .map(|c| c.value())
                .filter(|v| !v.is_empty() && v.len() <= 64)
                .map(hash_token),
        )
    }
}

impl FromRequestParts<AppState> for Visit {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &AppState) -> Result<Self, Self::Rejection> {
        Ok(Self::from_headers(&parts.headers))
    }
}

/// The cookie for a new visit token: HttpOnly, Secure, SameSite=Lax, and no
/// expiry, so it ends when the browser is closed.
pub fn cookie(token: String) -> Cookie<'static> {
    Cookie::build((VISIT_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(true)
        .same_site(SameSite::Lax)
        .build()
}

/// The request's token if it has one, or a new one to set as cookie.
pub fn token_or_new(headers: &axum::http::HeaderMap) -> (String, bool) {
    match CookieJar::from_headers(headers)
        .get(VISIT_COOKIE)
        .map(|c| c.value().to_owned())
        .filter(|v| !v.is_empty() && v.len() <= 64)
    {
        Some(token) => (token, false),
        None => (random_token(), true),
    }
}

/// Which of `albums` the visit has unlocked, while the unlock lasts.
pub async fn unlocked(
    db: impl PgExecutor<'_>,
    visit: &Visit,
    albums: &[Uuid],
) -> sqlx::Result<Vec<Uuid>> {
    let Some(hash) = &visit.0 else {
        return Ok(Vec::new());
    };
    if albums.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_scalar!(
        "SELECT album_id FROM album_unlocks
         WHERE visit_hash = $1 AND album_id = ANY($2) AND expires_at > now()",
        hash,
        albums,
    )
    .fetch_all(db)
    .await
}

/// Whether the visit has unlocked every password on the path of `album`,
/// for media files, which know only their album.
pub async fn covers(db: impl PgExecutor<'_>, visit: &Visit, album: Uuid) -> sqlx::Result<bool> {
    let Some(hash) = &visit.0 else {
        return Ok(false);
    };
    sqlx::query_scalar!(
        r#"WITH RECURSIVE up AS (
               SELECT id, parent_id, password_hash FROM albums WHERE id = $2
               UNION ALL
               SELECT p.id, p.parent_id, p.password_hash FROM albums p JOIN up ON p.id = up.parent_id
           )
           SELECT NOT EXISTS (
               SELECT 1 FROM up WHERE up.password_hash IS NOT NULL AND NOT EXISTS (
                   SELECT 1 FROM album_unlocks u
                   WHERE u.visit_hash = $1 AND u.album_id = up.id AND u.expires_at > now()
               )
           ) AS "covers!""#,
        hash,
        album,
    )
    .fetch_one(db)
    .await
}

/// Records that the visit with this token unlocked `album`.
pub async fn grant(db: impl PgExecutor<'_>, token: &str, album: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO album_unlocks (visit_hash, album_id, expires_at)
         VALUES ($1, $2, now() + make_interval(hours => $3))
         ON CONFLICT (visit_hash, album_id)
         DO UPDATE SET unlocked_at = now(), expires_at = excluded.expires_at",
        hash_token(token),
        album,
        LIFETIME_HOURS,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Ends every visitor's access to `album`, after its password changed.
pub async fn end(db: impl PgExecutor<'_>, album: Uuid) -> sqlx::Result<u64> {
    Ok(
        sqlx::query!("DELETE FROM album_unlocks WHERE album_id = $1", album)
            .execute(db)
            .await?
            .rows_affected(),
    )
}

/// Deletes unlocks that ended. Run regularly by the worker.
pub async fn remove_expired(db: impl PgExecutor<'_>) -> sqlx::Result<u64> {
    Ok(
        sqlx::query!("DELETE FROM album_unlocks WHERE expires_at <= now()")
            .execute(db)
            .await?
            .rows_affected(),
    )
}
