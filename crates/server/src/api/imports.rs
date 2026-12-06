//! Settings → Import: check a Chevereto instance, then start, pause, resume
//! and stop its import, and follow it. The work happens in the worker (see
//! `crate::imports` and `crate::chevereto::job`); these routes only change
//! the import's state and queue jobs. For admins.

use axum::Json;
use axum::extract::State;
use leafshutter_core::permissions::InstanceAction;
use serde_json::json;
use uuid::Uuid;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;
use crate::imports::ImportStatus;
use crate::jobs::queue::{NewJob, enqueue};

/// The newest import with its statistics; null before the first check.
#[utoipa::path(
    get,
    path = "/api/v1/admin/import",
    tag = "admin",
    responses((status = OK, body = Option<ImportStatus>), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn get_import(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Option<ImportStatus>>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    Ok(Json(crate::imports::latest(&state.db).await?))
}

async fn current(state: &AppState) -> Result<ImportStatus, ApiError> {
    crate::imports::latest(&state.db)
        .await?
        .ok_or(ApiError::NotFound)
}

fn wrong_state(action: &str, status: &ImportStatus) -> ApiError {
    ApiError::Conflict(format!(
        "the import can't {action} while it is {}",
        status.state
    ))
}

/// Checks the Chevereto instance the worker is configured for: the worker
/// reads its database and image folder and writes the report.
#[utoipa::path(
    post,
    path = "/api/v1/admin/import/check",
    tag = "admin",
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = ImportStatus),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "An import is running"),
    )
)]
pub async fn check_import(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<ImportStatus>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let id = crate::db::new_id();
    let mut tx = state.db.begin().await?;
    let inserted = sqlx::query!(
        "INSERT INTO imports (id, source, state, started_by) VALUES ($1, 'chevereto', 'checking', $2)",
        id,
        user.user_id,
    )
    .execute(&mut *tx)
    .await;
    if let Err(sqlx::Error::Database(e)) = &inserted
        && e.constraint() == Some("imports_one_active")
    {
        return Err(ApiError::Conflict(
            "an import is being checked or running; wait for it, or stop it first".into(),
        ));
    }
    inserted?;
    enqueue(
        &mut *tx,
        &NewJob::new(crate::chevereto::job::CHECK, json!({ "import": id })),
    )
    .await?;
    tx.commit().await?;
    tracing::info!(import = %id, by = %user.user_id, "import check queued");
    Ok(Json(current(&state).await?))
}

async fn queue_copy(db: &sqlx::PgPool, import: Uuid) -> sqlx::Result<()> {
    let waiting = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM jobs WHERE kind = $1 AND payload->>'import' = $2::text
                          AND status IN ('queued', 'running')) AS "waiting!""#,
        crate::chevereto::job::COPY,
        import.to_string(),
    )
    .fetch_one(db)
    .await?;
    if !waiting {
        enqueue(
            db,
            &NewJob::new(crate::chevereto::job::COPY, json!({ "import": import })),
        )
        .await?;
    }
    Ok(())
}

/// Starts the import the last check found ready.
#[utoipa::path(
    post,
    path = "/api/v1/admin/import/start",
    tag = "admin",
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = ImportStatus),
        (status = NOT_FOUND, body = ErrorBody, description = "Nothing checked yet"),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "The check didn't find it ready"),
    )
)]
pub async fn start_import(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<ImportStatus>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let status = current(&state).await?;
    if status.state != "ready" {
        return Err(wrong_state("start", &status));
    }
    let started = sqlx::query!(
        "UPDATE imports SET state = 'running', started_at = now(), started_by = $2
         WHERE id = $1 AND state = 'ready'",
        status.id,
        user.user_id,
    )
    .execute(&state.db)
    .await;
    if let Err(sqlx::Error::Database(e)) = &started
        && e.constraint() == Some("imports_one_active")
    {
        return Err(ApiError::Conflict("another import is running".into()));
    }
    started?;
    queue_copy(&state.db, status.id).await?;
    tracing::info!(import = %status.id, by = %user.user_id, "import started");
    Ok(Json(current(&state).await?))
}

/// Pauses the import: no more files are copied, and the queued processing
/// of its files waits. Jobs already running finish.
#[utoipa::path(
    post,
    path = "/api/v1/admin/import/pause",
    tag = "admin",
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = ImportStatus),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "Not running"),
    )
)]
pub async fn pause_import(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<ImportStatus>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let status = current(&state).await?;
    if !matches!(status.state.as_str(), "running" | "copied") {
        return Err(wrong_state("pause", &status));
    }
    let mut tx = state.db.begin().await?;
    sqlx::query!(
        "UPDATE imports SET state = 'paused', paused_at = now()
         WHERE id = $1 AND state IN ('running', 'copied')",
        status.id
    )
    .execute(&mut *tx)
    .await?;
    let held = crate::imports::hold(&mut *tx, status.id).await?;
    tx.commit().await?;
    tracing::info!(import = %status.id, held, by = %user.user_id, "import paused");
    Ok(Json(current(&state).await?))
}

/// Resumes a paused import where it stopped.
#[utoipa::path(
    post,
    path = "/api/v1/admin/import/resume",
    tag = "admin",
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = ImportStatus),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "Not paused"),
    )
)]
pub async fn resume_import(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<ImportStatus>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let status = current(&state).await?;
    if status.state != "paused" {
        return Err(wrong_state("resume", &status));
    }
    let mut tx = state.db.begin().await?;
    let copying = sqlx::query_scalar!(
        r#"UPDATE imports SET
               state = CASE WHEN copy_finished_at IS NULL THEN 'running' ELSE 'copied' END,
               paused_seconds = paused_seconds + extract(epoch FROM now() - paused_at),
               pauses = pauses || jsonb_build_array(jsonb_build_array(paused_at, now())),
               paused_at = NULL
           WHERE id = $1 AND state = 'paused'
           RETURNING copy_finished_at IS NULL AS "copying!""#,
        status.id
    )
    .fetch_one(&mut *tx)
    .await?;
    let released = crate::imports::release(&mut *tx, status.id).await?;
    tx.commit().await?;
    if copying {
        queue_copy(&state.db, status.id).await?;
    }
    tracing::info!(import = %status.id, released, by = %user.user_id, "import resumed");
    Ok(Json(current(&state).await?))
}

/// Stops copying for good. Files already copied are still processed.
#[utoipa::path(
    post,
    path = "/api/v1/admin/import/stop",
    tag = "admin",
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = ImportStatus),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "Not running or paused"),
    )
)]
pub async fn stop_import(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<ImportStatus>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let status = current(&state).await?;
    if !matches!(
        status.state.as_str(),
        "running" | "paused" | "checking" | "ready"
    ) {
        return Err(wrong_state("stop", &status));
    }
    let mut tx = state.db.begin().await?;
    sqlx::query!(
        "UPDATE imports SET state = 'stopped', finished_at = now(),
             paused_seconds = paused_seconds + coalesce(extract(epoch FROM now() - paused_at), 0),
             pauses = CASE WHEN paused_at IS NULL THEN pauses
                           ELSE pauses || jsonb_build_array(jsonb_build_array(paused_at, now())) END,
             paused_at = NULL
         WHERE id = $1",
        status.id
    )
    .execute(&mut *tx)
    .await?;
    crate::imports::release(&mut *tx, status.id).await?;
    tx.commit().await?;
    tracing::info!(import = %status.id, by = %user.user_id, "import stopped");
    Ok(Json(current(&state).await?))
}
