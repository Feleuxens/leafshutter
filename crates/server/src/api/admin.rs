//! The admin area's API: background jobs and settings.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use leafshutter_core::permissions::InstanceAction;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;
use crate::jobs::queue;
use crate::settings::SettingView;

/// A background job that ran out of attempts.
#[derive(Debug, Serialize, ToSchema)]
pub struct FailedJob {
    pub id: Uuid,
    pub kind: String,
    pub attempts: i32,
    pub last_error: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub failed_at: OffsetDateTime,
}

/// Background jobs that failed, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/admin/jobs/failed",
    tag = "admin",
    responses(
        (status = OK, body = Vec<FailedJob>),
        (status = UNAUTHORIZED, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    )
)]
pub async fn failed_jobs(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<FailedJob>>, ApiError> {
    user.permit(InstanceAction::ManageJobs)?;
    let jobs = queue::list_failed(&state.db, 200).await?;
    Ok(Json(
        jobs.into_iter()
            .map(|j| FailedJob {
                id: j.id,
                kind: j.kind,
                attempts: j.attempts,
                last_error: j.last_error,
                failed_at: j.failed_at,
            })
            .collect(),
    ))
}

/// Runs a failed job again, with a fresh set of attempts.
#[utoipa::path(
    post,
    path = "/api/v1/admin/jobs/{id}/retry",
    tag = "admin",
    params(("id" = Uuid, Path), ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn retry_job(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageJobs)?;
    if queue::retry_failed(&state.db, id).await? {
        tracing::info!(job = %id, by = %user.user_id, "failed job queued again");
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}

/// Deletes a failed job.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/jobs/{id}",
    tag = "admin",
    params(("id" = Uuid, Path), ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn discard_job(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageJobs)?;
    if queue::discard_failed(&state.db, id).await? {
        tracing::info!(job = %id, by = %user.user_id, "failed job discarded");
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}

/// A setting as the admin area shows it. Secret values are never sent.
#[derive(Debug, Serialize, ToSchema)]
pub struct Setting {
    pub key: String,
    pub description: String,
    /// The value is encrypted at rest and never returned.
    pub secret: bool,
    /// The current value, or the default when none is stored. Always null for
    /// secrets.
    #[schema(value_type = Option<Object>)]
    pub value: Option<Value>,
    #[schema(value_type = Option<Object>)]
    pub default: Option<Value>,
    /// A value is stored (for secrets: one is set).
    pub is_set: bool,
}

impl From<SettingView> for Setting {
    fn from(v: SettingView) -> Self {
        Self {
            key: v.key.to_owned(),
            description: v.description.to_owned(),
            secret: v.secret,
            value: v.value,
            default: v.default,
            is_set: v.is_set,
        }
    }
}

/// Every setting an admin can edit.
#[utoipa::path(
    get,
    path = "/api/v1/admin/settings",
    tag = "admin",
    responses((status = OK, body = Vec<Setting>), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn list_settings(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<Setting>>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let settings = state.settings.list().await?;
    Ok(Json(settings.into_iter().map(Setting::from).collect()))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SettingValue {
    #[schema(value_type = Object)]
    pub value: Value,
}

/// Changes a setting. Infrastructure settings can't be changed here: they are
/// environment variables.
#[utoipa::path(
    put,
    path = "/api/v1/admin/settings/{key}",
    tag = "admin",
    request_body = SettingValue,
    params(("key" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = NOT_FOUND, body = ErrorBody, description = "No such setting"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "The value isn't allowed"),
        (status = FORBIDDEN, body = ErrorBody),
    )
)]
pub async fn set_setting(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(key): Path<String>,
    Json(body): Json<SettingValue>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    state
        .settings
        .set_json(&key, &body.value, Some(user.user_id))
        .await?;
    tracing::info!(setting = key, by = %user.user_id, "setting changed");
    Ok(StatusCode::NO_CONTENT)
}

/// Resets a setting to its default (for secrets: removes it).
#[utoipa::path(
    delete,
    path = "/api/v1/admin/settings/{key}",
    tag = "admin",
    params(("key" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn reset_setting(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(key): Path<String>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    state.settings.reset(&key).await?;
    tracing::info!(setting = key, by = %user.user_id, "setting reset");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct HandOver {
    /// Username of the admin who becomes the owner.
    pub username: String,
}

/// Hands the owner role to an admin. The current owner becomes an admin.
#[utoipa::path(
    post,
    path = "/api/v1/admin/ownership",
    tag = "admin",
    request_body = HandOver,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "No active admin with this username"),
        (status = FORBIDDEN, body = ErrorBody),
    )
)]
pub async fn hand_over_ownership(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<HandOver>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::TransferOwnership)?;
    match crate::owner::hand_over(&state.db, user.user_id, &body.username).await {
        Ok(to) => {
            tracing::info!(from = %user.user_id, %to, "owner role handed over");
            Ok(StatusCode::NO_CONTENT)
        }
        Err(crate::owner::HandOverError::NoSuchAdmin) => Err(ApiError::Invalid(
            "there is no active admin with this username".into(),
        )),
        Err(crate::owner::HandOverError::Database(e)) => Err(e.into()),
    }
}
