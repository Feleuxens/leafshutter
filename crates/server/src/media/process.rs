//! The `process_media` job: everything the worker does with a new upload.
//!
//! Every step that opens the file runs a tool in the sandbox. The steps so
//! far: check the pixel limit and that the image decodes, read all metadata
//! with exiftool, keep it privately, fill in what follows from it, find HDR
//! data, and make the derivatives (SDR, and gain-map versions for HDR
//! photos). Videos come later.

use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use leafshutter_core::capture;
use leafshutter_core::metadata::{Normalized, normalize, strip_storage_details};
use serde_json::Value;
use uuid::Uuid;

use super::tools::{self, Limits, Run};
use crate::jobs::JobContext;
use crate::storage::Storage;

/// What processing needs besides the database.
#[derive(Clone)]
pub struct MediaContext {
    pub storage: Storage,
    /// Tool limits; the worker updates them when the settings change.
    pub limits: super::tools::LiveLimits,
    pub settings: crate::settings::Settings,
    /// `LEAFSHUTTER_PUBLIC_URL`: the default copyright URL.
    pub public_url: Option<String>,
}

struct Item {
    kind: String,
    storage_path: String,
    version: i32,
    generation: i32,
}

pub async fn process(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let item_id: Uuid = ctx
        .payload
        .get("item")
        .and_then(Value::as_str)
        .context("the job has no item")?
        .parse()?;
    let item = sqlx::query_as!(
        Item,
        "SELECT m.kind, f.storage_path, m.version, m.generation FROM media_items m
         JOIN media_files f ON f.item_id = m.id AND f.role = 'original' AND f.item_version = m.version
         WHERE m.id = $1",
        item_id
    )
    .fetch_optional(&ctx.db)
    .await?;
    let Some(item) = item else {
        // Deleted before processing: nothing to do.
        return Ok(());
    };
    let input = media.storage.path(&item.storage_path)?;
    // A private, empty directory for the tools; removed afterwards.
    let workdir = tempfile::Builder::new()
        .prefix("leafshutter-job-")
        .tempdir()?;
    // The limits as they are when the job starts.
    let limits = media.limits.get();

    let mut dimensions = None;
    if item.kind == "image" {
        dimensions = Some(tools::check_pixels(&limits, &input, workdir.path()).await?);
        ctx.set_progress(0.2).await?;
        tools::check_decodes(&limits, &input, workdir.path()).await?;
    }
    ctx.set_progress(0.5).await?;

    let raw = read_metadata(&limits, &input, workdir.path()).await?;
    let normalized = normalize(&raw);
    save(&ctx, item_id, &raw, &normalized, dimensions).await?;
    set_capture_time(&ctx, &media, item_id, &normalized).await?;

    if let Some((width, height)) = dimensions {
        // A broken or unusual gain map costs the HDR version, not the photo.
        let hdr = match super::hdr::prepare(&limits, &input, workdir.path(), &raw).await {
            Ok(hdr) => hdr,
            Err(error) => {
                tracing::warn!(item = %item_id, "HDR data skipped: {error:#}");
                None
            }
        };
        if let Some(h) = &hdr {
            tracing::info!(item = %item_id, kind = h.kind.as_str(), headroom = h.headroom, "HDR photo");
        }
        ctx.set_progress(0.6).await?;
        sqlx::query!(
            "UPDATE media_items SET hdr_format = $2 WHERE id = $1",
            item_id,
            hdr.as_ref().map(|h| h.kind.as_str()),
        )
        .execute(&ctx.db)
        .await?;
        let colour = match &hdr {
            // libultrahdr's tone-mapped SDR image is Display P3.
            Some(h) if matches!(h.kind, super::hdr::Kind::Pq | super::hdr::Kind::Hlg) => {
                super::derivatives::Colour::Keep("Display P3")
            }
            _ => super::derivatives::colour_for(normalized.color_profile.as_deref()),
        };
        let plan = super::derivatives::Plan::from_settings(&media.settings).await?;
        let copyright = super::copyright::for_item(
            &ctx.db,
            &media.settings,
            media.public_url.as_deref(),
            item_id,
        )
        .await?;
        let long_edge = u32::try_from(width.max(height)).unwrap_or(u32::MAX);
        super::derivatives::generate(
            &ctx.db,
            &media.storage,
            &limits,
            &plan,
            item_id,
            item.version,
            item.generation,
            hdr.as_ref().map_or(input.as_path(), |h| h.sdr.as_path()),
            workdir.path(),
            long_edge,
            colour,
            hdr.as_ref(),
            &copyright,
        )
        .await?;
    }

    // Only now is the item complete.
    sqlx::query!(
        "UPDATE media_items SET processed_at = now() WHERE id = $1",
        item_id
    )
    .execute(&ctx.db)
    .await?;
    ctx.set_progress(1.0).await?;
    Ok(())
}

