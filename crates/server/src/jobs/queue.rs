//! Database operations on the `jobs` table.

use std::time::Duration;

use serde_json::Value;
use sqlx::PgExecutor;
use sqlx::postgres::types::PgInterval;
use sqlx::types::Json;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::db::new_id;

fn interval(duration: Duration) -> PgInterval {
    PgInterval {
        months: 0,
        days: 0,
        microseconds: i64::try_from(duration.as_micros()).unwrap_or(i64::MAX),
    }
}

/// A job to add to the queue.
#[derive(Debug, Clone)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used once the first job kind exists (#39)")
)]
pub struct NewJob {
    pub kind: &'static str,
    pub payload: Value,
    pub priority: i16,
}

impl NewJob {
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used once the first job kind exists (#39)")
    )]
    pub fn new(kind: &'static str, payload: Value) -> Self {
        Self {
            kind,
            payload,
            priority: 0,
        }
    }
}

/// Adds a job. Returns its ID.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used once the first job kind exists (#39)")
)]
pub async fn enqueue(db: impl PgExecutor<'_>, job: &NewJob) -> sqlx::Result<Uuid> {
    let id = new_id();
    sqlx::query!(
        "INSERT INTO jobs (id, kind, payload, priority) VALUES ($1, $2, $3, $4)",
        id,
        job.kind,
        Json(&job.payload) as _,
        job.priority,
    )
    .execute(db)
    .await?;
    Ok(id)
}

/// A job claimed by a worker.
#[derive(Debug, Clone)]
pub struct ClaimedJob {
    pub id: Uuid,
    pub kind: String,
    pub payload: Value,
    /// Including this one.
    pub attempts: i32,
}

/// Claims the next due job of one of `kinds`: a queued job whose time has
/// come, or a running job whose lease has expired because its worker died.
/// Two workers never get the same job, because rows locked by one are
/// skipped by the other.
pub async fn claim(
    db: impl PgExecutor<'_>,
    kinds: &[String],
    worker: &str,
    lease: Duration,
) -> sqlx::Result<Option<ClaimedJob>> {
    let row = sqlx::query!(
        r#"UPDATE jobs
           SET status = 'running',
               attempts = attempts + 1,
               lease_expires_at = now() + $3,
               locked_by = $2,
               progress = NULL,
               updated_at = now()
           WHERE id = (
               SELECT id FROM jobs
               WHERE kind = ANY($1)
                 AND ((status = 'queued' AND run_after <= now())
                      OR (status = 'running' AND lease_expires_at < now()))
               ORDER BY priority DESC, run_after, id
               LIMIT 1
               FOR UPDATE SKIP LOCKED
           )
           RETURNING id, kind, payload AS "payload: Json<Value>", attempts"#,
        kinds,
        worker,
        interval(lease),
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| ClaimedJob {
        id: r.id,
        kind: r.kind,
        payload: r.payload.0,
        attempts: r.attempts,
    }))
}

/// Extends the lease of a running job. Returns false when the worker no
/// longer holds it.
pub async fn renew_lease(
    db: impl PgExecutor<'_>,
    id: Uuid,
    worker: &str,
    lease: Duration,
) -> sqlx::Result<bool> {
    let result = sqlx::query!(
        "UPDATE jobs SET lease_expires_at = now() + $3, updated_at = now()
         WHERE id = $1 AND locked_by = $2 AND status = 'running'",
        id,
        worker,
        interval(lease),
    )
    .execute(db)
    .await?;
    Ok(result.rows_affected() == 1)
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used once the first job kind exists (#39)")
)]
pub async fn set_progress(
    db: impl PgExecutor<'_>,
    id: Uuid,
    worker: &str,
    progress: f32,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE jobs SET progress = $3 WHERE id = $1 AND locked_by = $2 AND status = 'running'",
        id,
        worker,
        progress.clamp(0.0, 1.0),
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Removes a job that succeeded. Does nothing if another worker took it over.
pub async fn complete(db: impl PgExecutor<'_>, id: Uuid, worker: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM jobs WHERE id = $1 AND locked_by = $2 AND status = 'running'",
        id,
        worker
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Records a failed attempt: the job runs again after `retry_after`, or stays
/// failed when `retry_after` is `None`.
pub async fn fail(
    db: impl PgExecutor<'_>,
    id: Uuid,
    worker: &str,
    error: &str,
    retry_after: Option<Duration>,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE jobs
         SET status = CASE WHEN $4::interval IS NULL THEN 'failed' ELSE 'queued' END,
             run_after = now() + coalesce($4::interval, interval '0'),
             last_error = $3,
             lease_expires_at = NULL,
             locked_by = NULL,
             updated_at = now()
         WHERE id = $1 AND locked_by = $2 AND status = 'running'",
        id,
        worker,
        error,
        retry_after.map(interval),
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Puts the jobs a worker still holds back into the queue, without counting
/// the interrupted attempt. Used when a worker shuts down.
pub async fn hand_back(db: impl PgExecutor<'_>, worker: &str) -> sqlx::Result<u64> {
    let result = sqlx::query!(
        "UPDATE jobs
         SET status = 'queued', attempts = greatest(attempts - 1, 0), run_after = now(),
             lease_expires_at = NULL, locked_by = NULL, progress = NULL, updated_at = now()
         WHERE locked_by = $1 AND status = 'running'",
        worker
    )
    .execute(db)
    .await?;
    Ok(result.rows_affected())
}

/// A job that ran out of attempts, for the admin area.
#[derive(Debug, Clone)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "admin routes arrive with roles (#16)")
)]
pub struct FailedJob {
    pub id: Uuid,
    pub kind: String,
    pub attempts: i32,
    pub last_error: Option<String>,
    pub failed_at: OffsetDateTime,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "admin routes arrive with roles (#16)")
)]
pub async fn list_failed(db: impl PgExecutor<'_>, limit: i64) -> sqlx::Result<Vec<FailedJob>> {
    sqlx::query_as!(
        FailedJob,
        r#"SELECT id, kind, attempts, last_error, updated_at AS failed_at
           FROM jobs WHERE status = 'failed'
           ORDER BY updated_at DESC, id
           LIMIT $1"#,
        limit
    )
    .fetch_all(db)
    .await
}

/// Queues a failed job again with a fresh set of attempts. Returns false when
/// no failed job has this ID.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "admin routes arrive with roles (#16)")
)]
pub async fn retry_failed(db: impl PgExecutor<'_>, id: Uuid) -> sqlx::Result<bool> {
    let result = sqlx::query!(
        "UPDATE jobs SET status = 'queued', attempts = 0, run_after = now(), updated_at = now()
         WHERE id = $1 AND status = 'failed'",
        id
    )
    .execute(db)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Deletes a failed job. Returns false when no failed job has this ID.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "admin routes arrive with roles (#16)")
)]
pub async fn discard_failed(db: impl PgExecutor<'_>, id: Uuid) -> sqlx::Result<bool> {
    let result = sqlx::query!("DELETE FROM jobs WHERE id = $1 AND status = 'failed'", id)
        .execute(db)
        .await?;
    Ok(result.rows_affected() == 1)
}
