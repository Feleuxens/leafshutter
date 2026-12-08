//! Pages an admin writes (#83): a legal notice, a privacy policy, an "About"
//! page, at `/p/{slug}`. Title and Markdown per UI language; the web app
//! renders the Markdown without raw HTML. A renamed page keeps its old
//! address as a redirect.

use std::collections::BTreeMap;

use serde_json::Value;
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

/// The longest title, in characters.
pub const MAX_TITLE: usize = 120;
/// The longest text per language, in characters.
pub const MAX_BODY: usize = 100_000;

pub struct PageRow {
    pub id: Uuid,
    pub slug: String,
    pub titles: BTreeMap<String, String>,
    pub bodies: BTreeMap<String, String>,
    pub updated_at: OffsetDateTime,
}

fn texts(value: Value) -> BTreeMap<String, String> {
    serde_json::from_value(value).unwrap_or_default()
}

pub fn path(slug: &str) -> String {
    format!("/p/{slug}")
}

/// Every page, by slug.
pub async fn all(db: impl PgExecutor<'_>) -> sqlx::Result<Vec<PageRow>> {
    let rows = sqlx::query!("SELECT id, slug, titles, bodies, updated_at FROM pages ORDER BY slug")
        .fetch_all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| PageRow {
            id: r.id,
            slug: r.slug,
            titles: texts(r.titles),
            bodies: texts(r.bodies),
            updated_at: r.updated_at,
        })
        .collect())
}

pub async fn by_slug(db: impl PgExecutor<'_>, slug: &str) -> sqlx::Result<Option<PageRow>> {
    let row = sqlx::query!(
        "SELECT id, slug, titles, bodies, updated_at FROM pages WHERE slug = $1",
        slug
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| PageRow {
        id: r.id,
        slug: r.slug,
        titles: texts(r.titles),
        bodies: texts(r.bodies),
        updated_at: r.updated_at,
    }))
}

/// The page an old slug of it leads to.
pub async fn by_old_slug(db: &PgPool, slug: &str) -> sqlx::Result<Option<PageRow>> {
    let target = sqlx::query_scalar!(
        r#"SELECT p.slug FROM redirects r JOIN pages p ON p.id = r.page_id
           WHERE r.old_path = $1 AND r.target_kind = 'page'"#,
        path(slug)
    )
    .fetch_optional(db)
    .await?;
    let Some(target) = target else {
        return Ok(None);
    };
    crate::redirects::mark_path_used(db, &path(slug)).await?;
    by_slug(db, &target).await
}

/// A slug from a title: the title's, with a number when taken.
pub async fn unique_slug(db: &PgPool, title: &str) -> sqlx::Result<String> {
    let base = leafshutter_core::slug::Slug::from_title(title)
        .map_or_else(|| "page".to_owned(), |s| s.as_str().to_owned());
    let mut candidate = base.clone();
    for n in 2.. {
        let taken = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM pages WHERE slug = $1) AS "taken!""#,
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

fn json(texts: &BTreeMap<String, String>) -> Value {
    serde_json::to_value(texts).unwrap_or_default()
}

/// Creates a page. Its address stops redirecting to any other page.
pub async fn create(
    db: &mut PgConnection,
    slug: &str,
    titles: &BTreeMap<String, String>,
    bodies: &BTreeMap<String, String>,
) -> sqlx::Result<Uuid> {
    let id = crate::db::new_id();
    sqlx::query!(
        "INSERT INTO pages (id, slug, titles, bodies) VALUES ($1, $2, $3, $4)",
        id,
        slug,
        json(titles),
        json(bodies),
    )
    .execute(&mut *db)
    .await?;
    crate::redirects::remove_page_path(&mut *db, &path(slug)).await?;
    Ok(id)
}

/// Changes a page. A new slug keeps the old address as a redirect.
pub async fn update(
    db: &mut PgConnection,
    page: &PageRow,
    slug: Option<&str>,
    titles: Option<&BTreeMap<String, String>>,
    bodies: Option<&BTreeMap<String, String>>,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE pages SET
             slug = coalesce($2, slug),
             titles = coalesce($3, titles),
             bodies = coalesce($4, bodies),
             updated_at = now()
         WHERE id = $1",
        page.id,
        slug,
        titles.map(json),
        bodies.map(json),
    )
    .execute(&mut *db)
    .await?;
    if let Some(slug) = slug.filter(|s| *s != page.slug) {
        crate::redirects::remove_page_path(&mut *db, &path(slug)).await?;
        crate::redirects::add_page(&mut *db, &path(&page.slug), page.id).await?;
    }
    Ok(())
}

/// Deletes a page and the redirects to it. Returns whether it existed.
pub async fn delete(db: impl PgExecutor<'_>, slug: &str) -> sqlx::Result<bool> {
    let deleted = sqlx::query!("DELETE FROM pages WHERE slug = $1", slug)
        .execute(db)
        .await?;
    Ok(deleted.rows_affected() > 0)
}
