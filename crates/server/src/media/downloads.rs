//! Downloads (#56): what visitors may download, made on the first request
//! and kept.
//!
//! An album allows nothing, the web size, or full resolution:
//! - **Original** (full resolution): the original's image data unchanged,
//!   with every metadata field the album's policy hides removed by
//!   `exiftool` (see `leafshutter_core::metadata::removal::download_runs`),
//!   checked like a removal: same pixels, colour profile and gain map. Kept
//!   per policy, so a changed policy makes a new file.
//! - **JPEG** (full resolution, HEIC and HEIF only): a full-size JPEG,
//!   which carries only colour profile, HDR data and copyright, like every
//!   derivative. HDR photos get the adapted SDR image and gain map of
//!   [`super::hdr::adapted`].
//! - **Web size**: photos, the largest derivative as a JPEG; HDR photos get
//!   the adapted version at that size. Videos, the largest rendition up to
//!   1080p as one MP4, remuxed from its segments without re-encoding.
//!
//! Files are made by the `prepare_download` job, in the worker, and stored
//! as `media_files` with role `download`. They belong to an item version:
//! replacing a photo or removing metadata from it drops them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use leafshutter_core::metadata::MetadataPolicy;
use leafshutter_core::metadata::removal::{download_key, download_runs, needs_apple_maker_notes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::process::{MediaContext, read_metadata};
use super::tools::{self, Run, arg};
use crate::jobs::JobContext;
use crate::storage::{LOCAL_TARGET, Storage};

pub mod ahead;

pub const PREPARE_DOWNLOAD: &str = "prepare_download";

/// What a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The original, with hidden metadata removed.
    Original,
    /// A full-size JPEG of a HEIC or HEIF photo.
    Jpeg,
    /// The web size.
    Web,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Jpeg => "jpeg",
            Self::Web => "web",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Original, Self::Jpeg, Self::Web]
            .into_iter()
            .find(|k| k.as_str() == value)
    }
}

/// The key a download is stored under: the shown fields for originals; one
/// fixed key for files that carry only colour, HDR data and copyright.
pub fn key_for(kind: Kind, policy: &MetadataPolicy) -> String {
    match kind {
        Kind::Original => download_key(policy),
        Kind::Jpeg | Kind::Web => "derivative".to_owned(),
    }
}

/// What a download offers, for the download menu.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct Offer {
    pub kind: Kind,
    /// The file format: `jpeg`, `heif`, `png`, `mp4`, `mov` and so on.
    pub format: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
}

/// Formats whose originals exiftool can't write.
fn unwritable(format: &str) -> bool {
    matches!(format, "mkv" | "webm")
}

/// The downloads an item offers under its album's setting, without two
/// that would give the same picture.
pub async fn offers(db: &sqlx::PgPool, item: Uuid, setting: &str) -> sqlx::Result<Vec<Offer>> {
    if setting == "off" {
        return Ok(vec![]);
    }
    let row = sqlx::query!(
        r#"SELECT m.kind, f.format, f.width, f.height
           FROM media_items m
           JOIN media_files f ON f.item_id = m.id AND f.role = 'original' AND f.item_version = m.version
           WHERE m.id = $1 AND m.processed_at IS NOT NULL"#,
        item
    )
    .fetch_optional(db)
    .await?;
    let Some(row) = row else { return Ok(vec![]) };
    let web = if row.kind == "video" {
        web_rendition(db, item).await?.map(|r| (r.width, r.height))
    } else {
        sqlx::query!(
            r#"SELECT f.width AS "width!", f.height AS "height!" FROM media_files f
               JOIN media_items m ON m.id = f.item_id
               WHERE f.item_id = $1 AND f.role = 'derivative' AND f.format = 'jpeg' AND NOT f.is_hdr
                 AND f.size ~ '^[0-9]+$' AND f.item_version = m.version AND f.generation = m.generation
                 AND f.width IS NOT NULL AND f.height IS NOT NULL
               ORDER BY f.width * f.height DESC LIMIT 1"#,
            item
        )
        .fetch_optional(db)
        .await?
        .map(|r| (r.width, r.height))
    };
    let mut out = Vec::new();
    let same_size = |w: Option<(i32, i32)>| w == row.width.zip(row.height);
    if setting == "full" {
        if !unwritable(&row.format) {
            out.push(Offer {
                kind: Kind::Original,
                format: row.format.clone(),
                width: row.width,
                height: row.height,
            });
        }
        if row.kind == "image" && row.format == "heif" {
            out.push(Offer {
                kind: Kind::Jpeg,
                format: "jpeg".into(),
                width: row.width,
                height: row.height,
            });
        }
    }
    if let Some((width, height)) = web {
        // A web size as large as a full-size JPEG on offer adds nothing.
        let duplicate = setting == "full"
            && row.kind == "image"
            && (row.format == "jpeg" || row.format == "heif")
            && same_size(Some((width, height)));
        if !duplicate {
            out.push(Offer {
                kind: Kind::Web,
                format: if row.kind == "video" { "mp4" } else { "jpeg" }.into(),
                width: Some(width),
                height: Some(height),
            });
        }
    }
    Ok(out)
}

