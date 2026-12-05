//! The Status section (#74), for admins: is everything processed, and did
//! anything fail? Counts, background jobs (running, waiting and failed, with
//! the photo each one is about) and the recently changed albums.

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

/// What the Status section shows.
#[derive(Debug, Serialize, ToSchema)]
pub struct Overview {
    /// Albums, photos and videos not in the trash.
    pub albums: i64,
    pub photos: i64,
    pub videos: i64,
    /// Bytes used by the originals and every file made from them.
    pub storage_bytes: i64,
    /// Jobs running now, with progress.
    pub running: Vec<JobEntry>,
    /// How many jobs wait to run.
    pub waiting: i64,
    /// Jobs out of attempts, newest first.
    pub failed: Vec<JobEntry>,
    /// The most recently changed albums.
    pub recent_albums: Vec<RecentAlbum>,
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
    /// When it started or failed.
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
        r#"SELECT j.id, j.kind, j.progress, j.attempts, j.last_error, j.updated_at AS at,
                  m.short_id AS "photo?",
                  coalesce(nullif(m.title, ''), m.original_filename) AS "name?",
                  a.short_id AS "album?"
           FROM jobs j
           LEFT JOIN media_items m ON m.id = CASE WHEN j.payload->>'item' ~ '^[0-9a-f-]{36}$'
                                                  THEN (j.payload->>'item')::uuid END
           LEFT JOIN albums a ON a.id = m.album_id
           WHERE j.status = $1
           ORDER BY j.updated_at DESC, j.id
           LIMIT $2"#,
        status,
        limit
    )
    .fetch_all(&state.db)
    .await?;
    Ok(rows.into_iter().map(JobEntry::from).collect())
}

/// Counts, background jobs and recently changed albums.
#[utoipa::path(
    get,
    path = "/api/v1/admin/overview",
    tag = "admin",
    responses(
        (status = OK, body = Overview),
        (status = UNAUTHORIZED, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    )
)]
pub async fn overview(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Overview>, ApiError> {
    user.permit(InstanceAction::ManageJobs)?;
    let counts = sqlx::query!(
        r#"SELECT (SELECT count(*) FROM albums WHERE trashed_at IS NULL) AS "albums!",
                  (SELECT count(*) FROM media_items WHERE trashed_at IS NULL AND kind = 'image') AS "photos!",
                  (SELECT count(*) FROM media_items WHERE trashed_at IS NULL AND kind = 'video') AS "videos!",
                  (SELECT coalesce(sum(byte_size), 0)::bigint FROM media_files) AS "storage!",
                  (SELECT count(*) FROM jobs WHERE status = 'queued') AS "waiting!""#
    )
    .fetch_one(&state.db);
    let recent_albums = sqlx::query_as!(
        RecentAlbum,
        r#"SELECT a.short_id AS id, a.title, a.visibility,
                  greatest(a.updated_at, (SELECT max(m.created_at) FROM media_items m
                                          WHERE m.album_id = a.id)) AS "changed_at!"
           FROM albums a
           WHERE a.trashed_at IS NULL
           ORDER BY 4 DESC, a.id
           LIMIT 6"#
    )
    .fetch_all(&state.db);
    let (counts, recent_albums, running, failed) = tokio::try_join!(
        async { Ok::<_, ApiError>(counts.await?) },
        async { Ok(recent_albums.await?) },
        jobs(&state, "running", 50),
        jobs(&state, "failed", 100),
    )?;
    Ok(Json(Overview {
        albums: counts.albums,
        photos: counts.photos,
        videos: counts.videos,
        storage_bytes: counts.storage,
        running,
        waiting: counts.waiting,
        failed,
        recent_albums,
    }))
}

#[cfg(test)]
mod tests;
