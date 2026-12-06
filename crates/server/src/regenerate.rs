//! Regenerating derivatives (#44): after sizes, quality or copyright change,
//! existing photos and videos catch up without being uploaded again.
//!
//! Admins start a run for one photo or video, an album (with the albums in
//! it), or the whole instance, in the settings or with
//! `leafshutter regenerate`. Each item gets a `regenerate_media` job at low
//! priority, so new uploads go first; the run's ID in the payloads gives its
//! progress.
//!
//! The job is the processing job run again (see
//! [`crate::media::process`]): it makes every derivative from the original
//! as a new generation, which is part of every media URL, so caches load the
//! new files; old files go only once the new ones exist, so photos never
//! show as missing. Downloads made from derivatives go with the old
//! generation and are made again on request. Videos also get a new encode,
//! at the same low priority; the old renditions play until it is complete.
//! The originals are the only input, so a run also repairs derivatives lost
//! from storage.

use std::sync::Arc;

use anyhow::Context;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::jobs::JobContext;
use crate::media::process::MediaContext;

pub const REGENERATE_MEDIA: &str = "regenerate_media";

/// Below the default of 0, so new uploads and everything else go first.
pub const PRIORITY: i16 = -10;

/// What a run covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Instance,
    /// An album and every album in it.
    Album(Uuid),
    Item(Uuid),
}

/// A run and how far it is.
#[derive(Debug, Clone)]
pub struct Run {
    pub id: Uuid,
    pub scope: &'static str,
    pub album_id: Option<Uuid>,
    pub item_id: Option<Uuid>,
    pub total: i32,
    /// Jobs still queued or running.
    pub waiting: i64,
    /// Jobs out of attempts.
    pub failed: i64,
    pub created_at: OffsetDateTime,
}

impl Run {
    pub fn done(&self) -> i64 {
        (i64::from(self.total) - self.waiting - self.failed).max(0)
    }

    pub fn finished(&self) -> bool {
        self.waiting == 0
    }
}

/// Starts a run: queues a job for every photo and video it covers that
/// isn't in the trash and has no regeneration queued already.
pub async fn start(db: &PgPool, scope: Scope, by: Option<Uuid>) -> anyhow::Result<Run> {
    let id = crate::db::new_id();
    let (name, album, item) = match scope {
        Scope::Instance => ("instance", None, None),
        Scope::Album(album) => ("album", Some(album), None),
        Scope::Item(item) => ("item", None, Some(item)),
    };
    let mut tx = db.begin().await?;
    let items: Vec<Uuid> = sqlx::query_scalar!(
        r#"WITH RECURSIVE down AS (
               SELECT id FROM albums WHERE id = $2
               UNION ALL
               SELECT c.id FROM albums c JOIN down ON c.parent_id = down.id
           )
           SELECT m.id FROM media_items m
           WHERE m.trashed_at IS NULL
             AND ($1 = 'instance'
                  OR ($1 = 'album' AND m.album_id IN (SELECT id FROM down))
                  OR ($1 = 'item' AND m.id = $3))
             AND NOT EXISTS (SELECT 1 FROM jobs j
                             WHERE j.kind = $4 AND j.payload->>'item' = m.id::text
                               AND j.status IN ('queued', 'running'))
           ORDER BY m.created_at DESC, m.id"#,
        name,
        album,
        item,
        REGENERATE_MEDIA,
    )
    .fetch_all(&mut *tx)
    .await?;
    let total = i32::try_from(items.len())?;
    sqlx::query!(
        "INSERT INTO regenerations (id, scope, album_id, item_id, total, started_by)
         VALUES ($1, $2, $3, $4, $5, $6)",
        id,
        name,
        album,
        item,
        total,
        by,
    )
    .execute(&mut *tx)
    .await?;
    let job_ids: Vec<Uuid> = items.iter().map(|_| crate::db::new_id()).collect();
    let payloads: Vec<Value> = items
        .iter()
        .map(|item| json!({ "item": item, "run": id }))
        .collect();
    sqlx::query!(
        "INSERT INTO jobs (id, kind, payload, priority)
         SELECT j, $3, p, $4 FROM unnest($1::uuid[], $2::jsonb[]) AS x(j, p)",
        &job_ids,
        &payloads,
        REGENERATE_MEDIA,
        PRIORITY,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    tracing::info!(run = %id, scope = name, total, "regeneration started");
    run(db, id).await?.context("the new run is gone")
}

struct RunRow {
    id: Uuid,
    scope: String,
    album_id: Option<Uuid>,
    item_id: Option<Uuid>,
    total: i32,
    waiting: i64,
    failed: i64,
    created_at: OffsetDateTime,
}

