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

/// Fails unless every migration of this version has been applied, for
/// commands that need the current schema but shouldn't change it.
pub async fn check_current(pool: &sqlx::PgPool) -> anyhow::Result<()> {
    let newest = MIGRATOR.iter().map(|m| m.version).max().unwrap_or(0);
    let applied: Option<i64> =
        sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations WHERE success")
            .fetch_one(pool)
            .await
            .unwrap_or(None);
    anyhow::ensure!(
        applied.unwrap_or(0) >= newest,
        "Leafshutter's database isn't up to date: run `leafshutter migrate` first"
    );
    Ok(())
}
