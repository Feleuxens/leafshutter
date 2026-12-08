//! Old URLs that keep working. A redirect points at an album, a user or a
//! page, not at another path, so following one never leads to a second redirect.

use sqlx::{PgConnection, PgExecutor};
use time::OffsetDateTime;
use uuid::Uuid;

pub fn album_path(slug: &str) -> String {
    format!("/a/{slug}")
}

pub fn user_path(username: &str) -> String {
    format!("/u/{}", username.to_lowercase())
}

/// Remembers that `old_username` now means `user`.
pub async fn add_user(db: &mut PgConnection, old_username: &str, user: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO redirects (id, old_path, target_kind, user_id) VALUES ($1, $2, 'user', $3)
         ON CONFLICT (old_path) DO UPDATE
         SET target_kind = 'user', user_id = excluded.user_id, album_id = NULL, page_id = NULL,
             created_at = now(), last_used_at = NULL",
        crate::db::new_id(),
        user_path(old_username),
        user,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The user an old username redirects to.
pub async fn user_for_name(db: impl PgExecutor<'_>, username: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar!(
        r#"SELECT user_id AS "user_id!" FROM redirects WHERE old_path = $1 AND target_kind = 'user'"#,
        user_path(username)
    )
    .fetch_optional(db)
    .await
}

pub async fn mark_user_name_used(db: impl PgExecutor<'_>, username: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE redirects SET last_used_at = now() WHERE old_path = $1",
        user_path(username)
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Frees an old username, when someone takes it as their own.
pub async fn remove_user_name(db: impl PgExecutor<'_>, username: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM redirects WHERE old_path = $1 AND target_kind = 'user'",
        user_path(username)
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Remembers that `old_slug` now means `album`. Replaces any earlier redirect
/// from the same path.
pub async fn add_album(db: &mut PgConnection, old_slug: &str, album: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO redirects (id, old_path, target_kind, album_id) VALUES ($1, $2, 'album', $3)
         ON CONFLICT (old_path) DO UPDATE
         SET target_kind = 'album', album_id = excluded.album_id, user_id = NULL, page_id = NULL,
             created_at = now(), last_used_at = NULL",
        crate::db::new_id(),
        album_path(old_slug),
        album,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Remembers that `old_path` (`/p/old-slug`) now means `page`.
pub async fn add_page(db: &mut PgConnection, old_path: &str, page: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO redirects (id, old_path, target_kind, page_id) VALUES ($1, $2, 'page', $3)
         ON CONFLICT (old_path) DO UPDATE
         SET target_kind = 'page', page_id = excluded.page_id, album_id = NULL, user_id = NULL,
             created_at = now(), last_used_at = NULL",
        crate::db::new_id(),
        old_path,
        page,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Frees a page address, when a page takes it as its own.
pub async fn remove_page_path(db: impl PgExecutor<'_>, path: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM redirects WHERE old_path = $1 AND target_kind = 'page'",
        path
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Paths an admin can't redirect: Leafshutter's own pages and files.
const OWN_PREFIXES: &[&str] = &[
    "/a/",
    "/u/",
    "/p/",
    "/api/",
    "/media/",
    "/settings",
    "/upload",
];

/// Checks and tidies an old link for a redirect: a path from the site's
/// root, given as a path or a full URL of the old site. `None`: not usable.
pub fn old_link_path(input: &str) -> Option<String> {
    let input = input.trim();
    let path = match input.find("://") {
        Some(scheme) => {
            let rest = &input[scheme + 3..];
            &rest[rest.find('/')?..]
        }
        None => input,
    };
    // Query and fragment don't count: the old site's own parameters.
    let path = path.split(['?', '#']).next()?.trim_end_matches('/');
    let valid = path.starts_with('/')
        && path.len() > 1
        && path.len() <= 500
        && !path.contains("//")
        && !path.split('/').any(|s| s == "." || s == "..")
        && path.chars().all(|c| c.is_ascii_graphic())
        && !OWN_PREFIXES
            .iter()
            .any(|p| path.starts_with(p) || format!("{path}/") == *p);
    valid.then(|| path.to_owned())
}

/// Adds a redirect from any old path (an old site's album link) to an album.
/// Replaces an earlier redirect from the same path.
pub async fn add_old_link(
    db: impl PgExecutor<'_>,
    old_path: &str,
    album: Uuid,
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO redirects (id, old_path, target_kind, album_id) VALUES ($1, $2, 'album', $3)
         ON CONFLICT (old_path) DO UPDATE
         SET target_kind = 'album', album_id = excluded.album_id, user_id = NULL, page_id = NULL,
             created_at = now(), last_used_at = NULL",
        crate::db::new_id(),
        old_path,
        album,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The album an old path redirects to.
pub async fn album_for_path(db: impl PgExecutor<'_>, old_path: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar!(
        r#"SELECT album_id AS "album_id!" FROM redirects WHERE old_path = $1 AND target_kind = 'album'"#,
        old_path
    )
    .fetch_optional(db)
    .await
}

pub async fn mark_path_used(db: impl PgExecutor<'_>, old_path: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE redirects SET last_used_at = now() WHERE old_path = $1",
        old_path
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
    pub username: Option<String>,
    pub page_slug: Option<String>,
    pub created_at: OffsetDateTime,
    pub last_used_at: Option<OffsetDateTime>,
}

/// Every redirect, least recently used first, so unused ones are easy to find.
pub async fn list(db: impl PgExecutor<'_>) -> sqlx::Result<Vec<RedirectRow>> {
    sqlx::query_as!(
        RedirectRow,
        r#"SELECT r.old_path, r.target_kind, a.short_id AS "album_short_id?", a.slug AS "album_slug?",
                  a.title AS "album_title?", u.username AS "username?", p.slug AS "page_slug?",
                  r.created_at, r.last_used_at
           FROM redirects r LEFT JOIN albums a ON a.id = r.album_id LEFT JOIN users u ON u.id = r.user_id
                LEFT JOIN pages p ON p.id = r.page_id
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
