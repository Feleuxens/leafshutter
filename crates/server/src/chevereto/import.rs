//! The import (#86): albums and their items, read from a [`Snapshot`] and the
//! image folder, created in Leafshutter the way an upload creates them. The
//! worker then processes every item as it does an upload.
//!
//! - Albums keep their hierarchy, title, description and creation date.
//!   Public stays public, private-but-link becomes unlisted with a new secret
//!   link, everything else becomes private.
//! - Photos and videos keep title, description and file name. Their capture
//!   time comes from the file; Chevereto's upload time is the fallback.
//! - Items outside any album go to a private album "Not in an album".
//! - An album's cover is the item Chevereto showed as its cover, when that
//!   item was imported into the album and no cover was chosen here since.
//! - Categories come over with their name (in every UI language), URL key as
//!   slug, and description. A new album's default category is the one most
//!   of its photos have; a photo gets its own category, or "none", only
//!   where it differs, so the album's default carries the rest.
//! - Albums and items remember their Chevereto ID, so a second run creates
//!   only what is new: albums in `imported_albums` (source `chevereto`), items
//!   in `media_items.external_id` (`chevereto:12`).
//! - Old album links get no redirects here: admins add the ones worth keeping
//!   under Settings → Redirects.

use std::collections::HashMap;
use std::path::Path;

use leafshutter_core::ids::Secret;
use leafshutter_core::media_type::{self, Kind};
use sqlx::PgPool;
use time::{OffsetDateTime, PrimitiveDateTime};
use uuid::Uuid;

use super::read::{Album, Item, Snapshot};
use super::report::{Level, level, original_path};
use crate::settings::{MAX_IMAGE_MEGABYTES, MAX_VIDEO_MEGABYTES, Settings};
use crate::storage::Storage;
use crate::uploads::accept::{Created, NewItem, insert_item, inspect};

/// The title of the album for items that were in no album.
pub const NOT_IN_AN_ALBUM: &str = "Not in an album";

/// The source name in `imported_albums`.
pub const SOURCE: &str = "chevereto";

/// The external ID of a Chevereto item, in `media_items.external_id`.
pub fn external_id(id: u32) -> String {
    format!("chevereto:{id}")
}

/// The ID of a Chevereto album in `imported_albums`.
fn album_external_id(id: u32) -> String {
    id.to_string()
}

/// The "Not in an album" album of one owner, in `imported_albums`.
fn no_album_id(owner: Uuid) -> String {
    format!("none:{owner}")
}

/// What the import did.
#[derive(Debug, Default)]
pub struct Outcome {
    pub albums_created: usize,
    pub albums_found: usize,
    pub imported: usize,
    /// Items an earlier run imported.
    pub already: usize,
    /// (Chevereto ID, file name, reason)
    pub skipped: Vec<(u32, String, String)>,
    pub failed: Vec<(u32, String, String)>,
    /// New unlisted albums: (title, page path with the secret).
    pub unlisted: Vec<(String, String)>,
    /// Albums that lost a password or custom sharing and became private.
    pub made_private: Vec<String>,
    /// The import was paused or stopped before the last file.
    pub interrupted: bool,
}

fn utc(time: PrimitiveDateTime) -> OffsetDateTime {
    time.assume_utc()
}

/// Albums, parents before children.
fn parents_first(albums: &[Album]) -> Vec<&Album> {
    let known: HashMap<u32, &Album> = albums.iter().map(|a| (a.id, a)).collect();
    let depth = |album: &Album| {
        let mut depth = 0;
        let mut parent = album.parent_id;
        while let Some(id) = parent {
            depth += 1;
            // A loop or a missing parent ends the walk; such an album becomes
            // top-level below.
            if depth > albums.len() {
                break;
            }
            parent = known.get(&id).and_then(|a| a.parent_id);
        }
        depth
    };
    let mut ordered: Vec<&Album> = albums.iter().collect();
    ordered.sort_by_key(|a| (depth(a), a.id));
    ordered
}

async fn existing_album(db: &PgPool, external: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar!(
        "SELECT album_id FROM imported_albums WHERE source = $1 AND external_id = $2",
        SOURCE,
        external
    )
    .fetch_optional(db)
    .await
}

struct CreatedAlbum {
    id: Uuid,
    path: String,
}

