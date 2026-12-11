//! Search (#97) in the database.
//!
//! Which albums a search covers is decided per album by
//! `leafshutter_core::visibility::searchable`, from the effective settings
//! `albums::refresh_effective` stores; the queries below only look inside
//! those albums. What visitors typed arrives cleaned into words by
//! `leafshutter_core::search::Query`.
//!
//! Text is compared through `search_text` (lower case, no accents) on both
//! sides. Every word must match (#115): "Turm Linde" doesn't find "Turm
//! Eiche". A word matches a text in three tiers, best first:
//! 3. as a whole word (full text, `simple` configuration);
//! 2. longer words also as the start of a word;
//! 1. the word is close to a word of the text (trigrams), which finds typos.
//!
//! A result counts in the tier of its weakest word.
//!
//! Photos match on their title and description, their tags (camera and
//! lens tags only where the album's policy shows them, as in
//! `crate::tags`) and their category's names, each word wherever it
//! matches: "Lauf Müller" finds a photo titled "Lauf" tagged "Müller".
//! Albums match on their title and description.

use leafshutter_core::metadata::MetadataPolicy;
use leafshutter_core::search::Query;
use leafshutter_core::visibility::{AlbumAccess, Effective, Viewer, searchable};
use sqlx::PgPool;
use uuid::Uuid;

/// The albums whose content a viewer's search covers.
pub async fn scope(db: &PgPool, viewer: &Viewer<Uuid>) -> sqlx::Result<Vec<Uuid>> {
    // Private albums shared with the viewer, directly or through a parent.
    let shared = match viewer {
        Viewer::User { id, admin: false } => crate::shares::all_for_user(db, *id).await?,
        _ => std::collections::HashMap::new(),
    };
    let rows = sqlx::query!(
        "SELECT id, owner_id, effective_visibility, effective_locked FROM albums
         WHERE NOT effective_trashed"
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|r| {
            let effective = Effective {
                visibility: crate::albums::parse_visibility(&r.effective_visibility),
                secret_of: None,
                passwords: if r.effective_locked {
                    vec![r.id]
                } else {
                    vec![]
                },
            };
            let access = AlbumAccess {
                effective: &effective,
                owner: r.owner_id,
                shared_with_viewer: shared.contains_key(&r.id),
            };
            searchable(&access, viewer)
        })
        .map(|r| r.id)
        .collect())
}

/// The cleaned words as the queries take them: the words, and which of them
/// also match as prefixes.
fn words(query: &Query) -> (Vec<String>, Vec<bool>) {
    (query.words().to_vec(), query.prefixes())
}

/// Albums that match, best first, at most `limit`.
pub async fn albums(
    db: &PgPool,
    query: &Query,
    scope: &[Uuid],
    limit: i64,
) -> sqlx::Result<Vec<Uuid>> {
    let (words, prefixes) = words(query);
    sqlx::query_scalar!(
        r#"WITH words AS (
               SELECT n, regexp_replace(search_text(w), '[^[:alnum:]]+', '', 'g') AS w, p
               FROM unnest($1::text[], $2::bool[]) WITH ORDINALITY AS x(w, p, n)
           ), q AS (
               -- One row per word, numbered.
               SELECT n, w, quote_literal(w)::tsquery AS exact,
                      (quote_literal(w) || CASE WHEN p THEN ':*' ELSE '' END)::tsquery AS prefix
               FROM words WHERE w <> ''
           )
           SELECT a.id AS "id!"
           FROM albums a
           JOIN q ON to_tsvector('simple', search_text(a.title || ' ' || a.description)) @@ q.prefix
                  OR q.w <% search_text(a.title || ' ' || a.description)
           WHERE a.id = ANY($4)
           GROUP BY a.id
           HAVING count(*) = (SELECT count(*) FROM q)
           ORDER BY min(CASE
                        WHEN to_tsvector('simple', search_text(a.title || ' ' || a.description)) @@ q.exact THEN 3
                        WHEN to_tsvector('simple', search_text(a.title || ' ' || a.description)) @@ q.prefix THEN 2
                        ELSE 1
                    END) DESC,
                    word_similarity(search_text($3), search_text(a.title || ' ' || a.description)) DESC,
                    coalesce(a.event_date, a.created_at::date) DESC, a.id
           LIMIT $5"#,
        &words,
        &prefixes,
        query.text(),
        scope,
        limit,
    )
    .fetch_all(db)
    .await
}

/// A photo or video that matches.
pub struct Hit {
    pub id: Uuid,
    pub short_id: String,
    pub kind: String,
    pub title: String,
    pub duration_ms: Option<i32>,
    pub album_slug: String,
}

