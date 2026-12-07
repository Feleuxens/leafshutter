//! Album archives (#57): all downloads of an album in one ZIP file.
//!
//! An archive holds exactly what single downloads give under the album's
//! setting: the web size, or with full resolution the original without the
//! metadata the album hides (the web size for originals that can't be
//! offered, such as MKV videos). Videos are included at the same choice,
//! unless the album leaves them out. Only the album's own photos and
//! videos, not those of the albums inside it. Entries are stored as they
//! are (photos and videos are compressed already) and carry no times.
//!
//! A visitor's request starts the `build_archive` job, which makes the
//! missing downloads (see [`crate::media::downloads`]) and writes the ZIP.
//! The archive is reused while its content key matches: a hash of
//! everything that decides what is inside. When the album changes, the key
//! changes, the old archive is no longer served, and the worker deletes it,
//! as it deletes archives nobody downloaded within the expiry
//! (`downloads.archive_expiry_hours`). Archives above
//! `downloads.archive_max_mb` are refused.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use leafshutter_core::metadata::MetadataPolicy;
use leafshutter_core::metadata::removal::download_key;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use crate::albums::AlbumRow;
use crate::jobs::JobContext;
use crate::media::downloads::{self, Kind};
use crate::media::process::MediaContext;
use crate::storage::{LOCAL_TARGET, Storage};

pub const BUILD_ARCHIVE: &str = "build_archive";

/// Building archives that started longer ago than this are given up.
const STUCK_HOURS: i32 = 24;

/// One file in an archive.
#[derive(Debug, Clone)]
pub struct Entry {
    pub item: Uuid,
    pub short_id: String,
    pub title: String,
    pub kind: Kind,
}

/// What an album's archive holds right now.
#[derive(Debug, Clone)]
pub struct Content {
    pub key: String,
    pub entries: Vec<Entry>,
    pub policy: MetadataPolicy,
}

