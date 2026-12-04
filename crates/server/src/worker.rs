use tokio_util::sync::CancellationToken;

use crate::config;
use crate::jobs::{self, Registry, WorkerConfig};

/// Runs background jobs until the process is told to stop.
pub async fn run(args: &config::Worker) -> anyhow::Result<()> {
    // Checked at start, so a missing key shows up before the first job needs it.
    let cipher = args.secret_key.cipher()?;
    tracing::info!(key_id = cipher.key_id(), "secret key loaded");
    let db = crate::db::connect(&args.database.database_url).await?;
    let media = crate::media::process::MediaContext {
        storage: crate::storage::Storage::new(&args.media_dir.media_dir)?,
        settings: crate::settings::Settings::new(db.clone(), cipher),
        limits: crate::media::tools::Limits {
            timeout: std::time::Duration::from_secs(args.tools.timeout_seconds),
            memory_mib: args.tools.memory_mib,
            max_pixels: args.tools.max_pixels,
            ..crate::media::tools::Limits::default()
        },
        public_url: args
            .public_url
            .as_deref()
            .map(|u| u.trim().trim_end_matches('/').to_owned())
            .filter(|u| !u.is_empty()),
    };
    let mut registry = Registry::standard(std::sync::Arc::new(media.clone()));
    registry.set_concurrency(&args.concurrency.0);

    let shutdown = CancellationToken::new();
    tokio::spawn({
        let shutdown = shutdown.clone();
        async move {
            crate::shutdown::signal().await;
            shutdown.cancel();
        }
    });

    let config = WorkerConfig {
        shutdown_grace: args.shutdown_grace.into(),
        ..WorkerConfig::default()
    };
    tracing::info!(version = leafshutter_core::VERSION, "starting worker");
    let maintenance = tokio::spawn(maintenance(
        db.clone(),
        args.upload_dir.upload_dir.clone(),
        media.clone(),
        shutdown.clone(),
    ));
    if let Some(file) = args.heartbeat_file.clone() {
        tokio::spawn(crate::healthcheck::beat(file, shutdown.clone()));
    }
    jobs::run(db.clone(), registry, config, shutdown).await?;
    maintenance.await?;
    db.close().await;
    Ok(())
}

/// Regular housekeeping while the worker runs: removes uploads that never
/// finished, and purges the trash after its retention period.
async fn maintenance(
    db: sqlx::PgPool,
    upload_dir: std::path::PathBuf,
    media: crate::media::process::MediaContext,
    shutdown: CancellationToken,
) {
    let mut ticks = tokio::time::interval(std::time::Duration::from_secs(15 * 60));
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            _ = ticks.tick() => {}
        }
        match crate::uploads::remove_stale(&db, &upload_dir).await {
            Ok(0) => {}
            Ok(removed) => tracing::info!(removed, "removed stale uploads"),
            Err(error) => tracing::warn!("cannot remove stale uploads: {error:#}"),
        }
        let retention = match media
            .settings
            .get(&crate::settings::TRASH_RETENTION_DAYS)
            .await
        {
            Ok(days) => days,
            Err(error) => {
                tracing::warn!("cannot read the trash retention: {error:#}");
                continue;
            }
        };
        match crate::trash::purge_expired(&db, &media.storage, retention).await {
            Ok(0) => {}
            Ok(purged) => tracing::info!(purged, "purged expired items from the trash"),
            Err(error) => tracing::warn!("cannot purge the trash: {error:#}"),
        }
    }
}
