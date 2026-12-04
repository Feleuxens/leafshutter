//! The admin area's Server section: version, address, storage, the running
//! workers, and the limits they use (see `worker_limits`).

use std::collections::BTreeMap;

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
            let defaults: BTreeMap<&'static str, usize> =
                crate::jobs::STANDARD_CONCURRENCY.iter().copied().collect();
            worker_limits::effective(&state.settings, &Fixed::default(), &defaults).await?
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
