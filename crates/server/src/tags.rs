//! Tags in the database (#99). The rules are in `leafshutter_core::tags`.
//!
//! Lists that show tags to visitors cross albums, so they contain photos
//! from public albums only, like category pages: effectively public, no
//! password, not in the trash (`LISTABLE`). Automatic tags additionally
//! need the instance setting and an album policy that shows their field;
//! in SQL that is `VISIBLE_TAG`:
//! `t.kind = 'manual' OR ($automatic AND coalesce(a.effective_metadata_shown, $site_policy) ? t.kind)`,
//! since a tag's kind is the name of its metadata field.

use std::collections::{BTreeMap, BTreeSet};

use leafshutter_core::metadata::MetadataPolicy;
use leafshutter_core::tags::{TagKind, automatic_tags, clean_name};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgExecutor, PgPool};
use uuid::Uuid;

use crate::jobs::JobContext;

/// The job that makes the automatic tags of every photo again, queued once
/// by the migration that added tags.
pub const REFRESH_TAGS: &str = "refresh_tags";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagRow {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub kind: String,
}

impl TagRow {
    pub fn kind(&self) -> TagKind {
        TagKind::parse(&self.kind).unwrap_or(TagKind::Manual)
    }
}

/// The policy list as SQL compares it: field names in a JSON array.
pub fn policy_json(policy: &MetadataPolicy) -> Value {
    serde_json::to_value(policy).unwrap_or_else(|_| json!([]))
}

pub async fn by_slug(db: impl PgExecutor<'_>, slug: &str) -> sqlx::Result<Option<TagRow>> {
    sqlx::query_as!(
        TagRow,
        "SELECT id, slug, name, kind FROM tags WHERE slug = $1",
        slug
    )
    .fetch_optional(db)
    .await
}

/// A free slug from a name: the name's, with a number when taken.
pub async fn unique_slug(db: &mut PgConnection, name: &str) -> sqlx::Result<String> {
    let base = leafshutter_core::slug::Slug::from_title(name)
        .map_or_else(|| "tag".to_owned(), |s| s.as_str().to_owned());
    // "merge" is reserved for the admin API's merge address.
    let base = if base == "merge" {
        "merge-tag".to_owned()
    } else {
        base
    };
    let mut candidate = base.clone();
    for n in 2.. {
        let taken = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM tags WHERE slug = $1) AS "taken!""#,
            candidate
        )
        .fetch_one(&mut *db)
        .await?;
        if !taken {
            break;
        }
        candidate = format!("{base}-{n}");
    }
    Ok(candidate)
}

