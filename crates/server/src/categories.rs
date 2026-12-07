//! Categories (#98): groups of photos across albums. A photo's effective
//! category is its own; or none, when set to none (`category_none`);
//! otherwise its album's default. Only explicit choices are stored on photos.
//!
//! Lists that show categories to visitors cross albums, so they contain
//! photos from public albums only: the rule of
//! `leafshutter_core::visibility::in_cross_album_lists`, applied to the
//! effective settings `crate::albums::refresh_effective` stores. Albums
//! behind a password or in the trash stay out too, since their files can't
//! be loaded publicly. Every query here that lists photos for visitors spells
//! out that condition as `LISTABLE`.

use std::collections::BTreeMap;

use serde_json::Value;
use sqlx::{PgExecutor, PgPool};
use uuid::Uuid;

/// The languages a category has a name in; the UI languages.
pub const LANGUAGES: &[&str] = &["en", "de"];

/// A category as stored.
#[derive(Debug, Clone)]
pub struct CategoryRow {
    pub id: Uuid,
    pub slug: String,
    pub names: BTreeMap<String, String>,
    pub descriptions: BTreeMap<String, String>,
    pub cover_item_id: Option<Uuid>,
    pub position: i32,
}

fn texts(value: Value) -> BTreeMap<String, String> {
    serde_json::from_value(value).unwrap_or_default()
}

/// Checks names or descriptions: known languages, plain single values, at
/// most `max` characters; empty values are dropped.
pub fn clean_texts(
    input: &BTreeMap<String, String>,
    max: usize,
    what: &str,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (language, text) in input {
        if !LANGUAGES.contains(&language.as_str()) {
            return Err(format!(
                "{what}: {language:?} is not a language of the site"
            ));
        }
        let text = text.trim();
        if text.chars().count() > max {
            return Err(format!("{what}: use at most {max} characters"));
        }
        if !text.is_empty() {
            out.insert(language.clone(), text.to_owned());
        }
    }
    Ok(out)
}

/// The name to show in `language`, else in English, else any.
pub fn name_in(names: &BTreeMap<String, String>, language: &str) -> String {
    names
        .get(language)
        .or_else(|| names.get("en"))
        .or_else(|| names.values().next())
        .cloned()
        .unwrap_or_default()
}

pub async fn all(db: impl PgExecutor<'_>) -> sqlx::Result<Vec<CategoryRow>> {
    let rows = sqlx::query!(
        "SELECT id, slug, names, descriptions, cover_item_id, position FROM categories
         ORDER BY position, slug"
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| CategoryRow {
            id: r.id,
            slug: r.slug,
            names: texts(r.names),
            descriptions: texts(r.descriptions),
            cover_item_id: r.cover_item_id,
            position: r.position,
        })
        .collect())
}

pub async fn by_slug(db: impl PgExecutor<'_>, slug: &str) -> sqlx::Result<Option<CategoryRow>> {
    let row = sqlx::query!(
        "SELECT id, slug, names, descriptions, cover_item_id, position FROM categories WHERE slug = $1",
        slug
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| CategoryRow {
        id: r.id,
        slug: r.slug,
        names: texts(r.names),
        descriptions: texts(r.descriptions),
        cover_item_id: r.cover_item_id,
        position: r.position,
    }))
}

/// A slug from a name: the name's, with a number when taken.
pub async fn unique_slug(db: &PgPool, name: &str) -> sqlx::Result<String> {
    let base = leafshutter_core::slug::Slug::from_title(name)
        .map_or_else(|| "category".to_owned(), |s| s.as_str().to_owned());
    // "order" and "none" are reserved (the admin API's order address, and
    // "no category" in photo changes).
    let base = if base == "order" || base == "none" {
        format!("{base}-category")
    } else {
        base
    };
    let mut candidate = base.clone();
    for n in 2.. {
        let taken = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM categories WHERE slug = $1) AS "taken!""#,
            candidate
        )
        .fetch_one(db)
        .await?;
        if !taken {
            break;
        }
        candidate = format!("{base}-{n}");
    }
    Ok(candidate)
}

/// Creates a category at the end of the order.
pub async fn create(
    db: &PgPool,
    slug: &str,
    names: &BTreeMap<String, String>,
    descriptions: &BTreeMap<String, String>,
) -> sqlx::Result<Uuid> {
    let id = crate::db::new_id();
    sqlx::query!(
        "INSERT INTO categories (id, slug, names, descriptions, position)
         VALUES ($1, $2, $3, $4, (SELECT coalesce(max(position), 0) + 1 FROM categories))",
        id,
        slug,
        serde_json::to_value(names).unwrap_or_default(),
        serde_json::to_value(descriptions).unwrap_or_default(),
    )
    .execute(db)
    .await?;
    Ok(id)
}

