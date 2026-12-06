//! Imports from other systems, whatever the source: their state, the jobs
//! they hold while paused, and the statistics the settings show. The
//! Chevereto import (`crate::chevereto`) is the only source so far.
//!
//! Two jobs do the work, for every source: `import_check` reads the source
//! and writes the report; `import_run` brings the files over. Both take the
//! import's ID and hand over to the importer the import's `source` names.
//! Failures go into the import's row for the settings to show, not retried:
//! an admin runs the check again or resumes.
//!
//! An import runs in the worker, so it doesn't depend on anyone's session.
//! Pausing stops copying and holds the queued processing and encoding jobs of
//! the import's files (jobs already running finish); resuming releases them
//! and continues copying where it stopped. Stopping ends copying; files
//! already copied are still processed, so nothing stays half done.

use serde::Serialize;
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

/// Checks the source and writes the report.
pub const CHECK: &str = "import_check";
/// Brings the source's files over.
pub const RUN: &str = "import_run";

fn import_id(ctx: &crate::jobs::JobContext) -> anyhow::Result<Uuid> {
    use anyhow::Context;
    Ok(ctx
        .payload
        .get("import")
        .and_then(serde_json::Value::as_str)
        .context("the job has no import")?
        .parse()?)
}

async fn source(db: &PgPool, import: Uuid) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar!("SELECT source FROM imports WHERE id = $1", import)
        .fetch_optional(db)
        .await
}

async fn fail(db: &PgPool, import: Uuid, error: &anyhow::Error) -> anyhow::Result<()> {
    sqlx::query!(
        "UPDATE imports SET state = 'failed', error = $2, paused_at = NULL WHERE id = $1",
        import,
        format!("{error:#}"),
    )
    .execute(db)
    .await?;
    release(db, import).await?;
    Ok(())
}

/// The `import_check` job.
pub async fn check(
    ctx: crate::jobs::JobContext,
    media: std::sync::Arc<crate::media::process::MediaContext>,
) -> anyhow::Result<()> {
    let import = import_id(&ctx)?;
    let Some(source) = source(&ctx.db, import).await? else {
        return Ok(()); // Deleted meanwhile.
    };
    let result = match source.as_str() {
        "chevereto" => crate::chevereto::job::check(&ctx, &media, import).await,
        other => Err(anyhow::anyhow!("no importer for the source {other:?}")),
    };
    match result {
        Ok(()) => Ok(()),
        Err(error) => fail(&ctx.db, import, &error).await,
    }
}

/// The `import_run` job: brings every file over until done, paused or
/// stopped. A resumed import starts again from the top; what is there is
/// skipped.
pub async fn run(
    ctx: crate::jobs::JobContext,
    media: std::sync::Arc<crate::media::process::MediaContext>,
) -> anyhow::Result<()> {
    let import = import_id(&ctx)?;
    let Some(source) = source(&ctx.db, import).await? else {
        return Ok(());
    };
    // Files left out last time get another try, and are counted afresh.
    sqlx::query!(
        "UPDATE imports SET skipped = '[]', failed = '[]', items_already = 0
         WHERE id = $1 AND state = 'running'",
        import
    )
    .execute(&ctx.db)
    .await?;
    let result = match source.as_str() {
        "chevereto" => crate::chevereto::job::run(&ctx, &media, import).await,
        other => Err(anyhow::anyhow!("no importer for the source {other:?}")),
    };
    match result {
        Ok(false) => {
            sqlx::query!(
                "UPDATE imports SET state = 'copied', copy_finished_at = now()
                 WHERE id = $1 AND state = 'running'",
                import
            )
            .execute(&ctx.db)
            .await?;
            refresh_finished(&ctx.db, import).await?;
            Ok(())
        }
        // Paused or stopped: the admin's action set the state.
        Ok(true) => Ok(()),
        Err(error) => fail(&ctx.db, import, &error).await,
    }
}

/// Job kinds that process an import's files.
const PROCESSING_KINDS: &[&str] = &[
    crate::uploads::accept::PROCESS_MEDIA,
    crate::media::encode::ENCODE_VIDEO,
];

/// Holds the queued processing jobs of a paused import's files.
pub async fn hold(db: impl PgExecutor<'_>, import: Uuid) -> sqlx::Result<u64> {
    let kinds: Vec<String> = PROCESSING_KINDS.iter().map(|k| (*k).to_owned()).collect();
    let result = sqlx::query!(
        "UPDATE jobs SET status = 'held', updated_at = now()
         WHERE status = 'queued' AND kind = ANY($2)
           AND payload->>'item' IN (SELECT item_id::text FROM import_items WHERE import_id = $1)",
        import,
        &kinds,
    )
    .execute(db)
    .await?;
    Ok(result.rows_affected())
}

/// Releases the held jobs of an import's files.
pub async fn release(db: impl PgExecutor<'_>, import: Uuid) -> sqlx::Result<u64> {
    let result = sqlx::query!(
        "UPDATE jobs SET status = 'queued', run_after = now(), updated_at = now()
         WHERE status = 'held'
           AND payload->>'item' IN (SELECT item_id::text FROM import_items WHERE import_id = $1)",
        import,
    )
    .execute(db)
    .await?;
    Ok(result.rows_affected())
}

