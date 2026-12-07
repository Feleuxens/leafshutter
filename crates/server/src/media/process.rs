//! The `process_media` job: everything the worker does with a new upload.
//!
//! Every step that opens the file runs a tool in the sandbox. The steps so
//! far: check the pixel limit and that the image decodes, read all metadata
//! with exiftool, keep it privately, fill in what follows from it, find HDR
//! data, and make the derivatives (SDR, and gain-map versions for HDR
//! photos). Videos: read their properties with ffprobe and reject those above
//! the limits, read metadata like a photo's, make the poster frame's
//! derivatives (see [`super::video`]), and queue the encode (see
//! [`super::encode`]).
//!
//! Running the job again on a processed item (a new poster moment, for
//! example) makes the derivatives as a new generation and deletes the old
//! one afterwards, so the item always has an image.
//!
//! When the uploader chose to remove metadata (`"remove"` in the payload),
//! that happens first, so the removed fields are never read into the
//! database (see [`super::removal`]).
//!
//! A replacement (`"replace"` in the payload, #35) is the item's file with
//! the role `replacement`. It goes through the same steps, and its
//! derivatives are made for the next version. Only when they are complete
//! does it become the original of that version, in one transaction with
//! the version, generation and checksum; then the previous original and its
//! derivatives are deleted. Until then visitors see the previous version.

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
    /// The Chevereto instance imports read, from the worker's environment.
    pub chevereto: crate::config::CheveretoSource,
}

/// A replacement waiting for processing, as the payload names it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Replacement {
    /// The `media_files` row of the replacement.
    pub file: Uuid,
    /// SHA-256 of the uploaded file, in hex: the item's new checksum.
    pub sha256: String,
    /// The file's modification time, for the capture time.
    pub file_modified_ms: Option<i64>,
    /// The time zone chosen for the upload.
    pub time_zone: Option<String>,
}

struct Item {
    /// The file to process: the original, or the replacement.
    file_id: Uuid,
    kind: String,
    storage_path: String,
    format: String,
    version: i32,
    generation: i32,
    poster_time_ms: Option<i32>,
}

