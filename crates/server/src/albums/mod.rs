//! Albums in the database. Which album a visitor may see is decided by the
//! rules in `leafshutter_core::visibility`; this module loads what they need.

use std::collections::HashMap;

use leafshutter_core::ids::{Secret, ShortId};
use leafshutter_core::metadata::{MetadataPolicy, nearest_policy};
use leafshutter_core::slug::Slug;
use leafshutter_core::visibility::{AlbumNode, Effective, Visibility, effective_visibility};
use sqlx::types::Json;
use sqlx::{PgExecutor, PgPool};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

pub mod order;

pub fn parse_visibility(value: &str) -> Visibility {
    match value {
        "public" => Visibility::Public,
        "unlisted" => Visibility::Unlisted,
        // Anything unexpected is treated as the strictest level.
        _ => Visibility::Private,
    }
}

pub fn visibility_name(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Public => "public",
        Visibility::Unlisted => "unlisted",
        Visibility::Private => "private",
    }
}

/// An album as stored.
#[derive(Debug, Clone)]
pub struct AlbumRow {
    pub id: Uuid,
    pub short_id: String,
    pub owner_id: Uuid,
    pub owner_username: String,
    pub owner_name: String,
    /// The owner has a public profile (the rule of `/u/{username}`: an
    /// active account with at least one public top-level album).
    pub owner_has_profile: bool,
    pub parent_id: Option<Uuid>,
    pub parent_short_id: Option<String>,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub visibility: String,
    pub secret: Option<String>,
    pub has_password: bool,
    pub time_zone: Option<String>,
    pub event_date: Option<Date>,
    /// How it sorts its photos: its own choice, else the site's default.
    pub sort_order: String,
    /// The album's own choice; `None`: the site's default.
    pub sort_order_own: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub trashed_at: Option<OffsetDateTime>,
    /// Stored by [`refresh_effective`].
    pub effective_visibility: String,
    /// Slug of the category its photos have unless set otherwise.
    pub default_category: Option<String>,
    /// The metadata the album chose to show; `None`: as its parent.
    pub metadata_shown: Option<Json<MetadataPolicy>>,
    /// Stored by [`refresh_effective`]: the nearest list set on the album
    /// or an ancestor; `None`: the site's default applies.
    pub effective_metadata_shown: Option<Json<MetadataPolicy>>,
    /// The parent's stored list, for what the album shows without its own.
    pub parent_metadata_shown: Option<Json<MetadataPolicy>>,
    /// Whether search engines may index it; `None`: the site's default.
    pub search_engines: Option<bool>,
    /// A password is set on the album or an ancestor.
    pub effective_locked: bool,
    /// What visitors may download: `off`, `web` or `full`; its own choice,
    /// else the site's default.
    pub downloads: String,
    /// The album's own choice; `None`: the site's default.
    pub downloads_own: Option<String>,
    /// The album's archive includes its videos: its own choice, else the
    /// site's default.
    pub archive_videos: bool,
    /// The album's own choice; `None`: the site's default.
    pub archive_videos_own: Option<bool>,
    /// Whether visitors see its view, download and share counts; `None`:
    /// the site's default (`counts.public_*`).
    pub show_views: Option<bool>,
    pub show_downloads: Option<bool>,
    pub show_shares: Option<bool>,
    /// The call-to-action button; empty when not set.
    pub button_label: String,
    pub button_url: String,
    /// Texts for search results and link previews; empty: title and
    /// description.
    pub seo_title: String,
    pub seo_description: String,
}

impl AlbumRow {
    /// The metadata visitors of this album see.
    pub fn metadata_policy(&self, site_default: &MetadataPolicy) -> MetadataPolicy {
        self.effective_metadata_shown
            .as_ref()
            .map_or_else(|| site_default.clone(), |Json(p)| p.clone())
    }

    /// What the album would show without a list of its own.
    pub fn inherited_metadata_policy(&self, site_default: &MetadataPolicy) -> MetadataPolicy {
        self.parent_metadata_shown
            .as_ref()
            .map_or_else(|| site_default.clone(), |Json(p)| p.clone())
    }

    /// The title for search results and link previews.
    pub fn preview_title(&self) -> &str {
        if self.seo_title.is_empty() {
            &self.title
        } else {
            &self.seo_title
        }
    }

