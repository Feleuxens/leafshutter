//! The site's logo and favicon.
//!
//! Admins upload one file each. The API only checks the file type from its
//! first bytes and stores it; the worker does the rest, like with photos:
//! raster images are re-encoded through `vips` (which drops everything but
//! the pixels and colour profile), SVG logos are cleaned by
//! `leafshutter svg-clean`, and favicons become PNGs in the sizes browsers
//! and phones ask for. Files are served under `/media/site/`, with the
//! version in the name, so they can be cached for good.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use axum::body::Body;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::api::AppState;
use crate::jobs::JobContext;
use crate::media::process::MediaContext;
use crate::media::tools::{self, Run};
use crate::storage::Storage;

pub const PROCESS_BRANDING: &str = "process_branding";

/// Largest upload, in bytes.
pub const MAX_UPLOAD: usize = 5 * 1024 * 1024;

/// Favicon and touch icon sizes, in pixels.
pub const ICON_SIZES: [u32; 4] = [32, 180, 192, 512];

/// The logo fits into this box, never scaled up.
const LOGO_BOX: (u32, u32) = (1200, 400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Logo,
    Favicon,
}

impl Kind {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "logo" => Some(Self::Logo),
            "favicon" => Some(Self::Favicon),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Logo => "logo",
            Self::Favicon => "favicon",
        }
    }
}

/// What an upload is, from its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upload {
    Png,
    Webp,
    Svg,
}

impl Upload {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Svg => "svg",
        }
    }
}

/// Recognizes an upload, or says what is accepted.
pub fn recognize(kind: Kind, head: &[u8]) -> Result<Upload, &'static str> {
    use leafshutter_core::media_type::{MediaType, sniff};
    match sniff(head) {
        Ok(MediaType::Png) => return Ok(Upload::Png),
        Ok(MediaType::Webp) => return Ok(Upload::Webp),
        _ => {}
    }
    if kind == Kind::Logo && leafshutter_core::svg::looks_like_svg(head) {
        return Ok(Upload::Svg);
    }
    Err(match kind {
        Kind::Logo => "upload the logo as PNG, WebP or SVG",
        Kind::Favicon => "upload the icon as PNG or WebP, ideally square and at least 512 pixels",
    })
}

struct Row {
    upload_path: Option<String>,
    files: sqlx::types::Json<BTreeMap<String, String>>,
    version: i32,
}

/// The worker's job: turns the uploaded file into the files the site serves.
pub async fn process(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let kind = ctx
        .payload
        .get("kind")
        .and_then(Value::as_str)
        .and_then(Kind::parse)
        .context("the job names no asset")?;
    let row = sqlx::query_as!(
        Row,
        r#"SELECT upload_path, files AS "files: _", version FROM site_assets WHERE kind = $1"#,
        kind.name()
    )
    .fetch_optional(&ctx.db)
    .await?;
    let Some(Row {
        upload_path: Some(upload),
        files: old,
        version,
    }) = row
    else {
        // Removed, or already processed.
        return Ok(());
    };
    let workdir = tempfile::Builder::new()
        .prefix("leafshutter-brand-")
        .tempdir()?;
    let input = media.storage.path(&upload)?;
    let version = version + 1;
    let made = match convert(&media, kind, &input, workdir.path(), version).await {
        Ok(made) => made,
        Err(error) => {
            // A broken file is the uploader's problem, not a reason to retry.
            tracing::warn!(
                kind = kind.name(),
                "cannot process an uploaded site asset: {error:#}"
            );
            sqlx::query!(
                "UPDATE site_assets SET status = 'failed', upload_path = NULL, error = $2, updated_at = now()
                 WHERE kind = $1 AND upload_path = $3",
                kind.name(),
                user_message(&error),
                upload,
            )
            .execute(&ctx.db)
            .await?;
            media.storage.delete(&upload)?;
            return Ok(());
        }
    };
    let mut files = BTreeMap::new();
    for (name, path) in &made.files {
        let relative = Storage::random_path(extension(name));
        media.storage.put(path, &relative)?;
        files.insert(name.clone(), relative);
    }
    let updated = sqlx::query!(
        "UPDATE site_assets SET status = 'ready', upload_path = NULL, files = $2, width = $3, height = $4,
                version = $5, error = NULL, updated_at = now()
         WHERE kind = $1 AND upload_path = $6",
        kind.name(),
        sqlx::types::Json(&files) as _,
        made.width,
        made.height,
        version,
        upload,
    )
    .execute(&ctx.db)
    .await?
    .rows_affected();
    if updated == 0 {
        // Replaced or removed meanwhile: what was made here isn't needed.
        for path in files.values() {
            media.storage.delete(path)?;
        }
        return Ok(());
    }
    for path in old.0.values() {
        media.storage.delete(path)?;
    }
    media.storage.delete(&upload)?;
    Ok(())
}