/// Why a manual tag can't be added.
#[derive(Debug, thiserror::Error)]
pub enum TagError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("a camera or lens tag is called {0:?}; choose another name")]
    Automatic(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// The manual tag with this name, made if there is none yet. Names differing
/// only in case or spacing are the same tag.
pub async fn manual(db: &mut PgConnection, name: &str) -> Result<Uuid, TagError> {
    let name = clean_name(name).map_err(TagError::Invalid)?;
    if let Some(id) = sqlx::query_scalar!(
        "SELECT id FROM tags WHERE kind = 'manual' AND lower(name) = lower($1) LIMIT 1",
        name
    )
    .fetch_optional(&mut *db)
    .await?
    {
        return Ok(id);
    }
    if let Some(slug) = leafshutter_core::slug::Slug::from_title(&name)
        && let Some(existing) = by_slug(&mut *db, slug.as_str()).await?
    {
        return if existing.kind() == TagKind::Manual {
            Ok(existing.id)
        } else {
            Err(TagError::Automatic(existing.name))
        };
    }
    let id = crate::db::new_id();
    let slug = unique_slug(db, &name).await?;
    sqlx::query!(
        "INSERT INTO tags (id, slug, name, kind) VALUES ($1, $2, $3, 'manual')",
        id,
        slug,
        name
    )
    .execute(&mut *db)
    .await?;
    Ok(id)
}

/// The automatic tag for a camera or lens name: the one its source leads
/// to, made with that name if there is none.
async fn automatic(db: &mut PgConnection, kind: TagKind, source: &str) -> sqlx::Result<Uuid> {
    if let Some(id) = sqlx::query_scalar!(
        "SELECT tag_id FROM tag_sources WHERE kind = $1 AND source = $2",
        kind.as_str(),
        source
    )
    .fetch_optional(&mut *db)
    .await?
    {
        return Ok(id);
    }
    let id = crate::db::new_id();
    let slug = unique_slug(db, source).await?;
    sqlx::query!(
        "INSERT INTO tags (id, slug, name, kind) VALUES ($1, $2, $3, $4)",
        id,
        slug,
        source,
        kind.as_str()
    )
    .execute(&mut *db)
    .await?;
    sqlx::query!(
        "INSERT INTO tag_sources (kind, source, tag_id) VALUES ($1, $2, $3)
         ON CONFLICT (kind, source) DO NOTHING",
        kind.as_str(),
        source,
        id
    )
    .execute(&mut *db)
    .await?;
    // Another run may have added the source first; follow it.
    let winner = sqlx::query_scalar!(
        "SELECT tag_id FROM tag_sources WHERE kind = $1 AND source = $2",
        kind.as_str(),
        source
    )
    .fetch_one(&mut *db)
    .await?;
    if winner != id {
        sqlx::query!("DELETE FROM tags WHERE id = $1", id)
            .execute(&mut *db)
            .await?;
    }
    Ok(winner)
}

/// Makes the automatic tags of items from their camera and lens: adds the
/// ones they have now, removes those they no longer have.
pub async fn refresh_automatic(db: &PgPool, items: &[Uuid]) -> anyhow::Result<()> {
    let sources = crate::db::metadata::camera_and_lens(db, items).await?;
    let by_item: BTreeMap<Uuid, _> = sources.into_iter().collect();
    let mut conn = db.acquire().await?;
    for item in items {
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        let mut wanted = BTreeSet::new();
        if let Some(visible) = by_item.get(item) {
            for (kind, name) in automatic_tags(visible) {
                wanted.insert(automatic(&mut tx, kind, &name).await?);
            }
        }
        let wanted: Vec<Uuid> = wanted.into_iter().collect();
        sqlx::query!(
            "DELETE FROM media_item_tags mt USING tags t
             WHERE t.id = mt.tag_id AND mt.item_id = $1 AND t.kind <> 'manual'
               AND NOT (mt.tag_id = ANY($2))",
            item,
            &wanted
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "INSERT INTO media_item_tags (item_id, tag_id) SELECT $1, unnest($2::uuid[])
             ON CONFLICT DO NOTHING",
            item,
            &wanted
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
    Ok(())
}

/// The `refresh_tags` job: automatic tags for every item, in batches.
pub async fn refresh_all(ctx: JobContext) -> anyhow::Result<()> {
    let items: Vec<Uuid> = sqlx::query_scalar!("SELECT id FROM media_items ORDER BY id")
        .fetch_all(&ctx.db)
        .await?;
    let total = items.len().max(1);
    for (i, chunk) in items.chunks(200).enumerate() {
        refresh_automatic(&ctx.db, chunk).await?;
        #[allow(clippy::cast_precision_loss)]
        ctx.set_progress((((i + 1) * 200).min(total) as f64 / total as f64) as f32)
            .await?;
    }
    Ok(())
}

/// The tags visitors see on an item, by name.
pub async fn visible_on_item(
    db: impl PgExecutor<'_>,
    item: Uuid,
    policy: &MetadataPolicy,
    automatic: bool,
) -> sqlx::Result<Vec<TagRow>> {
    let rows = sqlx::query_as!(
        TagRow,
        "SELECT t.id, t.slug, t.name, t.kind FROM tags t
         JOIN media_item_tags mt ON mt.tag_id = t.id WHERE mt.item_id = $1
         ORDER BY t.kind = 'manual' DESC, lower(t.name)",
        item
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|t| leafshutter_core::tags::tag_visible(t.kind(), policy, automatic))
        .collect())
}

/// Every tag of items, for editors.
pub async fn on_items(
    db: impl PgExecutor<'_>,
    items: &[Uuid],
) -> sqlx::Result<BTreeMap<Uuid, Vec<TagRow>>> {
    let rows = sqlx::query!(
        "SELECT mt.item_id, t.id, t.slug, t.name, t.kind FROM tags t
         JOIN media_item_tags mt ON mt.tag_id = t.id WHERE mt.item_id = ANY($1)
         ORDER BY t.kind = 'manual' DESC, lower(t.name)",
        items
    )
    .fetch_all(db)
    .await?;
    let mut out: BTreeMap<Uuid, Vec<TagRow>> = BTreeMap::new();
    for r in rows {
        out.entry(r.item_id).or_default().push(TagRow {
            id: r.id,
            slug: r.slug,
            name: r.name,
            kind: r.kind,
        });
    }
    Ok(out)
}

/// A listable photo with a tag.
pub struct TagItem {
    pub id: Uuid,
    pub short_id: String,
    pub kind: String,
    pub title: String,
    pub duration_ms: Option<i32>,
    pub album_slug: String,
}

/// The listable photos with a tag, newest first, and how many there are.
pub async fn items(
    db: &PgPool,
    tag: Uuid,
    site_policy: &MetadataPolicy,
    automatic: bool,
    offset: i64,
    limit: Option<i64>,
) -> sqlx::Result<(Vec<TagItem>, i64)> {
    let policy = policy_json(site_policy);
    // LISTABLE and VISIBLE_TAG, see the module comment.
    let total = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM media_item_tags mt
           JOIN tags t ON t.id = mt.tag_id
           JOIN media_items m ON m.id = mt.item_id JOIN albums a ON a.id = m.album_id
           WHERE t.id = $1
             AND a.effective_visibility = 'public' AND NOT a.effective_locked
             AND NOT a.effective_trashed AND m.trashed_at IS NULL AND m.processed_at IS NOT NULL AND m.hidden_at IS NULL
             AND (t.kind = 'manual' OR ($2 AND coalesce(a.effective_metadata_shown, $3) ? t.kind))"#,
        tag,
        automatic,
        policy,
    )
    .fetch_one(db)
    .await?;
    let rows = sqlx::query_as!(
        TagItem,
        r#"SELECT m.id, m.short_id, m.kind, m.title, m.duration_ms, a.slug AS album_slug
           FROM media_item_tags mt
           JOIN tags t ON t.id = mt.tag_id
           JOIN media_items m ON m.id = mt.item_id JOIN albums a ON a.id = m.album_id
           WHERE t.id = $1
             AND a.effective_visibility = 'public' AND NOT a.effective_locked
             AND NOT a.effective_trashed AND m.trashed_at IS NULL AND m.processed_at IS NOT NULL AND m.hidden_at IS NULL
             AND (t.kind = 'manual' OR ($2 AND coalesce(a.effective_metadata_shown, $3) ? t.kind))
           ORDER BY m.captured_at DESC NULLS LAST, m.created_at DESC, m.id
           OFFSET $4 LIMIT $5"#,
        tag,
        automatic,
        policy,
        offset,
        limit,
    )
    .fetch_all(db)
    .await?;
    Ok((rows, total))
}

/// Every tag with how many photos have it (all of them, for the admin area).
pub async fn all_with_counts(db: &PgPool) -> sqlx::Result<Vec<(TagRow, i64)>> {
    let rows = sqlx::query!(
        r#"SELECT t.id, t.slug, t.name, t.kind,
                  (SELECT count(*) FROM media_item_tags mt JOIN media_items m ON m.id = mt.item_id
                   WHERE mt.tag_id = t.id AND m.trashed_at IS NULL) AS "photos!"
           FROM tags t ORDER BY lower(t.name)"#
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                TagRow {
                    id: r.id,
                    slug: r.slug,
                    name: r.name,
                    kind: r.kind,
                },
                r.photos,
            )
        })
        .collect())
}

/// Moves every photo and source of `from` to `into`, then deletes `from`.
pub async fn merge(db: &mut PgConnection, from: Uuid, into: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO media_item_tags (item_id, tag_id)
         SELECT item_id, $2 FROM media_item_tags WHERE tag_id = $1 ON CONFLICT DO NOTHING",
        from,
        into
    )
    .execute(&mut *db)
    .await?;
    sqlx::query!(
        "UPDATE tag_sources SET tag_id = $2 WHERE tag_id = $1",
        from,
        into
    )
    .execute(&mut *db)
    .await?;
    sqlx::query!("DELETE FROM tags WHERE id = $1", from)
        .execute(&mut *db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
