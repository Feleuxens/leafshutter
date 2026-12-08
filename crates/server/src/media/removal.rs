//! Removing metadata from originals (#89): on upload, before processing,
//! and later for chosen photos as the `remove_metadata` job.
//!
//! exiftool deletes the tags in a copy of the original, without re-encoding
//! (the groups and arguments are in `leafshutter_core::metadata::removal`).
//! The copy replaces the original only if its decoded image, colour profile
//! and HDR data are unchanged. The item then gets a new version: its media
//! URLs change, so caches load files of the new version. Derivatives carry
//! none of the removed fields and stay as they are, under the new version.
//!
//! The upload's checksum (`original_sha256`) stays, so uploading the same
//! file again is still recognized as a duplicate.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use leafshutter_core::metadata::normalize;
use leafshutter_core::metadata::removal::{Removal, exiftool_runs, needs_apple_maker_notes};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::process::{MediaContext, read_metadata};
use super::tools::{self, Limits, Run, arg};
use crate::jobs::JobContext;
use crate::storage::Storage;

/// The job that removes metadata from one item's original.
pub const REMOVE_METADATA: &str = "remove_metadata";

/// What a job asks to remove: `"remove": [...]` and `"version"`, the item
/// version it was asked for. A job that runs again after the version
/// changed (it already did its work, or the photo was replaced) does
/// nothing.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Request {
    #[serde(default)]
    pub remove: Vec<Removal>,
    pub version: Option<i32>,
}

impl Request {
    pub fn from_payload(payload: &Value) -> Self {
        serde_json::from_value(payload.clone()).unwrap_or_default()
    }

    /// The payload fields, to merge into a job's payload.
    pub fn payload(&self, item: Uuid) -> Value {
        serde_json::json!({ "item": item, "remove": self.remove, "version": self.version })
    }
}

/// The `remove_metadata` job: `{"item": "<uuid>", "remove": [...], "version": n}`.
pub async fn job(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let item_id: Uuid = ctx
        .payload
        .get("item")
        .and_then(Value::as_str)
        .context("the job has no item")?
        .parse()?;
    remove(
        &ctx.db,
        &media,
        item_id,
        &Request::from_payload(&ctx.payload),
    )
    .await?;
    // A new version: its downloads are made again.
    super::downloads::ahead::changed(
        &ctx.db,
        &media.settings,
        super::downloads::ahead::Scope::Item(item_id),
    )
    .await;
    ctx.set_progress(1.0).await?;
    Ok(())
}

struct Original {
    kind: String,
    version: i32,
    file_id: Uuid,
    storage_path: String,
    format: String,
}

/// Removes what `request` names from the item's original and from its
/// stored metadata.
pub async fn remove(
    db: &sqlx::PgPool,
    media: &MediaContext,
    item_id: Uuid,
    request: &Request,
) -> anyhow::Result<()> {
    // An earlier run may have stopped before deleting the old original.
    delete_older_originals(db, &media.storage, item_id).await?;
    let removals = request.remove.as_slice();
    if removals.is_empty() {
        return Ok(());
    }
    let Some(original) = sqlx::query_as!(
        Original,
        r#"SELECT m.kind, m.version, f.id AS file_id, f.storage_path, f.format
           FROM media_items m
           JOIN media_files f ON f.item_id = m.id AND f.role = 'original' AND f.item_version = m.version
           WHERE m.id = $1"#,
        item_id
    )
    .fetch_optional(db)
    .await?
    else {
        // Deleted meanwhile: nothing to do.
        return Ok(());
    };
    if request.version.is_some_and(|v| v != original.version) {
        // Done before, or the photo changed since the request.
        return Ok(());
    }
    let input = media.storage.path(&original.storage_path)?;
    let cleaned = clean(media, &original.kind, &original.format, &input, removals).await?;
    let (copy, after) = (&cleaned.copy, &cleaned.after);

    // The cleaned copy becomes the original of the next version.
    let new_path = Storage::random_path(&original.format);
    media.storage.put(copy, &new_path)?;
    let size = i64::try_from(std::fs::metadata(copy)?.len())?;
    let new_version = original.version + 1;
    let switched = async {
        let mut tx = db.begin().await?;
        sqlx::query!(
            "INSERT INTO media_files (id, item_id, role, item_version, generation, width, height,
                                      format, color_space, byte_size, storage_target_id, storage_path)
             SELECT $1, item_id, 'original', $3, generation, width, height, format, color_space, $4,
                    storage_target_id, $5
             FROM media_files WHERE id = $2",
            crate::db::new_id(),
            original.file_id,
            new_version,
            size,
            new_path,
        )
        .execute(&mut *tx)
        .await?;
        // Derivatives, posters and video renditions carry none of the removed
        // fields; they move to the new version, under new URLs.
        sqlx::query!(
            "UPDATE media_files SET item_version = $3
             WHERE item_id = $1 AND role NOT IN ('original', 'download') AND item_version = $2",
            item_id,
            original.version,
            new_version,
        )
        .execute(&mut *tx)
        .await?;
        let updated = sqlx::query!(
            "UPDATE media_items SET version = $2, updated_at = now() WHERE id = $1 AND version = $3",
            item_id,
            new_version,
            original.version,
        )
        .execute(&mut *tx)
        .await?;
        // Replaced or cleaned by someone else meanwhile: change nothing.
        anyhow::ensure!(
            updated.rows_affected() == 1,
            "the photo changed while its metadata was being removed; try again"
        );
        crate::db::metadata::replace_after_removal(&mut tx, item_id, after).await?;
        tx.commit().await?;
        anyhow::Ok(())
    }
    .await;
    if let Err(error) = switched {
        if let Err(cleanup) = media.storage.delete(&new_path) {
            tracing::warn!(path = new_path, error = %cleanup, "cannot remove a stored file");
        }
        return Err(error);
    }
    delete_older_originals(db, &media.storage, item_id).await?;
    // Data exports hold the original as it was: they go too.
    crate::exports::delete_for_items(db, &media.storage, &[item_id]).await?;
    // Camera and lens stay, but "everything" may have taken a lens name
    // the database kept only from before.
    crate::tags::refresh_automatic(db, &[item_id]).await?;
    tracing::info!(item = %item_id, version = new_version, ?removals, "metadata removed from the original");
    Ok(())
}

