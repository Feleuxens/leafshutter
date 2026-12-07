use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use sqlx::PgPool;
use sqlx::postgres::PgListener;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use super::{JobContext, Registry, backoff, queue};

#[derive(Debug, Clone)]
pub struct WorkerConfig {
    /// How often to look for jobs when the queue is empty and no
    /// notification came: jobs that became due later, expired leases, or a
    /// lost notification connection. New jobs wake the worker at once
    /// (migration `albums_media_sign_in_and_jobs`).
    pub poll_interval: Duration,
    /// How long a claimed job is reserved. Renewed while the job runs.
    pub lease: Duration,
    /// How long running jobs may finish after a shutdown signal before they
    /// are cancelled and put back into the queue.
    pub shutdown_grace: Duration,
    /// Wait before the first retry of a failed job; doubles with each retry.
    pub retry_base: Duration,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(2),
            lease: Duration::from_secs(60),
            shutdown_grace: Duration::from_secs(30),
            retry_base: Duration::from_secs(10),
        }
    }
}

/// Runs jobs until `shutdown` is cancelled, then lets running jobs finish
/// within the grace period and hands back the rest.
pub async fn run(
    db: PgPool,
    registry: Registry,
    config: WorkerConfig,
    shutdown: CancellationToken,
) -> anyhow::Result<()> {
    let worker: Arc<str> = format!("{}-{}", std::process::id(), crate::db::new_id()).into();
    // Running jobs per kind, compared with the kind's limit on every pass:
    // a changed limit applies to the next job without a restart.
    let running_per_kind: HashMap<&'static str, Arc<AtomicUsize>> = registry
        .kinds
        .keys()
        .map(|&kind| (kind, Arc::new(AtomicUsize::new(0))))
        .collect();
    let mut running = JoinSet::new();
    tracing::info!(%worker, kinds = ?running_per_kind.keys().collect::<Vec<_>>(), "worker started");
    let mut listener = listen(&db).await;

    while !shutdown.is_cancelled() {
        while running.try_join_next().is_some() {}

        let free: Vec<String> = running_per_kind
            .iter()
            .filter(|(kind, count)| {
                count.load(Ordering::Relaxed) < registry.limit(kind).unwrap_or(1)
            })
            .map(|(&kind, _)| kind.to_owned())
            .collect();

        let claimed = if free.is_empty() {
            None
        } else {
            match queue::claim(&db, &free, &worker, config.lease).await {
                Ok(job) => job,
                Err(error) => {
                    tracing::warn!(%error, "cannot claim jobs");
                    None
                }
            }
        };

        let Some(job) = claimed else {
            if listener.is_none() {
                listener = listen(&db).await;
            }
            tokio::select! {
                () = shutdown.cancelled() => {}
                () = tokio::time::sleep(config.poll_interval) => {}
                Some(_) = running.join_next(), if !running.is_empty() => {}
                woken = notified(&mut listener) => {
                    if let Err(error) = woken {
                        tracing::warn!(%error, "lost the job notifications; polling until they are back");
                        listener = None;
                    }
                }
            }
            continue;
        };

        let (kind_config, handler) = registry.kinds[job.kind.as_str()].clone();
        if job.attempts > kind_config.max_attempts {
            // The lease expired on the last allowed attempt: its worker died.
            let error = "the worker running this job stopped before it finished";
            tracing::error!(job = %job.id, kind = job.kind, error);
            if let Err(e) = queue::fail(&db, job.id, &worker, error, None).await {
                tracing::warn!(error = %e, "cannot record job failure");
            }
            continue;
        }

        let count = Arc::clone(&running_per_kind[job.kind.as_str()]);
        count.fetch_add(1, Ordering::Relaxed);
        let ctx = JobContext {
            id: job.id,
            payload: job.payload,
            attempt: job.attempts,
            db: db.clone(),
            worker: Arc::clone(&worker),
        };
        let (db, worker, timing) = (db.clone(), Arc::clone(&worker), config.clone());
        running.spawn(async move {
            run_job(
                &db,
                &worker,
                &timing,
                &job.kind,
                kind_config.max_attempts,
                ctx,
                handler,
            )
            .await;
            count.fetch_sub(1, Ordering::Relaxed);
        });
    }

    tracing::info!(running = running.len(), "worker stopping");
    let finished = tokio::time::timeout(config.shutdown_grace, async {
        while running.join_next().await.is_some() {}
    })
    .await;
    if finished.is_err() {
        running.shutdown().await;
        let handed_back = queue::hand_back(&db, &worker).await?;
        tracing::info!(handed_back, "unfinished jobs returned to the queue");
    }
    Ok(())
}

/// The channel the `jobs_notify` trigger sends on.
pub const CHANNEL: &str = "leafshutter_jobs";

/// Listens for new jobs; `None` when that isn't possible right now (the
/// worker then polls).
async fn listen(db: &PgPool) -> Option<PgListener> {
    let connected = async {
        let mut listener = PgListener::connect_with(db).await?;
        listener.listen(CHANNEL).await?;
        Ok::<_, sqlx::Error>(listener)
    };
    match connected.await {
        Ok(listener) => Some(listener),
        Err(error) => {
            tracing::warn!(%error, "cannot listen for new jobs; polling instead");
            None
        }
    }
}

/// Returns when a job notification arrives; never without a listener.
async fn notified(listener: &mut Option<PgListener>) -> sqlx::Result<()> {
    match listener {
        Some(listener) => listener.recv().await.map(|_| ()),
        None => std::future::pending().await,
    }
}

async fn run_job(
    db: &PgPool,
    worker: &str,
    timing: &WorkerConfig,
    kind: &str,
    max_attempts: i32,
    ctx: JobContext,
    handler: super::Handler,
) {
    let (id, attempt) = (ctx.id, ctx.attempt);
    tracing::info!(job = %id, kind, attempt, "job started");

    let lease = timing.lease;
    let heartbeat = {
        let (db, worker) = (db.clone(), worker.to_owned());
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(lease / 3);
            ticks.tick().await;
            loop {
                ticks.tick().await;
                match queue::renew_lease(&db, id, &worker, lease).await {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(error) => tracing::warn!(job = %id, %error, "cannot renew job lease"),
                }
            }
        })
    };

    // Run the handler in its own task, so a panic becomes a failed attempt.
    let result = match tokio::spawn(handler(ctx)).await {
        Ok(result) => result,
        Err(panic) => Err(anyhow::anyhow!("the job panicked: {panic}")),
    };
    heartbeat.abort();

    let recorded = match result {
        Ok(()) => {
            tracing::info!(job = %id, kind, "job succeeded");
            queue::complete(db, id, worker).await
        }
        Err(error) => {
            let message = format!("{error:#}");
            let retry_after = (attempt < max_attempts).then(|| backoff(timing.retry_base, attempt));
            tracing::warn!(job = %id, kind, attempt, error = message, ?retry_after, "job failed");
            queue::fail(db, id, worker, &message, retry_after).await
        }
    };
    if let Err(error) = recorded {
        tracing::warn!(job = %id, %error, "cannot record job result");
    }
}
