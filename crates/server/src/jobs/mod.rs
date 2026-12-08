//! Background jobs: a queue in PostgreSQL and the worker that runs it.
//!
//! Jobs must be idempotent: running one twice gives the same result. A job
//! whose worker dies runs again once its lease expires, so this keeps lease
//! expiry safe.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

pub mod queue;
mod worker;

pub use worker::{WorkerConfig, run};

/// The built-in number of parallel jobs per kind, for the worker and for the
/// admin area (which shows them without a running worker).
pub const STANDARD_CONCURRENCY: &[(&str, usize)] = &[
    (crate::uploads::accept::PROCESS_MEDIA, 2),
    // Encodes take long and use every core: one at a time, so photos and
    // posters keep being processed meanwhile.
    (crate::media::encode::ENCODE_VIDEO, 1),
    // One import at a time; its files are processed by the jobs above.
    (crate::imports::CHECK, 1),
    (crate::imports::RUN, 1),
    (crate::media::removal::REMOVE_METADATA, 1),
    (crate::tags::REFRESH_TAGS, 1),
    (crate::media::downloads::PREPARE_DOWNLOAD, 1),
    // Downloads made ahead of time: beside visitors' own requests.
    (crate::media::downloads::ahead::PREPARE_AHEAD, 1),
    (crate::media::downloads::ahead::SWEEP, 1),
    // Regeneration runs beside new uploads, one at a time.
    (crate::regenerate::REGENERATE_MEDIA, 1),
    (crate::archives::BUILD_ARCHIVE, 1),
    (crate::exports::EXPORT_USER_DATA, 1),
    (crate::avatars::PROCESS_AVATAR, 1),
    (crate::mail::SEND_EMAIL, 1),
    (crate::branding::PROCESS_BRANDING, 1),
];

/// Settings for one kind of job.
#[derive(Debug, Clone, Copy)]
pub struct KindConfig {
    /// How many jobs of this kind one worker runs at the same time.
    pub concurrency: usize,
    /// Attempts before the job stays failed.
    pub max_attempts: i32,
}

impl Default for KindConfig {
    fn default() -> Self {
        Self {
            concurrency: 2,
            max_attempts: 5,
        }
    }
}

/// What a running job gets.
pub struct JobContext {
    pub id: Uuid,
    pub payload: Value,
    /// 1 for the first attempt.
    pub attempt: i32,
    pub db: PgPool,
    worker: Arc<str>,
}

impl JobContext {
    #[cfg(test)]
    pub fn for_tests(db: PgPool, payload: Value) -> Self {
        Self {
            id: Uuid::nil(),
            payload,
            attempt: 1,
            db,
            worker: Arc::from("test"),
        }
    }

    /// Reports how far the job is, from 0 to 1, for the admin area.
    pub async fn set_progress(&self, progress: f32) -> sqlx::Result<()> {
        queue::set_progress(&self.db, self.id, &self.worker, progress).await
    }
}

type BoxFuture = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>;
type Handler = Arc<dyn Fn(JobContext) -> BoxFuture + Send + Sync>;

