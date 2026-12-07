use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::json;
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;

use super::queue::{self, NewJob};
use super::*;

fn fast() -> WorkerConfig {
    WorkerConfig {
        poll_interval: Duration::from_millis(20),
        lease: Duration::from_secs(5),
        shutdown_grace: Duration::from_secs(5),
        retry_base: Duration::from_millis(10),
    }
}

/// Starts a worker in the background. Cancel the token to stop it.
fn start(
    db: &PgPool,
    registry: Registry,
    config: WorkerConfig,
) -> (
    CancellationToken,
    tokio::task::JoinHandle<anyhow::Result<()>>,
) {
    let token = CancellationToken::new();
    let handle = tokio::spawn(run(db.clone(), registry, config, token.clone()));
    (token, handle)
}

async fn count_jobs(db: &PgPool, status: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM jobs WHERE status = $1")
        .bind(status)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn wait_until<F, Fut>(what: &str, mut condition: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    for _ in 0..500 {
        if condition().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting until {what}");
}

#[test]
fn backoff_doubles_up_to_an_hour() {
    let base = Duration::from_secs(10);
    assert_eq!(backoff(base, 1), Duration::from_secs(10));
    assert_eq!(backoff(base, 2), Duration::from_secs(20));
    assert_eq!(backoff(base, 4), Duration::from_secs(80));
    assert_eq!(backoff(base, 30), Duration::from_secs(3600));
}

#[sqlx::test(migrations = "../../migrations")]
async fn two_workers_run_each_job_exactly_once(db: PgPool) {
    sqlx::query("CREATE TABLE test_runs (job_id uuid NOT NULL)")
        .execute(&db)
        .await
        .unwrap();

    let mut registry = Registry::new();
    let config = KindConfig {
        concurrency: 4,
        max_attempts: 1,
    };
    registry.register("record", config, |ctx: JobContext| async move {
        anyhow::ensure!(ctx.payload["n"].is_u64(), "payload missing");
        ctx.set_progress(0.5).await?;
        sqlx::query("INSERT INTO test_runs (job_id) VALUES ($1)")
            .bind(ctx.id)
            .execute(&ctx.db)
            .await?;
        tokio::time::sleep(Duration::from_millis(5)).await;
        Ok(())
    });

    for i in 0..60 {
        queue::enqueue(&db, &NewJob::new("record", json!({ "n": i })))
            .await
            .unwrap();
    }
    let (a, worker_a) = start(&db, registry.clone(), fast());
    let (b, worker_b) = start(&db, registry, fast());

    wait_until("every job is done", || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs")
            .fetch_one(&db)
            .await
            .unwrap()
            == 0
    })
    .await;
    a.cancel();
    b.cancel();
    worker_a.await.unwrap().unwrap();
    worker_b.await.unwrap().unwrap();

    let (runs, distinct): (i64, i64) =
        sqlx::query_as("SELECT count(*), count(DISTINCT job_id) FROM test_runs")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!((runs, distinct), (60, 60));
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_expired_lease_lets_another_worker_take_over(db: PgPool) {
    let id = queue::enqueue(&db, &NewJob::new("any", json!({})))
        .await
        .unwrap();
    let kinds = ["any".to_owned()];

    let first = queue::claim(&db, &kinds, "worker-a", Duration::from_millis(100))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((first.id, first.attempts), (id, 1));
    // While the lease holds, nobody else gets the job.
    assert!(
        queue::claim(&db, &kinds, "worker-b", Duration::from_secs(5))
            .await
            .unwrap()
            .is_none()
    );

    tokio::time::sleep(Duration::from_millis(150)).await;
    let second = queue::claim(&db, &kinds, "worker-b", Duration::from_secs(5))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((second.id, second.attempts), (id, 2));

    // The first worker finishing late changes nothing.
    queue::complete(&db, id, "worker-a").await.unwrap();
    assert!(
        !queue::renew_lease(&db, id, "worker-a", Duration::from_secs(5))
            .await
            .unwrap()
    );
    assert_eq!(count_jobs(&db, "running").await, 1);
    queue::complete(&db, id, "worker-b").await.unwrap();
    assert_eq!(count_jobs(&db, "running").await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn failed_jobs_retry_then_stay_failed_with_their_error(db: PgPool) {
    let mut registry = Registry::new();
    let config = KindConfig {
        concurrency: 1,
        max_attempts: 3,
    };
    registry.register("broken", config, |ctx: JobContext| async move {
        anyhow::bail!("attempt {} went wrong", ctx.attempt)
    });
    let id = queue::enqueue(&db, &NewJob::new("broken", json!({})))
        .await
        .unwrap();

    let (token, worker) = start(&db, registry, fast());
    wait_until("the job has failed", || async {
        count_jobs(&db, "failed").await == 1
    })
    .await;
    token.cancel();
    worker.await.unwrap().unwrap();

    let failed = queue::list_failed(&db, 10).await.unwrap();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].id, id);
    assert_eq!(failed[0].attempts, 3);
    assert_eq!(
        failed[0].last_error.as_deref(),
        Some("attempt 3 went wrong")
    );
    assert_eq!(failed[0].kind, "broken");
    // The database clock may differ slightly from this machine's.
    let age = time::OffsetDateTime::now_utc() - failed[0].failed_at;
    assert!(
        age.abs() < time::Duration::minutes(1),
        "failed_at is {age} ago"
    );

    // An admin retries it: queued again with fresh attempts.
    assert!(queue::retry_failed(&db, id).await.unwrap());
    assert_eq!(count_jobs(&db, "queued").await, 1);
    assert!(
        !queue::retry_failed(&db, id).await.unwrap(),
        "only failed jobs can be retried"
    );

    // Or discards it.
    sqlx::query("UPDATE jobs SET status = 'failed'")
        .execute(&db)
        .await
        .unwrap();
    assert!(queue::discard_failed(&db, id).await.unwrap());
    assert!(queue::list_failed(&db, 10).await.unwrap().is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_panicking_job_counts_as_a_failed_attempt(db: PgPool) {
    let mut registry = Registry::new();
    let config = KindConfig {
        concurrency: 1,
        max_attempts: 1,
    };
    registry.register("panics", config, |_ctx: JobContext| async move {
        panic!("boom");
    });
    queue::enqueue(&db, &NewJob::new("panics", json!({})))
        .await
        .unwrap();

    let (token, worker) = start(&db, registry, fast());
    wait_until("the job has failed", || async {
        count_jobs(&db, "failed").await == 1
    })
    .await;
    token.cancel();
    worker.await.unwrap().unwrap();
    let failed = queue::list_failed(&db, 10).await.unwrap();
    assert!(
        failed[0]
            .last_error
            .as_deref()
            .unwrap()
            .contains("panicked")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_job_whose_worker_died_on_the_last_attempt_fails(db: PgPool) {
    let id = queue::enqueue(&db, &NewJob::new("crashes", json!({})))
        .await
        .unwrap();
    // The job's second and last attempt was claimed by a worker that died.
    sqlx::query(
        "UPDATE jobs SET status = 'running', attempts = 2, locked_by = 'dead',
                         lease_expires_at = now() - interval '1 second'",
    )
    .execute(&db)
    .await
    .unwrap();

    let mut registry = Registry::new();
    let config = KindConfig {
        concurrency: 1,
        max_attempts: 2,
    };
    registry.register("crashes", config, |_ctx: JobContext| async move {
        unreachable!("must not run a third time")
    });
    let (token, worker) = start(&db, registry, fast());
    wait_until("the job has failed", || async {
        count_jobs(&db, "failed").await == 1
    })
    .await;
    token.cancel();
    worker.await.unwrap().unwrap();
    assert_eq!(queue::list_failed(&db, 10).await.unwrap()[0].id, id);
}

#[sqlx::test(migrations = "../../migrations")]
async fn parallel_jobs_stay_within_the_limit_of_their_kind(db: PgPool) {
    let current = Arc::new(AtomicUsize::new(0));
    let highest = Arc::new(AtomicUsize::new(0));
    let mut registry = Registry::new();
    let config = KindConfig {
        concurrency: 2,
        max_attempts: 1,
    };
    {
        let (current, highest) = (Arc::clone(&current), Arc::clone(&highest));
        registry.register("slow", config, move |_ctx: JobContext| {
            let (current, highest) = (Arc::clone(&current), Arc::clone(&highest));
            async move {
                let now = current.fetch_add(1, Ordering::SeqCst) + 1;
                highest.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(50)).await;
                current.fetch_sub(1, Ordering::SeqCst);
                Ok(())
            }
        });
    }
    for _ in 0..8 {
        queue::enqueue(&db, &NewJob::new("slow", json!({})))
            .await
            .unwrap();
    }

    let (token, worker) = start(&db, registry, fast());
    wait_until("every job is done", || async {
        count_jobs(&db, "queued").await + count_jobs(&db, "running").await == 0
    })
    .await;
    token.cancel();
    worker.await.unwrap().unwrap();
    assert_eq!(highest.load(Ordering::SeqCst), 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrency_can_be_changed_per_kind(db: PgPool) {
    let _ = db;
    let mut registry = Registry::new();
    registry.register("a", KindConfig::default(), |_ctx: JobContext| async {
        Ok(())
    });
    assert_eq!(registry.limit("a"), Some(KindConfig::default().concurrency));
    // A clone shares the limits, as the worker loop and its settings refresh do.
    let shared = registry.clone();
    shared.set_limit("a", 7);
    shared.set_limit("unknown", 3);
    assert_eq!(registry.limit("a"), Some(7));
    assert_eq!(registry.limit("unknown"), None);
    shared.set_limit("a", 0);
    assert_eq!(registry.limit("a"), Some(1), "never below one");
}

#[sqlx::test(migrations = "../../migrations")]
async fn shutting_down_lets_short_jobs_finish(db: PgPool) {
    let mut registry = Registry::new();
    registry.register(
        "short",
        KindConfig::default(),
        |_ctx: JobContext| async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok(())
        },
    );
    queue::enqueue(&db, &NewJob::new("short", json!({})))
        .await
        .unwrap();

    let (token, worker) = start(&db, registry, fast());
    wait_until("the job is running", || async {
        count_jobs(&db, "running").await == 1
    })
    .await;
    token.cancel();
    worker.await.unwrap().unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(left, 0, "the job finished during the grace period");
}

#[sqlx::test(migrations = "../../migrations")]
async fn shutting_down_hands_long_jobs_back(db: PgPool) {
    let mut registry = Registry::new();
    registry.register(
        "long",
        KindConfig::default(),
        |_ctx: JobContext| async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            Ok(())
        },
    );
    let id = queue::enqueue(&db, &NewJob::new("long", json!({})))
        .await
        .unwrap();

    let config = WorkerConfig {
        shutdown_grace: Duration::from_millis(100),
        ..fast()
    };
    let (token, worker) = start(&db, registry, config);
    wait_until("the job is running", || async {
        count_jobs(&db, "running").await == 1
    })
    .await;
    token.cancel();
    worker.await.unwrap().unwrap();

    let (status, attempts, locked_by): (String, i32, Option<String>) =
        sqlx::query_as("SELECT status, attempts, locked_by FROM jobs WHERE id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!((status.as_str(), attempts, locked_by), ("queued", 0, None));
}

/// A new job wakes an idle worker at once, long before its next poll.
#[sqlx::test(migrations = "../../migrations")]
async fn a_new_job_wakes_an_idle_worker(db: PgPool) {
    let done = Arc::new(AtomicUsize::new(0));
    let mut registry = Registry::new();
    let counter = Arc::clone(&done);
    registry.register(
        "wake",
        KindConfig {
            concurrency: 1,
            max_attempts: 1,
        },
        move |_ctx: JobContext| {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        },
    );
    let config = WorkerConfig {
        poll_interval: Duration::from_secs(60),
        ..fast()
    };
    let (token, handle) = start(&db, registry, config);
    // Let the worker find the queue empty and go to sleep.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let queued = std::time::Instant::now();
    queue::enqueue(&db, &NewJob::new("wake", json!({})))
        .await
        .unwrap();
    wait_until("the job ran", || {
        let done = Arc::clone(&done);
        async move { done.load(Ordering::SeqCst) == 1 }
    })
    .await;
    assert!(
        queued.elapsed() < Duration::from_secs(2),
        "took {:?}",
        queued.elapsed()
    );
    token.cancel();
    handle.await.unwrap().unwrap();
}
