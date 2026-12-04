//! Profile pictures.
//!
//! The API only checks the file type from its first bytes and stores the
//! upload; the worker re-encodes it through `vips` into a square WebP, which
//! keeps only the pixels and the colour profile. Avatars are served under
//! `/media/avatars/` by their random storage path, so they can be cached for
//! good and can't be guessed.

use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use axum::body::Body;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use leafshutter_core::media_type::{Kind, sniff};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::api::AppState;
use crate::jobs::JobContext;
use crate::media::process::MediaContext;
use crate::media::tools::{self, Run};
use crate::storage::Storage;

pub const PROCESS_AVATAR: &str = "process_avatar";

/// Largest upload, in bytes.
pub const MAX_UPLOAD: usize = 10 * 1024 * 1024;

/// Width and height of the processed avatar, in pixels.
const SIZE: u32 = 512;

/// Checks an upload's first bytes: any still image the worker reads.
pub fn recognize(head: &[u8]) -> Result<&'static str, &'static str> {
    match sniff(head) {
        Ok(kind) if kind.kind() == Kind::Image => Ok(kind.name()),
        _ => Err("upload a JPEG, PNG, WebP, AVIF, HEIC or TIFF image"),
    }
}

/// The public address of a stored avatar.
pub fn url(storage_path: &str) -> String {
    format!("/media/avatars/{storage_path}")
}

/// Stores an upload and queues it for the worker. The current avatar stays
/// until the new one is ready.
pub async fn accept(state: &AppState, user: Uuid, bytes: &[u8]) -> anyhow::Result<()> {
    let format = recognize(&bytes[..bytes.len().min(8192)]).map_err(anyhow::Error::msg)?;
    let staged = tempfile::NamedTempFile::new()?;
    std::fs::write(staged.path(), bytes)?;
    let relative = Storage::random_path(format);
    state.storage.put(staged.path(), &relative)?;
    let mut tx = state.db.begin().await?;
    let previous: Option<String> = sqlx::query_scalar!(
        "SELECT avatar_upload_path FROM users WHERE id = $1 FOR UPDATE",
        user
    )
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE users SET avatar_upload_path = $2, avatar_error = NULL WHERE id = $1",
        user,
        relative
    )
    .execute(&mut *tx)
    .await?;
    crate::jobs::queue::enqueue(
        &mut *tx,
        &crate::jobs::queue::NewJob::new(PROCESS_AVATAR, json!({ "user": user })),
    )
    .await?;
    tx.commit().await?;
    if let Some(previous) = previous {
        state.storage.delete(&previous)?;
    }
    Ok(())
}

/// Removes the avatar, and an upload still waiting.
pub async fn remove(state: &AppState, user: Uuid) -> anyhow::Result<()> {
    let row = sqlx::query!(
        r#"UPDATE users u SET avatar_storage_target = NULL, avatar_storage_path = NULL,
                  avatar_upload_path = NULL, avatar_error = NULL
           FROM (SELECT avatar_storage_path, avatar_upload_path FROM users WHERE id = $1 FOR UPDATE) old
           WHERE u.id = $1
           RETURNING old.avatar_storage_path, old.avatar_upload_path"#,
        user
    )
    .fetch_optional(&state.db)
    .await?;
    if let Some(row) = row {
        for path in row
            .avatar_storage_path
            .iter()
            .chain(row.avatar_upload_path.iter())
        {
            state.storage.delete(path)?;
        }
    }
    Ok(())
}

/// The worker's job: turns the upload into the avatar the site serves.
pub async fn process(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let user: Uuid = ctx
        .payload
        .get("user")
        .and_then(Value::as_str)
        .and_then(|v| v.parse().ok())
        .context("the job names no user")?;
    let row = sqlx::query!(
        "SELECT avatar_upload_path, avatar_storage_path FROM users WHERE id = $1",
        user
    )
    .fetch_optional(&ctx.db)
    .await?;
    let Some((upload, old)) =
        row.and_then(|r| r.avatar_upload_path.map(|u| (u, r.avatar_storage_path)))
    else {
        // Removed, or already processed.
        return Ok(());
    };
    let workdir = tempfile::Builder::new()
        .prefix("leafshutter-avatar-")
        .tempdir()?;
    let input = media.storage.path(&upload)?;
    let out = workdir.path().join("avatar.webp");
    if let Err(error) = convert(&media, &input, &out, workdir.path()).await {
        // A broken file is the uploader's problem, not a reason to retry.
        tracing::warn!(%user, "cannot process an avatar: {error:#}");
        let message = match error.downcast_ref::<tools::ToolError>() {
            Some(tools::ToolError::TooManyPixels { .. }) => "the image is too large".to_owned(),
            _ => "the file can't be used as a picture".to_owned(),
        };
        sqlx::query!(
            "UPDATE users SET avatar_upload_path = NULL, avatar_error = $2
             WHERE id = $1 AND avatar_upload_path = $3",
            user,
            message,
            upload,
        )
        .execute(&ctx.db)
        .await?;
        media.storage.delete(&upload)?;
        return Ok(());
    }
    let relative = Storage::random_path("webp");
    media.storage.put(&out, &relative)?;
    let updated = sqlx::query!(
        "UPDATE users SET avatar_storage_path = $2, avatar_upload_path = NULL, avatar_error = NULL,
                avatar_storage_target = (SELECT id FROM storage_targets ORDER BY created_at, id LIMIT 1)
         WHERE id = $1 AND avatar_upload_path = $3",
        user,
        relative,
        upload,
    )
    .execute(&ctx.db)
    .await?
    .rows_affected();
    if updated == 0 {
        // Replaced or removed meanwhile.
        media.storage.delete(&relative)?;
        return Ok(());
    }
    if let Some(old) = old {
        media.storage.delete(&old)?;
    }
    media.storage.delete(&upload)?;
    Ok(())
}

async fn convert(
    media: &MediaContext,
    input: &Path,
    out: &Path,
    workdir: &Path,
) -> anyhow::Result<()> {
    let head = std::fs::read(input)?;
    recognize(&head[..head.len().min(8192)]).map_err(anyhow::Error::msg)?;
    let limits = &media.limits.get();
    tools::check_pixels(limits, input, workdir).await?;
    let s = |p: &Path| p.display().to_string();
    // Square, cropped to the middle; turned upright by its orientation tag,
    // then every tag is dropped except the colour profile.
    tools::run(
        limits,
        Run {
            program: "vips",
            args: vec![
                "thumbnail".into(),
                s(input),
                format!("{}[Q=85,keep=icc,effort=4]", s(out)),
                SIZE.to_string(),
                "--height".into(),
                SIZE.to_string(),
                "--crop".into(),
                "centre".into(),
                "--fail-on".into(),
                "truncated".into(),
            ],
            read: vec![input.to_owned()],
            write: workdir,
        },
    )
    .await?;
    Ok(())
}

/// `GET /media/avatars/{path}`: a processed avatar.
pub async fn serve(
    State(state): State<AppState>,
    UrlPath((dir, file)): UrlPath<(String, String)>,
) -> Response {
    let path = format!("{dir}/{file}");
    let known: Option<bool> = sqlx::query_scalar!(
        r#"SELECT true AS "known!" FROM users WHERE avatar_storage_path = $1 AND NOT deactivated"#,
        path
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    if known.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(full) = state.storage.path(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(bytes) = tokio::fs::read(full).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut response = (StatusCode::OK, Body::from(bytes)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/webp"));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

#[cfg(test)]
mod tests;
