//! Accepting finished uploads (#32).
//!
//! tusd calls the pre-finish hook once all bytes have arrived. The server
//! reads only the first bytes to recognise the type and hashes the file; it
//! never decodes it. Decoding happens in the worker's sandbox, through the
//! `process_media` job queued here.

use std::io::Read;
use std::path::Path;

use leafshutter_core::ids::{Secret, ShortId};
use std::collections::BTreeMap;

use leafshutter_core::media_type::{self, Kind, MediaType};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::UploadOptions;
use super::hooks::{HookRequest, HookResponse};
use crate::api::AppState;
use crate::api::error::Notice;
use crate::jobs::queue::{self, NewJob};
use crate::settings::{MAX_IMAGE_MEGABYTES, MAX_VIDEO_MEGABYTES};
use crate::storage::{LOCAL_TARGET, Storage};

/// What happened to an uploaded file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UploadResult {
    /// The file is now a photo or video; processing follows.
    Accepted {
        /// The new item's short ID.
        item: String,
        /// The item's page: `/a/{slug}/{item}`.
        link: String,
    },
    /// The album already has this file, or the client's external ID is
    /// already used. Nothing new was created.
    Duplicate {
        item: String,
        link: String,
        /// `duplicate_file` or `duplicate_external_id`.
        code: String,
        message: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        params: BTreeMap<String, String>,
    },
    /// The file isn't accepted. Codes: `upload_expired`, `svg_not_accepted`,
    /// `raw_not_accepted`, `unsupported_type`, `too_large`, `album_deleted`;
    /// for replacements also `replace_kind` (a photo for a video or the
    /// other way round), `replace_same` (the file the item already has)
    /// and `item_deleted`.
    Rejected {
        code: String,
        #[serde(alias = "reason")]
        message: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        params: BTreeMap<String, String>,
    },
}

impl UploadResult {
    fn rejected(notice: Notice) -> Self {
        Self::Rejected {
            code: notice.code,
            message: notice.message,
            params: notice.params,
        }
    }

    fn duplicate(item: String, link: String, notice: Notice) -> Self {
        Self::Duplicate {
            item,
            link,
            code: notice.code,
            message: notice.message,
            params: notice.params,
        }
    }
}

pub const PROCESS_MEDIA: &str = "process_media";

struct Upload {
    id: Uuid,
    user_id: Uuid,
    /// None: into the user's photos without an album.
    album_id: Option<Uuid>,
    filename: String,
    options: sqlx::types::Json<UploadOptions>,
    result: Option<sqlx::types::Json<UploadResult>>,
}

pub async fn pre_finish(state: &AppState, request: &HookRequest) -> anyhow::Result<HookResponse> {
    let tus_id = &request.event.upload.id;
    let upload = sqlx::query_as!(
        Upload,
        r#"SELECT id, user_id, album_id, filename, options AS "options: _", result AS "result: _"
           FROM uploads WHERE tus_id = $1"#,
        tus_id
    )
    .fetch_optional(&state.db)
    .await?;
    let Some(upload) = upload else {
        // Not created through our pre-create hook, or already removed.
        return Ok(respond(&UploadResult::rejected(Notice::new(
            "upload_expired",
            "this upload is unknown or expired; upload the file again",
            &[],
        ))));
    };
    // tusd may call again after a timeout; answer with the first result.
    if let Some(result) = upload.result {
        return Ok(respond(&result.0));
    }

    let path = state.uploads.dir.join(tus_id);
    let result = accept(state, &upload, &path).await?;
    sqlx::query!(
        "UPDATE uploads SET finished_at = now(), result = $2 WHERE id = $1",
        upload.id,
        sqlx::types::Json(&result) as _,
    )
    .execute(&state.db)
    .await?;
    tracing::info!(upload = tus_id, ?result, "upload handled");
    Ok(respond(&result))
}

fn respond(result: &UploadResult) -> HookResponse {
    HookResponse {
        http_response: Some(HookResponse::respond(200, result)),
        ..HookResponse::default()
    }
}

/// The first bytes of the file and its SHA-256, read without decoding.
pub(crate) fn inspect(path: &Path) -> std::io::Result<(Vec<u8>, [u8; 32], u64)> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut head = Vec::with_capacity(media_type::SNIFF_BYTES);
    let mut buffer = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        if head.len() < media_type::SNIFF_BYTES {
            let take = (media_type::SNIFF_BYTES - head.len()).min(n);
            head.extend_from_slice(&buffer[..take]);
        }
        hasher.update(&buffer[..n]);
        size += n as u64;
    }
    Ok((head, hasher.finalize().into(), size))
}