    /// The description for search results and link previews.
    pub fn preview_description(&self) -> &str {
        if self.seo_description.is_empty() {
            &self.description
        } else {
            &self.seo_description
        }
    }
}

macro_rules! select_albums {
    ($where_and_order:literal $(, $arg:expr)* $(,)?) => {
        sqlx::query_as!(
            AlbumRow,
            r#"SELECT a.id, a.short_id, a.owner_id, u.username AS owner_username,
                      u.display_name AS owner_name,
                      (NOT u.deactivated AND EXISTS (
                          SELECT 1 FROM albums o WHERE o.owner_id = a.owner_id AND o.parent_id IS NULL
                             AND o.visibility = 'public' AND o.trashed_at IS NULL
                      )) AS "owner_has_profile!",
                      a.parent_id,
                      p.short_id AS "parent_short_id?", a.slug, a.title, a.description,
                      a.visibility, a.secret, a.password_hash IS NOT NULL AS "has_password!",
                      a.time_zone, a.event_date,
                      album_sort_order(a.sort_order) AS "sort_order!",
                      a.sort_order AS sort_order_own, a.created_at, a.updated_at,
                      a.trashed_at, a.effective_visibility, dc.slug AS "default_category?",
                      a.metadata_shown AS "metadata_shown: Json<MetadataPolicy>",
                      a.effective_metadata_shown AS "effective_metadata_shown: Json<MetadataPolicy>",
                      p.effective_metadata_shown AS "parent_metadata_shown?: Json<MetadataPolicy>",
                      a.search_engines, a.effective_locked,
                      album_downloads(a.downloads) AS "downloads!", a.downloads AS downloads_own,
                      album_archive_videos(a.archive_videos) AS "archive_videos!",
                      a.archive_videos AS archive_videos_own,
                      a.show_views, a.show_downloads, a.show_shares,
                      a.button_label, a.button_url, a.seo_title, a.seo_description
               FROM albums a JOIN users u ON u.id = a.owner_id
               LEFT JOIN albums p ON p.id = a.parent_id
               LEFT JOIN categories dc ON dc.id = a.default_category_id "# + $where_and_order,
            $($arg),*
        )
    };
}

pub async fn by_slug(db: impl PgExecutor<'_>, slug: &str) -> sqlx::Result<Option<AlbumRow>> {
    select_albums!("WHERE a.slug = $1", slug)
        .fetch_optional(db)
        .await
}

pub async fn by_id(db: impl PgExecutor<'_>, id: Uuid) -> sqlx::Result<Option<AlbumRow>> {
    select_albums!("WHERE a.id = $1", id)
        .fetch_optional(db)
        .await
}

/// Albums by ID, in the order of `ids`; unknown IDs are left out. For
/// short lists: one query per album.
pub async fn by_ids(db: &PgPool, ids: &[Uuid]) -> sqlx::Result<Vec<AlbumRow>> {
    let mut rows = Vec::with_capacity(ids.len());
    for id in ids {
        rows.extend(by_id(db, *id).await?);
    }
    Ok(rows)
}

pub async fn by_short_id(
    db: impl PgExecutor<'_>,
    short_id: &str,
) -> sqlx::Result<Option<AlbumRow>> {
    select_albums!("WHERE a.short_id = $1", short_id)
        .fetch_optional(db)
        .await
}

/// One album on the path from an album to the top, as the visibility rules
/// need it.
#[derive(Debug, Clone)]
pub struct PathRow {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub short_id: String,
    pub slug: String,
    pub title: String,
    pub visibility: String,
    pub has_password: bool,
    pub secret: Option<String>,
    pub owner_id: Uuid,
    pub trashed: bool,
    /// The album's own metadata list; `None`: as its parent.
    pub metadata_shown: Option<Json<MetadataPolicy>>,
}

