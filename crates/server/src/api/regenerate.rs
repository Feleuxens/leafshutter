//! Regenerating derivatives (#44), for admins: start a run for the whole
//! instance, an album or one photo, and see how far runs are. See
//! [`crate::regenerate`].

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use leafshutter_core::permissions::InstanceAction;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;
use crate::regenerate::{self, Scope};

/// What a run covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RegenerationScope {
    /// Every photo and video.
    Instance,
    /// An album and the albums in it.
    Album,
    /// One photo or video.
    Photo,
}

/// A run to start.
#[derive(Debug, Deserialize, ToSchema)]
pub struct StartRegeneration {
    pub scope: RegenerationScope,
    /// The album's or photo's short ID; not for `instance`.
    pub id: Option<String>,
}

/// A regeneration run and how far it is.
#[derive(Debug, Serialize, ToSchema)]
pub struct Regeneration {
    pub id: Uuid,
    pub scope: RegenerationScope,
    /// The album's short ID and title, for `album`.
    pub album: Option<String>,
    pub album_title: Option<String>,
    /// The photo's short ID, for `photo`.
    pub photo: Option<String>,
    /// Photos and videos queued.
    pub total: i32,
    /// Done so far.
    pub done: i64,
    /// Failed for good; their jobs are listed under failed jobs.
    pub failed: i64,
    /// Nothing waits any more.
    pub finished: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
}

async fn response(state: &AppState, run: regenerate::Run) -> Result<Regeneration, ApiError> {
    let album = match run.album_id {
        Some(id) => crate::albums::by_id(&state.db, id).await?,
        None => None,
    };
    let photo = match run.item_id {
        Some(id) => {
            sqlx::query_scalar!("SELECT short_id FROM media_items WHERE id = $1", id)
                .fetch_optional(&state.db)
                .await?
        }
        None => None,
    };
    Ok(Regeneration {
        id: run.id,
        scope: match run.scope {
            "album" => RegenerationScope::Album,
            "item" => RegenerationScope::Photo,
            _ => RegenerationScope::Instance,
        },
        album: album.as_ref().map(|a| a.short_id.clone()),
        album_title: album.map(|a| a.title),
        photo,
        total: run.total,
        done: run.done(),
        failed: run.failed,
        finished: run.finished(),
        started_at: run.created_at,
    })
}

/// Recent regeneration runs, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/admin/regenerations",
    tag = "admin",
    responses(
        (status = OK, body = Vec<Regeneration>),
        (status = UNAUTHORIZED, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    )
)]
pub async fn list_regenerations(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<Regeneration>>, ApiError> {
    user.permit(InstanceAction::ManageJobs)?;
    let mut out = Vec::new();
    for run in regenerate::recent(&state.db, 10).await? {
        out.push(response(&state, run).await?);
    }
    Ok(Json(out))
}

/// Makes the derivatives of photos and videos again from their originals,
/// as background jobs at low priority: after sizes, quality or copyright
/// changed, or to repair lost files. Photos keep showing their current
/// files until the new ones exist.
#[utoipa::path(
    post,
    path = "/api/v1/admin/regenerations",
    tag = "admin",
    request_body = StartRegeneration,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = CREATED, body = Regeneration),
        (status = NOT_FOUND, body = ErrorBody, description = "No such album or photo"),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    )
)]
pub async fn start_regeneration(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<StartRegeneration>,
) -> Result<(StatusCode, Json<Regeneration>), ApiError> {
    user.permit(InstanceAction::ManageJobs)?;
    let id = body.id.as_deref().map(str::trim);
    let scope = match (body.scope, id) {
        (RegenerationScope::Instance, None) => Some(Scope::Instance),
        (RegenerationScope::Album, Some(id)) => {
            leafshutter_core::ids::ShortId::parse(id).map_err(|_| ApiError::NotFound)?;
            regenerate::resolve(&state.db, Some(id), None).await?
        }
        (RegenerationScope::Photo, Some(id)) => {
            leafshutter_core::ids::ShortId::parse(id).map_err(|_| ApiError::NotFound)?;
            regenerate::resolve(&state.db, None, Some(id)).await?
        }
        (RegenerationScope::Instance, Some(_)) => {
            return Err(ApiError::Invalid("id: not for the whole instance".into()));
        }
        (_, None) => return Err(ApiError::Invalid("id: name the album or photo".into())),
    }
    .ok_or(ApiError::NotFound)?;
    let run = regenerate::start(&state.db, scope, Some(user.user_id)).await?;
    tracing::info!(run = %run.id, by = %user.user_id, total = run.total, "regeneration started");
    Ok((StatusCode::CREATED, Json(response(&state, run).await?)))
}