#[allow(clippy::too_many_arguments)]
async fn create_album(
    db: &PgPool,
    owner: Uuid,
    parent: Option<Uuid>,
    title: &str,
    description: &str,
    level: Level,
    created: Option<OffsetDateTime>,
    external: &str,
    default_category: Option<Uuid>,
) -> anyhow::Result<CreatedAlbum> {
    let secret =
        (level == Level::Unlisted).then(|| Secret::generate(&mut rand::rng()).expose().to_owned());
    let visibility = match level {
        Level::Public => "public",
        Level::Unlisted => "unlisted",
        Level::Private => "private",
    };
    // Album titles are at most 200 characters; Chevereto's are shorter.
    let title: String = title.trim().chars().take(200).collect();
    let title = if title.is_empty() {
        "Untitled album".to_owned()
    } else {
        title
    };
    let row = crate::albums::create(
        db,
        &crate::albums::NewAlbum {
            owner_id: owner,
            parent_id: parent,
            title: &title,
            description,
            time_zone: None,
            sort_order: None,
            event_date: None,
            visibility,
            secret: secret.as_deref(),
        },
    )
    .await?;
    let mut tx = db.begin().await?;
    sqlx::query!(
        "UPDATE albums SET created_at = coalesce($2, created_at), default_category_id = $3
         WHERE id = $1",
        row.id,
        created,
        default_category,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO imported_albums (album_id, source, external_id) VALUES ($1, $2, $3)",
        row.id,
        SOURCE,
        external,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let path = match &secret {
        Some(secret) => format!("/a/{}~{secret}", row.slug),
        None => format!("/a/{}", row.slug),
    };
    Ok(CreatedAlbum { id: row.id, path })
}

/// Imports everything in `snapshot`. `owners` maps Chevereto user IDs to
/// Leafshutter users; anything else goes to `default_owner`. With `run`, the
/// import's row: before each file it checks that the import is still
/// running (it stops when paused or stopped), and after each file it records
/// the file's copy time or why it was left out.
#[allow(clippy::too_many_arguments)]
pub async fn import(
    db: &PgPool,
    storage: &Storage,
    settings: &Settings,
    snapshot: &Snapshot,
    images: &Path,
    owners: &HashMap<u32, Uuid>,
    default_owner: Uuid,
    run: Option<Uuid>,
) -> anyhow::Result<Outcome> {
    let mut outcome = Outcome::default();
    let owner_of = |user: Option<u32>| {
        user.and_then(|u| owners.get(&u).copied())
            .unwrap_or(default_owner)
    };
    let time_zone_of: HashMap<u32, &str> = snapshot
        .users
        .iter()
        .map(|u| (u.id, u.timezone.as_str()))
        .collect();

    // Categories, then each album's default: the category most of its photos
    // have (the lowest ID among equals).
    let categories = import_categories(db, &snapshot.categories).await?;
    let mut votes: HashMap<u32, HashMap<u32, usize>> = HashMap::new();
    for item in &snapshot.items {
        if let (Some(album), Some(category)) = (item.album_id, item.category_id) {
            *votes.entry(album).or_default().entry(category).or_default() += 1;
        }
    }
    let default_of = |album: u32| -> Option<Uuid> {
        let counts = votes.get(&album)?;
        let best = counts
            .iter()
            .max_by_key(|(id, n)| (**n, std::cmp::Reverse(**id)))?
            .0;
        categories.get(best).copied()
    };
    // Leafshutter's album defaults, to tell which photos need their own.
    let mut album_defaults: HashMap<Uuid, Option<Uuid>> = HashMap::new();

    // Albums, parents first, so children find their parent.
    let mut albums: HashMap<u32, Uuid> = HashMap::new();
    let by_id: HashMap<u32, &Album> = snapshot.albums.iter().map(|a| (a.id, a)).collect();
    for album in parents_first(&snapshot.albums) {
        let owner = owner_of(album.user_id);
        let external = album_external_id(album.id);
        if let Some(id) = existing_album(db, &external).await? {
            albums.insert(album.id, id);
            outcome.albums_found += 1;
            let default =
                sqlx::query_scalar!("SELECT default_category_id FROM albums WHERE id = $1", id)
                    .fetch_one(db)
                    .await?;
            album_defaults.insert(id, default);
            continue;
        }
        // A parent of another owner can't hold this album: it stays top-level.
        let parent = album
            .parent_id
            .filter(|p| by_id.get(p).is_some_and(|p| owner_of(p.user_id) == owner))
            .and_then(|p| albums.get(&p).copied());
        let (level, lossy) = level(album);
        let default = default_of(album.id);
        let created = create_album(
            db,
            owner,
            parent,
            &album.name,
            album.description.as_deref().unwrap_or_default(),
            level,
            Some(utc(album.date_gmt)),
            &external,
            default,
        )
        .await?;
        albums.insert(album.id, created.id);
        album_defaults.insert(created.id, default);
        outcome.albums_created += 1;
        if level == Level::Unlisted {
            outcome.unlisted.push((album.name.clone(), created.path));
        }
        if lossy {
            outcome.made_private.push(album.name.clone());
        }
    }

    let limit = |kind: Kind| async move {
        let mb = match kind {
            Kind::Image => settings.get(&MAX_IMAGE_MEGABYTES).await?,
            Kind::Video => settings.get(&MAX_VIDEO_MEGABYTES).await?,
        };
        anyhow::Ok(u64::from(mb) * 1024 * 1024)
    };
    let mut no_album: HashMap<Uuid, Uuid> = HashMap::new();
    for item in &snapshot.items {
        if let Some(run) = run {
            let state = sqlx::query_scalar!("SELECT state FROM imports WHERE id = $1", run)
                .fetch_one(db)
                .await?;
            if state != "running" {
                outcome.interrupted = true;
                break;
            }
        }
        let owner = owner_of(item.user_id);
        let name = format!("{}.{}", item.name, item.extension);
        let album = match item.album_id.and_then(|a| albums.get(&a).copied()) {
            Some(album) => album,
            None => match no_album.get(&owner) {
                Some(album) => *album,
                None => {
                    let album = match existing_album(db, &no_album_id(owner)).await? {
                        Some(id) => id,
                        None => {
                            outcome.albums_created += 1;
                            create_album(
                                db,
                                owner,
                                None,
                                NOT_IN_AN_ALBUM,
                                "",
                                Level::Private,
                                None,
                                &no_album_id(owner),
                                None,
                            )
                            .await?
                            .id
                        }
                    };
                    no_album.insert(owner, album);
                    album
                }
            },
        };
        let time_zone = item.user_id.and_then(|u| time_zone_of.get(&u).copied());
        // Its own choice only where the album's default doesn't give it: its
        // category, or none when it had none and the album has a default.
        let own = item.category_id.and_then(|c| categories.get(&c).copied());
        let default = album_defaults.get(&album).copied().flatten();
        let category = match own {
            Some(c) if Some(c) != default => (Some(c), false),
            None if default.is_some() => (None, true),
            _ => (None, false),
        };
        let started = std::time::Instant::now();
        let done = import_item(
            db, storage, images, item, owner, album, time_zone, category, &limit,
        )
        .await;
        let issue =
            |reason: &str| serde_json::json!([{ "id": item.id, "name": name, "reason": reason }]);
        match done {
            Ok(Done::Imported(id, kind)) => {
                outcome.imported += 1;
                if let Some(run) = run {
                    sqlx::query!(
                        "INSERT INTO import_items (item_id, import_id, kind, copy_ms) VALUES ($1, $2, $3, $4)
                         ON CONFLICT (item_id) DO NOTHING",
                        id,
                        run,
                        if kind == Kind::Video { "video" } else { "image" },
                        i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX),
                    )
                    .execute(db)
                    .await?;
                }
            }
            Ok(Done::Already) => {
                outcome.already += 1;
                if let Some(run) = run {
                    sqlx::query!(
                        "UPDATE imports SET items_already = items_already + 1 WHERE id = $1",
                        run
                    )
                    .execute(db)
                    .await?;
                }
            }
            Ok(Done::Skipped(reason)) => {
                if let Some(run) = run {
                    sqlx::query!(
                        "UPDATE imports SET skipped = skipped || $2 WHERE id = $1",
                        run,
                        issue(&reason),
                    )
                    .execute(db)
                    .await?;
                }
                outcome.skipped.push((item.id, name, reason));
            }
            Err(error) => {
                let reason = format!("{error:#}");
                if let Some(run) = run {
                    sqlx::query!(
                        "UPDATE imports SET failed = failed || $2 WHERE id = $1",
                        run,
                        issue(&reason),
                    )
                    .execute(db)
                    .await?;
                }
                outcome.failed.push((item.id, name, reason));
            }
        }
    }
    // Covers, once their items exist. An interrupted run sets those it got
    // to; the run that resumes it sets the rest.
    for album in &snapshot.albums {
        let (Some(cover), Some(id)) = (album.cover_id, albums.get(&album.id)) else {
            continue;
        };
        sqlx::query!(
            "UPDATE albums SET cover_item_id = m.id
             FROM media_items m
             WHERE albums.id = $1 AND albums.cover_item_id IS NULL
               AND m.album_id = albums.id AND m.owner_id = $2 AND m.external_id = $3",
            id,
            owner_of(album.user_id),
            external_id(cover),
        )
        .execute(db)
        .await?;
    }
    Ok(outcome)
}