/// The album and all its ancestors, the album first.
pub async fn path(db: impl PgExecutor<'_>, id: Uuid) -> sqlx::Result<Vec<PathRow>> {
    sqlx::query_as!(
        PathRow,
        r#"WITH RECURSIVE up AS (
               SELECT a.*, 0 AS depth FROM albums a WHERE a.id = $1
               UNION ALL
               SELECT p.*, up.depth + 1 FROM albums p JOIN up ON p.id = up.parent_id
           )
           SELECT id AS "id!", parent_id, short_id AS "short_id!", slug AS "slug!",
                  title AS "title!", visibility AS "visibility!",
                  password_hash IS NOT NULL AS "has_password!", secret,
                  owner_id AS "owner_id!", trashed_at IS NOT NULL AS "trashed!",
                  metadata_shown AS "metadata_shown: Json<MetadataPolicy>"
           FROM up ORDER BY depth"#,
        id
    )
    .fetch_all(db)
    .await
}

/// The album's whole subtree (itself and every descendant, also those in the
/// trash) and its ancestors, in one query.
pub async fn tree_around(db: impl PgExecutor<'_>, id: Uuid) -> sqlx::Result<Vec<PathRow>> {
    sqlx::query_as!(
        PathRow,
        r#"WITH RECURSIVE down AS (
               SELECT a.* FROM albums a WHERE a.id = $1
               UNION ALL
               SELECT c.* FROM albums c JOIN down d ON c.parent_id = d.id
           ), up AS (
               SELECT p.* FROM albums p WHERE p.id = (SELECT parent_id FROM albums WHERE id = $1)
               UNION ALL
               SELECT p.* FROM albums p JOIN up ON p.id = up.parent_id
           ), tree AS (
               SELECT * FROM down UNION ALL SELECT * FROM up
           )
           SELECT id AS "id!", parent_id, short_id AS "short_id!", slug AS "slug!",
                  title AS "title!", visibility AS "visibility!",
                  password_hash IS NOT NULL AS "has_password!", secret,
                  owner_id AS "owner_id!", trashed_at IS NOT NULL AS "trashed!",
                  metadata_shown AS "metadata_shown: Json<MetadataPolicy>"
           FROM tree"#,
        id
    )
    .fetch_all(db)
    .await
}

/// The IDs of an album and its descendants within `tree`.
pub fn subtree_ids(tree: &[PathRow], root: Uuid) -> Vec<Uuid> {
    let mut ids = vec![root];
    let mut i = 0;
    while i < ids.len() {
        let current = ids[i];
        ids.extend(
            tree.iter()
                .filter(|r| r.parent_id == Some(current))
                .map(|r| r.id),
        );
        i += 1;
    }
    ids
}

/// Direct child albums that aren't in the trash, newest event first.
pub async fn children(db: impl PgExecutor<'_>, parent: Uuid) -> sqlx::Result<Vec<AlbumRow>> {
    select_albums!(
        "WHERE a.parent_id = $1 AND a.trashed_at IS NULL
         ORDER BY coalesce(a.event_date, a.created_at::date) DESC, a.created_at DESC, a.id",
        parent,
    )
    .fetch_all(db)
    .await
}

/// Moves an album and its descendants to the trash, all with the same time,
/// so restoring brings back exactly what was trashed together.
pub async fn trash(db: impl PgExecutor<'_>, id: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "WITH RECURSIVE down AS (
             SELECT id FROM albums WHERE id = $1
             UNION ALL
             SELECT c.id FROM albums c JOIN down d ON c.parent_id = d.id
         )
         UPDATE albums SET trashed_at = now()
         WHERE id IN (SELECT id FROM down) AND trashed_at IS NULL",
        id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Takes the photos and videos out of an album and the albums inside it
/// that are not in the trash on their own, before the album is deleted:
/// they become items without an album, private to their owner. Each gets a
/// new media key, so nobody who could reach the album keeps a way to its
/// files. Items in the trash stay with the album. Returns how many moved.
pub async fn unfile_media(db: &mut sqlx::PgConnection, id: Uuid) -> sqlx::Result<usize> {
    let items: Vec<Uuid> = sqlx::query_scalar!(
        r#"WITH RECURSIVE down AS (
               SELECT id, trashed_at FROM albums WHERE id = $1
               UNION ALL
               SELECT c.id, c.trashed_at FROM albums c JOIN down d ON c.parent_id = d.id
           )
           SELECT m.id FROM media_items m JOIN down d ON d.id = m.album_id
           WHERE m.trashed_at IS NULL
             -- Albums trashed on their own, earlier, keep their photos.
             AND (d.id = $1 OR d.trashed_at IS NULL
                  OR d.trashed_at = (SELECT trashed_at FROM albums WHERE id = $1))"#,
        id
    )
    .fetch_all(&mut *db)
    .await?;
    for item in &items {
        let key = leafshutter_core::ids::Secret::generate(&mut rand::rng())
            .expose()
            .to_owned();
        sqlx::query!(
            "UPDATE media_items SET album_id = NULL, manual_sort_key = NULL, media_key = $2,
                    updated_at = now()
             WHERE id = $1",
            item,
            key
        )
        .execute(&mut *db)
        .await?;
    }
    Ok(items.len())
}