/// Whether a new job for `item` must wait: its import is paused.
pub async fn paused_for(db: impl PgExecutor<'_>, item: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM import_items ii JOIN imports i ON i.id = ii.import_id
                          WHERE ii.item_id = $1 AND i.state = 'paused') AS "paused!""#,
        item
    )
    .fetch_one(db)
    .await
}

/// Records how long the first processing of an imported file took.
pub async fn record_processing(db: &PgPool, item: Uuid, ms: u128) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE import_items SET processing_ms = $2, processed_at = now()
         WHERE item_id = $1 AND processed_at IS NULL",
        item,
        i32::try_from(ms).unwrap_or(i32::MAX),
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Records how long the first encode of an imported video took.
pub async fn record_encoding(db: &PgPool, item: Uuid, ms: u128) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE import_items SET encoding_ms = $2, encoded_at = now()
         WHERE item_id = $1 AND encoded_at IS NULL",
        item,
        i32::try_from(ms).unwrap_or(i32::MAX),
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Marks a copied import finished once none of its files waits for a job.
/// The finishing time is when the last file was done, whenever this runs.
pub async fn refresh_finished(db: &PgPool, import: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE imports i SET state = 'finished',
             finished_at = greatest(i.copy_finished_at,
                                    (SELECT max(greatest(processed_at, encoded_at)) FROM import_items
                                     WHERE import_id = i.id))
         WHERE i.id = $1 AND i.state = 'copied'
           AND NOT EXISTS (SELECT 1 FROM jobs j
                           WHERE j.status IN ('queued', 'running', 'held')
                             AND j.payload->>'item' IN (SELECT item_id::text FROM import_items
                                                        WHERE import_id = i.id))",
        import,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Time totals of one kind of file.
#[derive(Debug, Serialize, ToSchema, Default)]
pub struct KindStats {
    /// Files copied in.
    pub copied: i64,
    /// Files processed (sizes made; for videos: poster made).
    pub processed: i64,
    /// Time the worker spent on these files as it passed: from the first
    /// processing start to the last finish (for videos, encoding included),
    /// pauses left out, in seconds. Jobs that ran side by side count once.
    pub wall_seconds: f64,
    /// That time per file: what the import took per file, in seconds.
    pub per_file_seconds: Option<f64>,
    /// Processing times of all files added up, in seconds. Larger than
    /// `wall_seconds` when jobs ran side by side.
    pub processing_seconds: f64,
    /// How long processing one file took on average, in seconds.
    pub average_seconds: Option<f64>,
    /// Videos: encoded for streaming, and the summed encoding time.
    pub encoded: i64,
    pub encoding_seconds: f64,
}

/// A file left out, with the reason.
#[derive(Debug, Serialize, serde::Deserialize, ToSchema)]
pub struct Issue {
    /// Its ID in the other system.
    pub id: u32,
    pub name: String,
    pub reason: String,
}

/// An imported unlisted album and its new secret link.
#[derive(Debug, Serialize, ToSchema)]
pub struct UnlistedAlbum {
    pub title: String,
    /// The page path with the secret, `/a/{slug}~{secret}`.
    pub path: String,
}

/// An import as the settings show it.
#[derive(Debug, Serialize, ToSchema)]
pub struct ImportStatus {
    pub id: Uuid,
    pub source: String,
    /// `checking`, `ready`, `blocked`, `running`, `paused`, `copied`,
    /// `finished`, `stopped` or `failed`.
    pub state: String,
    /// The check's report.
    pub report: Option<String>,
    pub error: Option<String>,
    pub items_total: i32,
    pub items_already: i32,
    pub skipped: Vec<Issue>,
    pub failed: Vec<Issue>,
    /// Processing jobs that failed for good.
    pub processing_failed: i64,
    #[serde(with = "time::serde::rfc3339::option")]
    pub started_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    /// Time the import has run so far, pauses left out, in seconds.
    pub active_seconds: f64,
    /// Time spent copying, in seconds.
    pub copy_seconds: f64,
    pub photos: KindStats,
    pub videos: KindStats,
    /// Remaining time at the pace so far, in seconds; while running.
    pub remaining_seconds: Option<f64>,
    /// Unlisted albums from this source, with their new links: old links to
    /// them answer 404, so their people need the new ones.
    pub unlisted: Vec<UnlistedAlbum>,
}

fn parse_time(text: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).ok()
}

/// Seconds from `start` to `end`, without the parts of `pauses` within.
pub fn span_without_pauses(
    start: OffsetDateTime,
    end: OffsetDateTime,
    pauses: &[(OffsetDateTime, OffsetDateTime)],
) -> f64 {
    if end <= start {
        return 0.0;
    }
    let paused: f64 = pauses
        .iter()
        .map(|&(a, b)| {
            let (a, b) = (a.max(start), b.min(end));
            if b > a { (b - a).as_seconds_f64() } else { 0.0 }
        })
        .sum();
    ((end - start).as_seconds_f64() - paused).max(0.0)
}

