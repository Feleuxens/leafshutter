use std::time::Duration;

use anyhow::Context;
use leafshutter_core::ids::InternalId;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

/// How long a request waits for a free connection before it fails.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(3);

/// Creates a pool that connects on first use, so the server starts and can
/// report "not ready" while the database is still unreachable.
pub fn lazy_pool(url: &str) -> anyhow::Result<PgPool> {
    PgPoolOptions::new()
        .acquire_timeout(ACQUIRE_TIMEOUT)
        .connect_lazy(url)
        .context("invalid DATABASE_URL")
}

/// Creates a pool and checks that the database answers.
pub async fn connect(url: &str) -> anyhow::Result<PgPool> {
    let pool = lazy_pool(url)?;
    sqlx::query("SELECT 1")
        .execute(&pool)
        .await
        .context("cannot reach the database at DATABASE_URL")?;
    Ok(pool)
}

/// A new primary key: a UUIDv7 from the current time and the system CSPRNG.
pub fn new_id() -> Uuid {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    *InternalId::new_v7(millis, &mut rand::rng()).as_uuid()
}

pub mod metadata;
#[cfg(test)]
mod schema_tests;
#[cfg(test)]
pub mod testing;