async fn accept(state: &AppState, upload: &Upload, path: &Path) -> anyhow::Result<UploadResult> {
    let owned = path.to_owned();
    let (head, sha256, size) = tokio::task::spawn_blocking(move || inspect(&owned)).await??;

    let media_type: MediaType = match media_type::sniff(&head) {
        Ok(t) => t,
        Err(rejection) => {
            return Ok(UploadResult::rejected(super::rejection_notice(
                &upload.filename,
                &rejection,
            )));
        }
    };
    let limit_mb = match media_type.kind() {
        Kind::Image => state.settings.get(&MAX_IMAGE_MEGABYTES).await?,
        Kind::Video => state.settings.get(&MAX_VIDEO_MEGABYTES).await?,
    };
    if size > u64::from(limit_mb) * 1024 * 1024 {
        return Ok(UploadResult::rejected(super::too_large(
            &upload.filename,
            media_type.kind() == Kind::Video,
            limit_mb,
        )));
    }

    if let Some(item) = upload.options.0.replace {
        return accept_replacement(state, upload, path, item, media_type, sha256, size).await;
    }

    // The album's owner owns the item; without an album, the uploader.
    let (owner, slug) = match upload.album_id {
        Some(album_id) => {
            let album = sqlx::query!(
                "SELECT owner_id, slug FROM albums WHERE id = $1 AND trashed_at IS NULL",
                album_id
            )
            .fetch_optional(&state.db)
            .await?;
            let Some(album) = album else {
                return Ok(UploadResult::rejected(Notice::new(
                    "album_deleted",
                    "the album was deleted while uploading",
                    &[],
                )));
            };
            (album.owner_id, Some(album.slug))
        }
        None => (upload.user_id, None),
    };
    let link = |item: &str| item_link(slug.as_deref(), item);
    let options = &upload.options.0;

    // A repeated upload from the same client finds the existing item.
    if let Some(external_id) = &options.external_id
        && let Some(existing) = find_external(&state.db, owner, external_id).await?
    {
        return Ok(UploadResult::duplicate(
            existing.0,
            existing.1,
            same_external_id(),
        ));
    }
    if !options.add_duplicates {
        // In the same album, or among the owner's photos without an album.
        let same = sqlx::query_scalar!(
            "SELECT short_id FROM media_items
             WHERE album_id IS NOT DISTINCT FROM $1 AND ($1 IS NOT NULL OR owner_id = $3)
               AND original_sha256 = $2 AND trashed_at IS NULL
             ORDER BY created_at LIMIT 1",
            upload.album_id,
            &sha256[..],
            owner,
        )
        .fetch_optional(&state.db)
        .await?;
        if let Some(item) = same {
            return Ok(UploadResult::duplicate(
                item.clone(),
                link(&item),
                Notice::new(
                    "duplicate_file",
                    format!(
                        "{} is identical to a file already in this album",
                        upload.filename
                    ),
                    &[("filename", &upload.filename)],
                ),
            ));
        }
    }

    // Into storage under a random path, then into the database. If the
    // database step fails, the stored copy goes again.
    let storage_path = Storage::random_path(media_type.name());
    let (storage, source, target) = (state.storage.clone(), path.to_owned(), storage_path.clone());
    tokio::task::spawn_blocking(move || storage.put(&source, &target)).await??;
    let modified = options
        .last_modified_ms
        .and_then(|ms| OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok());
    let new = NewItem {
        album_id: upload.album_id,
        owner,
        media_type,
        sha256,
        size,
        storage_path: &storage_path,
        filename: &upload.filename,
        file_modified_at: modified,
        time_zone: options.time_zone.as_deref(),
        external_id: options.external_id.as_deref(),
        title: options.title.as_deref().unwrap_or_default(),
        description: options.description.as_deref().unwrap_or_default(),
        remove_metadata: &options.remove_metadata,
    };
    match insert_item(&state.db, &new).await {
        Ok(Created::New(item, _)) => Ok(UploadResult::Accepted {
            link: link(&item),
            item,
        }),
        Ok(Created::Existing((item, link))) => {
            state.storage.delete(&storage_path)?;
            Ok(UploadResult::duplicate(item, link, same_external_id()))
        }
        Err(e) => {
            if let Err(cleanup) = state.storage.delete(&storage_path) {
                tracing::warn!(path = storage_path, error = %cleanup, "cannot remove a stored file");
            }
            Err(e)
        }
    }
}

