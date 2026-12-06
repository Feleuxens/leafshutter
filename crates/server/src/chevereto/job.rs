//! The Chevereto importer's part of the import jobs (see `crate::imports`):
//! the check and the run, for an import whose source is `chevereto`.

use uuid::Uuid;

use crate::jobs::JobContext;
use crate::media::process::MediaContext;

/// The check: reads Chevereto and stores the report. Errors go into the
/// import's row (see `crate::imports::check`).
pub async fn check(ctx: &JobContext, media: &MediaContext, import: Uuid) -> anyhow::Result<()> {
    let (snapshot, found, text) = super::check(&media.chevereto, true).await?;
    sqlx::query!(
        "UPDATE imports SET state = $2, report = $3, items_total = $4, error = NULL
         WHERE id = $1 AND state = 'checking'",
        import,
        if found.importable() {
            "ready"
        } else {
            "blocked"
        },
        text,
        i32::try_from(snapshot.items.len()).unwrap_or(i32::MAX),
    )
    .execute(&ctx.db)
    .await?;
    Ok(())
}

/// The run: brings every file over until done, paused or stopped. Returns
/// whether it was interrupted (paused or stopped). A resumed import starts
/// again from the top; what is there is skipped.
pub async fn run(ctx: &JobContext, media: &MediaContext, import: Uuid) -> anyhow::Result<bool> {
    let (snapshot, found, _) = super::check(&media.chevereto, false).await?;
    anyhow::ensure!(
        found.importable(),
        "Chevereto changed since the check and now has problems; run the check again"
    );
    let (_, images) = super::configured(&media.chevereto)?;
    let (owners, owner) = super::owners(&ctx.db, &snapshot, &media.chevereto.users).await?;
    let outcome = super::import::import(
        &ctx.db,
        &media.storage,
        &media.settings,
        &snapshot,
        images,
        &owners,
        owner,
        Some(import),
    )
    .await?;
    Ok(outcome.interrupted)
}
