//! Data exports (#91): users ask for their own in their profile, admins for
//! any user under Users. Only the user and admins can download one. See
//! `crate::exports`.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use leafshutter_core::permissions::InstanceAction;
use serde::Serialize;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::{CurrentUser, SessionUser};
use crate::exports::{self, ExportRow};

/// A data export.
#[derive(Debug, Serialize, ToSchema)]
pub struct DataExport {
    pub id: String,
    /// `building`, `ready` or `failed`.
    pub state: String,
    /// From 0 to 1 while it is built.
    pub progress: f32,
    /// Photos and videos in it, once it is ready.
    pub items: i32,
    pub byte_size: Option<i64>,
    /// The name of whoever asked for it.
    pub requested_by: Option<String>,
    /// It was asked for by someone else: an admin.
    pub by_admin: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    /// After this, it is deleted.
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    /// Where to download it, once it is ready.
    pub download: Option<String>,
}

fn present(row: ExportRow) -> DataExport {
    let ready = row.state == "ready";
    DataExport {
        download: ready.then(|| format!("/api/v1/exports/{}/download", row.short_id)),
        by_admin: row.requested_by.is_some_and(|by| by != row.user_id),
        id: row.short_id,
        state: row.state,
        progress: row.progress,
        items: row.item_count,
        byte_size: row.byte_size,
        requested_by: row.requested_by_name,
        created_at: row.created_at,
        finished_at: row.finished_at,
        expires_at: row.expires_at,
    }
}

async fn listed(state: &AppState, user: Uuid) -> Result<Vec<DataExport>, ApiError> {
    Ok(exports::list(&state.db, user)
        .await?
        .into_iter()
        .map(present)
        .collect())
}

async fn start(
    state: &AppState,
    by: &SessionUser,
    user: Uuid,
) -> Result<(StatusCode, Json<DataExport>), ApiError> {
    let row = exports::request(&state.db, user, by.user_id).await?;
    tracing::info!(export = row.short_id, user = %user, by = %by.user_id, "data export requested");
    Ok((StatusCode::ACCEPTED, Json(present(row))))
}

/// The signed-in user's data exports, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/profile/exports",
    tag = "profile",
    responses((status = OK, body = Vec<DataExport>), (status = UNAUTHORIZED, body = ErrorBody))
)]
pub async fn own_exports(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<DataExport>>, ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    Ok(Json(listed(&state, user.user_id).await?))
}

/// Starts an export of the signed-in user's data, or returns the one being
/// built. When it is ready, the user gets an email if email is set up.
#[utoipa::path(
    post,
    path = "/api/v1/profile/exports",
    tag = "profile",
    params(("X-CSRF-Token" = String, Header)),
    responses((status = ACCEPTED, body = DataExport), (status = UNAUTHORIZED, body = ErrorBody))
)]
pub async fn request_own_export(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<(StatusCode, Json<DataExport>), ApiError> {
    user.permit(InstanceAction::ManageOwnAccount)?;
    let id = user.user_id;
    start(&state, &user, id).await
}

async fn existing_user(state: &AppState, id: Uuid) -> Result<(), ApiError> {
    sqlx::query_scalar!("SELECT id FROM users WHERE id = $1", id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(())
}

/// A user's data exports, for admins.
#[utoipa::path(
    get,
    path = "/api/v1/admin/users/{id}/exports",
    tag = "users",
    params(("id" = Uuid, Path)),
    responses(
        (status = OK, body = Vec<DataExport>),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    )
)]
pub async fn user_exports(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<DataExport>>, ApiError> {
    user.permit(InstanceAction::ManageUsers)?;
    existing_user(&state, id).await?;
    Ok(Json(listed(&state, id).await?))
}

/// Starts an export of any user's data, for admins. The admin gets the
/// email when it is ready; the user sees it in their profile too.
#[utoipa::path(
    post,
    path = "/api/v1/admin/users/{id}/exports",
    tag = "users",
    params(("id" = Uuid, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = ACCEPTED, body = DataExport),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    )
)]
pub async fn request_user_export(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<(StatusCode, Json<DataExport>), ApiError> {
    user.permit(InstanceAction::ManageUsers)?;
    existing_user(&state, id).await?;
    start(&state, &user, id).await
}

/// Downloads a data export, as an attachment. Only for the user whose data
/// it is and for admins; 404 for everyone else, and once it expired.
#[utoipa::path(
    get,
    path = "/api/v1/exports/{id}/download",
    tag = "profile",
    params(("id" = String, Path)),
    responses(
        (status = OK, content_type = "application/zip", body = Vec<u8>),
        (status = NOT_FOUND, body = ErrorBody),
        (status = UNAUTHORIZED, body = ErrorBody),
    )
)]
pub async fn download_export(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let row = exports::by_short_id(&state.db, &id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let allowed = (row.user_id == user.user_id
        && user.permit(InstanceAction::ManageOwnAccount).is_ok())
        || user.permit(InstanceAction::ManageUsers).is_ok();
    // Others learn nothing, not even that it exists.
    if !allowed {
        return Err(ApiError::NotFound);
    }
    let expired = row
        .expires_at
        .is_none_or(|at| at <= OffsetDateTime::now_utc());
    let (Some(storage_path), Some(byte_size)) = (row.storage_path, row.byte_size) else {
        return Err(ApiError::NotFound);
    };
    if row.state != "ready" || expired {
        return Err(ApiError::NotFound);
    }
    let username = sqlx::query_scalar!("SELECT username FROM users WHERE id = $1", row.user_id)
        .fetch_one(&state.db)
        .await?;
    let file = crate::media::serve::StoredFile {
        id: row.id,
        storage_path,
        byte_size,
    };
    let mut response =
        crate::media::serve::deliver(&state, &file, "application/zip", false, &method, &headers)
            .await?;
    let name = exports::file_name(&username, row.finished_at.unwrap_or(row.created_at));
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&crate::media::downloads::disposition(&name))
            .map_err(|e| ApiError::Internal(e.into()))?,
    );
    Ok(response)
}