/// Restores an album and the descendants that went to the trash with it.
/// Descendants trashed earlier on their own stay in the trash.
pub async fn restore(db: impl PgExecutor<'_>, id: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "WITH RECURSIVE down AS (
             SELECT id, trashed_at FROM albums WHERE id = $1
             UNION ALL
             SELECT c.id, c.trashed_at FROM albums c JOIN down d ON c.parent_id = d.id
         )
         UPDATE albums SET trashed_at = NULL
         WHERE id IN (SELECT id FROM down)
           AND trashed_at = (SELECT trashed_at FROM albums WHERE id = $1)",
        id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The effective settings of the albums in `tree` plus `extra` albums whose
/// parents are in `tree` (children of the last album on a path).
pub fn effective_with(tree: &[PathRow], extra: &[AlbumRow]) -> HashMap<Uuid, Effective<Uuid>> {
    let mut nodes: Vec<AlbumNode<Uuid>> = tree.iter().map(node).collect();
    nodes.extend(extra.iter().map(|row| AlbumNode {
        id: row.id,
        parent: row.parent_id,
        visibility: parse_visibility(&row.visibility),
        has_password: row.has_password,
    }));
    effective_visibility(&nodes).expect("albums from the database form a consistent tree")
}

/// The effective settings of a subtree after moving its root under
/// `new_parent`. `subtree` holds the root and its descendants; `new_path` the
/// new parent and its ancestors.
pub fn effective_after_move(
    subtree: &[PathRow],
    root: Uuid,
    new_parent: Option<Uuid>,
    new_path: &[PathRow],
) -> HashMap<Uuid, Effective<Uuid>> {
    let mut nodes: Vec<AlbumNode<Uuid>> = new_path.iter().map(node).collect();
    nodes.extend(subtree.iter().map(|row| {
        let mut n = node(row);
        if row.id == root {
            n.parent = new_parent;
        }
        n
    }));
    effective_visibility(&nodes).expect("a move checked for loops forms a consistent tree")
}

fn node(row: &PathRow) -> AlbumNode<Uuid> {
    AlbumNode {
        id: row.id,
        parent: row.parent_id,
        visibility: parse_visibility(&row.visibility),
        has_password: row.has_password,
    }
}

/// Albums whose effective visibility became stricter, or that stay unlisted
/// but now open with a different album's secret. Their media keys must be
/// renewed, and the user told.
pub fn became_stricter(
    before: &HashMap<Uuid, Effective<Uuid>>,
    after: &HashMap<Uuid, Effective<Uuid>>,
    albums: &[Uuid],
) -> Vec<Uuid> {
    albums
        .iter()
        .copied()
        .filter(|id| {
            let (b, a) = (&before[id], &after[id]);
            a.visibility > b.visibility
                || (a.visibility == Visibility::Unlisted
                    && b.visibility == Visibility::Unlisted
                    && a.secret_of != b.secret_of)
        })
        .collect()
}

/// The effective settings of every album on a path.
pub fn effective_on_path(path: &[PathRow]) -> HashMap<Uuid, Effective<Uuid>> {
    effective_with(path, &[])
}

/// The stored secret of the album that opens `effective`, if any.
pub fn required_secret(path: &[PathRow], effective: &Effective<Uuid>) -> Option<Secret> {
    let id = effective.secret_of?;
    path.iter()
        .find(|row| row.id == id)
        .and_then(|row| row.secret.as_deref())
        .and_then(|s| Secret::parse(s).ok())
}

/// Counts, capture date range and cover of an album.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub photo_count: i64,
    pub video_count: i64,
    pub first_capture: Option<OffsetDateTime>,
    pub last_capture: Option<OffsetDateTime>,
    pub cover: Option<String>,
    pub cover_image: Option<crate::media::images::Image>,
}