/// A cleaned copy of a file, in its own work directory.
pub(crate) struct Cleaned {
    /// Removed with the copy when this is dropped.
    _workdir: tempfile::TempDir,
    pub copy: PathBuf,
    /// The copy's metadata, as exiftool reads it.
    pub after: Value,
}

/// Removes what `removals` names from a copy of `input` and checks that the
/// image stayed the same (see [`Check`]). `input` itself is not changed.
pub(crate) async fn clean(
    media: &MediaContext,
    kind: &str,
    format: &str,
    input: &Path,
    removals: &[Removal],
) -> anyhow::Result<Cleaned> {
    anyhow::ensure!(
        !matches!(format, "mkv" | "webm"),
        "metadata can't be removed from MKV and WebM files; upload the video as MP4 or MOV to remove its metadata"
    );
    let limits = media.limits.get();
    let workdir = tempfile::Builder::new()
        .prefix("leafshutter-removal-")
        .tempdir()?;
    let copy = workdir.path().join(format!("work.{format}"));
    std::fs::copy(input, &copy)?;

    let before = read_metadata(&limits, input, workdir.path()).await?;
    for args in exiftool_runs(removals, needs_apple_maker_notes(&before)) {
        let mut args = args;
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
            &limits,
            Run {
                program: "exiftool",
                args,
                read: vec![],
                write: workdir.path(),
            },
        )
        .await?;
    }
    let after = read_metadata(&limits, &copy, workdir.path()).await?;
    let check = Check {
        limits: &limits,
        workdir: workdir.path(),
    };
    check
        .unchanged(kind, input, &copy, &before, &after)
        .await
        .context("removing metadata would have changed the image, so the original was kept")?;
    Ok(Cleaned {
        _workdir: workdir,
        copy,
        after,
    })
}

/// Deletes originals of earlier versions, file first, so no copy with the
/// removed fields stays behind.
pub(crate) async fn delete_older_originals(
    db: &sqlx::PgPool,
    storage: &Storage,
    item_id: Uuid,
) -> anyhow::Result<()> {
    let old = sqlx::query!(
        "SELECT f.id, f.storage_path FROM media_files f JOIN media_items m ON m.id = f.item_id
         WHERE f.item_id = $1 AND f.role IN ('original', 'download') AND f.item_version < m.version",
        item_id
    )
    .fetch_all(db)
    .await?;
    for file in &old {
        storage.delete(&file.storage_path)?;
        sqlx::query!("DELETE FROM media_files WHERE id = $1", file.id)
            .execute(db)
            .await?;
    }
    Ok(())
}

/// The HDR marker of an ISO 21496-1 gain map in the primary image (see
/// `leafshutter_core::metadata::normalize`).
const ISO_ANNOUNCEMENT: &str = "JPEG:UniformResourceName";

