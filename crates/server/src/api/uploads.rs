//! Results of uploads, for clients that missed tusd's final response, and
//! the uploader's defaults.

use axum::Json;
use axum::extract::{Path, State};
use serde::Serialize;
use utoipa::ToSchema;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use super::metadata::RemovalGroup;
use crate::auth::CurrentUser;
use crate::uploads::accept::UploadResult;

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