/// What a replacement needs to know about the item it replaces.
struct Replaced {
    short_id: String,
    kind: String,
    original_sha256: Vec<u8>,
    version: i32,
    generation: i32,
    slug: Option<String>,
}

/// A replacement for an existing photo or video (#35). The file is stored as
/// the item's `replacement` and the processing job checks it like a new
/// upload; the item shows its current version until the new one is ready.
/// A newer replacement supersedes one that is still waiting.
async fn accept_replacement(
    state: &AppState,
    upload: &Upload,
    path: &Path,
    item_id: Uuid,
    media_type: MediaType,
    sha256: [u8; 32],
    size: u64,
) -> anyhow::Result<UploadResult> {
    let item = sqlx::query_as!(
        Replaced,
        r#"SELECT m.short_id, m.kind, m.original_sha256, m.version, m.generation,
                  a.slug AS "slug?"
         FROM media_items m LEFT JOIN albums a ON a.id = m.album_id
         WHERE m.id = $1 AND m.trashed_at IS NULL AND (a.id IS NULL OR a.trashed_at IS NULL)"#,
        item_id
    )
    .fetch_optional(&state.db)
    .await?;
    let Some(item) = item else {
        return Ok(UploadResult::rejected(Notice::new(
            "item_deleted",
            "the photo was deleted while uploading its replacement",
            &[],
        )));
    };
    let video = item.kind == "video";
    if (media_type.kind() == Kind::Video) != video {
        return Ok(UploadResult::rejected(super::other_kind(
            &upload.filename,
            video,
        )));
    }
    if item.original_sha256 == sha256 {
        return Ok(UploadResult::rejected(Notice::new(
            "replace_same",
            format!("{} is the file the photo already has", upload.filename),
            &[("filename", &upload.filename)],
        )));
    }

    let storage_path = Storage::random_path(media_type.name());
    let (storage, source, target) = (state.storage.clone(), path.to_owned(), storage_path.clone());
    tokio::task::spawn_blocking(move || storage.put(&source, &target)).await??;
    let options = &upload.options.0;
    let file_id = crate::db::new_id();
    let queued = async {
        let mut tx = state.db.begin().await?;
        // A replacement still waiting is superseded; its file goes below.
        let superseded = sqlx::query_scalar!(
            "DELETE FROM media_files WHERE item_id = $1 AND role = 'replacement'
             RETURNING storage_path",
            item_id
        )
        .fetch_all(&mut *tx)
        .await?;
        sqlx::query!(
            "INSERT INTO media_files (id, item_id, role, item_version, generation, format,
                                      byte_size, storage_target_id, storage_path)
             VALUES ($1, $2, 'replacement', $3, $4, $5, $6, $7, $8)",
            file_id,
            item_id,
            item.version,
            item.generation,
            media_type.name(),
            i64::try_from(size)?,
            LOCAL_TARGET,
            storage_path,
        )
        .execute(&mut *tx)
        .await?;
        let replacement = crate::media::process::Replacement {
            file: file_id,
            sha256: sha256.iter().map(|b| format!("{b:02x}")).collect(),
            file_modified_ms: options.last_modified_ms,
            time_zone: options.time_zone.clone(),
        };
        let mut payload = crate::media::removal::Request {
            remove: options.remove_metadata.clone(),
            version: None,
        }
        .payload(item_id);
        payload["replace"] = serde_json::to_value(&replacement)?;
        queue::enqueue(&mut *tx, &NewJob::new(PROCESS_MEDIA, payload)).await?;
        tx.commit().await?;
        anyhow::Ok(superseded)
    }
    .await;
    match queued {
        Ok(superseded) => {
            for old in &superseded {
                if let Err(e) = state.storage.delete(old) {
                    tracing::warn!(path = old, error = %e, "cannot remove a superseded replacement");
                }
            }
            tracing::info!(item = item.short_id, "replacement queued");
            Ok(UploadResult::Accepted {
                link: item_link(item.slug.as_deref(), &item.short_id),
                item: item.short_id,
            })
        }
        Err(e) => {
            if let Err(cleanup) = state.storage.delete(&storage_path) {
                tracing::warn!(path = storage_path, error = %cleanup, "cannot remove a stored file");
            }
            Err(e)
        }
    }
}