struct Made {
    /// Public name → file in the work directory.
    files: Vec<(String, std::path::PathBuf)>,
    width: Option<i32>,
    height: Option<i32>,
}

fn extension(name: &str) -> &str {
    name.rsplit_once('.').map_or("bin", |(_, e)| e)
}

fn user_message(error: &anyhow::Error) -> String {
    match error.downcast_ref::<tools::ToolError>() {
        Some(tools::ToolError::TooManyPixels { .. }) => "the image is too large".into(),
        Some(_) | None => format!("the file can't be used: {}", error.root_cause()),
    }
}

async fn convert(
    media: &MediaContext,
    kind: Kind,
    input: &Path,
    workdir: &Path,
    version: i32,
) -> anyhow::Result<Made> {
    let head = std::fs::read(input)?;
    let upload = recognize(kind, &head[..head.len().min(8192)]).map_err(anyhow::Error::msg)?;
    let limits = &media.limits.get();
    let s = |p: &Path| p.display().to_string();
    if upload == Upload::Svg {
        let out = workdir.join("logo.svg");
        tools::run(
            limits,
            Run {
                program: &limits.sandbox.display().to_string(),
                args: vec!["svg-clean".into(), s(input), s(&out)],
                // The binary itself must be readable to run under Landlock.
                read: vec![input.to_owned(), limits.sandbox.clone()],
                write: workdir,
            },
        )
        .await?;
        return Ok(Made {
            files: vec![(format!("logo-{version}.svg"), out)],
            width: None,
            height: None,
        });
    }
    tools::check_pixels(limits, input, workdir).await?;
    let vips = |args: Vec<String>| {
        tools::run(
            limits,
            Run {
                program: "vips",
                args,
                read: vec![input.to_owned()],
                write: workdir,
            },
        )
    };
    match kind {
        Kind::Logo => {
            let out = workdir.join("logo.webp");
            vips(vec![
                "thumbnail".into(),
                s(input),
                format!("{}[Q=90,keep=icc,effort=4]", s(&out)),
                LOGO_BOX.0.to_string(),
                "--height".into(),
                LOGO_BOX.1.to_string(),
                "--size".into(),
                "down".into(),
                "--fail-on".into(),
                "truncated".into(),
            ])
            .await?;
            let (width, height) = tools::dimensions(limits, &out, workdir).await?;
            Ok(Made {
                files: vec![(format!("logo-{version}.webp"), out)],
                width: i32::try_from(width).ok(),
                height: i32::try_from(height).ok(),
            })
        }
        Kind::Favicon => {
            let mut files = Vec::new();
            for size in ICON_SIZES {
                let out = workdir.join(format!("icon-{size}.png"));
                // Square, cropped to the middle; small sources are scaled up
                // so every size exists.
                vips(vec![
                    "thumbnail".into(),
                    s(input),
                    format!("{}[keep=icc,compression=9]", s(&out)),
                    size.to_string(),
                    "--height".into(),
                    size.to_string(),
                    "--crop".into(),
                    "centre".into(),
                    "--fail-on".into(),
                    "truncated".into(),
                ])
                .await?;
                files.push((format!("icon-{version}-{size}.png"), out));
            }
            Ok(Made {
                files,
                width: None,
                height: None,
            })
        }
    }
}

