//! `leafshutter import-chevereto`: brings albums, photos and videos over from
//! Chevereto. The dry run (#85) reads the Chevereto database and image
//! folder and reports what an import would do; it never writes anything.
//! Without `--dry-run`, the import (#86) creates the albums and items, and
//! the worker processes them like uploads. Chevereto itself is only read.
//!
//! Clean room: the database layout comes from a running Chevereto instance
//! (tables and columns, `docs/chevereto-import.md`), never from its source.

pub mod import;
pub mod read;
pub mod report;

use std::collections::HashMap;
use std::fmt::Write as _;

use anyhow::Context;
use uuid::Uuid;

use crate::config::ImportChevereto;

pub async fn run(args: &ImportChevereto) -> anyhow::Result<()> {
    let url = args.database.as_deref().filter(|u| !u.trim().is_empty()).context(
        "name the Chevereto database with --chevereto-database or LEAFSHUTTER_CHEVERETO_DATABASE_URL, \
         for example mysql://reader:password@localhost:3306/chevereto",
    )?;
    let images = args.images.as_deref().context(
        "name Chevereto's image folder with --chevereto-images or LEAFSHUTTER_CHEVERETO_IMAGES",
    )?;
    std::fs::read_dir(images).with_context(|| {
        format!(
            "cannot read Chevereto's image folder {}; check the path and that this user may read it",
            images.display()
        )
    })?;

    let mut connection = read::connect(url).await?;
    let snapshot = read::snapshot(&mut connection, &args.table_prefix).await?;
    let found = report::build(&snapshot, |item| report::check_file(images, item));
    print!(
        "{}",
        report::render(&found, &snapshot, images, args.dry_run)
    );
    if args.dry_run {
        return Ok(());
    }
    anyhow::ensure!(
        found.importable(),
        "nothing was imported: fix the problems listed above, then run the import again"
    );

    let database = args
        .leafshutter_database
        .as_deref()
        .context("name Leafshutter's database with --database-url or DATABASE_URL")?;
    let db = crate::db::connect(database).await?;
    crate::migrate::check_current(&db).await?;
    let settings = crate::settings::Settings::new(db.clone(), args.secret_key.cipher()?);
    let storage = crate::storage::Storage::new(&args.media.media_dir).with_context(|| {
        format!(
            "cannot use the media folder {}",
            args.media.media_dir.display()
        )
    })?;
    let (owners, default_owner) = owners(&db, &snapshot, &args.map_user).await?;

    println!();
    println!("Importing…");
    let mut last = std::time::Instant::now();
    let outcome = import::import(
        &db,
        &storage,
        &settings,
        &snapshot,
        images,
        &owners,
        default_owner,
        |done, total| {
            if done == total || last.elapsed().as_secs() >= 5 {
                last = std::time::Instant::now();
                println!("  {done} of {total} files");
            }
        },
    )
    .await?;
    print!(
        "{}",
        render_outcome(&outcome, args.public_url.get().as_deref())
    );
    Ok(())
}

/// Leafshutter users for Chevereto users: those named with `--map-user`, and
/// the owner for everyone else.
async fn owners(
    db: &sqlx::PgPool,
    snapshot: &read::Snapshot,
    map: &[String],
) -> anyhow::Result<(HashMap<u32, Uuid>, Uuid)> {
    let owner = sqlx::query_scalar!("SELECT id FROM users WHERE role = 'owner' LIMIT 1")
        .fetch_optional(db)
        .await?
        .context(
            "Leafshutter has no owner yet: create one with `leafshutter create-owner` first",
        )?;
    let mut owners = HashMap::new();
    for entry in map {
        let (from, to) = entry.split_once('=').with_context(|| {
            format!("--map-user {entry:?}: write it as chevereto-name=leafshutter-name")
        })?;
        let chevereto = snapshot
            .users
            .iter()
            .find(|u| u.username.eq_ignore_ascii_case(from.trim()))
            .with_context(|| format!("--map-user: Chevereto has no user {:?}", from.trim()))?;
        let user = sqlx::query_scalar!(
            "SELECT id FROM users WHERE lower(username) = lower($1)",
            to.trim()
        )
        .fetch_optional(db)
        .await?
        .with_context(|| format!("--map-user: Leafshutter has no user {:?}", to.trim()))?;
        owners.insert(chevereto.id, user);
    }
    Ok((owners, owner))
}

/// The import's result for the terminal.
pub fn render_outcome(outcome: &import::Outcome, public_url: Option<&str>) -> String {
    let mut out = String::new();
    let base = public_url.unwrap_or_default();
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Imported {} files ({} were there from an earlier run). Albums: {} created, {} there \
         from an earlier run.",
        outcome.imported, outcome.already, outcome.albums_created, outcome.albums_found
    );
    let _ = writeln!(
        out,
        "The worker now makes their sizes; Settings → Status shows how far it is."
    );
    let list = |out: &mut String, title: &str, items: &[(u32, String, String)]| {
        if items.is_empty() {
            return;
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "{title}: {}", items.len());
        for (id, name, reason) in items.iter().take(50) {
            let _ = writeln!(out, "  image {id}, {name}: {reason}");
        }
        if items.len() > 50 {
            let _ = writeln!(out, "  … and {} more", items.len() - 50);
        }
    };
    list(&mut out, "Skipped", &outcome.skipped);
    list(&mut out, "Failed", &outcome.failed);
    if !outcome.unlisted.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "Unlisted albums and their new links (old links to them answer 404):"
        );
        for (title, path) in &outcome.unlisted {
            let _ = writeln!(out, "  {title}: {base}{path}");
        }
    }
    if !outcome.made_private.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "Became private (they had a password or custom sharing):"
        );
        for title in &outcome.made_private {
            let _ = writeln!(out, "  {title}");
        }
    }
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Old album links answer 404 with a note to contact you. To keep one working, add it \
         under Settings → Redirects."
    );
    if !outcome.failed.is_empty() {
        let _ = writeln!(
            out,
            "Run the import again to retry the failed files; it skips everything imported."
        );
    }
    out
}

#[cfg(test)]
mod tests;