pub async fn process(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    let item_id: Uuid = ctx
        .payload
        .get("item")
        .and_then(Value::as_str)
        .context("the job has no item")?
        .parse()?;
    let replacement: Option<Replacement> = ctx
        .payload
        .get("replace")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()?;
    let request = super::removal::Request::from_payload(&ctx.payload);
    let item = match &replacement {
        // The removal is for the replacement, never the current original.
        Some(r) => match prepare_replacement(&ctx, &media, item_id, r, &request).await? {
            Some(item) => item,
            // Superseded by a newer replacement, or the item is gone.
            None => return Ok(()),
        },
        None => {
            super::removal::remove(&ctx.db, &media, item_id, &request).await?;
            let item = sqlx::query_as!(
                Item,
                "SELECT f.id AS file_id, m.kind, f.storage_path, f.format, m.version, m.generation,
                        m.poster_time_ms
                 FROM media_items m
                 JOIN media_files f ON f.item_id = m.id AND f.role = 'original'
                                   AND f.item_version = m.version
                 WHERE m.id = $1",
                item_id
            )
            .fetch_optional(&ctx.db)
            .await?;
            let Some(item) = item else {
                // Deleted before processing: nothing to do.
                return Ok(());
            };
            item
        }
    };
    let input = media.storage.path(&item.storage_path)?;
    // A private, empty directory for the tools; removed afterwards.
    let workdir = tempfile::Builder::new()
        .prefix("leafshutter-job-")
        .tempdir()?;
    // The limits as they are when the job starts.
    let limits = media.limits.get();

    let (dimensions, video) = if item.kind == "image" {
        let dimensions = tools::check_pixels(&limits, &input, workdir.path()).await?;
        ctx.set_progress(0.2).await?;
        tools::check_decodes(&limits, &input, workdir.path()).await?;
        (Some(dimensions), None)
    } else {
        let probe = super::video::probe(&limits, &input, &item.format, workdir.path()).await?;
        probe
            .check(super::video::VideoLimits::from_settings(&media.settings).await?)
            .map_err(anyhow::Error::from)?;
        save_video(&ctx, item_id, &probe).await?;
        let dimensions = (u64::from(probe.width), u64::from(probe.height));
        (Some(dimensions), Some(probe))
    };
    ctx.set_progress(0.5).await?;

    let raw = read_metadata(&limits, &input, workdir.path()).await?;
    let normalized = normalize(&raw);
    save(&ctx, item_id, item.file_id, &raw, &normalized, dimensions).await?;
    if let Some(r) = &replacement {
        // The capture time is read again from the new file, with the new
        // upload's modification time and time zone; a time set by hand stays.
        let modified = r.file_modified_ms.and_then(|ms| {
            time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()
        });
        sqlx::query!(
            "UPDATE media_items SET file_modified_at = $2,
                 upload_time_zone = coalesce($3, upload_time_zone)
             WHERE id = $1",
            item_id,
            modified,
            r.time_zone,
        )
        .execute(&ctx.db)
        .await?;
    }
    set_capture_time(&ctx, &media, item_id, &normalized).await?;
    crate::tags::refresh_automatic(&ctx.db, &[item_id]).await?;

    // A processed item gets a new generation; see the module comment. A
    // replacement's derivatives belong to the next version.
    let (version, generation) = if replacement.is_some() {
        (item.version + 1, item.generation + 1)
    } else {
        (
            item.version,
            next_generation(&ctx, item_id, item.version, item.generation).await?,
        )
    };

    if let Some(probe) = &video {
        // A moment beyond the end of a replaced video falls back to the default.
        let at = item
            .poster_time_ms
            .and_then(|t| u64::try_from(t).ok())
            .filter(|&t| t < probe.duration_ms)
            .unwrap_or_else(|| probe.default_poster_ms());
        let frame =
            super::video::poster(&limits, &input, &item.format, probe, at, workdir.path()).await?;
        ctx.set_progress(0.7).await?;
        let plan = super::derivatives::Plan::from_settings(&media.settings).await?;
        let copyright = super::copyright::for_item(
            &ctx.db,
            &media.settings,
            media.public_url.as_deref(),
            item_id,
        )
        .await?;
        let (width, height) = probe.display_size();
        // The frame is BT.709, which browsers show like sRGB.
        super::derivatives::generate(
            &ctx.db,
            &media.storage,
            &limits,
            &plan,
            item_id,
            version,
            generation,
            &frame,
            workdir.path(),
            width.max(height),
            super::derivatives::Colour::Keep("sRGB"),
            None,
            &copyright,
        )
        .await?;
    } else if let Some((width, height)) = dimensions {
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
        let colour = hdr
            .as_ref()
            .and_then(|h| h.sdr_colour)
            .unwrap_or_else(|| super::derivatives::colour_for(normalized.color_profile.as_deref()));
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
            version,
            generation,
            hdr.as_ref().map_or(input.as_path(), |h| h.sdr.as_path()),
            workdir.path(),
            long_edge,
            colour,
            hdr.as_ref(),
            &copyright,
        )
        .await?;
    }

    // Only now is the item complete, and visitors get the new generation.
    if let Some(r) = &replacement {
        switch_to_replacement(&ctx, item_id, r, &item, version, generation).await?;
        delete_older_derivatives(&ctx, &media.storage, item_id, generation).await?;
        super::removal::delete_older_originals(&ctx.db, &media.storage, item_id).await?;
        tracing::info!(item = %item_id, version, "replaced");
    } else {
        sqlx::query!(
            "UPDATE media_items SET processed_at = now(), generation = $2 WHERE id = $1",
            item_id,
            generation,
        )
        .execute(&ctx.db)
        .await?;
        if generation != item.generation {
            delete_older_derivatives(&ctx, &media.storage, item_id, generation).await?;
        }
    }
    if video.is_some() {
        if replacement.is_some() {
            // The previous video plays until the new renditions are complete.
            super::encode::queue_again(&ctx.db, item_id, 0).await?;
        } else {
            // The poster shows meanwhile; a new poster moment needs no new encode.
            super::encode::queue(&ctx.db, item_id).await?;
        }
    }
    // For an import's statistics; nothing for other items.
    crate::imports::record_processing(&ctx.db, item_id, started.elapsed().as_millis()).await?;
    // New files: downloads made ahead of time, if the site wants that.
    super::downloads::ahead::changed(
        &ctx.db,
        &media.settings,
        super::downloads::ahead::Scope::Item(item_id),
    )
    .await;
    ctx.set_progress(1.0).await?;
    Ok(())
}

