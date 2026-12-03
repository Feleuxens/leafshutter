use tokio_util::sync::CancellationToken;

use crate::config;
use crate::jobs::{self, Registry, WorkerConfig};

/// Runs background jobs until the process is told to stop.
pub async fn run(args: &config::Worker) -> anyhow::Result<()> {
    // Checked at start, so a missing key shows up before the first job needs it.
    let cipher = args.secret_key.cipher()?;
    tracing::info!(key_id = cipher.key_id(), "secret key loaded");
    let db = crate::db::connect(&args.database.database_url).await?;
    let mut registry = Registry::standard();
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
        shutdown.clone(),
    ));
    jobs::run(db.clone(), registry, config, shutdown).await?;
    maintenance.await?;
    db.close().await;
    Ok(())
}

/// Regular housekeeping while the worker runs: removes uploads that never
/// finished.
async fn maintenance(
    db: sqlx::PgPool,
    upload_dir: std::path::PathBuf,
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
    }
}
