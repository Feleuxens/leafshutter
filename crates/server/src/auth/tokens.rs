//! API tokens (#20) in the database. A request carries one as
//! `Authorization: Bearer lsh_…`; the table holds only its SHA-256 hash.
//!
//! A token acts for its user with the user's current role: a deactivated
//! user's tokens stop working, and a lower role means fewer rights at once.
//! What its scopes allow is decided in `leafshutter_core::tokens`.

use leafshutter_core::tokens::{self, Scope};
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use super::session::{SessionUser, hash_token};

/// The token in an `Authorization` header, if it carries one of ours.
/// Other kinds of `Authorization` (from a proxy, say) are left alone.
pub fn from_headers(headers: &axum::http::HeaderMap) -> Option<&str> {
    let value = headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && token.starts_with(tokens::PREFIX)).then_some(token)
}

/// A new token, as handed to its user once.
pub struct NewToken {
    pub id: Uuid,
    pub token: String,
}

pub async fn create(
    db: impl PgExecutor<'_>,
    user: Uuid,
    name: &str,
    scopes: &[Scope],
    expires_at: Option<OffsetDateTime>,
) -> sqlx::Result<NewToken> {
    let token = tokens::generate(&mut rand::rng());
    let id = crate::db::new_id();
    let scopes: Vec<&str> = scopes.iter().map(|s| s.as_str()).collect();
    sqlx::query!(
        "INSERT INTO api_tokens (id, user_id, name, token_hash, hint, scopes, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        id,
        user,
        name,
        hash_token(&token),
        &token[..tokens::PREFIX.len() + 4],
        &scopes as &[&str],
        expires_at,
    )
    .execute(db)
    .await?;
    Ok(NewToken { id, token })
}

fn parse_scopes(scopes: &[String]) -> Vec<Scope> {
    scopes.iter().filter_map(|s| s.parse().ok()).collect()
}

/// The user behind a valid token: not expired, of an active user. Marks
/// the token as used, at most once a minute.
pub async fn lookup(db: &PgPool, token: &str) -> sqlx::Result<Option<SessionUser>> {
    if !tokens::looks_like_token(token) {
        return Ok(None);
    }
    let found = sqlx::query!(
        r#"SELECT t.id, t.scopes, u.id AS user_id, u.username, u.display_name, u.role,
                  u.avatar_storage_path
           FROM api_tokens t JOIN users u ON u.id = t.user_id
           WHERE t.token_hash = $1
             AND (t.expires_at IS NULL OR t.expires_at > now())
             AND NOT u.deactivated"#,
        hash_token(token),
    )
    .fetch_optional(db)
    .await?;
    let Some(found) = found else {
        return Ok(None);
    };
    sqlx::query!(
        "UPDATE api_tokens SET last_used_at = now()
         WHERE id = $1 AND (last_used_at IS NULL OR last_used_at < now() - interval '1 minute')",
        found.id,
    )
    .execute(db)
    .await?;
    Ok(Some(SessionUser {
        session_id: found.id,
        user_id: found.user_id,
        username: found.username,
        display_name: found.display_name,
        role: found.role,
        // Requests with a token need no CSRF token.
        csrf_token: String::new(),
        avatar_path: found.avatar_storage_path,
        token_scopes: Some(parse_scopes(&found.scopes)),
    }))
}

/// One of a user's tokens, without the token itself.
pub struct TokenRow {
    pub id: Uuid,
    pub name: String,
    pub hint: String,
    pub scopes: Vec<Scope>,
    pub created_at: OffsetDateTime,
    pub expires_at: Option<OffsetDateTime>,
    pub last_used_at: Option<OffsetDateTime>,
}

/// A user's tokens, newest first, expired ones included so the user sees
/// why a tool stopped working.
pub async fn list(db: impl PgExecutor<'_>, user: Uuid) -> sqlx::Result<Vec<TokenRow>> {
    let rows = sqlx::query!(
        "SELECT id, name, hint, scopes, created_at, expires_at, last_used_at
         FROM api_tokens WHERE user_id = $1 ORDER BY created_at DESC, id",
        user,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| TokenRow {
            id: r.id,
            name: r.name,
            hint: r.hint,
            scopes: parse_scopes(&r.scopes),
            created_at: r.created_at,
            expires_at: r.expires_at,
            last_used_at: r.last_used_at,
        })
        .collect())
}

/// Revokes one of a user's tokens. Returns false when they have none with
/// this ID.
pub async fn revoke(db: impl PgExecutor<'_>, user: Uuid, id: Uuid) -> sqlx::Result<bool> {
    let result = sqlx::query!(
        "DELETE FROM api_tokens WHERE id = $1 AND user_id = $2",
        id,
        user
    )
    .execute(db)
    .await?;
    Ok(result.rows_affected() == 1)
}
