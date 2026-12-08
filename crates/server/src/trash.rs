//! The trash, and purging: deleting for real.
//!
//! Albums and photos go to the trash first and can be restored within the
//! retention period (`trash.retention_days`). After that, or when deleted
//! permanently, they are purged: every stored file first (album archives
//! and data exports that contain them included), then the records.
//! If a purge stops halfway, running it again finishes it; no file is ever
//! left without a record pointing to it.

use std::collections::HashSet;

use leafshutter_core::ids::Secret;
use leafshutter_core::visibility::Visibility;
use sqlx::PgPool;
use uuid::Uuid;

use crate::albums;
use crate::storage::Storage;

/// Deletes the stored files of `items` (every role and version), then
/// returns how many were deleted.
async fn delete_files(db: &PgPool, storage: &Storage, items: &[Uuid]) -> anyhow::Result<usize> {
    let paths: Vec<String> = sqlx::query_scalar!(
        "SELECT storage_path FROM media_files WHERE item_id = ANY($1)",
        items
    )
    .fetch_all(db)
    .await?;
    for path in &paths {
        storage.delete(path)?;
    }
    Ok(paths.len())
}

/// Purges photos and videos: their files, then their records (metadata and
/// file records follow by cascade).
pub async fn purge_items(db: &PgPool, storage: &Storage, items: &[Uuid]) -> anyhow::Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    // Archives that contain them go too.
    let albums: Vec<Uuid> = sqlx::query_scalar!(
        r#"SELECT DISTINCT album_id AS "album_id!" FROM media_items
         WHERE id = ANY($1) AND album_id IS NOT NULL"#,
        items
    )
    .fetch_all(db)
    .await?;
    crate::archives::delete_for_albums(db, storage, &albums).await?;
    // So do data exports of their owners, which hold their originals.
    crate::exports::delete_for_items(db, storage, items).await?;
    let files = delete_files(db, storage, items).await?;
    sqlx::query!("DELETE FROM media_items WHERE id = ANY($1)", items)
        .execute(db)
        .await?;
    tracing::info!(items = items.len(), files, "purged");
    Ok(())
}

/// Purges an album with everything in it: child albums that went to the trash
/// with it or were never trashed, and every photo, including photos already in
/// the trash. Child albums trashed separately before keep their own time in
/// the trash; they move to the top level (see [`detach`]).
pub async fn purge_album(db: &PgPool, storage: &Storage, album: Uuid) -> anyhow::Result<()> {
    let tree = albums::tree_around(db, album).await?;
    let root_trashed_at: Option<time::OffsetDateTime> =
        sqlx::query_scalar!("SELECT trashed_at FROM albums WHERE id = $1", album)
            .fetch_optional(db)
            .await?
            .flatten();

    // Child albums trashed on their own, earlier: they survive the purge.
    let subtree = albums::subtree_ids(&tree, album);
    let separately: Vec<(Uuid, Option<time::OffsetDateTime>)> = sqlx::query!(
        "SELECT id, trashed_at FROM albums WHERE id = ANY($1) AND id <> $2 AND trashed_at IS NOT NULL",
        &subtree,
        album
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| (r.id, r.trashed_at))
    .filter(|(_, at)| *at != root_trashed_at)
    .collect();
    // Only the top of each separately trashed branch needs to move.
    let separate_ids: HashSet<Uuid> = separately.iter().map(|(id, _)| *id).collect();
    let mut survivors = HashSet::new();
    for id in &separate_ids {
        let mut parent = tree.iter().find(|r| r.id == *id).and_then(|r| r.parent_id);
        let mut inside_another = false;
        while let Some(p) = parent {
            if separate_ids.contains(&p) {
                inside_another = true;
                break;
            }
            parent = tree.iter().find(|r| r.id == p).and_then(|r| r.parent_id);
        }
        if !inside_another {
            survivors.insert(*id);
        }
    }
    for id in &survivors {
        detach(db, *id).await?;
    }

    // Everything still below the album goes.
    let tree = albums::tree_around(db, album).await?;
    let doomed = albums::subtree_ids(&tree, album);
    let items: Vec<Uuid> = sqlx::query_scalar!(
        "SELECT id FROM media_items WHERE album_id = ANY($1)",
        &doomed
    )
    .fetch_all(db)
    .await?;
    crate::archives::delete_for_albums(db, storage, &doomed).await?;
    let owners: Vec<Uuid> = sqlx::query_scalar!(
        "SELECT DISTINCT owner_id FROM albums WHERE id = ANY($1)",
        &doomed
    )
    .fetch_all(db)
    .await?;
    crate::exports::delete_for_owners(db, storage, &owners).await?;
    let files = delete_files(db, storage, &items).await?;
    // Albums cascade to their children, photos, files and metadata.
    sqlx::query!("DELETE FROM albums WHERE id = $1", album)
        .execute(db)
        .await?;
    tracing::info!(
        albums = doomed.len(),
        items = items.len(),
        files,
        "album purged"
    );
    Ok(())
}

