//! Private albums shared with users (#28), in the database. Which share
//! applies and what it allows is decided in `leafshutter_core::permissions`
//! (`effective_share`, `check_album`) and `leafshutter_core::visibility`;
//! this module loads the rows those rules need.
//!
//! Every access check reads the shares afresh, so removing one takes effect
//! with the next request, media files included.

use std::collections::HashMap;

use leafshutter_core::permissions::{ShareRole, effective_share};
use sqlx::PgExecutor;
use time::OffsetDateTime;
use uuid::Uuid;

fn parse(role: &str) -> Option<ShareRole> {
    role.parse().ok()
}

/// The user's own shares among `albums` (not those inherited from
/// ancestors): give them to `effective_share` with an album's path.
pub async fn own(
    db: impl PgExecutor<'_>,
    user: Uuid,
    albums: &[Uuid],
) -> sqlx::Result<HashMap<Uuid, ShareRole>> {
    let rows = sqlx::query!(
        "SELECT album_id, role FROM album_shares WHERE user_id = $1 AND album_id = ANY($2)",
        user,
        albums,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| Some((r.album_id, parse(&r.role)?)))
        .collect())
}

/// The share that applies to `user` in the album whose path (the album
/// first, then its ancestors) is `path`.
pub async fn on_path(
    db: impl PgExecutor<'_>,
    user: Uuid,
    path: &[Uuid],
) -> sqlx::Result<Option<ShareRole>> {
    let own = own(db, user, path).await?;
    Ok(effective_share(path.iter().copied(), |id| {
        own.get(id).copied()
    }))
}

/// The share that applies to `user` in one album, walking up its path.
pub async fn for_album(
    db: impl PgExecutor<'_>,
    user: Uuid,
    album: Uuid,
) -> sqlx::Result<Option<ShareRole>> {
    let role = sqlx::query_scalar!(
        r#"WITH RECURSIVE up AS (
               SELECT id, parent_id, 0 AS depth FROM albums WHERE id = $2
               UNION ALL
               SELECT a.id, a.parent_id, up.depth + 1 FROM albums a JOIN up ON a.id = up.parent_id
           )
           SELECT s.role FROM up JOIN album_shares s ON s.album_id = up.id AND s.user_id = $1
           ORDER BY up.depth LIMIT 1"#,
        user,
        album,
    )
    .fetch_optional(db)
    .await?;
    Ok(role.as_deref().and_then(parse))
}

/// The share that applies to `user` in every album covered by one of their
/// shares: each shared album and its descendants, down to a descendant that
/// is shared with them itself.
pub async fn all_for_user(
    db: impl PgExecutor<'_>,
    user: Uuid,
) -> sqlx::Result<HashMap<Uuid, ShareRole>> {
    let rows = sqlx::query!(
        r#"WITH RECURSIVE covered AS (
               SELECT album_id AS id, role FROM album_shares WHERE user_id = $1
               UNION ALL
               SELECT c.id, covered.role FROM albums c JOIN covered ON c.parent_id = covered.id
               WHERE NOT EXISTS (SELECT 1 FROM album_shares x
                                 WHERE x.album_id = c.id AND x.user_id = $1)
           )
           SELECT id AS "id!", role AS "role!" FROM covered"#,
        user,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| Some((r.id, parse(&r.role)?)))
        .collect())
}

/// One share of an album, for its owner.
pub struct ShareRow {
    pub username: String,
    pub display_name: String,
    pub role: ShareRole,
    pub created_at: OffsetDateTime,
}

/// The users an album itself is shared with (not those of its ancestors),
/// by name.
pub async fn list(db: impl PgExecutor<'_>, album: Uuid) -> sqlx::Result<Vec<ShareRow>> {
    let rows = sqlx::query!(
        "SELECT u.username, u.display_name, s.role, s.created_at
         FROM album_shares s JOIN users u ON u.id = s.user_id
         WHERE s.album_id = $1
         ORDER BY lower(u.display_name), u.username",
        album,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            Some(ShareRow {
                role: parse(&r.role)?,
                username: r.username,
                display_name: r.display_name,
                created_at: r.created_at,
            })
        })
        .collect())
}

/// Shares an album with a user, or changes the role of an existing share.
pub async fn set(
    db: impl PgExecutor<'_>,
    album: Uuid,
    user: Uuid,
    role: ShareRole,
    by: Uuid,
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO album_shares (album_id, user_id, role, created_by) VALUES ($1, $2, $3, $4)
         ON CONFLICT (album_id, user_id) DO UPDATE SET role = EXCLUDED.role",
        album,
        user,
        role.as_str(),
        by,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Removes a share. Returns false when there was none.
pub async fn remove(db: impl PgExecutor<'_>, album: Uuid, user: Uuid) -> sqlx::Result<bool> {
    let result = sqlx::query!(
        "DELETE FROM album_shares WHERE album_id = $1 AND user_id = $2",
        album,
        user,
    )
    .execute(db)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// The albums shared with a user directly, while their share counts:
/// effectively private, not in the trash. Albums inside them aren't listed
/// separately; they appear inside their parent.
pub async fn shared_with(db: impl PgExecutor<'_>, user: Uuid) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar!(
        r#"SELECT a.id FROM album_shares s JOIN albums a ON a.id = s.album_id
           WHERE s.user_id = $1 AND a.effective_visibility = 'private' AND NOT a.effective_trashed
             AND a.owner_id <> $1
             -- Not inside another album shared with them: that one is listed.
             AND NOT EXISTS (
                 WITH RECURSIVE up AS (
                     SELECT p.id, p.parent_id FROM albums p WHERE p.id = a.parent_id
                     UNION ALL
                     SELECT q.id, q.parent_id FROM albums q JOIN up ON q.id = up.parent_id
                 )
                 SELECT 1 FROM up JOIN album_shares o ON o.album_id = up.id AND o.user_id = $1
             )
           ORDER BY coalesce(a.event_date, a.created_at::date) DESC, a.created_at DESC, a.id"#,
        user,
    )
    .fetch_all(db)
    .await
}
