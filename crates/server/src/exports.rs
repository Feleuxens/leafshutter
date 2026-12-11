//! Data exports (#91): everything a user put into Leafshutter, in one ZIP.
//!
//! - A user asks for their own in their profile; an admin for any user.
//!   Each request is a row in `user_exports` and an `export_user_data` job.
//!   One export per user is built at a time.
//! - The archive holds the user's albums as nested folders, each with its
//!   originals as stored and an `album.json` ([`format::AlbumFile`]), the
//!   photos without an album in `without-album/`, and `account.json`
//!   ([`format::AccountFile`]) with the profile picture. Albums and photos
//!   in the trash are left out. Secrets never go in: no password hashes,
//!   unlisted links, media keys, tokens or second-factor secrets.
//! - When it is ready, whoever asked gets an email, if email is set up. The
//!   user and admins can download it for [`KEEP_DAYS`] days; then the
//!   worker deletes it. A new export replaces the user's older ones, since
//!   each holds a copy of every original.
//! - An export holds copies of originals, so purging a photo or album
//!   deletes its owner's exports too ([`delete_for_owners`]), and so does
//!   removing metadata from one of their originals.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::Context;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::jobs::JobContext;
use crate::media::downloads::clean_name;
use crate::media::process::MediaContext;
use crate::storage::{LOCAL_TARGET, Storage};

pub mod format;

pub const EXPORT_USER_DATA: &str = "export_user_data";
/// How long a finished export can be downloaded.
pub const KEEP_DAYS: i64 = 7;
/// Exports still building after this long are given up.
const STUCK_HOURS: i32 = 24;
/// Attempts per export job: a worker that dies while writing hands it on.
pub const ATTEMPTS: i32 = 2;

/// An export as stored.
#[derive(Debug, Clone)]
pub struct ExportRow {
    pub id: Uuid,
    pub short_id: String,
    pub user_id: Uuid,
    pub requested_by: Option<Uuid>,
    pub requested_by_name: Option<String>,
    pub state: String,
    pub progress: f32,
    pub item_count: i32,
    pub byte_size: Option<i64>,
    pub storage_path: Option<String>,
    pub created_at: OffsetDateTime,
    pub finished_at: Option<OffsetDateTime>,
    pub expires_at: Option<OffsetDateTime>,
}

/// A user's exports that can still be seen: building, failed, or ready and
/// not expired. Newest first.
pub async fn list(db: &PgPool, user: Uuid) -> sqlx::Result<Vec<ExportRow>> {
    sqlx::query_as!(
        ExportRow,
        r#"SELECT e.id, e.short_id, e.user_id, e.requested_by, r.display_name AS "requested_by_name?",
                  e.state, e.progress, e.item_count, e.byte_size, e.storage_path,
                  e.created_at, e.finished_at, e.expires_at
           FROM user_exports e LEFT JOIN users r ON r.id = e.requested_by
           WHERE e.user_id = $1 AND (e.expires_at IS NULL OR e.expires_at > now())
           ORDER BY e.created_at DESC"#,
        user
    )
    .fetch_all(db)
    .await
}

pub async fn by_short_id(db: &PgPool, short_id: &str) -> sqlx::Result<Option<ExportRow>> {
    sqlx::query_as!(
        ExportRow,
        r#"SELECT e.id, e.short_id, e.user_id, e.requested_by, r.display_name AS "requested_by_name?",
                  e.state, e.progress, e.item_count, e.byte_size, e.storage_path,
                  e.created_at, e.finished_at, e.expires_at
           FROM user_exports e LEFT JOIN users r ON r.id = e.requested_by
           WHERE e.short_id = $1"#,
        short_id
    )
    .fetch_optional(db)
    .await
}

