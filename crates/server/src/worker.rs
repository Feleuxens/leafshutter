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
    jobs::run(db.clone(), registry, config, shutdown).await?;
    db.close().await;
    Ok(())
}