/// Loads a replacement for processing, after removing the metadata the
/// uploader chose from it. `None` when it was superseded or the item is
/// gone.
async fn prepare_replacement(
    ctx: &JobContext,
    media: &MediaContext,
    item_id: Uuid,
    replacement: &Replacement,
    request: &super::removal::Request,
) -> anyhow::Result<Option<Item>> {
    let load = || {
        sqlx::query_as!(
            Item,
            "SELECT f.id AS file_id, m.kind, f.storage_path, f.format, m.version, m.generation,
                    m.poster_time_ms
             FROM media_items m
             JOIN media_files f ON f.item_id = m.id AND f.role = 'replacement'
             WHERE m.id = $1 AND f.id = $2",
            item_id,
            replacement.file,
        )
        .fetch_optional(&ctx.db)
    };
    let Some(item) = load().await? else {
        return Ok(None);
    };
    if request.remove.is_empty() {
        return Ok(Some(item));
    }
    // The cleaned copy takes the replacement's place; the uploaded file goes.
    let input = media.storage.path(&item.storage_path)?;
    let cleaned =
        super::removal::clean(media, &item.kind, &item.format, &input, &request.remove).await?;
    let new_path = Storage::random_path(&item.format);
    media.storage.put(&cleaned.copy, &new_path)?;
    let size = i64::try_from(std::fs::metadata(&cleaned.copy)?.len())?;
    let swapped = sqlx::query!(
        "UPDATE media_files SET storage_path = $3, byte_size = $4
         WHERE id = $1 AND storage_path = $2 AND role = 'replacement'",
        item.file_id,
        item.storage_path,
        new_path,
        size,
    )
    .execute(&ctx.db)
    .await?;
    if swapped.rows_affected() == 1 {
        media.storage.delete(&item.storage_path)?;
    } else {
        // Superseded meanwhile.
        media.storage.delete(&new_path)?;
        return Ok(None);
    }
    Ok(load().await?)
}

/// Makes the processed replacement the original of `version`, with the
/// new derivatives' `generation` and the new checksum, in one transaction.
/// The previous video renditions move along, so they play until the new
/// ones are complete. Fails, changing nothing, when the item changed since
/// processing started (its metadata was removed, for example).
async fn switch_to_replacement(
    ctx: &JobContext,
    item_id: Uuid,
    replacement: &Replacement,
    item: &Item,
    version: i32,
    generation: i32,
) -> anyhow::Result<()> {
    let sha256 = (0..replacement.sha256.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(replacement.sha256.get(i..i + 2).unwrap_or("zz"), 16))
        .collect::<Result<Vec<u8>, _>>()
        .context("the replacement's checksum is not hex")?;
    let mut tx = ctx.db.begin().await?;
    let updated = sqlx::query!(
        "UPDATE media_items SET version = $2, generation = $3, original_sha256 = $4,
             processed_at = now(), updated_at = now()
         WHERE id = $1 AND version = $5",
        item_id,
        version,
        generation,
        sha256,
        item.version,
    )
    .execute(&mut *tx)
    .await?;
    anyhow::ensure!(
        updated.rows_affected() == 1,
        "the photo changed while its replacement was processed; upload the replacement again"
    );
    let switched = sqlx::query!(
        "UPDATE media_files SET role = 'original', item_version = $3, generation = $4
         WHERE id = $2 AND item_id = $1 AND role = 'replacement'",
        item_id,
        item.file_id,
        version,
        generation,
    )
    .execute(&mut *tx)
    .await?;
    anyhow::ensure!(
        switched.rows_affected() == 1,
        "a newer replacement superseded this one"
    );
    sqlx::query!(
        "UPDATE media_files SET item_version = $3
         WHERE item_id = $1 AND role IN ('playlist', 'segment') AND item_version = $2",
        item_id,
        item.version,
        version,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The generation to make derivatives for: the item's own on first
/// processing, the next one when its derivatives already exist.
async fn next_generation(
    ctx: &JobContext,
    item_id: Uuid,
    version: i32,
    generation: i32,
) -> anyhow::Result<i32> {
    let exists = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM media_files
               WHERE item_id = $1 AND role = 'derivative' AND item_version = $2 AND generation = $3)
           AS "exists!""#,
        item_id,
        version,
        generation,
    )
    .fetch_one(&ctx.db)
    .await?;
    Ok(if exists { generation + 1 } else { generation })
}