/// `hdr_delivery`: the instance's HDR setting, for the cover images.
pub async fn stats(
    db: &PgPool,
    ids: &[Uuid],
    hdr_delivery: bool,
) -> sqlx::Result<HashMap<Uuid, Stats>> {
    let rows = sqlx::query!(
        r#"SELECT s.album_id AS "album_id!", s.photo_count AS "photo_count!",
                  s.video_count AS "video_count!", s.first_capture, s.last_capture,
                  s.cover_short_id, c.id AS "cover_id?"
           FROM album_stats s LEFT JOIN media_items c ON c.short_id = s.cover_short_id
           WHERE s.album_id = ANY($1)"#,
        ids
    )
    .fetch_all(db)
    .await?;
    let covers: Vec<Uuid> = rows.iter().filter_map(|r| r.cover_id).collect();
    let mut images = crate::media::images::for_items(db, &covers, hdr_delivery).await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r.album_id,
                Stats {
                    photo_count: r.photo_count,
                    video_count: r.video_count,
                    first_capture: r.first_capture,
                    last_capture: r.last_capture,
                    cover: r.cover_short_id,
                    cover_image: r.cover_id.and_then(|id| images.remove(&id)),
                },
            )
        })
        .collect())
}

/// A slug for a new album: from the title, with `-2`, `-3`, … when taken.
pub async fn unique_slug(db: impl PgExecutor<'_>, title: &str) -> sqlx::Result<String> {
    let base =
        Slug::from_title(title).map_or_else(|| "album".to_owned(), |s| s.as_str().to_owned());
    // Leave room for a suffix within the 80-character limit.
    let base = base
        .get(..72)
        .map_or(base.as_str(), |b| b.trim_end_matches('-'))
        .to_owned();
    // Slugs of other albums and old slugs that still redirect are both taken,
    // so a new album never hides someone's old link.
    let taken: Vec<String> = sqlx::query_scalar!(
        r#"SELECT slug AS "slug!" FROM albums WHERE slug = $1 OR slug LIKE $1 || '-%'
           UNION
           SELECT substr(old_path, 4) FROM redirects
           WHERE old_path = '/a/' || $1 OR old_path LIKE '/a/' || $1 || '-%'"#,
        base
    )
    .fetch_all(db)
    .await?;
    if !taken.contains(&base) {
        return Ok(base);
    }
    let next = (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|candidate| !taken.contains(candidate))
        .expect("an unused suffix exists");
    Ok(next)
}

pub struct NewAlbum<'a> {
    pub owner_id: Uuid,
    pub parent_id: Option<Uuid>,
    pub title: &'a str,
    pub description: &'a str,
    pub time_zone: Option<&'a str>,
    /// `None`: the site's default.
    pub sort_order: Option<&'a str>,
    pub event_date: Option<Date>,
    /// The album's own level, as stored (`public`, `unlisted`, `private`).
    pub visibility: &'a str,
    /// The secret link, required for an unlisted album.
    pub secret: Option<&'a str>,
}

/// Creates an album with the given level. A new album has no photos yet, so
/// no media keys need renewing; its effective settings are computed here.
pub async fn create(db: &PgPool, album: &NewAlbum<'_>) -> sqlx::Result<AlbumRow> {
    // Retry on the rare collision of a slug taken concurrently or a short ID.
    for _ in 0..5 {
        let id = crate::db::new_id();
        let short_id = ShortId::generate(&mut rand::rng());
        let slug = unique_slug(db, album.title).await?;
        let result = sqlx::query!(
            "INSERT INTO albums (id, short_id, owner_id, parent_id, slug, title, description,
                                 visibility, secret, time_zone, sort_order, event_date)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
            id,
            short_id.as_str(),
            album.owner_id,
            album.parent_id,
            slug,
            album.title,
            album.description,
            album.visibility,
            album.secret,
            album.time_zone,
            album.sort_order,
            album.event_date,
        )
        .execute(db)
        .await;
        match result {
            Ok(_) => {
                let mut conn = db.acquire().await?;
                refresh_effective(&mut conn, id).await?;
                return by_short_id(db, short_id.as_str())
                    .await?
                    .ok_or(sqlx::Error::RowNotFound);
            }
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => continue,
            Err(e) => return Err(e),
        }
    }
    Err(sqlx::Error::Protocol(
        "could not find a free slug or short ID".into(),
    ))
}

