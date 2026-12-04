//! The admin overview (#74): is everything processed, and did anything fail?
//!
//! Editors see their own albums' counts and their recently changed albums.
//! Admins see the whole instance and the background jobs (running, waiting
//! and failed, with the photo each one is about).

use axum::Json;
use axum::extract::State;
use leafshutter_core::permissions::InstanceAction;
use serde::Serialize;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;

/// What the overview shows.
#[derive(Debug, Serialize, ToSchema)]
pub struct Overview {
    /// Albums, photos and videos not in the trash: all of them for admins,
    /// the user's own for editors.
    pub albums: i64,
    pub photos: i64,
    pub videos: i64,
    /// Bytes used by the originals and every file made from them.
    pub storage_bytes: i64,
    /// Background jobs; only for admins.
    pub jobs: Option<Jobs>,
    /// The most recently changed albums the user may change.
    pub recent_albums: Vec<RecentAlbum>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Jobs {
    /// Running now, with progress.
    pub running: Vec<JobEntry>,
    /// How many wait to run, and the next of them.
    pub waiting: i64,
    pub next: Vec<JobEntry>,
    /// Out of attempts, newest first.
    pub failed: Vec<JobEntry>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct JobEntry {
    pub id: Uuid,
    /// For example `process_media`.
    pub kind: String,
    /// 0 to 1 while running, if the job reports it.
    pub progress: Option<f32>,
    pub attempts: i32,
    /// The error of the last attempt.
    pub error: Option<String>,
    /// When it was queued, started, or failed.
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    /// The photo or video the job is about, if any.
    pub item: Option<JobItem>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct JobItem {
    /// Short ID of the photo.
    pub id: String,
    /// Its title, else its file name.
    pub name: String,
    /// Short ID of its album.
    pub album: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RecentAlbum {
    /// Short ID.
    pub id: String,
    pub title: String,
    /// `public`, `unlisted` or `private` (its own setting).
    pub visibility: String,
    /// The album's last change or newest photo, whichever is later.
    #[serde(with = "time::serde::rfc3339")]
    pub changed_at: OffsetDateTime,
}

struct JobRow {
    id: Uuid,
    kind: String,
    progress: Option<f32>,
    attempts: i32,
    last_error: Option<String>,
    at: OffsetDateTime,
    photo: Option<String>,
    name: Option<String>,
    album: Option<String>,
}

impl From<JobRow> for JobEntry {
    fn from(r: JobRow) -> Self {
        let item = match (r.photo, r.album) {
            (Some(id), Some(album)) => Some(JobItem {
                id,
                name: r.name.unwrap_or_default(),
                album,
            }),
            _ => None,
        };
        Self {
            id: r.id,
            kind: r.kind,
            progress: r.progress,
            attempts: r.attempts,
            error: r.last_error,
            at: r.at,
            item,
        }
    }
}

/// Jobs with one status, with the photo from their payload.
async fn jobs(state: &AppState, status: &str, limit: i64) -> Result<Vec<JobEntry>, ApiError> {
    let rows = sqlx::query_as!(
        JobRow,
        r#"SELECT j.id, j.kind, j.progress, j.attempts, j.last_error,
                  CASE WHEN j.status = 'queued' THEN j.created_at ELSE j.updated_at END AS "at!",
                  m.short_id AS "photo?",
                  coalesce(nullif(m.title, ''), m.original_filename) AS "name?",
                  a.short_id AS "album?"
           FROM jobs j
           LEFT JOIN media_items m ON m.id::text = j.payload->>'item'
           LEFT JOIN albums a ON a.id = m.album_id
           WHERE j.status = $1
           ORDER BY CASE WHEN j.status = 'queued' THEN j.priority END DESC,
                    CASE WHEN j.status = 'queued' THEN j.run_after END,
                    j.updated_at DESC, j.id
           LIMIT $2"#,
        status,
        limit
    )
    .fetch_all(&state.db)
    .await?;
    Ok(rows.into_iter().map(JobEntry::from).collect())
}

/// Counts, background jobs and recently changed albums for the overview.
#[utoipa::path(
    get,
    path = "/api/v1/admin/overview",
    tag = "admin",
    responses(
        (status = OK, body = Overview),
        (status = UNAUTHORIZED, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody, description = "Viewers have no overview"),
    )
)]
pub async fn overview(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Overview>, ApiError> {
    user.permit(InstanceAction::CreateAlbum)?;
    let all = user.permit(InstanceAction::ManageJobs).is_ok();
    // Albums the user may change: all for admins, their own for editors.
    let counts = sqlx::query!(
        r#"WITH mine AS (
               SELECT id FROM albums
               WHERE trashed_at IS NULL AND ($1 OR owner_id = $2)
           ), items AS (
               SELECT m.id, m.kind FROM media_items m
               WHERE m.trashed_at IS NULL AND m.album_id IN (SELECT id FROM mine)
           )
           SELECT (SELECT count(*) FROM mine) AS "albums!",
                  (SELECT count(*) FROM items WHERE kind = 'image') AS "photos!",
                  (SELECT count(*) FROM items WHERE kind = 'video') AS "videos!",
                  (SELECT coalesce(sum(f.byte_size), 0)::bigint FROM media_files f
                   JOIN media_items m ON m.id = f.item_id
                   WHERE $1 OR m.owner_id = $2) AS "storage!""#,
        all,
        user.user_id,
    )
    .fetch_one(&state.db)
    .await?;
    let recent_albums = sqlx::query!(
        r#"SELECT a.short_id, a.title, a.visibility,
                  greatest(a.updated_at, (SELECT max(m.created_at) FROM media_items m
                                          WHERE m.album_id = a.id)) AS "changed_at!"
           FROM albums a
           WHERE a.trashed_at IS NULL AND ($1 OR a.owner_id = $2)
           ORDER BY 4 DESC, a.id
           LIMIT 6"#,
        all,
        user.user_id,
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| RecentAlbum {
        id: r.short_id,
        title: r.title,
        visibility: r.visibility,
        changed_at: r.changed_at,
    })
    .collect();
    let jobs = if all {
        let waiting =
            sqlx::query_scalar!(r#"SELECT count(*) AS "count!" FROM jobs WHERE status = 'queued'"#)
                .fetch_one(&state.db)
                .await?;
        Some(Jobs {
            running: jobs(&state, "running", 50).await?,
            waiting,
            next: jobs(&state, "queued", 10).await?,
            failed: jobs(&state, "failed", 100).await?,
        })
    } else {
        None
    };
    Ok(Json(Overview {
        albums: counts.albums,
        photos: counts.photos,
        videos: counts.videos,
        storage_bytes: counts.storage,
        jobs,
        recent_albums,
    }))
}

#[cfg(test)]
mod tests;