/// Photos and videos that match, best first, and how many there are.
pub async fn photos(
    db: &PgPool,
    query: &Query,
    scope: &[Uuid],
    site_policy: &MetadataPolicy,
    automatic_tags: bool,
    offset: i64,
    limit: i64,
) -> sqlx::Result<(Vec<Hit>, i64)> {
    let (words, prefixes) = words(query);
    let rows = sqlx::query!(
        r#"WITH words AS (
               SELECT n, regexp_replace(search_text(w), '[^[:alnum:]]+', '', 'g') AS w, p
               FROM unnest($1::text[], $2::bool[]) WITH ORDINALITY AS x(w, p, n)
           ), q AS (
               -- One row per word, numbered.
               SELECT n, w, quote_literal(w)::tsquery AS exact,
                      (quote_literal(w) || CASE WHEN p THEN ':*' ELSE '' END)::tsquery AS prefix
               FROM words WHERE w <> ''
           ), tag_hits AS (
               SELECT t.id, t.kind, q.n,
                      CASE WHEN to_tsvector('simple', search_text(t.name)) @@ q.exact THEN 3
                           WHEN to_tsvector('simple', search_text(t.name)) @@ q.prefix THEN 2
                           ELSE 1 END AS rank
               FROM tags t
               JOIN q ON to_tsvector('simple', search_text(t.name)) @@ q.prefix
                      OR q.w <% search_text(t.name)
           ), category_hits AS (
               SELECT c.id, q.n,
                      CASE WHEN to_tsvector('simple', search_text(cn.names)) @@ q.exact THEN 3
                           WHEN to_tsvector('simple', search_text(cn.names)) @@ q.prefix THEN 2
                           ELSE 1 END AS rank
               FROM categories c
               CROSS JOIN LATERAL (SELECT string_agg(value, ' ') AS names FROM jsonb_each_text(c.names)) cn
               JOIN q ON to_tsvector('simple', search_text(cn.names)) @@ q.prefix
                      OR q.w <% search_text(cn.names)
           ), hits AS (
               -- Which word matched which photo, and how well.
               SELECT m.id, q.n,
                      CASE WHEN to_tsvector('simple', search_text(m.title || ' ' || m.description)) @@ q.exact THEN 3
                           WHEN to_tsvector('simple', search_text(m.title || ' ' || m.description)) @@ q.prefix THEN 2
                           ELSE 1 END AS rank
               FROM media_items m
               JOIN q ON to_tsvector('simple', search_text(m.title || ' ' || m.description)) @@ q.prefix
                      OR q.w <% search_text(m.title || ' ' || m.description)
               WHERE m.album_id = ANY($3)
               UNION ALL
               -- Camera and lens tags only where the album's policy shows them.
               SELECT mt.item_id, th.n, th.rank
               FROM tag_hits th
               JOIN media_item_tags mt ON mt.tag_id = th.id
               JOIN media_items m ON m.id = mt.item_id JOIN albums a ON a.id = m.album_id
               WHERE m.album_id = ANY($3)
                 AND (th.kind = 'manual' OR ($4 AND coalesce(a.effective_metadata_shown, $5) ? th.kind))
               UNION ALL
               SELECT m.id, ch.n, ch.rank
               FROM media_items m JOIN albums a ON a.id = m.album_id
               JOIN category_hits ch ON ch.id = coalesce(m.category_id,
                   CASE WHEN m.category_none THEN NULL ELSE a.default_category_id END)
               WHERE m.album_id = ANY($3)
           ), per_word AS (
               SELECT id, n, max(rank) AS rank FROM hits GROUP BY id, n
           ), best AS (
               -- Every word matched somewhere; the weakest word sets the tier.
               SELECT id, min(rank) AS rank FROM per_word GROUP BY id
               HAVING count(*) = (SELECT count(*) FROM q)
           )
           SELECT m.id, m.short_id, m.kind, m.title, m.duration_ms, a.slug AS album_slug,
                  count(*) OVER () AS "total!"
           FROM best b JOIN media_items m ON m.id = b.id JOIN albums a ON a.id = m.album_id
           WHERE m.trashed_at IS NULL AND m.processed_at IS NOT NULL AND m.hidden_at IS NULL
           ORDER BY b.rank DESC, m.captured_at DESC NULLS LAST, m.created_at DESC, m.id
           OFFSET $6 LIMIT $7"#,
        &words,
        &prefixes,
        scope,
        automatic_tags,
        crate::tags::policy_json(site_policy),
        offset,
        limit,
    )
    .fetch_all(db)
    .await?;
    let total = rows.first().map_or(0, |r| r.total);
    Ok((
        rows.into_iter()
            .map(|r| Hit {
                id: r.id,
                short_id: r.short_id,
                kind: r.kind,
                title: r.title,
                duration_ms: r.duration_ms,
                album_slug: r.album_slug,
            })
            .collect(),
        total,
    ))
}

#[cfg(test)]
mod tests;