/// Moves a trashed album to the top level, because its parent is being
/// purged. Its own level becomes its effective level, so it never becomes
/// more visible than it was: a public album inside a private one turns
/// private. If it was reachable only through an ancestor's unlisted link, it
/// gets a link of its own and its photos new media keys.
async fn detach(db: &PgPool, album: Uuid) -> anyhow::Result<()> {
    let path = albums::path(db, album).await?;
    let effective = albums::effective_on_path(&path)
        .remove(&album)
        .expect("on its own path");
    let own = albums::parse_visibility(&path[0].visibility);
    let mut tx = db.begin().await?;
    let secret = match effective.visibility {
        Visibility::Unlisted if own == Visibility::Unlisted => path[0].secret.clone(),
        Visibility::Unlisted => {
            let subtree = albums::subtree_ids(&albums::tree_around(&mut *tx, album).await?, album);
            albums::renew_media_keys(&mut tx, &subtree).await?;
            Some(Secret::generate(&mut rand::rng()).expose().to_owned())
        }
        _ => None,
    };
    sqlx::query!(
        "UPDATE albums SET parent_id = NULL, visibility = $2, secret = $3, updated_at = now() WHERE id = $1",
        album,
        albums::visibility_name(effective.visibility),
        secret,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    // Its new place: the top level, outside the album being purged.
    albums::refresh_effective(&mut *db.acquire().await?, album).await?;
    tracing::info!(%album, visibility = albums::visibility_name(effective.visibility), "trashed album moved to the top level");
    Ok(())
}

/// Purges what has been in the trash longer than `retention_days`. Run
/// regularly by the worker.
pub async fn purge_expired(
    db: &PgPool,
    storage: &Storage,
    retention_days: u32,
) -> anyhow::Result<usize> {
    let days = i32::try_from(retention_days).unwrap_or(i32::MAX);
    // Albums whose parent isn't in the trash too (those go with the parent).
    let albums: Vec<Uuid> = sqlx::query_scalar!(
        "SELECT a.id FROM albums a LEFT JOIN albums p ON p.id = a.parent_id
         WHERE a.trashed_at < now() - make_interval(days => $1)
           AND (p.id IS NULL OR p.trashed_at IS NULL OR p.trashed_at <> a.trashed_at)
         ORDER BY a.trashed_at",
        days
    )
    .fetch_all(db)
    .await?;
    let mut purged = 0;
    for album in albums {
        // An earlier purge in this loop may have taken it already.
        let still_there = sqlx::query_scalar!("SELECT id FROM albums WHERE id = $1", album)
            .fetch_optional(db)
            .await?
            .is_some();
        if still_there {
            purge_album(db, storage, album).await?;
            purged += 1;
        }
    }
    let items: Vec<Uuid> = sqlx::query_scalar!(
        "SELECT id FROM media_items WHERE trashed_at < now() - make_interval(days => $1)",
        days
    )
    .fetch_all(db)
    .await?;
    purged += items.len();
    purge_items(db, storage, &items).await?;
    Ok(purged)
}

#[cfg(test)]
mod tests;