/// A stored file ready for download.
pub struct Ready {
    pub id: Uuid,
    pub storage_path: String,
    pub byte_size: i64,
    pub format: String,
}

/// The file for a download, if it is made.
pub async fn ready(
    db: &sqlx::PgPool,
    item: Uuid,
    kind: Kind,
    key: &str,
) -> sqlx::Result<Option<Ready>> {
    // Web size of an SDR photo: the largest derivative as it is.
    if kind == Kind::Web {
        let sdr = sqlx::query_scalar!(
            r#"SELECT (kind = 'image' AND (hdr_format IS NULL OR NOT hdr_enabled)) AS "sdr!"
               FROM media_items WHERE id = $1"#,
            item
        )
        .fetch_one(db)
        .await?;
        if sdr {
            return sqlx::query_as!(
                Ready,
                r#"SELECT f.id, f.storage_path, f.byte_size, f.format FROM media_files f
                   JOIN media_items m ON m.id = f.item_id
                   WHERE f.item_id = $1 AND f.role = 'derivative' AND f.format = 'jpeg'
                     AND NOT f.is_hdr AND f.size ~ '^[0-9]+$'
                     AND f.item_version = m.version AND f.generation = m.generation
                   ORDER BY f.width * f.height DESC NULLS LAST LIMIT 1"#,
                item
            )
            .fetch_optional(db)
            .await;
        }
    }
    sqlx::query_as!(
        Ready,
        r#"SELECT f.id, f.storage_path, f.byte_size, f.format FROM media_files f
           JOIN media_items m ON m.id = f.item_id
           WHERE f.item_id = $1 AND f.role = 'download' AND f.size = $2 AND f.download_key = $3
             AND f.item_version = m.version"#,
        item,
        kind.as_str(),
        key
    )
    .fetch_optional(db)
    .await
}

/// What a download job is asked to make.
pub(crate) fn payload(item: Uuid, kind: Kind, policy: &MetadataPolicy) -> Value {
    json!({ "item": item, "kind": kind.as_str(), "policy": policy })
}

/// Where a download that isn't ready stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requested {
    /// The worker makes it, or will.
    Preparing,
    /// Its job ran out of attempts, for example because the file would lose
    /// HDR data. It stays failed until an admin tries the job again or
    /// discards it in the overview; asking again doesn't queue another.
    Failed,
}

