//! Old URLs that keep working. A redirect points at an album, not at another
//! path, so following one never leads to a second redirect.

use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

pub fn album_path(slug: &str) -> String {
    format!("/a/{slug}")
}

/// Remembers that `old_slug` now means `album`. Replaces any earlier redirect
/// from the same path.
pub async fn add_album(db: &mut PgConnection, old_slug: &str, album: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO redirects (id, old_path, target_kind, album_id) VALUES ($1, $2, 'album', $3)
         ON CONFLICT (old_path) DO UPDATE
         SET target_kind = 'album', album_id = excluded.album_id, created_at = now(), last_used_at = NULL",
        crate::db::new_id(),
        album_path(old_slug),
        album,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The album an old slug redirects to.
pub async fn album_for_slug(db: impl PgExecutor<'_>, slug: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar!(
        r#"SELECT album_id AS "album_id!" FROM redirects WHERE old_path = $1 AND target_kind = 'album'"#,
        album_path(slug)
    )
    .fetch_optional(db)
    .await
}

pub async fn mark_used(db: impl PgExecutor<'_>, slug: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE redirects SET last_used_at = now() WHERE old_path = $1",
        album_path(slug)
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Removes a redirect from `slug`. Returns the album it pointed to.
pub async fn remove_album_slug(db: impl PgExecutor<'_>, slug: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar!(
        r#"DELETE FROM redirects WHERE old_path = $1 RETURNING album_id AS "album_id!""#,
        album_path(slug)
    )
    .fetch_optional(db)
    .await
}

pub struct RedirectRow {
    pub old_path: String,
    pub target_kind: String,
    pub album_short_id: Option<String>,
    pub album_slug: Option<String>,
    pub album_title: Option<String>,
    pub created_at: OffsetDateTime,
    pub last_used_at: Option<OffsetDateTime>,
}

/// Every redirect, least recently used first, so unused ones are easy to find.
pub async fn list(db: impl PgExecutor<'_>) -> sqlx::Result<Vec<RedirectRow>> {
    sqlx::query_as!(
        RedirectRow,
        r#"SELECT r.old_path, r.target_kind, a.short_id AS "album_short_id?", a.slug AS "album_slug?",
                  a.title AS "album_title?", r.created_at, r.last_used_at
           FROM redirects r LEFT JOIN albums a ON a.id = r.album_id
           ORDER BY r.last_used_at ASC NULLS FIRST, r.created_at, r.old_path"#
    )
    .fetch_all(db)
    .await
}

pub async fn delete(db: impl PgExecutor<'_>, old_path: &str) -> sqlx::Result<bool> {
    let result = sqlx::query!("DELETE FROM redirects WHERE old_path = $1", old_path)
        .execute(db)
        .await?;
    Ok(result.rows_affected() == 1)
}
