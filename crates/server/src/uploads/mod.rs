//! Resumable uploads through tusd.
//!
//! tusd receives the bytes; this module decides who may upload what. tusd
//! calls the hook endpoint with a shared secret in the URL:
//!
//! - `pre-create`: checks the session and CSRF token (or the API token and
//!   its scope), album (or the photo a replacement names) and declared
//!   size, and chooses the upload ID;
//! - `pre-finish`: hands the finished file to [`accept`] (see there);
//! - `post-finish`, `post-terminate`: remove tusd's copy and the record.
//!
//! Uploads that never finish are removed after 24 hours by the worker.

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use leafshutter_core::ids::Secret;
use leafshutter_core::media_type::Rejection;
use leafshutter_core::permissions::AlbumAction;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use crate::api::AppState;
use crate::api::error::{ApiError, Notice};
use crate::auth::session::constant_time_eq;
use crate::settings::{MAX_IMAGE_MEGABYTES, MAX_VIDEO_MEGABYTES};

pub mod hooks;

use hooks::{ChangeFileInfo, HookRequest, HookResponse};

/// Where tusd stores uploads, and the secret its hook calls carry.
#[derive(Debug, Clone)]
pub struct UploadConfig {
    pub dir: PathBuf,
    /// Uploads are refused while no secret is configured.
    pub hook_secret: Option<String>,
}

/// Uploads older than this are removed, finished or not.
pub const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// What the uploader declared, before the content is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclaredKind {
    Image,
    Video,
}

const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "avif", "heic", "heif", "tif", "tiff",
];
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "mkv", "webm"];

/// The kind an upload claims to be, from its declared type or file name.
/// Only used to pick the size limit; the content decides later.
pub fn declared_kind(filetype: Option<&str>, filename: &str) -> Option<DeclaredKind> {
    match filetype.unwrap_or_default() {
        t if t.starts_with("image/") => return Some(DeclaredKind::Image),
        t if t.starts_with("video/") => return Some(DeclaredKind::Video),
        _ => {}
    }
    let extension = Path::new(filename)
        .extension()?
        .to_str()?
        .to_ascii_lowercase();
    if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        Some(DeclaredKind::Image)
    } else if VIDEO_EXTENSIONS.contains(&extension.as_str()) {
        Some(DeclaredKind::Video)
    } else {
        None
    }
}

/// Options an upload carries in its tus metadata.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UploadOptions {
    /// IANA time zone for capture times without an offset.
    pub time_zone: Option<String>,
    /// The file's modification time (milliseconds since 1970), which tus
    /// doesn't keep by itself.
    pub last_modified_ms: Option<i64>,
    /// `true` adds a file even when the album has an identical one.
    pub add_duplicates: bool,
    /// An ID chosen by the uploading client, so repeating an upload finds the
    /// existing photo.
    pub external_id: Option<String>,
    /// Metadata to remove from the original before it is processed.
    #[serde(default)]
    pub remove_metadata: Vec<leafshutter_core::metadata::removal::Removal>,
    /// The photo or video this file replaces, instead of adding a new one.
    #[serde(default)]
    pub replace: Option<uuid::Uuid>,
    /// The new photo's title, so it never appears without one.
    #[serde(default)]
    pub title: Option<String>,
    /// The new photo's description.
    #[serde(default)]
    pub description: Option<String>,
}

/// The `album` upload metadata for photos without an album.
pub const UNFILED: &str = "none";

/// A photo or video an upload replaces, as the pre-create hook checks it.
struct ToReplace {
    id: uuid::Uuid,
    /// None for an item without an album.
    album_short_id: Option<String>,
    owner_id: uuid::Uuid,
    kind: String,
}

/// Finds the item a replacement names by its short ID; not in the trash.
async fn item_to_replace(db: &PgPool, short_id: &str) -> Result<ToReplace, ApiError> {
    sqlx::query_as!(
        ToReplace,
        r#"SELECT m.id, a.short_id AS "album_short_id?", m.owner_id, m.kind
         FROM media_items m LEFT JOIN albums a ON a.id = m.album_id
         WHERE m.short_id = $1 AND m.trashed_at IS NULL"#,
        short_id
    )
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::NotFound)
}