/// Queues the job that makes a download, unless one is queued or running,
/// or failed.
pub async fn request(
    db: &sqlx::PgPool,
    item: Uuid,
    kind: Kind,
    policy: &MetadataPolicy,
) -> sqlx::Result<Requested> {
    let payload = payload(item, kind, policy);
    // A queued or running job counts before a failed one. A background job
    // counts only while it runs: a queued one may wait behind many others.
    let status = sqlx::query_scalar!(
        "SELECT status FROM jobs
         WHERE payload = $2
           AND ((kind = $1 AND status IN ('queued', 'running', 'failed'))
                OR (kind = $3 AND status = 'running'))
         ORDER BY status = 'failed' LIMIT 1",
        PREPARE_DOWNLOAD,
        payload,
        ahead::PREPARE_AHEAD,
    )
    .fetch_optional(db)
    .await?;
    match status.as_deref() {
        Some("failed") => Ok(Requested::Failed),
        Some(_) => Ok(Requested::Preparing),
        None => {
            crate::jobs::queue::enqueue(
                db,
                &crate::jobs::queue::NewJob::new(PREPARE_DOWNLOAD, payload),
            )
            .await?;
            Ok(Requested::Preparing)
        }
    }
}

#[derive(Debug, Deserialize)]
struct Payload {
    item: Uuid,
    kind: Kind,
    policy: MetadataPolicy,
}

struct Original {
    kind: String,
    version: i32,
    generation: i32,
    storage_path: String,
    format: String,
}

/// The `prepare_download` job.
pub async fn job(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let payload: Payload =
        serde_json::from_value(ctx.payload.clone()).context("a download job without its fields")?;
    make(&ctx.db, &media, payload.item, payload.kind, &payload.policy).await?;
    ctx.set_progress(1.0).await?;
    Ok(())
}

/// The file for a download, made now if it isn't yet; `None` for items
/// deleted or not processed yet. Only in the worker: it runs the tools.
pub async fn make(
    db: &sqlx::PgPool,
    media: &MediaContext,
    item: Uuid,
    kind: Kind,
    policy: &MetadataPolicy,
) -> anyhow::Result<Option<Ready>> {
    let Some(original) = sqlx::query_as!(
        Original,
        r#"SELECT m.kind, m.version, m.generation, f.storage_path, f.format
           FROM media_items m
           JOIN media_files f ON f.item_id = m.id AND f.role = 'original' AND f.item_version = m.version
           WHERE m.id = $1 AND m.processed_at IS NOT NULL"#,
        item
    )
    .fetch_optional(db)
    .await?
    else {
        return Ok(None); // Deleted, or not processed yet.
    };
    let key = key_for(kind, policy);
    if let Some(file) = ready(db, item, kind, &key).await? {
        return Ok(Some(file));
    }
    let limits = media.limits.get();
    let workdir = tempfile::Builder::new()
        .prefix("leafshutter-download-")
        .tempdir()?;
    let input = media.storage.path(&original.storage_path)?;
    let made = match (kind, original.kind.as_str()) {
        (Kind::Original, _) => {
            filtered_original(&limits, &input, &original, policy, workdir.path()).await?
        }
        (Kind::Jpeg | Kind::Web, "image") => {
            let size = if kind == Kind::Web {
                Some(largest_size(db, item).await?)
            } else {
                None
            };
            jpeg(db, media, item, &input, size, workdir.path()).await?
        }
        (Kind::Web, "video") => video_web(db, media, item, workdir.path()).await?,
        (Kind::Jpeg, _) => anyhow::bail!("only photos have a JPEG download"),
        (Kind::Web, other) => anyhow::bail!("unknown kind of item: {other}"),
    };
    store(db, &media.storage, item, &original, kind, &key, &made).await?;
    Ok(ready(db, item, kind, &key).await?)
}

