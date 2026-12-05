//! The worker jobs of a Chevereto import: the check, and the copying. Both
//! take the import's ID; the import's row says what happened. Failures are
//! written there for the settings to show, not retried: an admin runs the
//! check again or resumes.

use std::sync::Arc;

use anyhow::Context;
use serde_json::Value;
use uuid::Uuid;

use crate::jobs::JobContext;
use crate::media::process::MediaContext;

pub const CHECK: &str = "import_check";
pub const COPY: &str = "import_copy";

fn import_id(ctx: &JobContext) -> anyhow::Result<Uuid> {
    Ok(ctx
        .payload
        .get("import")
        .and_then(Value::as_str)
        .context("the job has no import")?
        .parse()?)
}

async fn fail(ctx: &JobContext, import: Uuid, error: &anyhow::Error) -> anyhow::Result<()> {
    sqlx::query!(
        "UPDATE imports SET state = 'failed', error = $2, paused_at = NULL WHERE id = $1",
        import,
        format!("{error:#}"),
    )
    .execute(&ctx.db)
    .await?;
    crate::imports::release(&ctx.db, import).await?;
    Ok(())
}

/// The check: reads Chevereto and stores the report.
pub async fn check(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let import = import_id(&ctx)?;
    match super::check(&media.chevereto, true).await {
        Ok((snapshot, found, text)) => {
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
        Err(error) => fail(&ctx, import, &error).await,
    }
}

/// The copying: brings every file over until done, paused or stopped. A
/// resumed import starts again from the top; what is there is skipped.
pub async fn copy(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let import = import_id(&ctx)?;
    // Files left out last time get another try, and are counted afresh.
    sqlx::query!(
        "UPDATE imports SET skipped = '[]', failed = '[]', items_already = 0
         WHERE id = $1 AND state = 'running'",
        import
    )
    .execute(&ctx.db)
    .await?;
    let result = async {
        let (snapshot, found, _) = super::check(&media.chevereto, false).await?;
        anyhow::ensure!(
            found.importable(),
            "Chevereto changed since the check and now has problems; run the check again"
        );
        let (_, images) = super::configured(&media.chevereto)?;
        let (owners, owner) = super::owners(&ctx.db, &snapshot, &media.chevereto.users).await?;
        super::import::import(
            &ctx.db,
            &media.storage,
            &media.settings,
            &snapshot,
            images,
            &owners,
            owner,
            Some(import),
        )
        .await
    }
    .await;
    match result {
        Ok(outcome) if !outcome.interrupted => {
            sqlx::query!(
                "UPDATE imports SET state = 'copied', copy_finished_at = now()
                 WHERE id = $1 AND state = 'running'",
                import
            )
            .execute(&ctx.db)
            .await?;
            crate::imports::refresh_finished(&ctx.db, import).await?;
            Ok(())
        }
        // Paused or stopped: the admin's action set the state.
        Ok(_) => Ok(()),
        Err(error) => fail(&ctx, import, &error).await,
    }
}