/// A replacement of another kind: a photo is replaced by a photo, a video
/// by a video.
pub(crate) fn other_kind(filename: &str, video: bool) -> Notice {
    let (kind, wanted) = if video {
        ("video", "a video")
    } else {
        ("photo", "a photo")
    };
    Notice::new(
        "replace_kind",
        format!("{filename}: a {kind} can only be replaced by {wanted}"),
        &[("filename", filename), ("kind", kind)],
    )
}

#[derive(Debug, Deserialize)]
pub struct HookAuth {
    #[serde(default)]
    secret: String,
}

/// `POST /api/internal/tusd`: tusd's HTTP hook. Not part of the public API.
pub async fn hook(
    State(state): State<AppState>,
    Query(auth): Query<HookAuth>,
    Json(request): Json<HookRequest>,
) -> Response {
    let authorised = state
        .uploads
        .hook_secret
        .as_deref()
        .is_some_and(|secret| constant_time_eq(&auth.secret, secret));
    if !authorised {
        tracing::warn!(
            hook = request.kind,
            "tusd hook call without the right secret"
        );
        return StatusCode::FORBIDDEN.into_response();
    }
    let result = match request.kind.as_str() {
        "pre-create" => pre_create(&state, &request).await,
        "pre-finish" => accept::pre_finish(&state, &request).await,
        "post-finish" | "post-terminate" => finished(&state, &request).await,
        _ => Ok(HookResponse::default()),
    };
    match result {
        Ok(response) => Json(response).into_response(),
        Err(error) => {
            tracing::error!(hook = request.kind, "{error:#}");
            // tusd answers the client with 500 and retries later hooks.
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Why a file isn't accepted, from its content or name.
pub(crate) fn rejection_notice(filename: &str, rejection: &Rejection) -> Notice {
    let message = format!("{filename}: {}", rejection.message());
    match rejection {
        Rejection::Svg => Notice::new("svg_not_accepted", message, &[("filename", filename)]),
        Rejection::Raw(format) => Notice::new(
            "raw_not_accepted",
            message,
            &[("filename", filename), ("format", format)],
        ),
        Rejection::Unknown => Notice::new("unsupported_type", message, &[("filename", filename)]),
    }
}

/// A file over the size limit for its kind.
pub(crate) fn too_large(filename: &str, video: bool, limit_mb: u32) -> Notice {
    let kind = if video { "videos" } else { "photos" };
    Notice::new(
        "too_large",
        format!("{filename} is larger than the limit of {limit_mb} MB for {kind}"),
        &[
            ("filename", filename),
            ("limit", &limit_mb.to_string()),
            ("kind", if video { "video" } else { "photo" }),
        ],
    )
}

fn reject_for(error: ApiError) -> Result<HookResponse, anyhow::Error> {
    if let ApiError::Refused(notice) = &error {
        return Ok(HookResponse::reject(422, notice));
    }
    let (status, code) = match &error {
        ApiError::Unauthorized => (401, "unauthorized"),
        ApiError::Csrf => (403, "csrf"),
        ApiError::Forbidden => (403, "forbidden"),
        ApiError::TokenScope(_) => (403, "insufficient_scope"),
        ApiError::NotFound => (404, "not_found"),
        ApiError::Invalid(_) => (422, "invalid"),
        ApiError::Internal(_) => return Err(anyhow::anyhow!("{error:#}")),
        _ => (400, "rejected"),
    };
    Ok(HookResponse::reject(
        status,
        &Notice::new(code, error.to_string(), &[]),
    ))
}

async fn pre_create(state: &AppState, request: &HookRequest) -> anyhow::Result<HookResponse> {
    match check_new_upload(state, request).await {
        Ok(response) => Ok(response),
        Err(error) => reject_for(error),
    }
}

async fn check_new_upload(
    state: &AppState,
    request: &HookRequest,
) -> Result<HookResponse, ApiError> {
    // The client's own request headers: a browser's session cookie and
    // CSRF token, or an integration's API token, which needs the scope
    // `media:upload` and no CSRF token.
    let headers = request.event.http_request.headers();
    let user = crate::auth::user_from_headers(state, &headers)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    match &user.token_scopes {
        Some(scopes) => {
            let accepted = [leafshutter_core::tokens::Scope::MediaUpload];
            if !leafshutter_core::tokens::allows(scopes, &accepted) {
                return Err(ApiError::TokenScope(accepted.to_vec()));
            }
        }
        None => {
            let token = headers
                .get(crate::auth::CSRF_HEADER)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default();
            if !constant_time_eq(token, &user.csrf_token) {
                return Err(ApiError::Csrf);
            }
        }
    }

    let upload = &request.event.upload;
    let meta = |key: &str| {
        upload
            .metadata
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    };
    // A replacement names the photo; it goes into that photo's album.
    let replace = match meta("replace") {
        Some(short_id) => Some(item_to_replace(&state.db, short_id).await?),
        None => None,
    };
    // `album: none` uploads into the user's photos without an album.
    let album_id = match (&replace, meta("album")) {
        (Some(item), _) => match &item.album_short_id {
            Some(album) => Some(album.as_str()),
            None => {
                crate::api::media::unfiled_for(&user, item.owner_id)?;
                None
            }
        },
        (None, Some(UNFILED)) => {
            user.permit(leafshutter_core::permissions::InstanceAction::CreateAlbum)?;
            None
        }
        (None, Some(album)) => Some(album),
        (None, None) => {
            return Err(ApiError::Invalid(
                "album: name the album to upload into, or none".into(),
            ));
        }
    };
    let album = match album_id {
        Some(album_id) => Some(
            crate::api::albums::album_for(state, &user, album_id, AlbumAction::ManageMedia).await?,
        ),
        None => None,
    };

    let filename = meta("filename")
        .unwrap_or("upload")
        .chars()
        .take(255)
        .collect::<String>();
    let size = match upload.size {
        Some(size) if !upload.size_is_deferred => size,
        _ => return Err(ApiError::Invalid("the upload must declare its size".into())),
    };
    let kind = declared_kind(meta("filetype"), &filename)
        .ok_or_else(|| ApiError::Refused(rejection_notice(&filename, &Rejection::Unknown)))?;
    let limit_mb = match kind {
        DeclaredKind::Image => state.settings.get(&MAX_IMAGE_MEGABYTES).await?,
        DeclaredKind::Video => state.settings.get(&MAX_VIDEO_MEGABYTES).await?,
    };
    if size > i64::from(limit_mb) * 1024 * 1024 {
        return Err(ApiError::Refused(too_large(
            &filename,
            kind == DeclaredKind::Video,
            limit_mb,
        )));
    }
    // The content decides again when the file is complete.
    if let Some(item) = &replace
        && (item.kind == "video") != (kind == DeclaredKind::Video)
    {
        return Err(ApiError::Refused(other_kind(
            &filename,
            item.kind == "video",
        )));
    }

    let time_zone = meta("timeZone").map(str::to_owned);
    if let Some(zone) = &time_zone
        && !leafshutter_core::capture::is_time_zone(zone)
    {
        return Err(ApiError::Invalid(format!(
            "timeZone: {zone:?} is not a time zone name"
        )));
    }
    // "gps_position,serial_numbers": what to remove from the original.
    let remove_metadata = meta("removeMetadata")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| {
            serde_json::from_value(serde_json::Value::String(name.to_owned())).map_err(|_| {
                ApiError::Invalid(format!(
                    "removeMetadata: {name:?} is not gps_position, serial_numbers, software or everything"
                ))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Texts for the new photo. A replacement keeps the photo's own texts.
    let title = meta("title").map(str::trim).filter(|t| !t.is_empty());
    let description = meta("description");
    if replace.is_some() && (title.is_some() || description.is_some()) {
        return Err(ApiError::Invalid(
            "title, description: a replacement keeps the photo's texts; change them on the photo"
                .into(),
        ));
    }
    crate::api::media::check_texts(
        title.map(|t| ("title", t)),
        description.map(|d| ("description", d)),
    )?;
    let options = UploadOptions {
        title: title.map(str::to_owned),
        description: description.map(str::to_owned),
        remove_metadata,
        time_zone,
        last_modified_ms: meta("lastModified").and_then(|v| v.parse().ok()),
        add_duplicates: meta("duplicates") == Some("add"),
        external_id: meta("externalId").map(|v| v.chars().take(200).collect()),
        replace: replace.as_ref().map(|item| item.id),
    };

    // The upload ID is the secret in the upload URL.
    let tus_id = Secret::generate(&mut rand::rng()).expose().to_owned();
    sqlx::query!(
        "INSERT INTO uploads (id, tus_id, user_id, album_id, filename, declared_size, options)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        crate::db::new_id(),
        tus_id,
        user.user_id,
        album.as_ref().map(|a| a.row.id),
        filename,
        size,
        sqlx::types::Json(&options) as _,
    )
    .execute(&state.db)
    .await?;
    tracing::info!(
        upload = tus_id,
        album = album.as_ref().map_or("none", |a| a.row.short_id.as_str()),
        by = %user.user_id,
        size,
        "upload started"
    );
    Ok(HookResponse {
        change_file_info: Some(ChangeFileInfo { id: tus_id }),
        ..HookResponse::default()
    })
}

/// The files tusd keeps for an upload: the data and its `.info` file.
pub fn tus_files(dir: &Path, tus_id: &str) -> Option<[PathBuf; 2]> {
    // Only IDs this server chose; never a path from elsewhere.
    Secret::parse(tus_id).ok()?;
    Some([dir.join(tus_id), dir.join(format!("{tus_id}.info"))])
}

fn remove_tus_files(dir: &Path, tus_id: &str) {
    for path in tus_files(dir, tus_id).into_iter().flatten() {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "cannot delete an upload file")
            }
        }
    }
}

/// After the server handled the file, or the client cancelled: tusd's copy
/// goes. A cancelled upload's record goes too; a finished one keeps its
/// result for clients that missed the response.
async fn finished(state: &AppState, request: &HookRequest) -> anyhow::Result<HookResponse> {
    let tus_id = &request.event.upload.id;
    remove_tus_files(&state.uploads.dir, tus_id);
    if request.kind == "post-terminate" {
        sqlx::query!("DELETE FROM uploads WHERE tus_id = $1", tus_id)
            .execute(&state.db)
            .await?;
    }
    Ok(HookResponse::default())
}

/// Removes uploads older than [`MAX_AGE`] and their files, and files in the
/// upload directory that belong to no upload. Run regularly by the worker.
pub async fn remove_stale(db: &PgPool, dir: &Path) -> anyhow::Result<u64> {
    let stale: Vec<String> = sqlx::query_scalar!(
        "DELETE FROM uploads WHERE created_at < now() - make_interval(secs => $1) RETURNING tus_id",
        MAX_AGE.as_secs_f64(),
    )
    .fetch_all(db)
    .await?;
    for tus_id in &stale {
        remove_tus_files(dir, tus_id);
    }

    // Files nobody knows about, for example after a crash.
    let known: std::collections::HashSet<String> =
        sqlx::query_scalar!("SELECT tus_id FROM uploads")
            .fetch_all(db)
            .await?
            .into_iter()
            .collect();
    let mut orphans = 0;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let id = name.strip_suffix(".info").unwrap_or(&name);
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().unwrap_or_default() > MAX_AGE);
            if path.is_file() && old && !known.contains(id) {
                std::fs::remove_file(&path)?;
                orphans += 1;
            }
        }
    }
    Ok(stale.len() as u64 + orphans)
}

pub mod accept;

#[cfg(test)]
mod accept_tests;
#[cfg(test)]
mod replace_tests;
#[cfg(test)]
pub(crate) mod tests;