/// Public top-level albums for the overview, newest event first. Lists that
/// cross albums contain public albums only, whoever is looking.
/// Top-level public albums, of one owner if given. These are effectively
/// public: nothing above them restricts them.
///
/// `views_since`: most viewed album pages since that day first.
pub async fn public_top_level(
    db: impl PgExecutor<'_>,
    owner: Option<Uuid>,
    only: Option<&[Uuid]>,
    page: Page,
    views_since: Option<Date>,
) -> sqlx::Result<Vec<AlbumRow>> {
    select_albums!(
        "WHERE a.parent_id IS NULL AND a.visibility = 'public' AND a.trashed_at IS NULL
           AND ($3::uuid IS NULL OR a.owner_id = $3)
           AND ($4::uuid[] IS NULL OR a.id = ANY($4))
         ORDER BY (SELECT coalesce(sum(c.views), 0) FROM album_counts c
                   WHERE $5::date IS NOT NULL AND c.album_id = a.id AND c.day >= $5) DESC,
                  coalesce(a.event_date, a.created_at::date) DESC, a.created_at DESC, a.id
         OFFSET $1 LIMIT $2",
        page.offset,
        page.limit,
        owner,
        only,
        views_since,
    )
    .fetch_all(db)
    .await
}

/// Top-level albums with listable photos of a category in them or in their
/// child albums, for the overview's category filter. Listable as on category
/// pages (see `crate::categories`): effectively public, no password, not in
/// the trash.
pub async fn top_level_with_category(
    db: impl PgExecutor<'_>,
    category: Uuid,
) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar!(
        r#"WITH RECURSIVE up (id, parent_id) AS (
               SELECT DISTINCT a.id, a.parent_id
               FROM albums a JOIN media_items m ON m.album_id = a.id
               WHERE coalesce(m.category_id, CASE WHEN m.category_none THEN NULL ELSE a.default_category_id END) = $1
                 AND a.effective_visibility = 'public' AND NOT a.effective_locked
                 AND NOT a.effective_trashed AND m.trashed_at IS NULL AND m.processed_at IS NOT NULL AND m.hidden_at IS NULL
               UNION
               SELECT p.id, p.parent_id FROM albums p JOIN up ON p.id = up.parent_id
           )
           SELECT id AS "id!" FROM up WHERE parent_id IS NULL"#,
        category
    )
    .fetch_all(db)
    .await
}

/// The newest albums for feeds and embeds (#107): the start page's albums
/// (top level, in its order) that anyone can open, so effectively public,
/// without a password and not in the trash. `only` narrows them like the
/// start page's category filter.
pub async fn for_feed(
    db: impl PgExecutor<'_>,
    only: Option<&[Uuid]>,
    limit: i64,
) -> sqlx::Result<Vec<AlbumRow>> {
    select_albums!(
        "WHERE a.parent_id IS NULL AND a.effective_visibility = 'public'
           AND NOT a.effective_locked AND NOT a.effective_trashed
           AND ($2::uuid[] IS NULL OR a.id = ANY($2))
         ORDER BY coalesce(a.event_date, a.created_at::date) DESC, a.created_at DESC, a.id
         LIMIT $1",
        limit,
        only,
    )
    .fetch_all(db)
    .await
}

/// Albums a user manages: their own, or every album for admins. Includes
/// nested albums, not those in the trash.
pub async fn managed_by(
    db: impl PgExecutor<'_>,
    user: Uuid,
    all: bool,
) -> sqlx::Result<Vec<AlbumRow>> {
    select_albums!(
        "WHERE ($2 OR a.owner_id = $1) AND a.trashed_at IS NULL
         ORDER BY coalesce(a.event_date, a.created_at::date) DESC, a.created_at DESC, a.id",
        user,
        all,
    )
    .fetch_all(db)
    .await
}

