//! Background jobs: a queue in PostgreSQL and the worker that runs it.
//!
//! Jobs must be idempotent: running one twice gives the same result. A job
//! whose worker dies runs again once its lease expires, so this keeps lease
//! expiry safe.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

pub mod queue;
mod worker;

pub use worker::{WorkerConfig, run};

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
        self.kinds.insert(kind, (config, handler));
    }

    /// Overrides the number of parallel jobs per kind, as configured in
    /// `LEAFSHUTTER_WORKER_CONCURRENCY`. Unknown kinds are reported and ignored.
    pub fn set_concurrency(&mut self, limits: &HashMap<String, usize>) {
        for (kind, &limit) in limits {
            match self.kinds.get_mut(kind.as_str()) {
                Some((config, _)) => config.concurrency = limit,
                None => tracing::warn!(
                    kind,
                    "LEAFSHUTTER_WORKER_CONCURRENCY names an unknown job kind"
                ),
            }
        }
    }

    /// Every job kind Leafshutter has.
    pub fn standard(media: Arc<crate::media::process::MediaContext>) -> Self {
        let mut registry = Self::new();
        registry.register(
            crate::uploads::accept::PROCESS_MEDIA,
            KindConfig {
                concurrency: 2,
                max_attempts: 3,
            },
            {
                let media = Arc::clone(&media);
                move |ctx| crate::media::process::process(ctx, Arc::clone(&media))
            },
        );
        registry.register(
            crate::avatars::PROCESS_AVATAR,
            KindConfig {
                concurrency: 1,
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
                concurrency: 1,
                // A mail server that is down for a while gets several tries.
                max_attempts: 6,
            },
            {
                let settings = media.settings.clone();
                move |ctx| crate::mail::process(ctx, settings.clone())
            },
        );
        registry.register(
            crate::branding::PROCESS_BRANDING,
            KindConfig {
                concurrency: 1,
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