enum Done {
    Imported(Uuid, Kind),
    Already,
    Skipped(String),
}

#[allow(clippy::too_many_arguments)]
async fn import_item<F, Fut>(
    db: &PgPool,
    storage: &Storage,
    images: &Path,
    item: &Item,
    owner: Uuid,
    album: Uuid,
    time_zone: Option<&str>,
    category: (Option<Uuid>, bool),
    limit: &F,
) -> anyhow::Result<Done>
where
    F: Fn(Kind) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<u64>>,
{
    let external = external_id(item.id);
    let known = sqlx::query_scalar!(
        "SELECT short_id FROM media_items WHERE owner_id = $1 AND external_id = $2",
        owner,
        external
    )
    .fetch_optional(db)
    .await?;
    if known.is_some() {
        return Ok(Done::Already);
    }

    let path = original_path(images, item);
    let source = path.clone();
    let (head, sha256, size) = tokio::task::spawn_blocking(move || inspect(&source))
        .await?
        .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", path.display()))?;
    let media_type = match media_type::sniff(&head) {
        Ok(t) => t,
        Err(rejection) => return Ok(Done::Skipped(rejection.message())),
    };
    let max = limit(media_type.kind()).await?;
    if size > max {
        return Ok(Done::Skipped(format!(
            "larger than the upload limit of {} MB",
            max / 1024 / 1024
        )));
    }

    let storage_path = Storage::random_path(media_type.name());
    let (store, from, to) = (storage.clone(), path.clone(), storage_path.clone());
    tokio::task::spawn_blocking(move || store.put(&from, &to)).await??;
    let title: String = item
        .title
        .as_deref()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(200)
        .collect();
    let description: String = item
        .description
        .as_deref()
        .unwrap_or_default()
        .chars()
        .take(5000)
        .collect();
    let new = NewItem {
        album_id: Some(album),
        owner,
        media_type,
        sha256,
        size,
        storage_path: &storage_path,
        filename: &item.original_filename,
        // The capture time comes from the file; without one, from here.
        file_modified_at: Some(utc(item.date_gmt)),
        time_zone,
        external_id: Some(&external),
        title: &title,
        description: &description,
        remove_metadata: &[],
    };
    match insert_item(db, &new).await {
        Ok(Created::New(_, id)) => {
            if category != (None, false) {
                sqlx::query!(
                    "UPDATE media_items SET category_id = $2, category_none = $3 WHERE id = $1",
                    id,
                    category.0,
                    category.1,
                )
                .execute(db)
                .await?;
            }
            Ok(Done::Imported(id, media_type.kind()))
        }
        Ok(Created::Existing(_)) => {
            storage.delete(&storage_path)?;
            Ok(Done::Already)
        }
        Err(error) => {
            if let Err(cleanup) = storage.delete(&storage_path) {
                tracing::warn!(path = storage_path, error = %cleanup, "cannot remove a stored file");
            }
            Err(error)
        }
    }
}