fn same_external_id() -> Notice {
    Notice::new(
        "duplicate_external_id",
        "this file was uploaded before with the same ID",
        &[],
    )
}

/// Where the uploader links an item: its photo page, or the list of
/// photos without an album, which have no public page.
pub(crate) fn item_link(album_slug: Option<&str>, short_id: &str) -> String {
    match album_slug {
        Some(slug) => format!("/a/{slug}/{short_id}"),
        None => UNFILED_PAGE.to_owned(),
    }
}

/// The settings page that lists photos without an album.
pub const UNFILED_PAGE: &str = "/settings/without-album";

/// The item with this external ID: its short ID and link.
async fn find_external(
    db: &sqlx::PgPool,
    owner: Uuid,
    external_id: &str,
) -> sqlx::Result<Option<(String, String)>> {
    let row = sqlx::query!(
        r#"SELECT m.short_id, a.slug AS "slug?" FROM media_items m
           LEFT JOIN albums a ON a.id = m.album_id
           WHERE m.owner_id = $1 AND m.external_id = $2"#,
        owner,
        external_id
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| {
        let link = item_link(r.slug.as_deref(), &r.short_id);
        (r.short_id, link)
    }))
}

pub(crate) enum Created {
    /// The new item's short ID and ID.
    New(String, Uuid),
    /// Another upload with the same external ID won the race: its short ID
    /// and link.
    Existing((String, String)),
}

/// A new photo or video whose original is already in storage.
pub(crate) struct NewItem<'a> {
    /// None for an item without an album.
    pub album_id: Option<Uuid>,
    pub owner: Uuid,
    pub media_type: MediaType,
    pub sha256: [u8; 32],
    pub size: u64,
    pub storage_path: &'a str,
    /// The file name as uploaded.
    pub filename: &'a str,
    pub file_modified_at: Option<OffsetDateTime>,
    pub time_zone: Option<&'a str>,
    pub external_id: Option<&'a str>,
    pub title: &'a str,
    pub description: &'a str,
    /// Metadata to remove from the original before processing.
    pub remove_metadata: &'a [leafshutter_core::metadata::removal::Removal],
}

/// Records a new item and queues its processing. Uploads and imports both
/// come through here.
pub(crate) async fn insert_item(db: &sqlx::PgPool, new: &NewItem<'_>) -> anyhow::Result<Created> {
    let (short_id, media_key) = {
        let mut rng = rand::rng();
        (ShortId::generate(&mut rng), Secret::generate(&mut rng))
    };
    let item_id = crate::db::new_id();
    let kind = match new.media_type.kind() {
        Kind::Image => "image",
        Kind::Video => "video",
    };

    let mut tx = db.begin().await?;
    let inserted = sqlx::query!(
        "INSERT INTO media_items (id, album_id, owner_id, kind, short_id, media_key, original_sha256,
                                  original_filename, file_modified_at, upload_time_zone, external_id,
                                  title, description)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
        item_id,
        new.album_id,
        new.owner,
        kind,
        short_id.as_str(),
        media_key.expose(),
        &new.sha256[..],
        new.filename,
        new.file_modified_at,
        new.time_zone,
        new.external_id,
        new.title,
        new.description,
    )
    .execute(&mut *tx)
    .await;
    if let Err(sqlx::Error::Database(e)) = &inserted
        && e.constraint() == Some("media_items_external_id_key")
    {
        drop(tx);
        let external = new.external_id.unwrap_or_default();
        let existing = find_external(db, new.owner, external)
            .await?
            .ok_or_else(|| anyhow::anyhow!("lost the race"))?;
        return Ok(Created::Existing(existing));
    }
    inserted?;
    sqlx::query!(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, format, byte_size,
                                  storage_target_id, storage_path)
         VALUES ($1, $2, 'original', 1, 1, $3, $4, $5, $6)",
        crate::db::new_id(),
        item_id,
        new.media_type.name(),
        i64::try_from(new.size)?,
        LOCAL_TARGET,
        new.storage_path,
    )
    .execute(&mut *tx)
    .await?;
    queue::enqueue(
        &mut *tx,
        &NewJob::new(
            PROCESS_MEDIA,
            crate::media::removal::Request {
                remove: new.remove_metadata.to_vec(),
                // A new item's first version.
                version: Some(1),
            }
            .payload(item_id),
        ),
    )
    .await?;
    tx.commit().await?;
    Ok(Created::New(short_id.as_str().to_owned(), item_id))
}