/// The job kinds a worker knows how to run.
#[derive(Clone, Default)]
pub struct Registry {
    kinds: HashMap<&'static str, (KindConfig, Handler)>,
    /// Parallel jobs per kind, as the worker loop reads them on every pass:
    /// shared, so a changed setting applies without a restart.
    limits: HashMap<&'static str, Arc<AtomicUsize>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers the handler for one kind of job.
    pub fn register<F, Fut>(&mut self, kind: &'static str, config: KindConfig, handler: F)
    where
        F: Fn(JobContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let handler: Handler = Arc::new(move |ctx| Box::pin(handler(ctx)));
        self.limits
            .insert(kind, Arc::new(AtomicUsize::new(config.concurrency.max(1))));
        self.kinds.insert(kind, (config, handler));
    }

    /// Changes how many jobs of `kind` run at the same time, while the worker
    /// runs. Jobs already running finish; the new limit applies to the next.
    pub fn set_limit(&self, kind: &str, limit: usize) {
        if let Some(current) = self.limits.get(kind) {
            current.store(limit.max(1), Ordering::Relaxed);
        }
    }

    /// The current number of parallel jobs per kind.
    pub fn limit(&self, kind: &str) -> Option<usize> {
        self.limits.get(kind).map(|l| l.load(Ordering::Relaxed))
    }

    /// Every job kind Leafshutter has.
    pub fn standard(media: Arc<crate::media::process::MediaContext>) -> Self {
        let concurrency = |kind: &str| {
            STANDARD_CONCURRENCY
                .iter()
                .find(|(k, _)| *k == kind)
                .map_or(1, |(_, n)| *n)
        };
        let mut registry = Self::new();
        registry.register(
            crate::uploads::accept::PROCESS_MEDIA,
            KindConfig {
                concurrency: concurrency(crate::uploads::accept::PROCESS_MEDIA),
                max_attempts: 3,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::media::process::process(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::media::removal::REMOVE_METADATA,
            KindConfig {
                concurrency: concurrency(crate::media::removal::REMOVE_METADATA),
                max_attempts: 3,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::media::removal::job(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::media::downloads::PREPARE_DOWNLOAD,
            KindConfig {
                concurrency: concurrency(crate::media::downloads::PREPARE_DOWNLOAD),
                max_attempts: 2,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::media::downloads::job(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::media::downloads::ahead::PREPARE_AHEAD,
            KindConfig {
                concurrency: concurrency(crate::media::downloads::ahead::PREPARE_AHEAD),
                // A failure stays in the overview; visitors still try.
                max_attempts: 1,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::media::downloads::job(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::media::downloads::ahead::SWEEP,
            KindConfig {
                concurrency: concurrency(crate::media::downloads::ahead::SWEEP),
                max_attempts: 3,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::media::downloads::ahead::sweep_job(ctx, media.settings.clone())
            },
        );
        registry.register(
            crate::regenerate::REGENERATE_MEDIA,
            KindConfig {
                concurrency: concurrency(crate::regenerate::REGENERATE_MEDIA),
                max_attempts: 3,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::regenerate::job(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::archives::BUILD_ARCHIVE,
            KindConfig {
                concurrency: concurrency(crate::archives::BUILD_ARCHIVE),
                // A failed archive shows as failed; the visitor asks again.
                max_attempts: 1,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::archives::job(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::exports::EXPORT_USER_DATA,
            KindConfig {
                concurrency: concurrency(crate::exports::EXPORT_USER_DATA),
                // A worker that dies while writing hands the job on; it
                // starts over.
                max_attempts: crate::exports::ATTEMPTS,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::exports::job(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::tags::REFRESH_TAGS,
            KindConfig {
                concurrency: concurrency(crate::tags::REFRESH_TAGS),
                max_attempts: 3,
            },
            crate::tags::refresh_all,
        );
        registry.register(
            crate::media::encode::ENCODE_VIDEO,
            KindConfig {
                concurrency: concurrency(crate::media::encode::ENCODE_VIDEO),
                max_attempts: 2,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::media::encode::encode(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::imports::CHECK,
            KindConfig {
                concurrency: concurrency(crate::imports::CHECK),
                // Failures go into the import's row; the admin checks again.
                max_attempts: 1,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::imports::check(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::imports::RUN,
            KindConfig {
                concurrency: concurrency(crate::imports::RUN),
                // A worker that dies mid-copy hands the job on; copying
                // skips what is there.
                max_attempts: 3,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::imports::run(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::avatars::PROCESS_AVATAR,
            KindConfig {
                concurrency: concurrency(crate::avatars::PROCESS_AVATAR),
                max_attempts: 3,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::avatars::process(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::mail::SEND_EMAIL,
            KindConfig {
                concurrency: concurrency(crate::mail::SEND_EMAIL),
                // A mail server that is down for a while gets several tries.
                max_attempts: 6,
            },
            {
                let settings = media.settings.clone();
                move |ctx| crate::mail::process(ctx, settings.clone())
            },
        );
        registry.register(
            crate::media::hardware::TEST_ENCODER,
            KindConfig {
                concurrency: 1,
                // The outcome goes into the test's row; the admin tries again.
                max_attempts: 1,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::media::hardware::test_job(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::branding::PROCESS_BRANDING,
            KindConfig {
                concurrency: concurrency(crate::branding::PROCESS_BRANDING),
                max_attempts: 3,
            },
            move |ctx| crate::branding::process(ctx, Arc::clone(&media)),
        );
        registry
    }
}

/// How long to wait before attempt `attempt + 1` after attempt `attempt`
/// failed: `base`, doubling each time, at most an hour.
pub fn backoff(base: Duration, attempt: i32) -> Duration {
    let exponent = u32::try_from(attempt.saturating_sub(1))
        .unwrap_or(0)
        .min(20);
    base.saturating_mul(1 << exponent)
        .min(Duration::from_secs(3600))
}

#[cfg(test)]
mod tests;