/// All metadata of a file as exiftool reports it: EXIF, XMP, IPTC, ICC,
/// maker notes and container tags, without details of the stored file.
pub async fn read_metadata(limits: &Limits, input: &Path, workdir: &Path) -> anyhow::Result<Value> {
    let out = tools::run(
        limits,
        Run {
            program: "exiftool",
            args: vec![
                "-json".into(),
                "-n".into(),
                "-G".into(),
                "-u".into(),
                "-api".into(),
                "largefilesupport=1".into(),
                input.display().to_string(),
            ],
            read: vec![input.to_owned()],
            write: workdir,
        },
    )
    .await?;
    let mut list: Vec<Value> = serde_json::from_slice(&out).context("exiftool returned no JSON")?;
    let mut raw = list.pop().context("exiftool returned nothing")?;
    let object = raw.as_object_mut().context("exiftool returned no object")?;
    strip_storage_details(object);
    Ok(raw)
}

async fn save(
    ctx: &JobContext,
    item_id: Uuid,
    raw: &Value,
    normalized: &Normalized,
    dimensions: Option<(u64, u64)>,
) -> anyhow::Result<()> {
    let (width, height) = match dimensions {
        Some((w, h)) => (i32::try_from(w).ok(), i32::try_from(h).ok()),
        None => (
            normalized.width.and_then(|w| i32::try_from(w).ok()),
            normalized.height.and_then(|h| i32::try_from(h).ok()),
        ),
    };
    let mut tx = ctx.db.begin().await?;
    crate::db::metadata::store(&mut *tx, item_id, raw, normalized).await?;
    sqlx::query!(
        "UPDATE media_files SET width = $2, height = $3, color_space = $4
         WHERE item_id = $1 AND role = 'original'",
        item_id,
        width,
        height,
        normalized.color_profile,
    )
    .execute(&mut *tx)
    .await?;
    // The file's creator and copyright are the photo's defaults; what the
    // photographer already set stays.
    sqlx::query!(
        "UPDATE media_items SET
             copyright_creator = coalesce(copyright_creator, $2),
             copyright_notice = coalesce(copyright_notice, $3),
             updated_at = now()
         WHERE id = $1",
        item_id,
        normalized.creator,
        normalized.copyright,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

struct Zones {
    upload_time_zone: Option<String>,
    album_time_zone: Option<String>,
    file_modified_at: Option<time::OffsetDateTime>,
    capture_time_source: Option<String>,
}

/// Sets when the photo was taken, from its metadata and the time zones that
/// apply (see `leafshutter_core::capture`). A time set by hand stays.
async fn set_capture_time(
    ctx: &JobContext,
    media: &MediaContext,
    item_id: Uuid,
    normalized: &Normalized,
) -> anyhow::Result<()> {
    let zones = sqlx::query_as!(
        Zones,
        "SELECT m.upload_time_zone, a.time_zone AS album_time_zone, m.file_modified_at, m.capture_time_source
         FROM media_items m JOIN albums a ON a.id = m.album_id WHERE m.id = $1",
        item_id
    )
    .fetch_one(&ctx.db)
    .await?;
    if zones.capture_time_source.as_deref() == Some("manual") {
        return Ok(());
    }
    let instance = media.settings.get(&crate::settings::SITE_TIME_ZONE).await?;
    let file_modified = zones
        .file_modified_at
        .map(|t| i64::try_from(t.unix_timestamp_nanos() / 1000).unwrap_or(i64::MAX));
    let capture = capture::capture_time(
        &normalized.time,
        file_modified,
        &capture::Zones {
            upload: zones.upload_time_zone.as_deref(),
            album: zones.album_time_zone.as_deref(),
            instance: &instance,
        },
    );
    let (at, offset, source, zone) = match capture {
        Some(c) => (
            Some(time::OffsetDateTime::from_unix_timestamp_nanos(
                i128::from(c.unix_micros) * 1000,
            )?),
            Some(i16::try_from(c.offset_seconds / 60)?),
            Some(c.time_source.as_str()),
            Some(c.zone_source.as_str()),
        ),
        None => (None, None, None, None),
    };
    sqlx::query!(
        "UPDATE media_items SET captured_at = $2, capture_offset_minutes = $3,
             capture_time_source = $4, capture_zone_source = $5, updated_at = now()
         WHERE id = $1",
        item_id,
        at,
        offset,
        source,
        zone,
    )
    .execute(&ctx.db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