/// About how many bytes a download will have, before it is made: the
/// original's size for originals and full-size JPEGs, the largest
/// derivative's for web-size photos, the rendition's segments for web-size
/// videos. For refusing archives that would be too large before building
/// them.
pub async fn estimate(
    db: &sqlx::PgPool,
    item: Uuid,
    kind: Kind,
    policy: &MetadataPolicy,
) -> sqlx::Result<i64> {
    if let Some(file) = ready(db, item, kind, &key_for(kind, policy)).await? {
        return Ok(file.byte_size);
    }
    let video = sqlx::query_scalar!("SELECT kind = 'video' FROM media_items WHERE id = $1", item)
        .fetch_optional(db)
        .await?
        .flatten()
        .unwrap_or(false);
    let bytes = match (kind, video) {
        (Kind::Web, true) => match web_rendition(db, item).await? {
            Some(rendition) => {
                sqlx::query_scalar!(
                    r#"SELECT coalesce(sum(f.byte_size), 0)::bigint AS "bytes!" FROM media_files f
                       JOIN media_items m ON m.id = f.item_id
                       WHERE f.item_id = $1 AND f.item_version = m.version AND f.generation = $2
                         AND (f.name = $3 || '/init.mp4' OR f.name LIKE $3 || '/seg-%')"#,
                    item,
                    rendition.generation,
                    rendition.prefix,
                )
                .fetch_one(db)
                .await?
            }
            None => 0,
        },
        (Kind::Web, false) => sqlx::query_scalar!(
            r#"SELECT f.byte_size FROM media_files f JOIN media_items m ON m.id = f.item_id
               WHERE f.item_id = $1 AND f.role = 'derivative' AND f.format = 'jpeg' AND NOT f.is_hdr
                 AND f.size ~ '^[0-9]+$' AND f.item_version = m.version AND f.generation = m.generation
               ORDER BY f.width * f.height DESC NULLS LAST LIMIT 1"#,
            item
        )
        .fetch_optional(db)
        .await?
        .unwrap_or(0),
        (Kind::Original | Kind::Jpeg, _) => sqlx::query_scalar!(
            r#"SELECT f.byte_size FROM media_files f JOIN media_items m ON m.id = f.item_id
               WHERE f.item_id = $1 AND f.role = 'original' AND f.item_version = m.version"#,
            item
        )
        .fetch_optional(db)
        .await?
        .unwrap_or(0),
    };
    Ok(bytes)
}

/// A made file and its format.
struct Made {
    path: PathBuf,
    format: String,
}

/// The original without the fields the policy hides, checked to show the
/// same picture.
async fn filtered_original(
    limits: &tools::Limits,
    input: &Path,
    original: &Original,
    policy: &MetadataPolicy,
    workdir: &Path,
) -> anyhow::Result<Made> {
    anyhow::ensure!(
        !unwritable(&original.format),
        "MKV and WebM originals can't be offered for download"
    );
    let copy = workdir.join(format!("download.{}", original.format));
    std::fs::copy(input, &copy)?;
    let before = read_metadata(limits, input, workdir).await?;
    let video = original.kind == "video";
    for mut args in download_runs(policy, needs_apple_maker_notes(&before), video) {
        args.extend(
            [
                "-q",
                "-q",
                "-overwrite_original",
                "-api",
                "largefilesupport=1",
            ]
            .map(str::to_owned),
        );
        args.push(arg(&copy));
        tools::run(
            limits,
            Run {
                program: "exiftool",
                args,
                read: vec![],
                write: workdir,
            },
        )
        .await?;
    }
    let after = read_metadata(limits, &copy, workdir).await?;
    super::removal::Check { limits, workdir }
        .unchanged(&original.kind, input, &copy, &before, &after)
        .await
        .context("the download would show another picture than the original")?;
    Ok(Made {
        path: copy,
        format: original.format.clone(),
    })
}

/// The long edge of the largest derivative size of an item.
async fn largest_size(db: &sqlx::PgPool, item: Uuid) -> anyhow::Result<u32> {
    let size = sqlx::query_scalar!(
        r#"SELECT greatest(f.width, f.height) AS "edge!" FROM media_files f
           JOIN media_items m ON m.id = f.item_id
           WHERE f.item_id = $1 AND f.role = 'derivative' AND f.format = 'jpeg' AND NOT f.is_hdr
             AND f.size ~ '^[0-9]+$' AND f.item_version = m.version AND f.generation = m.generation
             AND f.width IS NOT NULL AND f.height IS NOT NULL
           ORDER BY 1 DESC LIMIT 1"#,
        item
    )
    .fetch_optional(db)
    .await?
    .context("the photo has no derivatives yet")?;
    Ok(u32::try_from(size)?)
}

