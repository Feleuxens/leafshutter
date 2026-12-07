//! Making downloads ahead of time (setting `downloads.prepare`), so the
//! downloads that take real work start at once when a visitor asks.
//!
//! Which downloads: the full-size JPEG of HEIC photos (decoding, gain-map
//! conversion), the web size of HDR photos (an adapted SDR image and gain
//! map) and photo originals (the check decodes every pixel twice). Video
//! downloads are a remux or a metadata edit and stay on request.
//!
//! When, by mode:
//!
//! - `on_request`: never ahead; the first visitor waits.
//! - `after_upload`: a photo's downloads are queued when it is processed,
//!   replaced, regenerated or cleaned of metadata, and an album's when it
//!   starts offering downloads, changes what it shows, or moves; all albums'
//!   when the site's defaults change.
//! - `nightly`: every night at `downloads.prepare_time` in the site's time
//!   zone, everything missing. The run is a job held until that time; it
//!   queues the next night's run when it finishes.
//!
//! Only albums that offer a download get it made. Files are made by the
//! same code as on request, under their own job kind with a lower priority,
//! so a backlog never delays a visitor's own request. Whatever is missing is
//! still made on request.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use anyhow::Context;
use leafshutter_core::metadata::MetadataPolicy;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Kind, key_for, offers, payload, ready};
use crate::albums::AlbumRow;
use crate::jobs::JobContext;
use crate::jobs::queue::{self, NewJob};
use crate::settings::{
    DOWNLOAD_PREPARATION, DOWNLOAD_PREPARATION_TIME, METADATA_SHOWN, SITE_TIME_ZONE, Settings,
};

/// Makes one download ahead of time: payload as for `prepare_download`.
pub const PREPARE_AHEAD: &str = "prepare_download_ahead";
/// Queues the downloads of an album (`{"album": id}`), of all albums
/// (`{"all": true}`), or the nightly run (`{"night": true}`).
pub const SWEEP: &str = "prepare_downloads";

/// Background jobs give way to visitors' requests.
const PRIORITY: i16 = -1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    OnRequest,
    AfterUpload,
    Nightly,
}

impl Mode {
    pub fn parse(value: &str) -> Self {
        match value {
            "after_upload" => Self::AfterUpload,
            "nightly" => Self::Nightly,
            _ => Self::OnRequest,
        }
    }
}

pub async fn mode(settings: &Settings) -> anyhow::Result<Mode> {
    Ok(Mode::parse(&settings.get(&DOWNLOAD_PREPARATION).await?))
}

/// What changed, for [`changed`].
#[derive(Debug, Clone, Copy)]
pub enum Scope {
    /// One photo's files are new.
    Item(Uuid),
    /// An album, and the albums in it, offer or show something else.
    Album(Uuid),
    /// The site's defaults changed.
    All,
}

/// Queues the work a change makes necessary, in `after_upload` mode. Never
/// fails the change itself: problems are logged, and the files are made on
/// request.
pub async fn changed(db: &PgPool, settings: &Settings, scope: Scope) {
    let result = async {
        if mode(settings).await? != Mode::AfterUpload {
            return Ok(());
        }
        match scope {
            Scope::Item(item) => {
                queue_item(db, settings, item, &mut HashMap::new()).await?;
            }
            Scope::Album(album) => queue_sweep(db, json!({ "album": album })).await?,
            Scope::All => queue_sweep(db, json!({ "all": true })).await?,
        }
        anyhow::Ok(())
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(
            error = format!("{error:#}"),
            ?scope,
            "cannot queue downloads ahead"
        );
    }
}

/// Queues a sweep unless the same one waits already.
async fn queue_sweep(db: &PgPool, payload: Value) -> sqlx::Result<()> {
    let waiting = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM jobs WHERE kind = $1 AND payload = $2
                          AND status = 'queued') AS "waiting!""#,
        SWEEP,
        payload
    )
    .fetch_one(db)
    .await?;
    if !waiting {
        queue::enqueue(db, &sweep(payload)).await?;
    }
    Ok(())
}

fn sweep(payload: Value) -> NewJob {
    NewJob {
        priority: PRIORITY,
        ..NewJob::new(SWEEP, payload)
    }
}

/// Whether a download takes real work to make.
fn takes_work(kind: Kind, item_kind: &str, hdr: bool) -> bool {
    match kind {
        Kind::Jpeg => true,
        Kind::Web => item_kind == "image" && hdr,
        Kind::Original => item_kind == "image",
    }
}

/// An album as the queueing needs it: what it offers and shows.
struct Album {
    downloads: String,
    policy: MetadataPolicy,
}

async fn album<'a>(
    db: &PgPool,
    settings: &Settings,
    id: Uuid,
    cache: &'a mut HashMap<Uuid, Option<Album>>,
) -> anyhow::Result<Option<&'a Album>> {
    let entry = match cache.entry(id) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => {
            let row: Option<AlbumRow> = crate::albums::by_id(db, id).await?;
            let default = settings.get(&METADATA_SHOWN).await?;
            entry.insert(row.map(|row| Album {
                policy: row.metadata_policy(&default),
                downloads: row.downloads,
            }))
        }
    };
    Ok(entry.as_ref())
}