/// `GET /media/site/{file}`: a processed logo or icon.
pub async fn serve(State(state): State<AppState>, UrlPath(file): UrlPath<String>) -> Response {
    let found: Option<String> = sqlx::query_scalar!(
        r#"SELECT files->>$1 AS "path!" FROM site_assets WHERE status = 'ready' AND files ? $1"#,
        file
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let Some(path) = found else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(full) = state.storage.path(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(bytes) = tokio::fs::read(full).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let content_type = match extension(&file) {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        _ => "image/webp",
    };
    let mut response = (StatusCode::OK, Body::from(bytes)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // Opened directly, an SVG may not run or load anything.
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    );
    response
}

/// The public URLs of the processed files, by role.
pub struct Assets {
    pub logo: Option<(String, Option<i32>, Option<i32>)>,
    pub icons: BTreeMap<u32, String>,
}

pub async fn ready(db: &sqlx::PgPool) -> sqlx::Result<Assets> {
    let rows = sqlx::query!(
        r#"SELECT kind, files AS "files: sqlx::types::Json<BTreeMap<String, String>>", width, height
           FROM site_assets WHERE status = 'ready'"#
    )
    .fetch_all(db)
    .await?;
    let mut assets = Assets {
        logo: None,
        icons: BTreeMap::new(),
    };
    for row in rows {
        for name in row.files.0.keys() {
            let url = format!("/media/site/{name}");
            if row.kind == "logo" {
                assets.logo = Some((url, row.width, row.height));
            } else if let Some(size) = name
                .strip_suffix(".png")
                .and_then(|n| n.rsplit('-').next())
                .and_then(|n| n.parse().ok())
            {
                assets.icons.insert(size, url);
            }
        }
    }
    Ok(assets)
}

/// `leafshutter svg-clean IN OUT`: cleans an SVG. Run by the worker inside
/// the sandbox, never in the API process.
pub fn svg_clean_command(input: &Path, output: &Path) -> anyhow::Result<()> {
    use std::io::Read;
    let mut data = Vec::new();
    std::fs::File::open(input)?
        .take(leafshutter_core::svg::MAX_BYTES as u64 + 1)
        .read_to_end(&mut data)?;
    let cleaned = leafshutter_core::svg::clean(&data)?;
    std::fs::write(output, cleaned)?;
    Ok(())
}

/// Stores an upload and queues it for the worker.
pub async fn accept(state: &AppState, kind: Kind, bytes: &[u8]) -> anyhow::Result<()> {
    let upload = recognize(kind, &bytes[..bytes.len().min(8192)]).map_err(anyhow::Error::msg)?;
    let staged = tempfile::NamedTempFile::new()?;
    std::fs::write(staged.path(), bytes)?;
    let relative = Storage::random_path(upload.extension());
    state.storage.put(staged.path(), &relative)?;
    let mut tx = state.db.begin().await?;
    let previous: Option<String> = sqlx::query_scalar!(
        "SELECT upload_path FROM site_assets WHERE kind = $1 FOR UPDATE",
        kind.name()
    )
    .fetch_optional(&mut *tx)
    .await?
    .flatten();
    sqlx::query!(
        "INSERT INTO site_assets (kind, status, upload_path) VALUES ($1, 'processing', $2)
         ON CONFLICT (kind) DO UPDATE SET status = 'processing', upload_path = $2, error = NULL, updated_at = now()",
        kind.name(),
        relative,
    )
    .execute(&mut *tx)
    .await?;
    crate::jobs::queue::enqueue(
        &mut *tx,
        &crate::jobs::queue::NewJob::new(PROCESS_BRANDING, json!({ "kind": kind.name() })),
    )
    .await?;
    tx.commit().await?;
    if let Some(previous) = previous {
        state.storage.delete(&previous)?;
    }
    Ok(())
}

/// Removes a logo or favicon: the site falls back to its defaults.
pub async fn remove(state: &AppState, kind: Kind) -> anyhow::Result<()> {
    let row = sqlx::query!(
        r#"DELETE FROM site_assets WHERE kind = $1
           RETURNING upload_path, files AS "files: sqlx::types::Json<BTreeMap<String, String>>""#,
        kind.name()
    )
    .fetch_optional(&state.db)
    .await?;
    if let Some(row) = row {
        for path in row.files.0.values().chain(row.upload_path.iter()) {
            state.storage.delete(path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