/// Counts of listable photos per category, and the newest listable photo of
/// each (the cover when none is chosen or the chosen one isn't listable).
pub struct Listing {
    pub photos: i64,
    pub cover: Option<Uuid>,
}

/// The listable photos of every category that has any.
pub async fn listings(db: &PgPool) -> sqlx::Result<BTreeMap<Uuid, Listing>> {
    // LISTABLE: effectively public, no password, not in the trash. The
    // chosen cover counts only while it is listable and in the category.
    let rows = sqlx::query!(
        r#"WITH listable AS (
               SELECT m.id, m.captured_at, m.created_at,
                      coalesce(m.category_id, CASE WHEN m.category_none THEN NULL ELSE a.default_category_id END) AS category
               FROM media_items m JOIN albums a ON a.id = m.album_id
               WHERE a.effective_visibility = 'public' AND NOT a.effective_locked
                 AND NOT a.effective_trashed AND m.trashed_at IS NULL
                 AND m.processed_at IS NOT NULL AND m.hidden_at IS NULL
                 AND coalesce(m.category_id, CASE WHEN m.category_none THEN NULL ELSE a.default_category_id END) IS NOT NULL
           )
           SELECT c.id AS category, count(l.id) AS "photos!",
                  coalesce(
                      (SELECT l2.id FROM listable l2 WHERE l2.id = c.cover_item_id AND l2.category = c.id),
                      (SELECT l3.id FROM listable l3 WHERE l3.category = c.id
                       ORDER BY l3.captured_at DESC NULLS LAST, l3.created_at DESC, l3.id LIMIT 1)
                  ) AS cover
           FROM categories c JOIN listable l ON l.category = c.id
           GROUP BY c.id"#
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r.category,
                Listing {
                    photos: r.photos,
                    cover: r.cover,
                },
            )
        })
        .collect())
}

/// Photos per category, every photo counted (for the admin area).
pub async fn all_counts(db: &PgPool) -> sqlx::Result<BTreeMap<Uuid, i64>> {
    let rows = sqlx::query!(
        r#"SELECT coalesce(m.category_id, CASE WHEN m.category_none THEN NULL ELSE a.default_category_id END) AS "category!", count(*) AS "photos!"
           FROM media_items m JOIN albums a ON a.id = m.album_id
           WHERE m.trashed_at IS NULL AND coalesce(m.category_id, CASE WHEN m.category_none THEN NULL ELSE a.default_category_id END) IS NOT NULL
           GROUP BY 1"#
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.category, r.photos)).collect())
}

/// A listable photo of a category, newest first.
pub struct CategoryItem {
    pub id: Uuid,
    pub short_id: String,
    pub kind: String,
    pub title: String,
    pub duration_ms: Option<i32>,
    pub album_slug: String,
}

/// The listable photos of a category, newest first, and how many there are.
pub async fn items(
    db: &PgPool,
    category: Uuid,
    offset: i64,
    limit: Option<i64>,
) -> sqlx::Result<(Vec<CategoryItem>, i64)> {
    // LISTABLE: effectively public, no password, not in the trash.
    let total = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM media_items m JOIN albums a ON a.id = m.album_id
           WHERE coalesce(m.category_id, CASE WHEN m.category_none THEN NULL ELSE a.default_category_id END) = $1
             AND a.effective_visibility = 'public' AND NOT a.effective_locked
             AND NOT a.effective_trashed AND m.trashed_at IS NULL AND m.processed_at IS NOT NULL AND m.hidden_at IS NULL"#,
        category
    )
    .fetch_one(db)
    .await?;
    let rows = sqlx::query_as!(
        CategoryItem,
        r#"SELECT m.id, m.short_id, m.kind, m.title, m.duration_ms, a.slug AS album_slug
           FROM media_items m JOIN albums a ON a.id = m.album_id
           WHERE coalesce(m.category_id, CASE WHEN m.category_none THEN NULL ELSE a.default_category_id END) = $1
             AND a.effective_visibility = 'public' AND NOT a.effective_locked
             AND NOT a.effective_trashed AND m.trashed_at IS NULL AND m.processed_at IS NOT NULL AND m.hidden_at IS NULL
           ORDER BY m.captured_at DESC NULLS LAST, m.created_at DESC, m.id
           OFFSET $2 LIMIT $3"#,
        category,
        offset,
        limit,
    )
    .fetch_all(db)
    .await?;
    Ok((rows, total))
}

#[cfg(test)]
mod tests;
