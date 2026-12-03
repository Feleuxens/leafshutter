use crate::config;

/// Runs background jobs until the process is told to stop.
///
/// The job queue arrives in its own issue; for now the worker only checks
/// that it can reach the database and then waits.
pub async fn run(database: &config::Database) -> anyhow::Result<()> {
    let pool = crate::db::connect(&database.database_url).await?;
    tracing::info!(version = leafshutter_core::VERSION, "worker started");

    crate::shutdown::signal().await;
    pool.close().await;
    Ok(())
}