/// Chevereto's categories in Leafshutter, by Chevereto ID: found from an
/// earlier run, or created now.
async fn import_categories(
    db: &PgPool,
    categories: &[super::read::Category],
) -> anyhow::Result<HashMap<u32, Uuid>> {
    let mut found = HashMap::new();
    for category in categories {
        let external = category.id.to_string();
        let known = sqlx::query_scalar!(
            "SELECT category_id FROM imported_categories WHERE source = $1 AND external_id = $2",
            SOURCE,
            external
        )
        .fetch_optional(db)
        .await?;
        if let Some(id) = known {
            found.insert(category.id, id);
            continue;
        }
        let name: String = category.name.trim().chars().take(60).collect();
        let name = if name.is_empty() {
            format!("Category {}", category.id)
        } else {
            name
        };
        let names: std::collections::BTreeMap<String, String> = crate::categories::LANGUAGES
            .iter()
            .map(|l| ((*l).to_owned(), name.clone()))
            .collect();
        let descriptions: std::collections::BTreeMap<String, String> = category
            .description
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(|d| {
                let d: String = d.chars().take(2000).collect();
                crate::categories::LANGUAGES
                    .iter()
                    .map(|l| ((*l).to_owned(), d.clone()))
                    .collect()
            })
            .unwrap_or_default();
        // Chevereto's URL key as slug, when it is one and free.
        let key = leafshutter_core::slug::Slug::parse(&category.url_key)
            .ok()
            .map(|s| s.as_str().to_owned())
            .filter(|s| s != "order" && s != "none");
        let slug = match key {
            Some(key) if crate::categories::by_slug(db, &key).await?.is_none() => key,
            _ => crate::categories::unique_slug(db, &name).await?,
        };
        let id = crate::categories::create(db, &slug, &names, &descriptions).await?;
        sqlx::query!(
            "INSERT INTO imported_categories (category_id, source, external_id) VALUES ($1, $2, $3)",
            id,
            SOURCE,
            external
        )
        .execute(db)
        .await?;
        found.insert(category.id, id);
    }
    Ok(found)
}