/// The newest import, if any.
pub async fn latest(db: &PgPool) -> sqlx::Result<Option<ImportStatus>> {
    let Some(row) = sqlx::query!(
        r#"SELECT id, source, state, report, error, items_total, items_already, skipped, failed,
                  started_at, finished_at, copy_finished_at, paused_at, paused_seconds, pauses,
                  extract(epoch FROM (coalesce(finished_at, paused_at, now()) - started_at))::float8
                      AS "elapsed?"
           FROM imports ORDER BY created_at DESC LIMIT 1"#
    )
    .fetch_optional(db)
    .await?
    else {
        return Ok(None);
    };
    if row.state == "copied" {
        refresh_finished(db, row.id).await?;
        if sqlx::query_scalar!("SELECT state FROM imports WHERE id = $1", row.id)
            .fetch_one(db)
            .await?
            != "copied"
        {
            return Box::pin(latest(db)).await;
        }
    }
    let kinds = sqlx::query!(
        r#"SELECT kind, count(*) AS "copied!", count(processed_at) AS "processed!",
                  coalesce(sum(processing_ms), 0)::float8 / 1000 AS "processing!",
                  count(encoded_at) AS "encoded!",
                  coalesce(sum(encoding_ms), 0)::float8 / 1000 AS "encoding!",
                  coalesce(sum(copy_ms), 0)::float8 / 1000 AS "copy!",
                  min(processed_at - make_interval(secs => processing_ms / 1000.0)) AS span_start,
                  max(greatest(processed_at, encoded_at)) AS span_end
           FROM import_items WHERE import_id = $1 GROUP BY kind"#,
        row.id
    )
    .fetch_all(db)
    .await?;
    let unlisted = sqlx::query!(
        r#"SELECT a.title, a.slug, a.secret AS "secret!" FROM albums a
           JOIN imported_albums i ON i.album_id = a.id
           WHERE i.source = $1 AND a.visibility = 'unlisted' AND a.secret IS NOT NULL
             AND a.trashed_at IS NULL
           ORDER BY a.title"#,
        row.source
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| UnlistedAlbum {
        title: r.title,
        path: format!("/a/{}~{}", r.slug, r.secret),
    })
    .collect();
    let processing_failed = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM jobs
           WHERE status = 'failed'
             AND payload->>'item' IN (SELECT item_id::text FROM import_items WHERE import_id = $1)"#,
        row.id
    )
    .fetch_one(db)
    .await?;

    // Pauses as (start, end); a pause still going on ends now.
    let mut pauses: Vec<(OffsetDateTime, OffsetDateTime)> =
        serde_json::from_value::<Vec<(String, String)>>(row.pauses.clone())
            .unwrap_or_default()
            .iter()
            .filter_map(|(a, b)| Some((parse_time(a)?, parse_time(b)?)))
            .collect();
    if let Some(since) = row.paused_at {
        pauses.push((since, OffsetDateTime::now_utc()));
    }
    let mut photos = KindStats::default();
    let mut videos = KindStats::default();
    let mut copy_seconds = 0.0;
    for k in kinds {
        let stats = if k.kind == "video" {
            &mut videos
        } else {
            &mut photos
        };
        let wall = match (k.span_start, k.span_end) {
            (Some(start), Some(end)) => span_without_pauses(start, end, &pauses),
            _ => 0.0,
        };
        let done = if k.kind == "video" {
            k.encoded
        } else {
            k.processed
        };
        *stats = KindStats {
            copied: k.copied,
            processed: k.processed,
            wall_seconds: wall,
            per_file_seconds: (done > 0).then(|| wall / done as f64),
            processing_seconds: k.processing,
            average_seconds: (k.processed > 0).then(|| k.processing / k.processed as f64),
            encoded: k.encoded,
            encoding_seconds: k.encoding,
        };
        copy_seconds += k.copy;
    }
    let active_seconds = (row.elapsed.unwrap_or(0.0) - row.paused_seconds).max(0.0);
    // The pace so far: files done per second of active time.
    let done = (photos.processed + videos.encoded) as f64;
    let total = f64::from(row.items_total - row.items_already).max(0.0);
    let remaining_seconds = (matches!(row.state.as_str(), "running" | "copied") && done > 0.0)
        .then(|| (total - done).max(0.0) * active_seconds / done);
    Ok(Some(ImportStatus {
        id: row.id,
        source: row.source,
        state: row.state,
        report: row.report,
        error: row.error,
        items_total: row.items_total,
        items_already: row.items_already,
        skipped: serde_json::from_value(row.skipped).unwrap_or_default(),
        failed: serde_json::from_value(row.failed).unwrap_or_default(),
        processing_failed,
        started_at: row.started_at,
        finished_at: row.finished_at,
        active_seconds,
        copy_seconds,
        photos,
        videos,
        remaining_seconds,
        unlisted,
    }))
}