/// Starts an export of `user`'s data for `by`, or returns the one being
/// built.
pub async fn request(db: &PgPool, user: Uuid, by: Uuid) -> anyhow::Result<ExportRow> {
    let id = crate::db::new_id();
    let short_id = leafshutter_core::ids::ShortId::generate(&mut rand::rng());
    let mut tx = db.begin().await?;
    let inserted = sqlx::query!(
        "INSERT INTO user_exports (id, short_id, user_id, requested_by) VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id) WHERE state = 'building' DO NOTHING",
        id,
        short_id.as_str(),
        user,
        by,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 1 {
        crate::jobs::queue::enqueue(
            &mut *tx,
            &crate::jobs::queue::NewJob::new(EXPORT_USER_DATA, json!({ "export": id })),
        )
        .await?;
    }
    tx.commit().await?;
    let building = sqlx::query_scalar!(
        "SELECT short_id FROM user_exports WHERE user_id = $1 AND state = 'building'",
        user
    )
    .fetch_optional(db)
    .await?
    .context("the export is gone")?;
    by_short_id(db, &building)
        .await?
        .context("the export is gone")
}

/// The archive's file name: `leafshutter-{username}-{date}.zip`.
pub fn file_name(username: &str, at: OffsetDateTime) -> String {
    format!(
        "leafshutter-{username}-{:04}-{:02}-{:02}.zip",
        at.year(),
        u8::from(at.month()),
        at.day()
    )
}

/// Deletes one export: its file, then its row.
async fn delete(
    db: &PgPool,
    storage: &Storage,
    id: Uuid,
    path: Option<&str>,
) -> anyhow::Result<()> {
    if let Some(path) = path {
        storage.delete(path)?;
    }
    sqlx::query!("DELETE FROM user_exports WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}

/// Deletes every export of these users, for purging their photos and
/// albums: an export holds copies of the originals. An export being built
/// notices and deletes what it wrote.
pub async fn delete_for_owners(
    db: &PgPool,
    storage: &Storage,
    owners: &[Uuid],
) -> anyhow::Result<usize> {
    let rows = sqlx::query!(
        "SELECT id, storage_path FROM user_exports WHERE user_id = ANY($1)",
        owners
    )
    .fetch_all(db)
    .await?;
    for row in &rows {
        delete(db, storage, row.id, row.storage_path.as_deref()).await?;
    }
    Ok(rows.len())
}

/// Deletes the exports of whoever owns `items`.
pub async fn delete_for_items(
    db: &PgPool,
    storage: &Storage,
    items: &[Uuid],
) -> anyhow::Result<usize> {
    let owners: Vec<Uuid> = sqlx::query_scalar!(
        "SELECT DISTINCT owner_id FROM media_items WHERE id = ANY($1)",
        items
    )
    .fetch_all(db)
    .await?;
    delete_for_owners(db, storage, &owners).await
}

/// Deletes expired exports, failed ones older than [`KEEP_DAYS`] and those
/// stuck building. Run regularly by the worker.
pub async fn clean(db: &PgPool, storage: &Storage) -> anyhow::Result<usize> {
    let rows = sqlx::query!(
        "SELECT id, storage_path FROM user_exports
         WHERE expires_at < now()
            OR (state = 'failed' AND created_at < now() - make_interval(days => $1))
            OR (state = 'building' AND created_at < now() - make_interval(hours => $2))",
        i32::try_from(KEEP_DAYS).unwrap_or(7),
        STUCK_HOURS,
    )
    .fetch_all(db)
    .await?;
    for row in &rows {
        delete(db, storage, row.id, row.storage_path.as_deref()).await?;
    }
    Ok(rows.len())
}

// --- Building ----------------------------------------------------------------

/// What goes into the archive under one name.
#[derive(Debug)]
enum Source {
    File(PathBuf),
    Bytes(Vec<u8>),
}

/// Folder and file names that are unique within their folder, compared
/// without case: a second "Race" becomes "Race (2)".
#[derive(Default)]
struct Names(HashSet<String>);

impl Names {
    fn take(&mut self, folder: &str, name: &str) -> String {
        let (stem, extension) = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() && !ext.contains(' ') => {
                (stem.to_owned(), format!(".{ext}"))
            }
            _ => (name.to_owned(), String::new()),
        };
        (1..)
            .map(|n| {
                if n == 1 {
                    format!("{folder}{stem}{extension}")
                } else {
                    format!("{folder}{stem} ({n}){extension}")
                }
            })
            .find(|candidate| self.0.insert(candidate.to_lowercase()))
            .expect("some number is free")
    }
}

/// A file or folder name from a title: no slashes or other characters
/// file systems refuse, at most 100 characters, never empty.
fn entry_name(text: &str, fallback: &str) -> String {
    let name: String = clean_name(text).chars().take(100).collect();
    // No hidden files and no "..": leading and trailing dots go.
    let name = name.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if name.is_empty() {
        fallback.to_owned()
    } else {
        name.to_owned()
    }
}

/// The original's name in its folder: the uploaded name, else the ID, with
/// the format's extension when the name has none.
fn item_file_name(original_filename: &str, short_id: &str, format: &str) -> String {
    let name = entry_name(original_filename, short_id);
    if name.contains('.') {
        name
    } else {
        format!("{name}.{format}")
    }
}

fn texts(value: Option<Value>) -> BTreeMap<String, String> {
    value
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn copyright(
    creator: Option<String>,
    notice: Option<String>,
    usage_terms: Option<String>,
) -> format::Copyright {
    format::Copyright {
        creator,
        notice,
        usage_terms,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn to_json<T: serde::Serialize>(value: &T) -> anyhow::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    Ok(bytes)
}

struct AlbumInfo {
    id: Uuid,
    parent_id: Option<Uuid>,
    album: format::Album,
}

struct ItemInfo {
    album_id: Option<Uuid>,
    storage_path: String,
    item: format::Item,
}

/// Every file of the user's export, by name in the archive, and how many
/// photos and videos it holds.
async fn collect(
    db: &PgPool,
    storage: &Storage,
    user: Uuid,
) -> anyhow::Result<(Vec<(String, Source)>, usize)> {
    let categories: HashMap<Uuid, format::Category> =
        sqlx::query!("SELECT id, slug, names FROM categories")
            .fetch_all(db)
            .await?
            .into_iter()
            .map(|r| {
                (
                    r.id,
                    format::Category {
                        slug: r.slug,
                        names: texts(Some(r.names)),
                    },
                )
            })
            .collect();

    let albums: Vec<AlbumInfo> = sqlx::query!(
        r#"SELECT a.id, a.short_id, a.parent_id, p.short_id AS "parent_short_id?", a.slug, a.title,
                  a.description, a.visibility, a.effective_visibility,
                  a.password_hash IS NOT NULL AS "password!", a.event_date, a.time_zone,
                  a.sort_order, a.downloads, a.metadata_shown, a.search_engines,
                  c.short_id AS "cover?", a.default_category_id, a.copyright_creator,
                  a.copyright_notice, a.copyright_usage_terms, a.button_label, a.button_url,
                  a.seo_title, a.seo_description, a.created_at, a.updated_at
           FROM albums a
           LEFT JOIN albums p ON p.id = a.parent_id
           LEFT JOIN media_items c ON c.id = a.cover_item_id AND c.trashed_at IS NULL
           WHERE a.owner_id = $1 AND NOT a.effective_trashed
           ORDER BY a.created_at, a.id"#,
        user
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| AlbumInfo {
        id: r.id,
        parent_id: r.parent_id,
        album: format::Album {
            id: r.short_id,
            parent: r.parent_short_id,
            slug: r.slug,
            title: r.title,
            description: r.description,
            visibility: r.visibility,
            effective_visibility: r.effective_visibility,
            password: r.password,
            event_date: r.event_date.map(|d| d.to_string()),
            time_zone: r.time_zone,
            sort_order: r.sort_order,
            downloads: r.downloads,
            metadata_shown: r
                .metadata_shown
                .and_then(|v| serde_json::from_value(v).ok()),
            search_engines: r.search_engines,
            cover: r.cover,
            default_category: r
                .default_category_id
                .and_then(|c| categories.get(&c).cloned()),
            copyright: copyright(
                r.copyright_creator,
                r.copyright_notice,
                r.copyright_usage_terms,
            ),
            button_label: r.button_label,
            button_url: r.button_url,
            seo_title: r.seo_title,
            seo_description: r.seo_description,
            created_at: r.created_at,
            updated_at: r.updated_at,
        },
    })
    .collect();
    let album_ids: Vec<Uuid> = albums.iter().map(|a| a.id).collect();
    let album_default: HashMap<Uuid, Option<format::Category>> = albums
        .iter()
        .map(|a| (a.id, a.album.default_category.clone()))
        .collect();

    let item_rows = sqlx::query!(
        r#"SELECT m.id, m.short_id, m.album_id, m.kind, m.title, m.description, m.alt_text,
                  m.original_filename, m.original_sha256, m.captured_at, m.capture_offset_minutes,
                  m.capture_time_source, m.capture_shift_seconds, m.category_id, m.category_none,
                  m.hidden_at IS NOT NULL AS "hidden!", m.copyright_creator, m.copyright_notice,
                  m.copyright_usage_terms, m.created_at, f.storage_path, f.format,
                  o.position AS "position?"
           FROM media_items m
           JOIN media_files f ON f.item_id = m.id AND f.role = 'original'
                             AND f.item_version = m.version
           LEFT JOIN media_item_order o ON o.item_id = m.id AND o.album_id = m.album_id
           WHERE m.trashed_at IS NULL
             AND ((m.album_id IS NULL AND m.owner_id = $1) OR m.album_id = ANY($2))
           ORDER BY o.position NULLS LAST, m.captured_at NULLS LAST, m.original_filename, m.id"#,
        user,
        &album_ids,
    )
    .fetch_all(db)
    .await?;
    let item_ids: Vec<Uuid> = item_rows.iter().map(|r| r.id).collect();
    let mut tags: HashMap<Uuid, Vec<String>> = HashMap::new();
    for row in sqlx::query!(
        "SELECT mt.item_id, t.name FROM media_item_tags mt JOIN tags t ON t.id = mt.tag_id
         WHERE mt.item_id = ANY($1) ORDER BY t.name",
        &item_ids
    )
    .fetch_all(db)
    .await?
    {
        tags.entry(row.item_id).or_default().push(row.name);
    }
    let items: Vec<ItemInfo> = item_rows
        .into_iter()
        .map(|r| {
            let (category, choice) = if r.category_none {
                (None, "none")
            } else if let Some(own) = r.category_id {
                (categories.get(&own).cloned(), "own")
            } else {
                (
                    r.album_id
                        .and_then(|a| album_default.get(&a).cloned().flatten()),
                    "album",
                )
            };
            ItemInfo {
                album_id: r.album_id,
                storage_path: r.storage_path,
                item: format::Item {
                    file: item_file_name(&r.original_filename, &r.short_id, &r.format),
                    id: r.short_id,
                    kind: r.kind,
                    title: r.title,
                    description: r.description,
                    alt_text: r.alt_text,
                    original_filename: r.original_filename,
                    sha256: hex(&r.original_sha256),
                    captured_at: r.captured_at,
                    capture_offset_minutes: r.capture_offset_minutes,
                    capture_time_source: r.capture_time_source,
                    capture_shift_seconds: r.capture_shift_seconds,
                    tags: tags.remove(&r.id).unwrap_or_default(),
                    category,
                    category_choice: choice.to_owned(),
                    hidden: r.hidden,
                    copyright: copyright(
                        r.copyright_creator,
                        r.copyright_notice,
                        r.copyright_usage_terms,
                    ),
                    created_at: r.created_at,
                },
            }
        })
        .collect();
    let item_count = items.len();

    // Folders: each album inside its parent's, when the parent is exported
    // too; otherwise at the top of `albums/`.
    let mut names = Names::default();
    let exported: HashSet<Uuid> = album_ids.iter().copied().collect();
    let mut folders: HashMap<Uuid, String> = HashMap::new();
    let mut pending: Vec<&AlbumInfo> = albums.iter().collect();
    while !pending.is_empty() {
        let before = pending.len();
        pending.retain(|a| {
            let parent = a.parent_id.filter(|p| exported.contains(p));
            let base = match parent {
                Some(p) => match folders.get(&p) {
                    Some(folder) => folder.clone(),
                    None => return true, // after its parent
                },
                None => "albums/".to_owned(),
            };
            let folder = names.take(&base, &entry_name(&a.album.title, &a.album.id));
            folders.insert(a.id, format!("{folder}/"));
            false
        });
        anyhow::ensure!(pending.len() < before, "the albums form a loop");
    }

    let mut files: Vec<(String, Source)> = Vec::new();
    let account = account(db, user).await?;
    if let Some((name, path)) = &account.1 {
        files.push((name.clone(), Source::File(storage.path(path)?)));
    }
    files.push(("account.json".into(), Source::Bytes(to_json(&account.0)?)));

    let mut by_album: HashMap<Option<Uuid>, Vec<ItemInfo>> = HashMap::new();
    for item in items {
        by_album.entry(item.album_id).or_default().push(item);
    }
    let unfiled = by_album.remove(&None).unwrap_or_default();
    let mut groups: Vec<(String, Option<format::Album>, Vec<ItemInfo>)> = albums
        .into_iter()
        .map(|a| {
            let items = by_album.remove(&Some(a.id)).unwrap_or_default();
            (folders[&a.id].clone(), Some(a.album), items)
        })
        .collect();
    if !unfiled.is_empty() {
        groups.push(("without-album/".into(), None, unfiled));
    }
    for (folder, album, items) in groups {
        // album.json is the folder's first name, so no photo takes it.
        let json_name = names.take(&folder, "album.json");
        let mut listed = Vec::with_capacity(items.len());
        for mut info in items {
            let name = names.take(&folder, &info.item.file);
            info.item.file = name[folder.len()..].to_owned();
            files.push((name, Source::File(storage.path(&info.storage_path)?)));
            listed.push(info.item);
        }
        let file = format::AlbumFile {
            format: format::FORMAT.into(),
            version: format::VERSION,
            album,
            items: listed,
        };
        files.push((json_name, Source::Bytes(to_json(&file)?)));
    }
    Ok((files, item_count))
}

/// `account.json` and the profile picture's name and storage path.
async fn account(
    db: &PgPool,
    user: Uuid,
) -> anyhow::Result<(format::AccountFile, Option<(String, String)>)> {
    let row = sqlx::query!(
        r#"SELECT username, display_name, email, role, bio,
                links AS "links: sqlx::types::Json<Vec<crate::links::ProfileLink>>",
                deactivated, created_at, last_seen_at, avatar_storage_path
         FROM users WHERE id = $1"#,
        user
    )
    .fetch_one(db)
    .await?;
    let avatar = row.avatar_storage_path.map(|path| {
        let extension = path.rsplit_once('.').map_or("webp", |(_, e)| e).to_owned();
        (format!("avatar.{extension}"), path)
    });
    let sessions = sqlx::query!(
        "SELECT user_agent, created_at, last_used_at, expires_at FROM sessions
         WHERE user_id = $1 ORDER BY created_at",
        user
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| format::Session {
        user_agent: r.user_agent,
        created_at: r.created_at,
        last_used_at: r.last_used_at,
        expires_at: r.expires_at,
    })
    .collect();
    let api_tokens = sqlx::query!(
        "SELECT name, hint, scopes, created_at, expires_at, last_used_at FROM api_tokens
         WHERE user_id = $1 ORDER BY created_at",
        user
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| format::ApiToken {
        name: r.name,
        hint: r.hint,
        scopes: r.scopes,
        created_at: r.created_at,
        expires_at: r.expires_at,
        last_used_at: r.last_used_at,
    })
    .collect();
    let authenticator_app = sqlx::query_scalar!(
        "SELECT confirmed_at FROM user_totp WHERE user_id = $1",
        user
    )
    .fetch_optional(db)
    .await?
    .flatten();
    let passkeys = sqlx::query!(
        "SELECT name, created_at, last_used_at FROM user_passkeys WHERE user_id = $1
         ORDER BY created_at",
        user
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| format::Passkey {
        name: r.name,
        created_at: r.created_at,
        last_used_at: r.last_used_at,
    })
    .collect();
    let recovery_codes_left = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM recovery_codes WHERE user_id = $1"#,
        user
    )
    .fetch_one(db)
    .await?;
    let shares_given = sqlx::query!(
        "SELECT a.short_id, a.title, u.username, s.role, s.created_at
         FROM album_shares s JOIN albums a ON a.id = s.album_id JOIN users u ON u.id = s.user_id
         WHERE a.owner_id = $1 ORDER BY s.created_at",
        user
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| format::Share {
        album: r.short_id,
        album_title: r.title,
        username: r.username,
        role: r.role,
        created_at: r.created_at,
    })
    .collect();
    let shares_received = sqlx::query!(
        "SELECT a.short_id, a.title, u.username, s.role, s.created_at
         FROM album_shares s JOIN albums a ON a.id = s.album_id JOIN users u ON u.id = a.owner_id
         WHERE s.user_id = $1 ORDER BY s.created_at",
        user
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| format::Share {
        album: r.short_id,
        album_title: r.title,
        username: r.username,
        role: r.role,
        created_at: r.created_at,
    })
    .collect();
    let removal_requests = sqlx::query!(
        r#"SELECT m.short_id AS "photo?", a.short_id AS "album?", r.status, r.created_at,
                  r.closed_at
           FROM removal_requests r
           LEFT JOIN media_items m ON m.id = r.item_id
           LEFT JOIN albums a ON a.id = r.album_id
           WHERE a.owner_id = $1 OR m.owner_id = $1
           ORDER BY r.created_at"#,
        user
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| format::RemovalRequest {
        photo: r.photo,
        album: r.album,
        status: r.status,
        created_at: r.created_at,
        closed_at: r.closed_at,
    })
    .collect();
    let file = format::AccountFile {
        format: format::FORMAT.into(),
        version: format::VERSION,
        exported_at: OffsetDateTime::now_utc(),
        account: format::Account {
            username: row.username,
            display_name: row.display_name,
            email: row.email,
            role: row.role,
            bio: row.bio,
            website: row
                .links
                .0
                .iter()
                .find(|l| leafshutter_core::links::web_address(&l.url, usize::MAX).is_some())
                .map(|l| l.url.clone()),
            links: row.links.0,
            deactivated: row.deactivated,
            created_at: row.created_at,
            last_seen_at: row.last_seen_at,
        },
        avatar: avatar.as_ref().map(|(name, _)| name.clone()),
        sessions,
        api_tokens,
        second_factors: format::SecondFactors {
            authenticator_app,
            passkeys,
            recovery_codes_left,
        },
        shares_given,
        shares_received,
        removal_requests,
    };
    Ok((file, avatar))
}

/// Writes the files into a ZIP, stored without compression (photos and
/// videos are compressed already) and without times. `done` counts the
/// files written, for the progress.
fn write_zip(
    path: &std::path::Path,
    files: &[(String, Source)],
    done: &AtomicUsize,
) -> anyhow::Result<()> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let out = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut zip = zip::ZipWriter::new(out);
    for (name, source) in files {
        let size = match source {
            Source::File(path) => std::fs::metadata(path)
                .with_context(|| format!("the original of {name} is missing from storage"))?
                .len(),
            Source::Bytes(bytes) => bytes.len() as u64,
        };
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .large_file(size >= u64::from(u32::MAX))
            .unix_permissions(0o644);
        zip.start_file(name.as_str(), options)?;
        match source {
            Source::File(path) => {
                let mut input = std::fs::File::open(path)
                    .with_context(|| format!("the original of {name} is missing from storage"))?;
                std::io::copy(&mut input, &mut zip)?;
            }
            Source::Bytes(bytes) => zip.write_all(bytes)?,
        }
        done.fetch_add(1, Ordering::Relaxed);
    }
    zip.finish()?.flush()?;
    Ok(())
}

async fn set_progress(ctx: &JobContext, export: Uuid, progress: f32) -> anyhow::Result<()> {
    let progress = progress.clamp(0.0, 1.0);
    sqlx::query!(
        "UPDATE user_exports SET progress = $2 WHERE id = $1",
        export,
        progress
    )
    .execute(&ctx.db)
    .await?;
    ctx.set_progress(progress).await?;
    Ok(())
}

/// Collects the files and writes the archive into storage. Returns its
/// storage path, size and number of photos and videos.
async fn build(
    ctx: &JobContext,
    storage: &Storage,
    export: Uuid,
    user: Uuid,
) -> anyhow::Result<(String, i64, usize)> {
    let (files, item_count) = collect(&ctx.db, storage, user).await?;
    set_progress(ctx, export, 0.02).await?;
    let workdir = tempfile::Builder::new()
        .prefix("leafshutter-export-")
        .tempdir()?;
    let zip_path = workdir.path().join("export.zip");
    let total = files.len().max(1);
    let done = Arc::new(AtomicUsize::new(0));
    let mut writing = {
        let path = zip_path.clone();
        let done = Arc::clone(&done);
        tokio::task::spawn_blocking(move || write_zip(&path, &files, &done))
    };
    let mut ticks = tokio::time::interval(std::time::Duration::from_secs(2));
    loop {
        tokio::select! {
            result = &mut writing => { result??; break; }
            _ = ticks.tick() => {
                #[allow(clippy::cast_precision_loss)]
                let share = done.load(Ordering::Relaxed) as f32 / total as f32;
                set_progress(ctx, export, 0.02 + 0.95 * share).await?;
            }
        }
    }
    let relative = Storage::random_path("zip");
    storage.put(&zip_path, &relative)?;
    let bytes = i64::try_from(std::fs::metadata(&zip_path)?.len())?;
    Ok((relative, bytes, item_count))
}

/// The `export_user_data` job.
pub async fn job(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let export: Uuid = ctx
        .payload
        .get("export")
        .and_then(Value::as_str)
        .context("the job has no export")?
        .parse()?;
    let Some(row) = sqlx::query!(
        "SELECT user_id, requested_by, state FROM user_exports WHERE id = $1",
        export
    )
    .fetch_optional(&ctx.db)
    .await?
    else {
        return Ok(()); // Deleted meanwhile.
    };
    if row.state == "failed" {
        // An admin chose "Try again" under Status: build it again, unless
        // the user started another export meanwhile.
        let again = sqlx::query!(
            "UPDATE user_exports SET state = 'building', progress = 0, error = NULL,
                 finished_at = NULL
             WHERE id = $1 AND state = 'failed' AND NOT EXISTS (
                 SELECT 1 FROM user_exports WHERE user_id = $2 AND state = 'building')",
            export,
            row.user_id,
        )
        .execute(&ctx.db)
        .await?
        .rows_affected();
        if again == 0 {
            return Ok(());
        }
    } else if row.state != "building" {
        return Ok(());
    }
    match build(&ctx, &media.storage, export, row.user_id).await {
        Ok((path, bytes, items)) => {
            let saved = sqlx::query!(
                "UPDATE user_exports SET state = 'ready', progress = 1, byte_size = $2,
                     item_count = $3, storage_target_id = $4, storage_path = $5, error = NULL,
                     finished_at = now(), expires_at = now() + make_interval(days => $6)
                 WHERE id = $1 AND state = 'building'",
                export,
                bytes,
                i32::try_from(items)?,
                LOCAL_TARGET,
                path,
                i32::try_from(KEEP_DAYS)?,
            )
            .execute(&ctx.db)
            .await?
            .rows_affected();
            if saved == 0 {
                // Deleted while it was built, by a purge: it may hold a
                // photo that is gone now.
                media.storage.delete(&path)?;
                return Ok(());
            }
            tracing::info!(%export, user = %row.user_id, bytes, items, "data export built");
            // Only the newest export is kept: each holds a copy of every
            // original.
            let older = sqlx::query!(
                "SELECT id, storage_path FROM user_exports
                 WHERE user_id = $1 AND id <> $2 AND state <> 'building'",
                row.user_id,
                export,
            )
            .fetch_all(&ctx.db)
            .await?;
            for old in older {
                delete(&ctx.db, &media.storage, old.id, old.storage_path.as_deref()).await?;
            }
            if let Some(by) = row.requested_by
                && let Err(error) = notify(&ctx.db, &media, export, row.user_id, by).await
            {
                tracing::warn!(%export, "cannot send the export email: {error:#}");
            }
            Ok(())
        }
        Err(error) => {
            // The last attempt shows the export as failed; the job's error
            // is listed under Status.
            if ctx.attempt >= ATTEMPTS {
                sqlx::query!(
                    "UPDATE user_exports SET state = 'failed', error = $2, finished_at = now()
                     WHERE id = $1",
                    export,
                    format!("{error:#}"),
                )
                .execute(&ctx.db)
                .await?;
            }
            Err(error)
        }
    }
}

/// Emails whoever asked for the export that it is ready, when email is set
/// up. The link leads to where they download it: their profile, or the
/// users page for an admin's export of someone else.
async fn notify(
    db: &PgPool,
    media: &MediaContext,
    export: Uuid,
    user: Uuid,
    by: Uuid,
) -> anyhow::Result<()> {
    let Some(base) = crate::mail::link_base(&media.settings, media.public_url.as_deref()).await?
    else {
        return Ok(());
    };
    let recipient = sqlx::query!(
        "SELECT email, display_name FROM users WHERE id = $1 AND NOT deactivated AND email <> ''",
        by
    )
    .fetch_optional(db)
    .await?;
    let Some(recipient) = recipient else {
        return Ok(());
    };
    let whose = if by == user {
        None
    } else {
        sqlx::query_scalar!("SELECT display_name FROM users WHERE id = $1", user)
            .fetch_optional(db)
            .await?
    };
    let expires = sqlx::query_scalar!("SELECT expires_at FROM user_exports WHERE id = $1", export)
        .fetch_one(db)
        .await?
        .context("the export has no expiry")?;
    let language = media.settings.get(&crate::settings::SITE_LANGUAGE).await?;
    let site = media.settings.get(&crate::settings::SITE_NAME).await?;
    let page = if whose.is_some() {
        format!("/settings/users?export={user}#exports")
    } else {
        "/settings/profile#exports".to_owned()
    };
    let link = format!("{}{page}", base.trim_end_matches('/'));
    let email = crate::mail::templates::export_ready(
        &language,
        &recipient.email,
        &site,
        &recipient.display_name,
        whose.as_deref(),
        &link,
        &crate::mail::templates::date(&language, expires),
    );
    crate::mail::enqueue(db, &media.settings, &email).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