pub(crate) struct Check<'a> {
    pub limits: &'a Limits,
    pub workdir: &'a Path,
}

impl Check<'_> {
    /// Fails unless the cleaned file shows the same image as the original:
    /// the same decoded pixels (photos) or media data (videos), colour
    /// profile, and HDR data.
    pub(crate) async fn unchanged(
        &self,
        kind: &str,
        original: &Path,
        cleaned: &Path,
        before: &Value,
        after: &Value,
    ) -> anyhow::Result<()> {
        let (b, a) = (normalize(before), normalize(after));
        anyhow::ensure!(
            b.color_profile == a.color_profile,
            "the colour profile changed from {:?} to {:?}",
            b.color_profile,
            a.color_profile
        );
        let mut lost: Vec<&String> = b
            .hdr_markers
            .iter()
            .filter(|m| !a.hdr_markers.contains(m))
            .collect();
        // exiftool always deletes the ISO 21496-1 announcement with `-all=`.
        // Browsers find the gain map through the `hdrgm` XMP instead, when
        // the file has it.
        if lost.iter().any(|m| *m == ISO_ANNOUNCEMENT) && self.has_hdrgm(cleaned).await? {
            lost.retain(|m| *m != ISO_ANNOUNCEMENT);
        }
        anyhow::ensure!(lost.is_empty(), "HDR data would be lost: {lost:?}");
        if kind == "video" {
            let size = |raw: &Value| raw.get("QuickTime:MediaDataSize").cloned();
            anyhow::ensure!(size(before) == size(after), "the video data changed size");
            return Ok(());
        }
        if b.hdr_markers.iter().any(|m| m == "MPF:MPImage") {
            anyhow::ensure!(
                self.second_image(original).await? == self.second_image(cleaned).await?,
                "the gain map image changed"
            );
        }
        self.same_pixels(original, cleaned).await
    }

    /// Whether a JPEG announces its gain map in `hdrgm` XMP (Ultra HDR).
    /// Asked separately: `-G` metadata names it `XMP:Version`, like other
    /// namespaces' versions.
    async fn has_hdrgm(&self, file: &Path) -> anyhow::Result<bool> {
        let out = tools::tool(
            self.limits,
            "exiftool",
            &["-s3", "-XMP-hdrgm:Version", &arg(file)],
            file,
            self.workdir,
        )
        .await?;
        Ok(!String::from_utf8_lossy(&out).trim().is_empty())
    }

    /// A hash of a JPEG's second image (the gain map), as exiftool finds it
    /// through the MPF index.
    async fn second_image(&self, file: &Path) -> anyhow::Result<Vec<u8>> {
        let bytes = tools::tool(
            self.limits,
            "exiftool",
            &["-b", "-MPImage2", &arg(file)],
            file,
            self.workdir,
        )
        .await?;
        anyhow::ensure!(!bytes.is_empty(), "the gain map image can't be read");
        Ok(Sha256::digest(&bytes).to_vec())
    }

    /// Decodes both files and compares every pixel.
    async fn same_pixels(&self, original: &Path, cleaned: &Path) -> anyhow::Result<()> {
        let file = |name: &str| -> PathBuf { self.workdir.join(name) };
        let run = |args: Vec<String>| {
            tools::run(
                self.limits,
                Run {
                    program: "vips",
                    args,
                    read: vec![original.to_owned()],
                    write: self.workdir,
                },
            )
        };
        let sizes = (
            tools::dimensions(self.limits, original, self.workdir).await?,
            tools::dimensions(self.limits, cleaned, self.workdir).await?,
        );
        anyhow::ensure!(sizes.0 == sizes.1, "the image size changed");
        // TIFF, not vips's own format: the sandbox blocks loaders vips
        // marks as untrusted, and that one is.
        let difference = file("difference.tif");
        // Compressed: identical images give a file of zeros, a few hundred
        // kilobytes even for 50 megapixels.
        run(vec![
            "subtract".into(),
            arg(original),
            arg(cleaned),
            format!("{}[compression=deflate]", arg(&difference)),
        ])
        .await?;
        let mut largest = 0.0_f64;
        for op in ["max", "min"] {
            let out = run(vec![op.into(), arg(&difference)]).await?;
            largest = largest.max(super::hdr::parse_number(&out)?.abs());
        }
        anyhow::ensure!(largest == 0.0, "pixels differ by up to {largest}");
        Ok(())
    }
}

#[cfg(test)]
mod tests;
