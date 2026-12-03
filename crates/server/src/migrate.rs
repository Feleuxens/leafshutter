use anyhow::Context;

use crate::config;

/// Migrations are embedded in the binary at build time.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

pub async fn run(database: &config::Database) -> anyhow::Result<()> {
    let pool = crate::db::connect(&database.database_url).await?;
    MIGRATOR
        .run(&pool)
        .await
        .context("applying migrations failed")?;
    tracing::info!(count = MIGRATOR.iter().count(), "database is up to date");
    pool.close().await;
    Ok(())
}
