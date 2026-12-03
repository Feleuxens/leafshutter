//! The `process_media` job: everything the worker does with a new upload.
//!
//! Every step that opens the file runs a tool in the sandbox. The steps so
//! far: check the pixel limit and that the image decodes, read all metadata
//! with exiftool, keep it privately, and fill in what follows from it.
//! Derivatives (#41) come later.

use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use leafshutter_core::metadata::{Normalized, normalize, strip_storage_details};
use serde_json::Value;
use uuid::Uuid;

use super::tools::{self, Limits, Run};
use crate::jobs::JobContext;
use crate::storage::Storage;

/// What processing needs besides the database.
#[derive(Debug, Clone)]
pub struct MediaContext {
    pub storage: Storage,
    pub limits: Limits,
}

struct Item {
    kind: String,
    storage_path: String,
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
        "SELECT m.kind, f.storage_path FROM media_items m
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

    let mut dimensions = None;
    if item.kind == "image" {
        dimensions = Some(tools::check_pixels(&media.limits, &input, workdir.path()).await?);
        ctx.set_progress(0.2).await?;
        tools::check_decodes(&media.limits, &input, workdir.path()).await?;
    }
    ctx.set_progress(0.5).await?;

    let raw = read_metadata(&media.limits, &input, workdir.path()).await?;
    let normalized = normalize(&raw);
    save(&ctx, item_id, &raw, &normalized, dimensions).await?;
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
             processed_at = now(), updated_at = now()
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

#[cfg(test)]
mod tests;