/// Gives every photo and video in `albums` a new media key, so their old media
/// URLs stop working. Returns how many items got one.
pub async fn renew_media_keys(db: &mut sqlx::PgConnection, albums: &[Uuid]) -> sqlx::Result<u64> {
    if albums.is_empty() {
        return Ok(0);
    }
    let items: Vec<Uuid> = sqlx::query_scalar!(
        "SELECT id FROM media_items WHERE album_id = ANY($1)",
        albums
    )
    .fetch_all(&mut *db)
    .await?;
    // The thread-local generator must not live across an await.
    let keys: Vec<String> = {
        let mut rng = rand::rng();
        items
            .iter()
            .map(|_| Secret::generate(&mut rng).expose().to_owned())
            .collect()
    };
    let result = sqlx::query!(
        "UPDATE media_items m SET media_key = k.key, updated_at = now()
         FROM unnest($1::uuid[], $2::text[]) AS k(id, key)
         WHERE m.id = k.id",
        &items,
        &keys,
    )
    .execute(&mut *db)
    .await?;
    Ok(result.rows_affected())
}

/// Albums in `tree` that open with `album`'s secret: the album itself and
/// descendants that are unlisted only because of it.
pub fn opened_by_secret_of(tree: &[PathRow], album: Uuid) -> Vec<Uuid> {
    effective_with(tree, &[])
        .into_iter()
        .filter(|(_, e)| e.secret_of == Some(album))
        .map(|(id, _)| id)
        .collect()
}

/// Stores the effective settings of an album and all its descendants, from
/// the rules in `leafshutter_core::visibility`. Call after anything that
/// changes a level, parent, password or trash state.
pub async fn refresh_effective(db: &mut sqlx::PgConnection, album: Uuid) -> sqlx::Result<()> {
    let tree = tree_around(&mut *db, album).await?;
    let effective = effective_with(&tree, &[]);
    let subtree = subtree_ids(&tree, album);
    let trashed_on_path = |id: Uuid| {
        let mut current = Some(id);
        while let Some(c) = current {
            let Some(row) = tree.iter().find(|r| r.id == c) else {
                break;
            };
            if row.trashed {
                return true;
            }
            current = row.parent_id;
        }
        false
    };
    // The album and its ancestors, the album first.
    let path_up = |id: Uuid| {
        std::iter::successors(tree.iter().find(|r| r.id == id), |row| {
            row.parent_id
                .and_then(|parent| tree.iter().find(|r| r.id == parent))
        })
    };
    // The nearest metadata list on the path, or none (the site's default).
    let metadata_on_path = |id: Uuid| {
        nearest_policy(path_up(id).map(|row| row.metadata_shown.as_ref().map(|Json(p)| p)))
            .and_then(|policy| serde_json::to_value(policy).ok())
    };
    let (mut ids, mut levels, mut secrets, mut locked, mut trashed, mut metadata) =
        (vec![], vec![], vec![], vec![], vec![], vec![]);
    for id in subtree {
        let e = &effective[&id];
        ids.push(id);
        levels.push(visibility_name(e.visibility).to_owned());
        secrets.push(e.secret_of);
        locked.push(!e.passwords.is_empty());
        trashed.push(trashed_on_path(id));
        metadata.push(metadata_on_path(id));
    }
    sqlx::query!(
        "UPDATE albums a SET effective_visibility = u.level, effective_secret_album = u.secret,
                             effective_locked = u.locked, effective_trashed = u.trashed,
                             effective_metadata_shown = u.metadata
         FROM unnest($1::uuid[], $2::text[], $3::uuid[], $4::bool[], $5::bool[], $6::jsonb[])
              AS u(id, level, secret, locked, trashed, metadata)
         WHERE a.id = u.id",
        &ids,
        &levels,
        &secrets as &[Option<Uuid>],
        &locked,
        &trashed,
        &metadata as &[Option<serde_json::Value>],
    )
    .execute(&mut *db)
    .await?;
    Ok(())
}

/// Recomputes every album's effective settings. Run after migrations.
pub async fn refresh_all(db: &PgPool) -> sqlx::Result<usize> {
    let roots: Vec<Uuid> = sqlx::query_scalar!("SELECT id FROM albums WHERE parent_id IS NULL")
        .fetch_all(db)
        .await?;
    let mut conn = db.acquire().await?;
    for root in &roots {
        refresh_effective(&mut conn, *root).await?;
    }
    Ok(roots.len())
}

/// A slice of a list: `limit` entries after skipping `offset`. No limit
/// means all.
#[derive(Debug, Clone, Copy, Default)]
pub struct Page {
    pub offset: i64,
    pub limit: Option<i64>,
}
