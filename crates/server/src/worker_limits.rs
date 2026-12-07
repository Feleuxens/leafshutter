//! The worker's limits: parallel jobs per kind and the limits of each tool
//! run. Each value comes from an environment variable when one is set (then
//! the admin area shows it read-only), otherwise from the settings, starting
//! at its default. The worker reads them at start and every half minute, so a
//! changed setting applies without a restart, and reports what it uses in the
//! `workers` table for the admin area's Server section.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use crate::config;
use crate::jobs::Registry;
use crate::media::hardware::{Encoder, Hardware};
use crate::media::tools::{Limits, LiveLimits};
use crate::settings::{
    MAX_MEGAPIXELS, Settings, TOOL_MEMORY_MIB, TOOL_TIMEOUT_SECONDS, VIDEO_ENCODER,
    WORKER_CONCURRENCY,
};

/// How often the worker reads its settings and reports in.
pub const REFRESH: Duration = Duration::from_secs(30);

/// One value as the worker uses it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LimitValue {
    pub value: u64,
    pub default: u64,
    /// The environment variable that fixes the value, when it is set.
    pub env: Option<String>,
}

/// Everything the worker reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct WorkerLimits {
    /// Parallel jobs, by job kind.
    pub concurrency: BTreeMap<String, LimitValue>,
    pub tool_timeout_seconds: LimitValue,
    pub tool_memory_mib: LimitValue,
    pub max_megapixels: LimitValue,
    /// The video encoder (#50). Workers before it reported none.
    #[serde(default)]
    pub video_encoder: EncoderValue,
}

/// The video encoder as the worker uses it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct EncoderValue {
    pub value: Encoder,
    /// `LEAFSHUTTER_VIDEO_ENCODER`, when it fixes the value.
    pub env: Option<String>,
}

/// What the environment fixes.
#[derive(Debug, Clone)]
pub struct Fixed {
    pub concurrency: HashMap<String, usize>,
    pub timeout_seconds: Option<u64>,
    pub memory_mib: Option<u64>,
    pub max_pixels: Option<u64>,
    pub video_encoder: Option<Encoder>,
    pub vaapi_device: std::path::PathBuf,
}

impl Default for Fixed {
    fn default() -> Self {
        Self {
            concurrency: HashMap::new(),
            timeout_seconds: None,
            memory_mib: None,
            max_pixels: None,
            video_encoder: None,
            vaapi_device: crate::media::hardware::DEFAULT_VAAPI_DEVICE.into(),
        }
    }
}

impl Fixed {
    pub fn from_args(args: &config::Worker) -> Self {
        Self {
            concurrency: args.concurrency.0.clone(),
            timeout_seconds: args.tools.timeout_seconds,
            memory_mib: args.tools.memory_mib,
            max_pixels: args.tools.max_pixels,
            video_encoder: args.tools.video_encoder,
            vaapi_device: args.tools.vaapi_device.clone(),
        }
    }
}

fn value(env: Option<u64>, variable: &str, stored: u64, default: u64) -> LimitValue {
    LimitValue {
        value: env.unwrap_or(stored),
        default,
        env: env.map(|_| variable.to_owned()),
    }
}

/// Combines environment, settings and defaults.
pub async fn effective(
    settings: &Settings,
    fixed: &Fixed,
    defaults: &[(&str, usize)],
) -> anyhow::Result<WorkerLimits> {
    let stored = settings.get(&WORKER_CONCURRENCY).await?;
    let concurrency = defaults
        .iter()
        .map(|&(kind, default)| {
            let env = fixed.concurrency.get(kind).map(|&v| v as u64);
            let saved = stored.get(kind).map_or(default as u64, |&v| u64::from(v));
            (
                kind.to_owned(),
                value(env, "LEAFSHUTTER_WORKER_CONCURRENCY", saved, default as u64),
            )
        })
        .collect();
    let max_pixels_env = fixed.max_pixels.map(|p| p.div_ceil(1_000_000));
    Ok(WorkerLimits {
        concurrency,
        tool_timeout_seconds: value(
            fixed.timeout_seconds,
            "LEAFSHUTTER_TOOL_TIMEOUT",
            u64::from(settings.get(&TOOL_TIMEOUT_SECONDS).await?),
            u64::from((TOOL_TIMEOUT_SECONDS.default)()),
        ),
        tool_memory_mib: value(
            fixed.memory_mib,
            "LEAFSHUTTER_TOOL_MEMORY_MIB",
            u64::from(settings.get(&TOOL_MEMORY_MIB).await?),
            u64::from((TOOL_MEMORY_MIB.default)()),
        ),
        max_megapixels: value(
            max_pixels_env,
            "LEAFSHUTTER_MAX_PIXELS",
            u64::from(settings.get(&MAX_MEGAPIXELS).await?),
            u64::from((MAX_MEGAPIXELS.default)()),
        ),
        video_encoder: match fixed.video_encoder {
            Some(encoder) => EncoderValue {
                value: encoder,
                env: Some("LEAFSHUTTER_VIDEO_ENCODER".to_owned()),
            },
            None => EncoderValue {
                value: Encoder::parse(&settings.get(&VIDEO_ENCODER).await?).unwrap_or_default(),
                env: None,
            },
        },
    })
}

/// Puts the values to work: job limits and tool limits.
pub fn apply(report: &WorkerLimits, fixed: &Fixed, registry: &Registry, limits: &LiveLimits) {
    for (kind, v) in &report.concurrency {
        registry.set_limit(kind, usize::try_from(v.value).unwrap_or(1));
    }
    limits.set(Limits {
        timeout: Duration::from_secs(report.tool_timeout_seconds.value),
        memory_mib: report.tool_memory_mib.value,
        // The exact number when the environment gives one.
        max_pixels: fixed
            .max_pixels
            .unwrap_or(report.max_megapixels.value.saturating_mul(1_000_000)),
        video: Hardware {
            encoder: report.video_encoder.value,
            vaapi_device: fixed.vaapi_device.clone(),
        },
        ..limits.get()
    });
}

/// Tells the admin area what this worker uses, and forgets workers that
/// haven't reported for a day.
pub async fn report(db: &PgPool, worker: &str, report: &WorkerLimits) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO workers (id, version, settings) VALUES ($1, $2, $3)
         ON CONFLICT (id) DO UPDATE SET version = excluded.version, settings = excluded.settings, seen_at = now()",
        worker,
        leafshutter_core::VERSION,
        sqlx::types::Json(report) as _,
    )
    .execute(db)
    .await?;
    sqlx::query!("DELETE FROM workers WHERE seen_at < now() - interval '1 day'")
        .execute(db)
        .await?;
    Ok(())
}

/// Reads, applies and reports the limits once.
pub async fn refresh(
    db: &PgPool,
    settings: &Settings,
    fixed: &Fixed,
    registry: &Registry,
    limits: &LiveLimits,
    worker: &str,
) -> anyhow::Result<()> {
    let current = effective(settings, fixed, crate::jobs::STANDARD_CONCURRENCY).await?;
    apply(&current, fixed, registry, limits);
    report(db, worker, &current).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
