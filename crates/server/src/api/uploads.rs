//! Results of uploads, for clients that missed tusd's final response, the
//! uploader's defaults, and the check for files an album already has.

use axum::Json;
use axum::extract::{Path, State};
use leafshutter_core::permissions::{AlbumAction, InstanceAction};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use super::metadata::RemovalGroup;
use crate::auth::CurrentUser;
use crate::uploads::UNFILED;
use crate::uploads::accept::{UploadResult, item_link};

/// What the uploader starts with.
#[derive(Debug, Serialize, ToSchema)]
pub struct UploadDefaults {
    /// Metadata removed from originals unless the photographer changes it
    /// for the batch (Settings → Privacy).
    pub remove_metadata: Vec<RemovalGroup>,
}

/// The uploader's defaults, for those who may upload.
#[utoipa::path(
    get,
    path = "/api/v1/uploads/defaults",
    tag = "uploads",
    responses((status = OK, body = UploadDefaults), (status = FORBIDDEN, body = ErrorBody)),
    security(("session" = []), ("token" = ["media:upload"]))
)]
pub async fn upload_defaults(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<UploadDefaults>, ApiError> {
    user.permit(leafshutter_core::permissions::InstanceAction::CreateAlbum)?;
    let remove = state
        .settings
        .get(&crate::settings::REMOVE_METADATA_ON_UPLOAD)
        .await?;
    Ok(Json(UploadDefaults {
        remove_metadata: remove.into_iter().map(Into::into).collect(),
    }))
}

/// What happened to an upload, by its tus upload ID (the last part of the
/// upload URL). Kept for 24 hours; only the uploader may ask.
#[utoipa::path(
    get,
    path = "/api/v1/uploads/{id}",
    tag = "uploads",
    params(("id" = String, Path, description = "The tus upload ID")),
    responses(
        (status = OK, body = UploadResult),
        (status = NOT_FOUND, body = ErrorBody, description = "Unknown, expired, someone else's, or not finished yet"),
    ),
    security(("session" = []), ("token" = ["media:upload"]))
)]
pub async fn upload_result(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<UploadResult>, ApiError> {
    user.permit(leafshutter_core::permissions::InstanceAction::ManageOwnAccount)?;
    let result = sqlx::query_scalar!(
        r#"SELECT result AS "result!: sqlx::types::Json<UploadResult>" FROM uploads
           WHERE tus_id = $1 AND user_id = $2 AND result IS NOT NULL"#,
        id,
        user.user_id
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(Json(result.0))
}

/// Checksums asked for in one request, at most.
pub const MAX_CHECKSUMS: usize = 1000;

/// Files a client is about to upload, by checksum.
#[derive(Debug, Deserialize, ToSchema)]
pub struct DuplicateCheck {
    /// The album's short ID, or `none` for photos without an album: the
    /// `album` upload metadata.
    pub album: String,
    /// SHA-256 of each file's bytes, as 64 hexadecimal digits. At most 1000.
    pub sha256: Vec<String>,
}

/// A file the target already has.
#[derive(Debug, Serialize, ToSchema)]
pub struct KnownFile {
    /// The checksum, in lowercase.
    pub sha256: String,
    /// The existing item's short ID.
    pub item: String,
    /// The existing item's page.
    pub link: String,
}

/// Which of these files the album already has, so a client can skip them
/// before sending them. Uploading one anyway gives the same answer
/// (`duplicate_file`) after the upload. Only those who may upload into the
/// album may ask: for anyone else the answer would tell what it contains.
#[utoipa::path(
    post,
    path = "/api/v1/uploads/duplicates",
    tag = "uploads",
    request_body = DuplicateCheck,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = Vec<KnownFile>),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = NOT_FOUND, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["media:upload"]))
)]
pub async fn check_duplicates(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<DuplicateCheck>,
) -> Result<Json<Vec<KnownFile>>, ApiError> {
    // The same checks as starting an upload into this target.
    let (album_id, slug) = if body.album == UNFILED {
        user.permit(InstanceAction::CreateAlbum)?;
        (None, None)
    } else {
        let album =
            super::albums::album_for(&state, &user, &body.album, AlbumAction::ManageMedia).await?;
        (Some(album.row.id), Some(album.row.slug))
    };
    if body.sha256.len() > MAX_CHECKSUMS {
        return Err(ApiError::Invalid(format!(
            "sha256: at most {MAX_CHECKSUMS} checksums per request"
        )));
    }
    let checksums = body
        .sha256
        .iter()
        .map(|hex| {
            parse_sha256(hex).ok_or_else(|| {
                ApiError::Invalid(format!("sha256: {hex:?} is not 64 hexadecimal digits"))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Matches the check after an upload (`uploads::accept`): the same album,
    // or the uploader's own photos without an album; not in the trash.
    let rows = sqlx::query!(
        r#"SELECT DISTINCT ON (original_sha256) original_sha256, short_id
           FROM media_items
           WHERE album_id IS NOT DISTINCT FROM $1 AND ($1 IS NOT NULL OR owner_id = $3)
             AND original_sha256 = ANY($2::bytea[]) AND trashed_at IS NULL
           ORDER BY original_sha256, created_at"#,
        album_id,
        &checksums[..],
        user.user_id,
    )
    .fetch_all(&state.db)
    .await?;
    let known = rows
        .into_iter()
        .map(|row| KnownFile {
            sha256: hex_of(&row.original_sha256),
            link: item_link(slug.as_deref(), &row.short_id),
            item: row.short_id,
        })
        .collect();
    Ok(Json(known))
}

fn parse_sha256(hex: &str) -> Option<Vec<u8>> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..64)
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