/// Queues the downloads of a photo that take work and aren't made yet.
/// Returns how many jobs it queued.
async fn queue_item(
    db: &PgPool,
    settings: &Settings,
    item: Uuid,
    albums: &mut HashMap<Uuid, Option<Album>>,
) -> anyhow::Result<usize> {
    let Some(row) = sqlx::query!(
        r#"SELECT m.kind, m.album_id AS "album_id!", (m.hdr_format IS NOT NULL AND m.hdr_enabled) AS "hdr!"
           FROM media_items m JOIN albums a ON a.id = m.album_id
           WHERE m.id = $1 AND m.processed_at IS NOT NULL AND m.trashed_at IS NULL
             AND m.hidden_at IS NULL AND NOT a.effective_trashed"#,
        item
    )
    .fetch_optional(db)
    .await?
    else {
        // Gone, hidden, not processed or without an album (only its owner
        // sees it): nothing to prepare ahead.
        return Ok(0);
    };
    let Some(album) = album(db, settings, row.album_id, albums).await? else {
        return Ok(0);
    };
    let mut queued = 0;
    for offer in offers(db, item, &album.downloads).await? {
        if !takes_work(offer.kind, &row.kind, row.hdr) {
            continue;
        }
        let key = key_for(offer.kind, &album.policy);
        if ready(db, item, offer.kind, &key).await?.is_some() {
            continue;
        }
        if queue_once(db, payload(item, offer.kind, &album.policy)).await? {
            queued += 1;
        }
    }
    Ok(queued)
}

/// Queues a background job unless one for the same file is queued, runs
/// or failed (a failed one stays in the admin overview; a visitor's request
/// still tries again).
async fn queue_once(db: &PgPool, payload: Value) -> sqlx::Result<bool> {
    let exists = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM jobs WHERE kind = ANY($1) AND payload = $2
                          AND status IN ('queued', 'running', 'failed')) AS "exists!""#,
        &[super::PREPARE_DOWNLOAD.to_owned(), PREPARE_AHEAD.to_owned()],
        payload
    )
    .fetch_one(db)
    .await?;
    if !exists {
        queue::enqueue(
            db,
            &NewJob {
                priority: PRIORITY,
                ..NewJob::new(PREPARE_AHEAD, payload)
            },
        )
        .await?;
    }
    Ok(!exists)
}

/// The `prepare_downloads` job: queues the downloads of the photos it names.
pub async fn sweep_job(ctx: JobContext, settings: Settings) -> anyhow::Result<()> {
    let night = ctx.payload.get("night").and_then(Value::as_bool) == Some(true);
    let album: Option<Uuid> = ctx
        .payload
        .get("album")
        .and_then(Value::as_str)
        .map(str::parse)
        .transpose()
        .context("the job names no album")?;
    // The nightly run only runs in nightly mode; a run left from before the
    // mode changed does nothing.
    let wanted = match mode(&settings).await? {
        Mode::Nightly => night,
        Mode::AfterUpload => !night,
        Mode::OnRequest => false,
    };
    if wanted {
        let items = sqlx::query_scalar!(
            r#"WITH RECURSIVE tree AS (
                   SELECT id FROM albums WHERE id = $1
                   UNION ALL
                   SELECT a.id FROM albums a JOIN tree t ON a.parent_id = t.id
               )
               SELECT m.id FROM media_items m JOIN albums a ON a.id = m.album_id
               WHERE m.kind = 'image' AND m.processed_at IS NOT NULL AND m.trashed_at IS NULL
                 AND m.hidden_at IS NULL AND NOT a.effective_trashed
                 AND album_downloads(a.downloads) <> 'off'
                 AND ($1::uuid IS NULL OR m.album_id IN (SELECT id FROM tree))
               ORDER BY m.album_id, m.id"#,
            album
        )
        .fetch_all(&ctx.db)
        .await?;
        let mut albums = HashMap::new();
        let mut queued = 0;
        for (index, item) in items.iter().enumerate() {
            queued += queue_item(&ctx.db, &settings, *item, &mut albums).await?;
            if index % 100 == 0 {
                #[allow(clippy::cast_precision_loss)]
                ctx.set_progress(index as f32 / items.len() as f32).await?;
            }
        }
        tracing::info!(
            photos = items.len(),
            queued,
            night,
            ?album,
            "downloads queued ahead"
        );
    }
    if night {
        schedule_night(&ctx.db, &settings).await?;
    }
    Ok(())
}

/// Queues the next nightly run in nightly mode, and removes a waiting one
/// otherwise. Run when the worker starts and when the mode, the time or the
/// site's time zone changes.
pub async fn schedule_night(db: &PgPool, settings: &Settings) -> anyhow::Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query!(
        "DELETE FROM jobs WHERE kind = $1 AND status = 'queued' AND payload ? 'night'",
        SWEEP
    )
    .execute(&mut *tx)
    .await?;
    if mode(settings).await? == Mode::Nightly {
        let time = settings.get(&DOWNLOAD_PREPARATION_TIME).await?;
        let (hour, minute) = leafshutter_core::schedule::parse_time_of_day(&time)
            .context("the nightly time isn't a time of day")?;
        let zone = settings.get(&SITE_TIME_ZONE).await?;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let at = leafshutter_core::schedule::next_daily(now, &zone, hour, minute);
        let at = time::OffsetDateTime::from_unix_timestamp(at)?;
        queue::enqueue(&mut *tx, &sweep(json!({ "night": true })).at(at)).await?;
        tracing::info!(%at, "nightly download run scheduled");
    }
    tx.commit().await?;
    Ok(())
}

/// Settings whose change needs the nightly run scheduled again.
pub fn moves_the_night(key: &str) -> bool {
    [
        DOWNLOAD_PREPARATION.key,
        DOWNLOAD_PREPARATION_TIME.key,
        SITE_TIME_ZONE.key,
    ]
    .contains(&key)
}

/// Settings whose change can make new downloads necessary everywhere.
pub fn changes_all_downloads(key: &str) -> bool {
    [
        DOWNLOAD_PREPARATION.key,
        crate::settings::DOWNLOADS_DEFAULT.key,
        METADATA_SHOWN.key,
    ]
    .contains(&key)
}

#[cfg(test)]
mod tests;
