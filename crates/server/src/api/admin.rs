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
    after_setting_change(&state, &key).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Background work a changed setting needs: downloads made ahead of time,
/// and maintenance mode applying at once.
async fn after_setting_change(state: &AppState, key: &str) -> Result<(), ApiError> {
    use crate::media::downloads::ahead;
    if key == crate::settings::MAINTENANCE.key {
        state.maintenance.forget();
    }
    if ahead::moves_the_night(key) {
        ahead::schedule_night(&state.db, &state.settings).await?;
    }
    if ahead::changes_all_downloads(key) {
        ahead::changed(&state.db, &state.settings, ahead::Scope::All).await;
    }
    Ok(())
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
    after_setting_change(&state, &key).await?;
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

/// A redirect from an old URL.
#[derive(Debug, Serialize, ToSchema)]
pub struct Redirect {
    /// The old path, for example `/a/old-slug`.
    pub path: String,
    /// What it points to: `album`, `user` or `page`.
    pub target_kind: String,
    /// The target album's short ID, current slug and title.
    pub album: Option<String>,
    pub album_slug: Option<String>,
    pub album_title: Option<String>,
    /// The target user's current username.
    pub username: Option<String>,
    /// The target page's current slug.
    pub page: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Last time a visitor followed it; null if never.
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
}

/// Every redirect, least recently used first.
#[utoipa::path(
    get,
    path = "/api/v1/admin/redirects",
    tag = "admin",
    responses((status = OK, body = Vec<Redirect>), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn list_redirects(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<Redirect>>, ApiError> {
    user.permit(InstanceAction::ManageRedirects)?;
    let rows = crate::redirects::list(&state.db).await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| Redirect {
                path: r.old_path,
                target_kind: r.target_kind,
                album: r.album_short_id,
                album_slug: r.album_slug,
                album_title: r.album_title,
                username: r.username,
                page: r.page_slug,
                created_at: r.created_at,
                last_used_at: r.last_used_at,
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewRedirect {
    /// The old link, as a path (`/album/43n`) or the old site's full URL.
    pub path: String,
    /// Short ID of the album it leads to.
    pub album: String,
}

/// Adds a redirect from an old link to an album, or points an existing one
/// at another album. Visitors follow it only while they may open the album;
/// for an unlisted album they never do, since the old link carries no secret.
#[utoipa::path(
    post,
    path = "/api/v1/admin/redirects",
    tag = "admin",
    request_body = NewRedirect,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = CREATED, body = Redirect),
        (status = NOT_FOUND, body = ErrorBody, description = "No such album"),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "Not a usable old link"),
    )
)]
pub async fn add_redirect(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<NewRedirect>,
) -> Result<(StatusCode, Json<Redirect>), ApiError> {
    user.permit(InstanceAction::ManageRedirects)?;
    let path = crate::redirects::old_link_path(&body.path).ok_or_else(|| {
        ApiError::Invalid(
            "path: enter the old link, for example /album/43n or its full address; \
             Leafshutter's own addresses can't be redirected"
                .into(),
        )
    })?;
    let album = crate::albums::by_short_id(&state.db, &body.album)
        .await?
        .ok_or(ApiError::NotFound)?;
    crate::redirects::add_old_link(&state.db, &path, album.id).await?;
    tracing::info!(path, album = body.album, by = %user.user_id, "redirect added");
    let row = crate::redirects::list(&state.db)
        .await?
        .into_iter()
        .find(|r| r.old_path == path)
        .ok_or(ApiError::NotFound)?;
    Ok((
        StatusCode::CREATED,
        Json(Redirect {
            path: row.old_path,
            target_kind: row.target_kind,
            album: row.album_short_id,
            album_slug: row.album_slug,
            album_title: row.album_title,
            username: row.username,
            page: row.page_slug,
            created_at: row.created_at,
            last_used_at: row.last_used_at,
        }),
    ))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct RedirectQuery {
    /// The old path to stop redirecting, for example `/a/old-slug`.
    pub path: String,
}

/// Deletes a redirect. The old URL then answers 404.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/redirects",
    tag = "admin",
    params(RedirectQuery, ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn delete_redirect(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    axum::extract::Query(query): axum::extract::Query<RedirectQuery>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageRedirects)?;
    if crate::redirects::delete(&state.db, &query.path).await? {
        tracing::info!(path = query.path, by = %user.user_id, "redirect deleted");
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}
