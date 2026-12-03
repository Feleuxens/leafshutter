//! Results of uploads, for clients that missed tusd's final response.

use axum::Json;
use axum::extract::{Path, State};

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;
use crate::uploads::accept::UploadResult;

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
    )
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
