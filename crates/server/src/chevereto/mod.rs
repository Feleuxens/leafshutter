//! Importing albums, photos and videos from Chevereto.
//!
//! - The check (#85) reads the Chevereto database and image folder and
//!   reports what an import would do; it never writes anything. It runs as a
//!   worker job, started in the settings, and as
//!   `leafshutter import-chevereto --dry-run`.
//! - The import (#86) runs as a worker job too (see [`job`]): it creates the
//!   albums and items, and the worker processes them like uploads. Admins
//!   start, pause, resume and stop it in the settings (`crate::imports`).
//!   Chevereto itself is only read.
//!
//! Clean room: the database layout comes from a running Chevereto instance
//! (tables and columns, `docs/chevereto-import.md`), never from its source.

pub mod import;
pub mod job;
pub mod read;
pub mod report;

use std::collections::HashMap;
use std::path::Path;

use anyhow::Context;
use uuid::Uuid;

use crate::config::{CheveretoSource, ImportChevereto};

/// The database URL and image folder, or what's missing.
pub fn configured(source: &CheveretoSource) -> anyhow::Result<(&str, &Path)> {
    let url = source
        .database
        .as_deref()
        .filter(|u| !u.trim().is_empty())
        .context(
            "the Chevereto database isn't set: give the worker LEAFSHUTTER_CHEVERETO_DATABASE_URL, \
             for example mysql://reader:password@db:3306/chevereto",
        )?;
    let images = source.images.as_deref().context(
        "Chevereto's image folder isn't set: mount it into the worker and give the worker \
         LEAFSHUTTER_CHEVERETO_IMAGES with its path",
    )?;
    std::fs::read_dir(images).with_context(|| {
        format!(
            "cannot read Chevereto's image folder {}; check that it is mounted at this path and \
             readable",
            images.display()
        )
    })?;
    Ok((url, images))
}

/// Reads Chevereto and builds the check's report.
pub async fn check(
    source: &CheveretoSource,
    dry_run: bool,
) -> anyhow::Result<(read::Snapshot, report::Report, String)> {
    let (url, images) = configured(source)?;
    let mut connection = read::connect(url).await?;
    let snapshot = read::snapshot(&mut connection, &source.table_prefix).await?;
    let found = report::build(&snapshot, |item| report::check_file(images, item));
    let text = report::render(&found, &snapshot, images, dry_run);
    Ok((snapshot, found, text))
}

/// `leafshutter import-chevereto --dry-run`.
pub async fn run(args: &ImportChevereto) -> anyhow::Result<()> {
    anyhow::ensure!(
        args.dry_run,
        "start imports under Settings → Import; on the command line, only --dry-run is available"
    );
    let (_, _, text) = check(&args.source, true).await?;
    print!("{text}");
    Ok(())
}

/// Leafshutter users for Chevereto users: those `map` names
/// (`anna=anna,ben=ben.mueller`), and the owner for everyone else.
pub async fn owners(
    db: &sqlx::PgPool,
    snapshot: &read::Snapshot,
    map: &str,
) -> anyhow::Result<(HashMap<u32, Uuid>, Uuid)> {
    let owner = sqlx::query_scalar!("SELECT id FROM users WHERE role = 'owner' LIMIT 1")
        .fetch_optional(db)
        .await?
        .context(
            "Leafshutter has no owner yet: create one with `leafshutter create-owner` first",
        )?;
    let mut owners = HashMap::new();
    for entry in map.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let (from, to) = entry.split_once('=').with_context(|| {
            format!(
                "LEAFSHUTTER_CHEVERETO_USERS: write {entry:?} as chevereto-name=leafshutter-name"
            )
        })?;
        let chevereto = snapshot
            .users
            .iter()
            .find(|u| u.username.eq_ignore_ascii_case(from.trim()))
            .with_context(|| {
                format!(
                    "LEAFSHUTTER_CHEVERETO_USERS: Chevereto has no user {:?}",
                    from.trim()
                )
            })?;
        let user = sqlx::query_scalar!(
            "SELECT id FROM users WHERE lower(username) = lower($1)",
            to.trim()
        )
        .fetch_optional(db)
        .await?
        .with_context(|| {
            format!(
                "LEAFSHUTTER_CHEVERETO_USERS: Leafshutter has no user {:?}",
                to.trim()
            )
        })?;
        owners.insert(chevereto.id, user);
    }
    Ok((owners, owner))
}

#[cfg(test)]
mod tests;
