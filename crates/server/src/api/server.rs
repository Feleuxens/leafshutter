//! The admin area's Server section: version, address, storage, the running
//! workers, and the limits they use (see `worker_limits`).

use axum::Json;
use axum::extract::State;
use leafshutter_core::permissions::InstanceAction;
use serde::Serialize;
use time::OffsetDateTime;
use utoipa::ToSchema;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;
use crate::worker_limits::{self, Fixed, WorkerLimits};

/// A worker counts as running when it reported within this many seconds.
const ACTIVE_SECONDS: i64 = 90;

#[derive(Debug, Serialize, ToSchema)]
pub struct ServerInfo {
    /// Leafshutter's version.
    pub version: String,
    /// `LEAFSHUTTER_PUBLIC_URL`, or none.
    pub public_url: Option<String>,
    /// Bytes used by originals and everything made from them.
    pub storage_bytes: i64,
    /// Workers that reported in the last day, newest first.
    pub workers: Vec<WorkerEntry>,
    /// The limits the newest running worker uses. Without a running worker:
    /// the settings and defaults, which apply when one starts.
    pub limits: WorkerLimits,
    /// `limits` comes from a running worker (and so knows which values the
    /// environment fixes).
    pub from_worker: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WorkerEntry {
    /// Host name and process ID.
    pub id: String,
    pub version: String,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub seen_at: OffsetDateTime,
    /// Reported within the last 90 seconds.
    pub running: bool,
}

/// What the server runs with.
#[utoipa::path(
    get,
    path = "/api/v1/admin/server",
    tag = "admin",
    responses((status = OK, body = ServerInfo), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn server_info(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<ServerInfo>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let storage_bytes = sqlx::query_scalar!(
        r#"SELECT coalesce(sum(byte_size), 0)::bigint AS "bytes!" FROM media_files"#
    )
    .fetch_one(&state.db)
    .await?;
    let rows = sqlx::query!(
        r#"SELECT id, version, started_at, seen_at, settings,
                  seen_at > now() - make_interval(secs => $1) AS "running!"
           FROM workers ORDER BY seen_at DESC, id"#,
        ACTIVE_SECONDS as f64,
    )
    .fetch_all(&state.db)
    .await?;
    let reported = rows
        .iter()
        .find(|r| r.running)
        .and_then(|r| serde_json::from_value::<WorkerLimits>(r.settings.clone()).ok());
    let from_worker = reported.is_some();
    let limits = match reported {
        Some(report) => report,
        None => {
            let standard = crate::jobs::STANDARD_CONCURRENCY;
            worker_limits::effective(&state.settings, &Fixed::default(), standard).await?
        }
    };
    Ok(Json(ServerInfo {
        version: leafshutter_core::VERSION.to_owned(),
        public_url: state.public_url.as_deref().map(str::to_owned),
        storage_bytes,
        workers: rows
            .into_iter()
            .map(|r| WorkerEntry {
                id: r.id,
                version: r.version,
                started_at: r.started_at,
                seen_at: r.seen_at,
                running: r.running,
            })
            .collect(),
        limits,
        from_worker,
    }))
}

#[cfg(test)]
mod tests;

/// What the check for new releases found (#105).
#[derive(Debug, Serialize, ToSchema)]
pub struct UpdateStatus {
    /// The check is on (`updates.check`).
    pub enabled: bool,
    /// The running version.
    pub current: String,
    /// What the check contacts, for the setting's explanation.
    pub source: String,
    /// The last successful check; none before the first or while off.
    #[serde(with = "time::serde::rfc3339::option")]
    pub checked_at: Option<OffsetDateTime>,
    /// Why the last check failed, when it did.
    pub error: Option<String>,
    /// A newer stable release, when there is one.
    pub available: Option<AvailableRelease>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AvailableRelease {
    /// Its version, without a leading `v`.
    pub version: String,
    /// Its release notes.
    pub url: String,
    /// It, or a release between it and the running version, fixes security
    /// issues.
    pub security: bool,
}

/// Whether a newer release exists, from the worker's last daily check.
/// While the check is off, nothing is reported.
#[utoipa::path(
    get,
    path = "/api/v1/admin/updates",
    tag = "admin",
    responses((status = OK, body = UpdateStatus), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn update_status(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<UpdateStatus>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let enabled = state.settings.get(&crate::settings::UPDATE_CHECK).await?;
    let stored = if enabled {
        crate::updates::stored(&state.db).await?
    } else {
        None
    };
    let current = leafshutter_core::VERSION;
    let available = stored
        .as_ref()
        .and_then(|s| leafshutter_core::releases::notice(current, &s.releases))
        .map(|n| AvailableRelease {
            version: n.version,
            url: n.url,
            security: n.security,
        });
    Ok(Json(UpdateStatus {
        enabled,
        current: current.to_owned(),
        source: crate::updates::RELEASES_URL
            .split('?')
            .next()
            .unwrap_or_default()
            .to_owned(),
        checked_at: stored.as_ref().and_then(|s| s.checked_at),
        error: stored.and_then(|s| s.error),
        available,
    }))
}

/// A test of a video encoder (#50).
#[derive(Debug, Serialize, ToSchema)]
pub struct EncoderTest {
    pub id: String,
    pub encoder: crate::media::hardware::Encoder,
    /// `queued` until a worker ran it, then `passed` or `failed`.
    pub status: String,
    /// The error, when it failed.
    pub message: Option<String>,
}

#[derive(Debug, serde::Deserialize, ToSchema)]
pub struct NewEncoderTest {
    pub encoder: crate::media::hardware::Encoder,
}

/// Tests a video encoder: a worker encodes a two-second generated clip with
/// it, as H.264 and as HEVC Main 10. Ask for the outcome with the ID.
#[utoipa::path(
    post,
    path = "/api/v1/admin/encoder-tests",
    tag = "admin",
    params(("X-CSRF-Token" = String, Header)),
    request_body = NewEncoderTest,
    responses((status = ACCEPTED, body = EncoderTest), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn start_encoder_test(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<NewEncoderTest>,
) -> Result<(axum::http::StatusCode, Json<EncoderTest>), ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let id = crate::db::new_id();
    let mut tx = state.db.begin().await?;
    sqlx::query!("DELETE FROM encoder_tests WHERE created_at < now() - interval '1 day'")
        .execute(&mut *tx)
        .await?;
    sqlx::query!(
        "INSERT INTO encoder_tests (id, encoder) VALUES ($1, $2)",
        id,
        body.encoder.as_str(),
    )
    .execute(&mut *tx)
    .await?;
    crate::jobs::queue::enqueue(
        &mut *tx,
        &crate::jobs::queue::NewJob {
            kind: crate::media::hardware::TEST_ENCODER,
            payload: serde_json::json!({ "test": id }),
            // Before waiting uploads: the admin is looking at the page.
            priority: 10,
            run_after: None,
        },
    )
    .await?;
    tx.commit().await?;
    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(EncoderTest {
            id: id.to_string(),
            encoder: body.encoder,
            status: "queued".to_owned(),
            message: None,
        }),
    ))
}

/// The outcome of an encoder test.
#[utoipa::path(
    get,
    path = "/api/v1/admin/encoder-tests/{id}",
    tag = "admin",
    params(("id" = String, Path)),
    responses((status = OK, body = EncoderTest), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn encoder_test(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<EncoderTest>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let id: uuid::Uuid = id.parse().map_err(|_| ApiError::NotFound)?;
    let row = sqlx::query!(
        "SELECT encoder, status, message FROM encoder_tests WHERE id = $1",
        id
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(Json(EncoderTest {
        id: id.to_string(),
        encoder: crate::media::hardware::Encoder::parse(&row.encoder).unwrap_or_default(),
        status: row.status,
        message: row.message,
    }))
}
