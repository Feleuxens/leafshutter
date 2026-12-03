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
    // Stored effective visibility follows the rules of this version.
    let roots = crate::albums::refresh_all(&pool).await?;
    tracing::info!(
        count = MIGRATOR.iter().count(),
        albums = roots,
        "database is up to date"
    );
    pool.close().await;
    Ok(())
}