/// A JPEG of the photo at `size` (its long edge) or full size: only colour
/// profile, HDR data and copyright. HDR photos get the adapted SDR image
/// and gain map.
async fn jpeg(
    db: &sqlx::PgPool,
    media: &MediaContext,
    item: Uuid,
    input: &Path,
    size: Option<u32>,
    workdir: &Path,
) -> anyhow::Result<Made> {
    let limits = media.limits.get();
    let raw = read_metadata(&limits, input, workdir).await?;
    let hdr_enabled =
        sqlx::query_scalar!("SELECT hdr_enabled FROM media_items WHERE id = $1", item)
            .fetch_one(db)
            .await?;
    let hdr = if hdr_enabled {
        super::hdr::prepare(&limits, input, workdir, &raw).await?
    } else {
        None
    };
    let source = hdr.as_ref().map_or(input, |h| h.sdr.as_path());
    let (width, height) = tools::dimensions(&limits, input, workdir).await?;
    let long_edge = u32::try_from(width.max(height))?;
    let colour = hdr.as_ref().and_then(|h| h.sdr_colour).unwrap_or_else(|| {
        super::derivatives::colour_for(
            leafshutter_core::metadata::normalize(&raw)
                .color_profile
                .as_deref(),
        )
    });
    let quality = media.settings.get(&crate::settings::QUALITY_JPEG).await?;
    let resized = super::derivatives::resized(
        &limits,
        source,
        workdir,
        size.unwrap_or(long_edge).min(long_edge),
        colour,
    )
    .await?;
    let sdr = workdir.join("download-sdr.jpg");
    tools::vips(
        &limits,
        &[
            "copy",
            &arg(&resized),
            &format!(
                "{}[Q={quality},keep=icc,optimize_coding,interlace]",
                arg(&sdr)
            ),
        ],
        input,
        workdir,
    )
    .await?;
    let out = match &hdr {
        Some(hdr) => super::hdr::adapted(&limits, hdr, &sdr, quality, workdir).await?,
        None => sdr,
    };
    let copyright =
        super::copyright::for_item(db, &media.settings, media.public_url.as_deref(), item).await?;
    super::copyright::write(&limits, &copyright, std::slice::from_ref(&out), workdir).await?;
    Ok(Made {
        path: out,
        format: "jpeg".into(),
    })
}

/// A video rendition: its directory name and size.
struct Rendition {
    prefix: String,
    width: i32,
    height: i32,
    generation: i32,
}

/// The largest SDR rendition up to 1080 lines (or the smallest, if all are
/// larger) of the newest complete set. Downloads never carry HDR video.
async fn web_rendition(db: &sqlx::PgPool, item: Uuid) -> sqlx::Result<Option<Rendition>> {
    let rows = sqlx::query!(
        r#"SELECT f.name AS "name!", f.width AS "width!", f.height AS "height!", f.generation
           FROM media_files f JOIN media_items m ON m.id = f.item_id
           WHERE f.item_id = $1 AND f.role = 'playlist' AND f.item_version = m.version
             AND f.name LIKE '%/index.m3u8' AND NOT f.is_hdr
             AND f.width IS NOT NULL AND f.height IS NOT NULL
             AND f.generation = (SELECT max(g.generation) FROM media_files g
                                 WHERE g.item_id = $1 AND g.name = 'master.m3u8'
                                   AND g.item_version = m.version)"#,
        item
    )
    .fetch_all(db)
    .await?;
    let mut renditions: Vec<Rendition> = rows
        .into_iter()
        .map(|r| Rendition {
            prefix: r.name.trim_end_matches("/index.m3u8").to_owned(),
            width: r.width,
            height: r.height,
            generation: r.generation,
        })
        .collect();
    renditions.sort_by_key(|r| r.width.min(r.height));
    let fitting = renditions
        .iter()
        .rposition(|r| r.width.min(r.height) <= 1080)
        .unwrap_or(0);
    Ok((!renditions.is_empty()).then(|| renditions.swap_remove(fitting)))
}