/// The archive's content under the album's current settings.
pub async fn content(
    db: &PgPool,
    album: &AlbumRow,
    site_policy: &MetadataPolicy,
) -> anyhow::Result<Content> {
    let policy = album.metadata_policy(site_policy);
    let rows = sqlx::query!(
        r#"SELECT m.id, m.short_id, m.kind, m.title, m.version, m.generation
           FROM media_items m JOIN media_item_order o ON o.item_id = m.id AND o.album_id = $1
           WHERE m.album_id = $1 AND m.processed_at IS NOT NULL AND m.hidden_at IS NULL
           ORDER BY o.position"#,
        album.id
    )
    .fetch_all(db)
    .await?;
    let mut entries = Vec::new();
    let mut described = Vec::new();
    if album.downloads != "off" {
        for row in rows {
            if row.kind == "video" && !album.archive_videos {
                continue;
            }
            let offers = downloads::offers(db, row.id, &album.downloads).await?;
            let offered = |kind: Kind| offers.iter().any(|o| o.kind == kind);
            let kind = if album.downloads == "full" && offered(Kind::Original) {
                Kind::Original
            } else if offered(Kind::Web) {
                Kind::Web
            } else {
                continue;
            };
            described.push(json!([
                row.id,
                row.version,
                row.generation,
                kind.as_str(),
                row.title,
                row.short_id
            ]));
            entries.push(Entry {
                item: row.id,
                short_id: row.short_id,
                title: row.title,
                kind,
            });
        }
    }
    let description = json!({
        "downloads": album.downloads,
        "videos": album.archive_videos,
        "metadata": download_key(&policy),
        "title": album.title,
        "entries": described,
    });
    let key = Sha256::digest(description.to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(Content {
        key,
        entries,
        policy,
    })
}

/// An archive as stored.
#[derive(Debug, Clone)]
pub struct Archive {
    pub id: Uuid,
    pub state: String,
    pub progress: f32,
    pub item_count: i32,
    pub byte_size: Option<i64>,
    pub storage_path: Option<String>,
}

/// The album's archive for `key`, if there is one.
pub async fn find(db: &PgPool, album: Uuid, key: &str) -> sqlx::Result<Option<Archive>> {
    sqlx::query_as!(
        Archive,
        "SELECT id, state, progress, item_count, byte_size, storage_path
         FROM album_archives WHERE album_id = $1 AND content_key = $2",
        album,
        key
    )
    .fetch_optional(db)
    .await
}

/// Marks an archive as asked for, which postpones its expiry.
pub async fn touch(db: &PgPool, id: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE album_archives SET last_requested_at = now() WHERE id = $1",
        id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Why an archive can't be requested.
#[derive(Debug)]
pub enum Refusal {
    /// Nothing to put in it.
    Empty,
    /// Larger than the limit, in megabytes.
    TooLarge { limit_mb: u32 },
}

/// The archive for the album's current content: the one there is, or a new
/// one queued for the worker.
pub async fn request(
    db: &PgPool,
    settings: &crate::settings::Settings,
    album: &AlbumRow,
    content: &Content,
) -> anyhow::Result<Result<Archive, Refusal>> {
    let limit_mb = settings
        .get(&crate::settings::ARCHIVE_MAX_MEGABYTES)
        .await?;
    if let Some(archive) = find(db, album.id, &content.key).await? {
        match archive.state.as_str() {
            "ready" | "building" => {
                touch(db, archive.id).await?;
                return Ok(Ok(archive));
            }
            "too_large" => return Ok(Err(Refusal::TooLarge { limit_mb })),
            // Failed: try again.
            _ => {
                sqlx::query!("DELETE FROM album_archives WHERE id = $1", archive.id)
                    .execute(db)
                    .await?;
            }
        }
    }
    if content.entries.is_empty() {
        return Ok(Err(Refusal::Empty));
    }
    let mut estimate = 0i64;
    for entry in &content.entries {
        estimate += downloads::estimate(db, entry.item, entry.kind, &content.policy).await?;
    }
    if estimate > limit_bytes(limit_mb) {
        return Ok(Err(Refusal::TooLarge { limit_mb }));
    }
    let id = crate::db::new_id();
    let mut tx = db.begin().await?;
    let inserted = sqlx::query!(
        "INSERT INTO album_archives (id, album_id, content_key, state, item_count)
         VALUES ($1, $2, $3, 'building', $4)
         ON CONFLICT (album_id, content_key) DO NOTHING",
        id,
        album.id,
        content.key,
        i32::try_from(content.entries.len())?,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 1 {
        crate::jobs::queue::enqueue(
            &mut *tx,
            &crate::jobs::queue::NewJob::new(BUILD_ARCHIVE, json!({ "archive": id })),
        )
        .await?;
    }
    tx.commit().await?;
    // Another request may have queued the same archive meanwhile.
    Ok(Ok(find(db, album.id, &content.key)
        .await?
        .context("the archive is gone")?))
}

fn limit_bytes(limit_mb: u32) -> i64 {
    i64::from(limit_mb) * 1024 * 1024
}

/// The archive's file name: the album's title.
pub fn file_name(album_title: &str) -> String {
    let name: String = downloads::clean_name(album_title)
        .chars()
        .take(120)
        .collect();
    let name = name.trim();
    format!("{}.zip", if name.is_empty() { "album" } else { name })
}

/// Names that are unique within the archive: a second "Race - Start.jpg"
/// becomes "Race - Start (2).jpg".
fn unique_name(taken: &mut std::collections::HashSet<String>, name: String) -> String {
    if taken.insert(name.to_lowercase()) {
        return name;
    }
    let (stem, extension) = name.rsplit_once('.').unwrap_or((&name, ""));
    (2..)
        .map(|n| format!("{stem} ({n}).{extension}"))
        .find(|candidate| taken.insert(candidate.to_lowercase()))
        .expect("some number is free")
}

async fn set_progress(ctx: &JobContext, archive: Uuid, progress: f32) -> anyhow::Result<()> {
    sqlx::query!(
        "UPDATE album_archives SET progress = $2 WHERE id = $1",
        archive,
        progress.clamp(0.0, 1.0)
    )
    .execute(&ctx.db)
    .await?;
    ctx.set_progress(progress).await?;
    Ok(())
}

async fn finish(db: &PgPool, archive: Uuid, state: &str, error: Option<&str>) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE album_archives SET state = $2, error = $3, finished_at = now() WHERE id = $1",
        archive,
        state,
        error,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The `build_archive` job.
pub async fn job(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let archive_id: Uuid = ctx
        .payload
        .get("archive")
        .and_then(Value::as_str)
        .context("the job has no archive")?
        .parse()?;
    let Some(row) = sqlx::query!(
        "SELECT album_id, content_key, state FROM album_archives WHERE id = $1",
        archive_id
    )
    .fetch_optional(&ctx.db)
    .await?
    else {
        return Ok(()); // Deleted meanwhile.
    };
    if row.state != "building" {
        return Ok(());
    }
    let Some(album) = crate::albums::by_id(&ctx.db, row.album_id).await? else {
        return Ok(());
    };
    let site_policy = media.settings.get(&crate::settings::METADATA_SHOWN).await?;
    let content = content(&ctx.db, &album, &site_policy).await?;
    if content.key != row.content_key {
        // The album changed since the request: the next request asks for
        // the new content.
        sqlx::query!("DELETE FROM album_archives WHERE id = $1", archive_id)
            .execute(&ctx.db)
            .await?;
        return Ok(());
    }
    let limit = limit_bytes(
        media
            .settings
            .get(&crate::settings::ARCHIVE_MAX_MEGABYTES)
            .await?,
    );

    let result = build(&ctx, &media, archive_id, &album, &content, limit).await;
    match result {
        Ok(Some((path, bytes))) => {
            sqlx::query!(
                "UPDATE album_archives SET state = 'ready', progress = 1, byte_size = $2,
                     storage_target_id = $3, storage_path = $4, error = NULL, finished_at = now()
                 WHERE id = $1",
                archive_id,
                bytes,
                LOCAL_TARGET,
                path,
            )
            .execute(&ctx.db)
            .await?;
            tracing::info!(archive = %archive_id, album = album.short_id, bytes, "album archive built");
            Ok(())
        }
        Ok(None) => {
            finish(&ctx.db, archive_id, "too_large", None).await?;
            Ok(())
        }
        Err(error) => {
            // The visitor sees it failed; asking again starts over.
            finish(&ctx.db, archive_id, "failed", Some(&format!("{error:#}"))).await?;
            Err(error)
        }
    }
}

/// Makes the downloads and writes the ZIP. Returns its storage path and
/// size, or `None` when it would be larger than `limit` bytes.
async fn build(
    ctx: &JobContext,
    media: &MediaContext,
    archive_id: Uuid,
    album: &AlbumRow,
    content: &Content,
    limit: i64,
) -> anyhow::Result<Option<(String, i64)>> {
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let mut taken = std::collections::HashSet::new();
    let mut total = 0i64;
    let count = content.entries.len();
    for (index, entry) in content.entries.iter().enumerate() {
        let Some(file) =
            downloads::make(&ctx.db, media, entry.item, entry.kind, &content.policy).await?
        else {
            continue; // Deleted meanwhile.
        };
        total += file.byte_size;
        if total > limit {
            return Ok(None);
        }
        let name = downloads::file_name(&album.title, &entry.title, &entry.short_id, &file.format);
        files.push((
            unique_name(&mut taken, name),
            media.storage.path(&file.storage_path)?,
        ));
        // Making the downloads is most of the work.
        #[allow(clippy::cast_precision_loss)]
        set_progress(ctx, archive_id, 0.9 * (index + 1) as f32 / count as f32).await?;
    }

    let workdir = tempfile::Builder::new()
        .prefix("leafshutter-archive-")
        .tempdir()?;
    let zip_path = workdir.path().join("archive.zip");
    let written = zip_path.clone();
    tokio::task::spawn_blocking(move || write_zip(&written, &files)).await??;
    let relative = Storage::random_path("zip");
    media.storage.put(&zip_path, &relative)?;
    let bytes = i64::try_from(std::fs::metadata(&zip_path)?.len())?;
    Ok(Some((relative, bytes)))
}

/// Writes the files into a ZIP, stored without compression and without
/// times (every entry carries the format's earliest date).
fn write_zip(path: &std::path::Path, files: &[(String, PathBuf)]) -> anyhow::Result<()> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let out = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut zip = zip::ZipWriter::new(out);
    for (name, source) in files {
        let size = std::fs::metadata(source)?.len();
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .large_file(size >= u64::from(u32::MAX))
            .unix_permissions(0o644);
        zip.start_file(name.as_str(), options)?;
        let mut input = std::fs::File::open(source)
            .with_context(|| format!("a download for {name} is missing from storage"))?;
        std::io::copy(&mut input, &mut zip)?;
    }
    zip.finish()?.flush()?;
    Ok(())
}

/// Deletes one archive: its file, then its row.
async fn delete(
    db: &PgPool,
    storage: &Storage,
    id: Uuid,
    path: Option<&str>,
) -> anyhow::Result<()> {
    if let Some(path) = path {
        storage.delete(path)?;
    }
    sqlx::query!("DELETE FROM album_archives WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}

/// Deletes every archive of `albums`, for purging photos and albums.
pub async fn delete_for_albums(
    db: &PgPool,
    storage: &Storage,
    albums: &[Uuid],
) -> anyhow::Result<usize> {
    let rows = sqlx::query!(
        "SELECT id, storage_path FROM album_archives WHERE album_id = ANY($1)",
        albums
    )
    .fetch_all(db)
    .await?;
    for row in &rows {
        delete(db, storage, row.id, row.storage_path.as_deref()).await?;
    }
    Ok(rows.len())
}

/// Deletes archives that are no longer served: expired (not asked for
/// within `expiry_hours`), outdated (the album changed, stopped allowing
/// downloads or went to the trash), refused or failed and not asked for
/// again, or stuck building. Run regularly by the worker.
pub async fn clean(
    db: &PgPool,
    storage: &Storage,
    settings: &crate::settings::Settings,
) -> anyhow::Result<usize> {
    let expiry = settings.get(&crate::settings::ARCHIVE_EXPIRY_HOURS).await?;
    let site_policy = settings.get(&crate::settings::METADATA_SHOWN).await?;
    let rows = sqlx::query!(
        r#"SELECT r.id, r.album_id, r.content_key, r.state, r.storage_path,
                  a.effective_trashed AS "trashed?",
                  (r.last_requested_at < now() - make_interval(hours => $1)) AS "expired!",
                  (r.state = 'building' AND r.created_at < now() - make_interval(hours => $2))
                      AS "stuck!"
           FROM album_archives r LEFT JOIN albums a ON a.id = r.album_id"#,
        i32::try_from(expiry).unwrap_or(i32::MAX),
        STUCK_HOURS,
    )
    .fetch_all(db)
    .await?;
    let mut deleted = 0;
    for row in rows {
        let outdated = if row.expired || row.stuck || row.trashed != Some(false) {
            true
        } else if row.state == "building" {
            false
        } else {
            match crate::albums::by_id(db, row.album_id).await? {
                Some(album) => content(db, &album, &site_policy).await?.key != row.content_key,
                None => true,
            }
        };
        if outdated {
            delete(db, storage, row.id, row.storage_path.as_deref()).await?;
            deleted += 1;
        }
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests;