impl From<RunRow> for Run {
    fn from(r: RunRow) -> Self {
        Self {
            id: r.id,
            scope: match r.scope.as_str() {
                "album" => "album",
                "item" => "item",
                _ => "instance",
            },
            album_id: r.album_id,
            item_id: r.item_id,
            total: r.total,
            waiting: r.waiting,
            failed: r.failed,
            created_at: r.created_at,
        }
    }
}

/// The most recent runs, newest first.
pub async fn recent(db: &PgPool, limit: i64) -> sqlx::Result<Vec<Run>> {
    let rows = sqlx::query_as!(
        RunRow,
        r#"SELECT r.id, r.scope, r.album_id, r.item_id, r.total, r.created_at,
                  (SELECT count(*) FROM jobs j WHERE j.kind = $2 AND j.payload->>'run' = r.id::text
                     AND j.status IN ('queued', 'running', 'held')) AS "waiting!",
                  (SELECT count(*) FROM jobs j WHERE j.kind = $2 AND j.payload->>'run' = r.id::text
                     AND j.status = 'failed') AS "failed!"
           FROM regenerations r
           ORDER BY r.created_at DESC, r.id
           LIMIT $1"#,
        limit,
        REGENERATE_MEDIA,
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// One run.
pub async fn run(db: &PgPool, id: Uuid) -> sqlx::Result<Option<Run>> {
    let row = sqlx::query_as!(
        RunRow,
        r#"SELECT r.id, r.scope, r.album_id, r.item_id, r.total, r.created_at,
                  (SELECT count(*) FROM jobs j WHERE j.kind = $2 AND j.payload->>'run' = r.id::text
                     AND j.status IN ('queued', 'running', 'held')) AS "waiting!",
                  (SELECT count(*) FROM jobs j WHERE j.kind = $2 AND j.payload->>'run' = r.id::text
                     AND j.status = 'failed') AS "failed!"
           FROM regenerations r WHERE r.id = $1"#,
        id,
        REGENERATE_MEDIA,
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(Into::into))
}

/// The `regenerate_media` job: processing again, then a new encode for
/// videos.
pub async fn job(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let db = ctx.db.clone();
    let item: Uuid = ctx
        .payload
        .get("item")
        .and_then(Value::as_str)
        .context("the job has no item")?
        .parse()?;
    crate::media::process::process(ctx, media).await?;
    let video = sqlx::query_scalar!(
        "SELECT kind = 'video' FROM media_items WHERE id = $1 AND processed_at IS NOT NULL",
        item
    )
    .fetch_optional(&db)
    .await?
    .flatten()
    .unwrap_or(false);
    if video {
        crate::media::encode::queue_again(&db, item, PRIORITY).await?;
    }
    Ok(())
}

/// What the command line or the API names: an album by slug or short ID,
/// a photo by short ID.
pub async fn resolve(
    db: &PgPool,
    album: Option<&str>,
    photo: Option<&str>,
) -> anyhow::Result<Option<Scope>> {
    if let Some(album) = album {
        let id = sqlx::query_scalar!(
            "SELECT id FROM albums WHERE (slug = $1 OR short_id = $1) AND trashed_at IS NULL",
            album
        )
        .fetch_optional(db)
        .await?;
        return Ok(id.map(Scope::Album));
    }
    if let Some(photo) = photo {
        let id = sqlx::query_scalar!(
            "SELECT id FROM media_items WHERE short_id = $1 AND trashed_at IS NULL",
            photo
        )
        .fetch_optional(db)
        .await?;
        return Ok(id.map(Scope::Item));
    }
    Ok(Some(Scope::Instance))
}

/// `leafshutter regenerate`.
pub async fn command(args: &crate::config::Regenerate) -> anyhow::Result<()> {
    let db = crate::db::connect(&args.database.database_url).await?;
    let scope = resolve(&db, args.album.as_deref(), args.photo.as_deref())
        .await?
        .context(if args.album.is_some() {
            "no album has this slug or ID"
        } else {
            "no photo or video has this ID"
        })?;
    let run = start(&db, scope, None).await?;
    if run.total == 0 {
        println!("Nothing to regenerate: no photos or videos, or all of them are queued already.");
    } else {
        println!(
            "Queued {} photos and videos for regeneration. The worker makes them at low \
             priority; Settings → Status shows the progress.",
            run.total
        );
    }
    db.close().await;
    Ok(())
}

#[cfg(test)]
mod tests;