/// The web-size video: the rendition's init segment and segments joined,
/// then remuxed into one MP4 that starts playing before it is complete.
async fn video_web(
    db: &sqlx::PgPool,
    media: &MediaContext,
    item: Uuid,
    workdir: &Path,
) -> anyhow::Result<Made> {
    let rendition = web_rendition(db, item)
        .await?
        .context("the video has no renditions yet")?;
    let files = sqlx::query!(
        r#"SELECT name AS "name!", storage_path FROM media_files f
           JOIN media_items m ON m.id = f.item_id
           WHERE f.item_id = $1 AND f.item_version = m.version AND f.generation = $2
             AND (f.name = $3 || '/init.mp4' OR f.name LIKE $3 || '/seg-%')
           ORDER BY f.name"#,
        item,
        rendition.generation,
        rendition.prefix,
    )
    .fetch_all(db)
    .await?;
    let joined = workdir.join("joined.mp4");
    {
        use std::io::Write;
        let mut out = std::fs::File::create(&joined)?;
        // init.mp4 sorts before seg-00000.m4s.
        for file in &files {
            let mut input = std::fs::File::open(media.storage.path(&file.storage_path)?)?;
            std::io::copy(&mut input, &mut out)?;
        }
        out.flush()?;
    }
    let out = workdir.join("download.mp4");
    tools::run(
        &media.limits.get(),
        Run {
            program: "ffmpeg",
            args: [
                "-nostdin",
                "-v",
                "error",
                "-f",
                "mov",
                "-i",
                &arg(&joined),
                "-map",
                "0",
                "-c",
                "copy",
                "-map_metadata",
                "-1",
                "-movflags",
                "+faststart",
                "-f",
                "mp4",
                &arg(&out),
            ]
            .map(str::to_owned)
            .to_vec(),
            read: vec![],
            write: workdir,
        },
    )
    .await?;
    Ok(Made {
        path: out,
        format: "mp4".into(),
    })
}

/// Stores a made download, replacing earlier ones of the same kind.
async fn store(
    db: &sqlx::PgPool,
    storage: &Storage,
    item: Uuid,
    original: &Original,
    kind: Kind,
    key: &str,
    made: &Made,
) -> anyhow::Result<()> {
    let relative = Storage::random_path(&made.format);
    storage.put(&made.path, &relative)?;
    let bytes = i64::try_from(std::fs::metadata(&made.path)?.len())?;
    let old = sqlx::query!(
        "SELECT id, storage_path FROM media_files WHERE item_id = $1 AND role = 'download' AND size = $2",
        item,
        kind.as_str()
    )
    .fetch_all(db)
    .await?;
    let mut tx = db.begin().await?;
    let ids: Vec<Uuid> = old.iter().map(|o| o.id).collect();
    sqlx::query!("DELETE FROM media_files WHERE id = ANY($1)", &ids)
        .execute(&mut *tx)
        .await?;
    sqlx::query!(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, size, format,
                                  byte_size, storage_target_id, storage_path, download_key)
         VALUES ($1, $2, 'download', $3, $4, $5, $6, $7, $8, $9, $10)",
        crate::db::new_id(),
        item,
        original.version,
        original.generation,
        kind.as_str(),
        made.format,
        bytes,
        LOCAL_TARGET,
        relative,
        key,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    for file in old {
        storage.delete(&file.storage_path)?;
    }
    Ok(())
}

/// Text for a file name: without characters file systems refuse, and with
/// single spaces.
pub fn clean_name(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A readable file name: album and photo title, without characters file
/// systems refuse.
pub fn file_name(album: &str, title: &str, short_id: &str, format: &str) -> String {
    let name = clean_name(title);
    let base = format!(
        "{} - {}",
        clean_name(album),
        if name.is_empty() { short_id } else { &name }
    );
    let base: String = base.chars().take(120).collect();
    let extension = match format {
        "jpeg" => "jpg",
        "heif" => "heic",
        "tiff" => "tif",
        other => other,
    };
    format!("{}.{extension}", base.trim())
}

/// A `Content-Disposition` value that every browser reads: a plain ASCII
/// name, and the real one encoded.
pub fn disposition(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .filter(|c| *c != '"' && *c != '\\')
        .collect();
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

#[cfg(test)]
pub(crate) mod tests;