/// Deletes the derivatives of earlier generations, files first, and the
/// downloads made from them (web size and full-size JPEG, which carry the
/// copyright as it was), so they are made again on request. Downloads of
/// the original don't depend on derivatives and stay.
async fn delete_older_derivatives(
    ctx: &JobContext,
    storage: &Storage,
    item_id: Uuid,
    generation: i32,
) -> anyhow::Result<()> {
    let old = sqlx::query!(
        "SELECT id, storage_path FROM media_files
         WHERE item_id = $1 AND generation < $2
           AND (role = 'derivative' OR (role = 'download' AND size IN ('web', 'jpeg')))",
        item_id,
        generation,
    )
    .fetch_all(&ctx.db)
    .await?;
    for file in &old {
        storage.delete(&file.storage_path)?;
    }
    let ids: Vec<Uuid> = old.iter().map(|f| f.id).collect();
    sqlx::query!("DELETE FROM media_files WHERE id = ANY($1)", &ids)
        .execute(&ctx.db)
        .await?;
    Ok(())
}

/// Stores what ffprobe found. The stored width and height go to the
/// original's file record with the rest of the metadata.
async fn save_video(
    ctx: &JobContext,
    item_id: Uuid,
    probe: &super::video::Probe,
) -> anyhow::Result<()> {
    if probe.dolby_vision_profile == Some(5) {
        // Its base layer needs the Dolby Vision metadata to look right,
        // which the tone mapping doesn't apply.
        tracing::warn!(item = %item_id, "Dolby Vision profile 5: the colours of the poster may be off");
    }
    sqlx::query!(
        "UPDATE media_items SET duration_ms = $2, frame_rate = $3, rotation = $4,
             video_codec = $5, audio_codec = $6, hdr_format = $7, dolby_vision_profile = $8,
             updated_at = now()
         WHERE id = $1",
        item_id,
        i32::try_from(probe.duration_ms)?,
        probe.frame_rate,
        i16::try_from(probe.rotation)?,
        probe.video_codec,
        probe.audio_codec,
        probe.transfer.hdr_format(),
        probe.dolby_vision_profile.map(i16::from),
    )
    .execute(&ctx.db)
    .await?;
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
    file_id: Uuid,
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
        "UPDATE media_files SET width = $2, height = $3, color_space = $4 WHERE id = $1",
        file_id,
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
    capture_shift_seconds: i32,
}

/// Sets when the photo was taken, from its metadata and the time zones that
/// apply (see `leafshutter_core::capture`). A time set or shifted by hand
/// stays, through replacements and regeneration alike (#34, #35).
async fn set_capture_time(
    ctx: &JobContext,
    media: &MediaContext,
    item_id: Uuid,
    normalized: &Normalized,
) -> anyhow::Result<()> {
    let zones = sqlx::query_as!(
        Zones,
        "SELECT m.upload_time_zone, a.time_zone AS album_time_zone, m.file_modified_at,
                m.capture_time_source, m.capture_shift_seconds
         FROM media_items m LEFT JOIN albums a ON a.id = m.album_id WHERE m.id = $1",
        item_id
    )
    .fetch_one(&ctx.db)
    .await?;
    if zones.capture_time_source.as_deref() == Some("manual") || zones.capture_shift_seconds != 0 {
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
