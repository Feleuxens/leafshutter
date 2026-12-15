//! Photos and videos: trash, restore, delete permanently; the trash view;
//! and a video's poster moment.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use leafshutter_core::ids::ShortId;
use leafshutter_core::permissions::{AlbumAction, Decision, InstanceAction, check_unfiled};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::AppState;
use super::albums::album_for;
use super::error::{ApiError, ErrorBody};
use crate::auth::{CurrentUser, SessionUser};
use crate::settings::TRASH_RETENTION_DAYS;

#[derive(Debug, Deserialize, IntoParams)]
pub struct DeleteQuery {
    /// Skip the trash and delete at once, with every stored file. This can't
    /// be undone.
    #[serde(default)]
    pub permanently: bool,
}

pub(crate) struct ItemRow {
    pub id: Uuid,
    /// None for an item without an album.
    pub album_short_id: Option<String>,
    pub owner_id: Uuid,
    pub trashed: bool,
}

/// Loads a photo for a change through its album: 404 unless the user may see
/// the album, 403 unless they may manage its photos. An item without an
/// album: 404 unless the user is its owner or an admin.
pub(crate) async fn item_for(
    state: &AppState,
    user: &SessionUser,
    short_id: &str,
) -> Result<ItemRow, ApiError> {
    ShortId::parse(short_id).map_err(|_| ApiError::NotFound)?;
    let item = sqlx::query_as!(
        ItemRow,
        r#"SELECT m.id, a.short_id AS "album_short_id?", m.owner_id,
                  m.trashed_at IS NOT NULL AS "trashed!"
           FROM media_items m LEFT JOIN albums a ON a.id = m.album_id WHERE m.short_id = $1"#,
        short_id
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    match &item.album_short_id {
        Some(album) => {
            album_for(state, user, album, AlbumAction::ManageMedia).await?;
        }
        None => unfiled_for(user, item.owner_id)?,
    }
    Ok(item)
}

/// Whether the user manages the items without an album of `owner`: the
/// owner and admins only; anyone else gets 404.
pub(crate) fn unfiled_for(user: &SessionUser, owner: Uuid) -> Result<(), ApiError> {
    match check_unfiled(Some(&user.actor()?), &owner) {
        Decision::Allow => Ok(()),
        denied => Err(denied.into()),
    }
}

/// Moves a photo or video to the trash, or deletes it permanently.
#[utoipa::path(
    delete,
    path = "/api/v1/media/{id}",
    tag = "media",
    params(("id" = String, Path), DeleteQuery, ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody)),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn delete_item(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> Result<StatusCode, ApiError> {
    let item = item_for(&state, &user, &id).await?;
    if query.permanently {
        crate::trash::purge_items(&state.db, &state.storage, &[item.id]).await?;
        tracing::info!(item = id, by = %user.user_id, "photo deleted permanently");
    } else if !item.trashed {
        sqlx::query!(
            "UPDATE media_items SET trashed_at = now() WHERE id = $1",
            item.id
        )
        .execute(&state.db)
        .await?;
        tracing::info!(item = id, by = %user.user_id, "photo moved to the trash");
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Characters a photo's title may have, at most.
pub(crate) const MAX_TITLE_CHARS: usize = 200;
/// Characters a photo's description may have, at most.
pub(crate) const MAX_DESCRIPTION_CHARS: usize = 5000;

/// Refuses a title or description that is too long. Each comes with the
/// name the error message gives it, such as the field or metadata key.
pub(crate) fn check_texts(
    title: Option<(&str, &str)>,
    description: Option<(&str, &str)>,
) -> Result<(), ApiError> {
    if let Some((name, title)) = title
        && title.chars().count() > MAX_TITLE_CHARS
    {
        return Err(ApiError::Invalid(format!(
            "{name}: use at most {MAX_TITLE_CHARS} characters"
        )));
    }
    if let Some((name, description)) = description
        && description.chars().count() > MAX_DESCRIPTION_CHARS
    {
        return Err(ApiError::Invalid(format!(
            "{name}: use at most {MAX_DESCRIPTION_CHARS} characters"
        )));
    }
    Ok(())
}

/// New texts for one photo or video. Fields left out keep their value.
#[derive(Debug, Deserialize, ToSchema)]
pub struct MediaEdit {
    pub title: Option<String>,
    pub description: Option<String>,
    /// The title the client last read. When given, the change is made only
    /// while the stored title is still this one; otherwise the answer is
    /// 409 with the current texts and nothing changes.
    pub expected_title: Option<String>,
    /// The description the client last read, with the same rule as
    /// `expected_title`. Tools that write descriptions send it, so they
    /// never overwrite a change someone made in the meantime.
    pub expected_description: Option<String>,
}

/// A photo's or video's texts.
#[derive(Debug, Serialize, ToSchema)]
pub struct MediaText {
    /// Short ID.
    pub id: String,
    pub title: String,
    pub description: String,
}

/// The answer when the stored texts are no longer what the client expected.
#[derive(Debug, Serialize, ToSchema)]
pub struct MediaEditConflict {
    /// Always `text_changed`.
    pub error: String,
    /// A sentence for people, in English.
    pub message: String,
    /// The texts as they are now. Nothing was changed.
    pub current: MediaText,
}

/// Changes one photo's or video's title or description. With
/// `expected_title` or `expected_description`, the change is made only while
/// the stored value still matches, in one step, so a change made in between
/// is never overwritten: the answer is then 409 with the current texts.
#[utoipa::path(
    patch,
    path = "/api/v1/media/{id}",
    tag = "media",
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    request_body = MediaEdit,
    responses(
        (status = OK, body = MediaText),
        (status = CONFLICT, body = MediaEditConflict, description = "The title or description is no longer the expected one"),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn edit_item(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(edit): Json<MediaEdit>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let title = edit.title.as_deref().map(str::trim);
    check_texts(
        title.map(|t| ("title", t)),
        edit.description.as_deref().map(|d| ("description", d)),
    )?;
    let item = item_for(&state, &user, &id).await?;
    if item.trashed {
        return Err(ApiError::NotFound);
    }
    // Compare and change in one statement: nothing can come in between.
    let changed = sqlx::query_as!(
        MediaText,
        r#"UPDATE media_items SET title = coalesce($2, title),
                  description = coalesce($3, description), updated_at = now()
           WHERE id = $1 AND trashed_at IS NULL
             AND ($4::text IS NULL OR title = $4)
             AND ($5::text IS NULL OR description = $5)
           RETURNING short_id AS id, title, description"#,
        item.id,
        title,
        edit.description.as_deref(),
        edit.expected_title.as_deref(),
        edit.expected_description.as_deref(),
    )
    .fetch_optional(&state.db)
    .await?;
    if let Some(changed) = changed {
        tracing::info!(item = id, by = %user.user_id, "photo texts changed");
        return Ok(Json(changed).into_response());
    }
    let current = sqlx::query_as!(
        MediaText,
        "SELECT short_id AS id, title, description FROM media_items
         WHERE id = $1 AND trashed_at IS NULL",
        item.id
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok((
        StatusCode::CONFLICT,
        Json(MediaEditConflict {
            error: "text_changed".into(),
            message: "the title or description changed in the meantime; nothing was changed".into(),
            current,
        }),
    )
        .into_response())
}

/// Downloads a photo's or video's original exactly as stored, with all its
/// metadata, whatever its album allows visitors to download or see. Only
/// for the owner of its album and admins; API tokens need the scope
/// `media:originals`. After metadata was removed or the photo replaced,
/// this is the current file. Supports ranges; not counted as a download.
#[utoipa::path(
    get,
    path = "/api/v1/media/{id}/original",
    tag = "media",
    params(("id" = String, Path)),
    responses(
        (status = OK, content_type = "application/octet-stream", description = "The original file, with its own media type"),
        (status = PARTIAL_CONTENT, description = "The requested range"),
        (status = NOT_FOUND, body = ErrorBody, description = "No such item, or only its album's owner and admins get its original"),
    ),
    security(("session" = []), ("token" = ["media:originals"]))
)]
pub async fn download_original(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
) -> Result<axum::response::Response, ApiError> {
    use axum::http::{HeaderValue, header};
    ShortId::parse(&id).map_err(|_| ApiError::NotFound)?;
    let found = sqlx::query!(
        r#"SELECT m.original_filename, coalesce(a.owner_id, m.owner_id) AS "album_owner!",
                  f.id AS file_id, f.storage_path, f.byte_size, f.format
           FROM media_items m
           LEFT JOIN albums a ON a.id = m.album_id
           JOIN media_files f ON f.item_id = m.id AND f.role = 'original'
                             AND f.item_version = m.version
           WHERE m.short_id = $1 AND m.trashed_at IS NULL
             AND NOT coalesce(a.effective_trashed, false)"#,
        id
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    match leafshutter_core::permissions::check_original(Some(&user.actor()?), &found.album_owner) {
        Decision::Allow => {}
        denied => return Err(denied.into()),
    }
    let file = crate::media::serve::StoredFile {
        id: found.file_id,
        storage_path: found.storage_path,
        byte_size: found.byte_size,
    };
    let mime = crate::media::serve::mime_for(&found.format);
    let name = if found.original_filename.is_empty() {
        format!("{id}.{}", found.format)
    } else {
        found.original_filename
    };
    let mut response =
        crate::media::serve::deliver(&state, &file, mime, false, &method, &headers).await?;
    let response_headers = response.headers_mut();
    // The file holds what the album may hide: never in any cache.
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response_headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&crate::media::downloads::disposition(&name))
            .map_err(|e| ApiError::Internal(e.into()))?,
    );
    tracing::info!(item = id, by = %user.user_id, "original downloaded");
    Ok(response)
}

/// Restores a photo or video from the trash to its album.
#[utoipa::path(
    post,
    path = "/api/v1/media/{id}/restore",
    tag = "media",
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody)),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn restore_item(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let item = item_for(&state, &user, &id).await?;
    if !item.trashed {
        return Err(ApiError::NotFound);
    }
    sqlx::query!(
        "UPDATE media_items SET trashed_at = NULL WHERE id = $1",
        item.id
    )
    .execute(&state.db)
    .await?;
    tracing::info!(item = id, by = %user.user_id, "photo restored");
    Ok(StatusCode::NO_CONTENT)
}

/// Something in the trash.
#[derive(Debug, Serialize, ToSchema)]
pub struct TrashEntry {
    /// `album`, `image` or `video`.
    pub kind: String,
    /// Short ID: restore with `POST /api/v1/albums/{id}/restore` or
    /// `POST /api/v1/media/{id}/restore`.
    pub id: String,
    /// The album's title, or the photo's file name.
    pub name: String,
    /// The album it comes back to: a photo's album (none for a photo without
    /// an album), an album's parent (none for a top-level album).
    pub album: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub trashed_at: OffsetDateTime,
    /// When it will be deleted for good.
    #[serde(with = "time::serde::rfc3339")]
    pub purge_at: OffsetDateTime,
}

/// What is in the trash: the signed-in user's albums and photos, or
/// everyone's for admins. Albums inside a trashed album are listed with it,
/// not separately.
#[utoipa::path(
    get,
    path = "/api/v1/admin/trash",
    tag = "media",
    responses((status = OK, body = Vec<TrashEntry>), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn list_trash(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<TrashEntry>>, ApiError> {
    user.permit(InstanceAction::CreateAlbum)?;
    let all = user.actor()?.role.is_admin();
    let retention = i64::from(state.settings.get(&TRASH_RETENTION_DAYS).await?);
    let rows = sqlx::query!(
        r#"SELECT 'album' AS "kind!", a.short_id AS "id!", a.title AS "name!",
                  p.title AS album, a.trashed_at AS "trashed_at!"
           FROM albums a LEFT JOIN albums p ON p.id = a.parent_id
           WHERE a.trashed_at IS NOT NULL AND ($2 OR a.owner_id = $1)
             AND (p.id IS NULL OR p.trashed_at IS NULL OR p.trashed_at <> a.trashed_at)
           UNION ALL
           SELECT m.kind, m.short_id, m.original_filename, a.title, m.trashed_at
           FROM media_items m LEFT JOIN albums a ON a.id = m.album_id
           WHERE m.trashed_at IS NOT NULL AND (a.id IS NULL OR a.trashed_at IS NULL)
             AND ($2 OR m.owner_id = $1)
           ORDER BY 5 DESC"#,
        user.user_id,
        all,
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| TrashEntry {
                kind: r.kind,
                id: r.id,
                name: r.name,
                album: r.album,
                trashed_at: r.trashed_at,
                purge_at: r.trashed_at + time::Duration::days(retention),
            })
            .collect(),
    ))
}

/// One entry of a batch on the trash.
#[derive(Debug, Deserialize, ToSchema)]
pub struct TrashItem {
    /// `album`, or `image`/`video` for a photo or video.
    pub kind: String,
    /// Short ID.
    pub id: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TrashBatch {
    pub items: Vec<TrashItem>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TrashFailure {
    pub id: String,
    pub message: String,
}

/// What a batch did: entries that worked, and those that didn't with why.
#[derive(Debug, Default, Serialize, ToSchema)]
pub struct TrashBatchResult {
    pub done: Vec<String>,
    pub failed: Vec<TrashFailure>,
}

impl TrashBatchResult {
    fn record(&mut self, id: String, result: Result<(), ApiError>) {
        match result {
            Ok(()) => self.done.push(id),
            Err(error) => self.failed.push(TrashFailure {
                id,
                message: error.to_string(),
            }),
        }
    }
}

/// Each entry goes through the same checks as a single restore or delete.
async fn apply(
    state: &AppState,
    user: &SessionUser,
    items: Vec<TrashItem>,
    permanently: bool,
) -> TrashBatchResult {
    let mut result = TrashBatchResult::default();
    for item in items.into_iter().take(1000) {
        let id = item.id.clone();
        let outcome = match (item.kind.as_str(), permanently) {
            ("album", false) => super::albums::restore_album(
                State(state.clone()),
                CurrentUser(user.clone()),
                Path(item.id),
            )
            .await
            .map(|_| ()),
            ("album", true) => super::albums::trash_album(
                State(state.clone()),
                CurrentUser(user.clone()),
                Path(item.id),
                Query(super::albums::AlbumDeleteQuery {
                    permanently: true,
                    keep_media: false,
                }),
            )
            .await
            .map(|_| ()),
            ("image" | "video", false) => restore_item(
                State(state.clone()),
                CurrentUser(user.clone()),
                Path(item.id),
            )
            .await
            .map(|_| ()),
            ("image" | "video", true) => delete_item(
                State(state.clone()),
                CurrentUser(user.clone()),
                Path(item.id),
                Query(DeleteQuery { permanently: true }),
            )
            .await
            .map(|_| ()),
            _ => Err(ApiError::Invalid(format!(
                "{} is not a kind of item",
                item.kind
            ))),
        };
        result.record(id, outcome);
    }
    result
}

/// Restores several albums and photos from the trash. Albums are restored
/// before photos, so a photo can come back into a restored album.
#[utoipa::path(
    post,
    path = "/api/v1/admin/trash/restore",
    tag = "media",
    request_body = TrashBatch,
    params(("X-CSRF-Token" = String, Header)),
    responses((status = OK, body = TrashBatchResult), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn restore_batch(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(mut batch): Json<TrashBatch>,
) -> Result<Json<TrashBatchResult>, ApiError> {
    user.permit(InstanceAction::CreateAlbum)?;
    batch.items.sort_by_key(|i| i.kind != "album");
    Ok(Json(apply(&state, &user, batch.items, false).await))
}

/// Deletes several albums and photos permanently, with every stored file.
/// This can't be undone.
#[utoipa::path(
    post,
    path = "/api/v1/admin/trash/delete",
    tag = "media",
    request_body = TrashBatch,
    params(("X-CSRF-Token" = String, Header)),
    responses((status = OK, body = TrashBatchResult), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn delete_batch(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(batch): Json<TrashBatch>,
) -> Result<Json<TrashBatchResult>, ApiError> {
    user.permit(InstanceAction::CreateAlbum)?;
    Ok(Json(apply(&state, &user, batch.items, true).await))
}

/// Empties the trash: deletes everything listed in it permanently (the
/// user's own items, or everyone's for admins). This can't be undone.
#[utoipa::path(
    post,
    path = "/api/v1/admin/trash/empty",
    tag = "media",
    params(("X-CSRF-Token" = String, Header)),
    responses((status = OK, body = TrashBatchResult), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn empty_trash(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<TrashBatchResult>, ApiError> {
    let Json(entries) = list_trash(State(state.clone()), CurrentUser(user.clone())).await?;
    let items = entries
        .into_iter()
        .map(|e| TrashItem {
            kind: e.kind,
            id: e.id,
        })
        .collect();
    Ok(Json(apply(&state, &user, items, true).await))
}

/// Changes for many photos and videos at once. Fields left out keep each
/// item's own value.
#[derive(Debug, Deserialize, ToSchema)]
pub struct MediaChanges {
    pub title: Option<String>,
    pub description: Option<String>,
    /// Short ID of the album to move them to.
    pub album: Option<String>,
    /// Take them out of their album: they become photos without an album,
    /// which only their owner and admins see. Only for the owner of the
    /// photos and admins; not together with `album`.
    #[serde(default)]
    pub unfile: bool,
    /// Seconds to add to their capture times (negative: earlier), for
    /// cameras whose clock was wrong. Only the stored time changes, never
    /// the file; shifts add up and can be undone. Items without a capture
    /// time fail.
    pub shift_capture_seconds: Option<i32>,
    /// Undo every shift: back to the capture time read from the file.
    #[serde(default)]
    pub undo_capture_shift: bool,
    /// Move them to the trash.
    #[serde(default)]
    pub trash: bool,
    /// Show HDR photos and videos in HDR (on HDR displays) or always in SDR.
    /// Has no effect on SDR ones.
    pub hdr: Option<bool>,
    /// A category's slug to set on them, `none` for no category (whatever
    /// their album's default), or an empty string for their album's default.
    pub category: Option<String>,
    /// Metadata to delete from their originals and the database, for good.
    /// Runs in the background; it can't be undone.
    #[serde(default)]
    pub remove_metadata: Vec<super::metadata::RemovalGroup>,
    /// Hide them from everyone but their album's owner and admins (with
    /// new media keys), or show them again. Only for those who may change
    /// the album.
    pub hidden: Option<bool>,
    /// Tags to add, by name; a name no tag has yet makes a new tag.
    #[serde(default)]
    pub add_tags: Vec<String>,
    /// Tags to take off, by slug. Only tags editors added: camera and lens
    /// tags follow the metadata.
    #[serde(default)]
    pub remove_tags: Vec<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MediaBatch {
    /// Short IDs of the photos and videos.
    pub items: Vec<String>,
    pub changes: MediaChanges,
}

/// Edits or moves many photos and videos in one request. Each item is
/// checked on its own; the answer lists those that failed and why.
#[utoipa::path(
    post,
    path = "/api/v1/media/batch",
    tag = "media",
    request_body = MediaBatch,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = TrashBatchResult),
        (status = NOT_FOUND, body = ErrorBody, description = "The target album doesn't exist"),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn edit_batch(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(batch): Json<MediaBatch>,
) -> Result<Json<TrashBatchResult>, ApiError> {
    user.permit(InstanceAction::CreateAlbum)?;
    let changes = batch.changes;
    check_texts(
        changes.title.as_deref().map(|t| ("title", t)),
        changes.description.as_deref().map(|d| ("description", d)),
    )?;
    if batch.items.len() > 2000 {
        return Err(ApiError::Invalid(
            "items: change at most 2000 at once".into(),
        ));
    }
    if changes.add_tags.len() + changes.remove_tags.len() > 50 {
        return Err(ApiError::Invalid(
            "tags: add or remove at most 50 tags at once".into(),
        ));
    }
    // Tags first, so every photo gets the same ones.
    let mut add_tags = Vec::new();
    if !changes.add_tags.is_empty() {
        let mut tx = state.db.begin().await?;
        for name in &changes.add_tags {
            add_tags.push(
                crate::tags::manual(&mut tx, name)
                    .await
                    .map_err(|e| match e {
                        crate::tags::TagError::Database(e) => ApiError::from(e),
                        other => ApiError::Invalid(format!("add_tags: {other}")),
                    })?,
            );
        }
        tx.commit().await?;
    }
    let remove_tags: Vec<Uuid> = sqlx::query_scalar!(
        "SELECT id FROM tags WHERE slug = ANY($1) AND kind = 'manual'",
        &changes.remove_tags
    )
    .fetch_all(&state.db)
    .await?;
    // (category, none): a category, no category, or the album's.
    let category: Option<(Option<Uuid>, bool)> = match changes.category.as_deref() {
        None => None,
        Some("") => Some((None, false)),
        Some("none") => Some((None, true)),
        Some(slug) => Some((Some(super::albums::category_id(&state, slug).await?), false)),
    };
    if changes.shift_capture_seconds.is_some() && changes.undo_capture_shift {
        return Err(ApiError::Invalid(
            "shift_capture_seconds: either shift the capture times or undo the shift".into(),
        ));
    }
    if let Some(by) = changes.shift_capture_seconds {
        leafshutter_core::capture::shifted_total(0, by)
            .map_err(|e| ApiError::Invalid(format!("shift_capture_seconds: {e}")))?;
    }
    if changes.unfile && changes.album.is_some() {
        return Err(ApiError::Invalid(
            "unfile: either move the photos to an album or take them out".into(),
        ));
    }
    // The target album: the user must be allowed to add photos to it.
    let target = match &changes.album {
        Some(album) => Some(album_for(&state, &user, album, AlbumAction::ManageMedia).await?),
        None => None,
    };
    let mut result = TrashBatchResult::default();
    for id in batch.items {
        let outcome = async {
            let item = item_for(&state, &user, &id).await?;
            if item.trashed {
                return Err(ApiError::NotFound);
            }
            if changes.hidden.is_some()
                && let Some(album) = &item.album_short_id
            {
                album_for(&state, &user, album, AlbumAction::Edit).await?;
            }
            // Out of the album, into the owner's photos without an album:
            // only the owner and admins, who still see them there. An album
            // editor who isn't the owner would lose them.
            if changes.unfile && item.album_short_id.is_some() {
                unfiled_for(&user, item.owner_id).map_err(|_| ApiError::Forbidden)?;
            }
            let mut tx = state.db.begin().await?;
            if let Some(hidden) = changes.hidden {
                crate::removals::set_hidden(&mut tx, item.id, hidden).await?;
            }
            sqlx::query!(
                "UPDATE media_items SET title = coalesce($2, title), description = coalesce($3, description),
                        hdr_enabled = coalesce($4, hdr_enabled),
                        category_id = CASE WHEN $5 THEN $6 ELSE category_id END,
                        category_none = CASE WHEN $5 THEN $7 ELSE category_none END,
                        updated_at = now()
                 WHERE id = $1",
                item.id,
                changes.title.as_deref().map(str::trim),
                changes.description.as_deref(),
                changes.hdr,
                category.is_some(),
                category.and_then(|c| c.0),
                category.is_some_and(|c| c.1),
            )
            .execute(&mut *tx)
            .await?;
            if let Some(by) = changes.shift_capture_seconds {
                let current = sqlx::query!(
                    r#"SELECT capture_shift_seconds, captured_at IS NOT NULL AS "has_time!"
                       FROM media_items WHERE id = $1 FOR UPDATE"#,
                    item.id
                )
                .fetch_one(&mut *tx)
                .await?;
                if !current.has_time {
                    return Err(ApiError::Invalid("it has no capture time to shift".into()));
                }
                let total = leafshutter_core::capture::shifted_total(current.capture_shift_seconds, by)
                    .map_err(|e| ApiError::Invalid(e.to_string()))?;
                sqlx::query!(
                    "UPDATE media_items
                     SET captured_at = captured_at + make_interval(secs => $2::integer),
                         capture_shift_seconds = $3, updated_at = now()
                     WHERE id = $1",
                    item.id,
                    by,
                    total,
                )
                .execute(&mut *tx)
                .await?;
            }
            if changes.undo_capture_shift {
                sqlx::query!(
                    "UPDATE media_items
                     SET captured_at = captured_at - make_interval(secs => capture_shift_seconds),
                         capture_shift_seconds = 0, updated_at = now()
                     WHERE id = $1 AND capture_shift_seconds <> 0",
                    item.id,
                )
                .execute(&mut *tx)
                .await?;
            }
            if changes.trash {
                sqlx::query!(
                    "UPDATE media_items SET trashed_at = now() WHERE id = $1",
                    item.id
                )
                .execute(&mut *tx)
                .await?;
            }
            if !add_tags.is_empty() || !remove_tags.is_empty() {
                sqlx::query!(
                    "DELETE FROM media_item_tags WHERE item_id = $1 AND tag_id = ANY($2)",
                    item.id,
                    &remove_tags
                )
                .execute(&mut *tx)
                .await?;
                sqlx::query!(
                    "INSERT INTO media_item_tags (item_id, tag_id) SELECT $1, unnest($2::uuid[])
                     ON CONFLICT DO NOTHING",
                    item.id,
                    &add_tags
                )
                .execute(&mut *tx)
                .await?;
            }
            if !changes.remove_metadata.is_empty() {
                let row = sqlx::query!(
                    r#"SELECT version, processed_at IS NOT NULL AS "processed!" FROM media_items WHERE id = $1"#,
                    item.id
                )
                .fetch_one(&mut *tx)
                .await?;
                // Processing writes files of the current version; removal
                // starts a new one. One after the other.
                if !row.processed {
                    return Err(ApiError::Invalid(
                        "remove_metadata: wait until the file is processed".into(),
                    ));
                }
                let version = row.version;
                let request = crate::media::removal::Request {
                    remove: changes.remove_metadata.iter().copied().map(Into::into).collect(),
                    version: Some(version),
                };
                crate::jobs::queue::enqueue(
                    &mut *tx,
                    &crate::jobs::queue::NewJob::new(
                        crate::media::removal::REMOVE_METADATA,
                        request.payload(item.id),
                    ),
                )
                .await?;
            }
            if let Some(target) = &target {
                // Moved items go to the end of a manual order. Unless the
                // new album is public, they get new media keys: people who
                // could reach the old album keep no way to the files.
                let key = (target.effective.visibility
                    != leafshutter_core::visibility::Visibility::Public)
                    .then(|| leafshutter_core::ids::Secret::generate(&mut rand::rng()).expose().to_owned());
                sqlx::query!(
                    "UPDATE media_items SET album_id = $2, manual_sort_key = NULL,
                            media_key = coalesce($3, media_key), updated_at = now()
                     WHERE id = $1 AND album_id IS DISTINCT FROM $2",
                    item.id,
                    target.row.id,
                    key,
                )
                .execute(&mut *tx)
                .await?;
            }
            if changes.unfile && item.album_short_id.is_some() {
                // Private from now on: a new media key, so nobody who could
                // reach the album keeps a way to the files.
                let key = leafshutter_core::ids::Secret::generate(&mut rand::rng())
                    .expose()
                    .to_owned();
                sqlx::query!(
                    "UPDATE media_items SET album_id = NULL, manual_sort_key = NULL,
                            media_key = $2, updated_at = now()
                     WHERE id = $1",
                    item.id,
                    key,
                )
                .execute(&mut *tx)
                .await?;
            }
            tx.commit().await?;
            if target.is_some() || changes.unfile || changes.hdr == Some(true) {
                // Another album may offer other downloads; HDR switched on
                // makes the web size a download that takes work.
                crate::media::downloads::ahead::changed(
                    &state.db,
                    &state.settings,
                    crate::media::downloads::ahead::Scope::Item(item.id),
                )
                .await;
            }
            Ok(())
        }
        .await;
        result.record(id, outcome);
    }
    tracing::info!(
        done = result.done.len(),
        failed = result.failed.len(),
        remove_metadata = ?changes.remove_metadata,
        by = %user.user_id,
        "photos edited"
    );
    Ok(Json(result))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PosterChange {
    /// The moment shown as the video's poster, in milliseconds from the
    /// start; null: the default, one second in.
    pub time_ms: Option<u32>,
}

/// Chooses the poster frame of a video. The poster is made again in the
/// background; until then the old one stays.
#[utoipa::path(
    put,
    path = "/api/v1/media/{id}/poster",
    tag = "media",
    request_body = PosterChange,
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = ACCEPTED),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "Not a processed video, or the moment is past its end"),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn set_poster(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    Json(change): Json<PosterChange>,
) -> Result<StatusCode, ApiError> {
    let item = item_for(&state, &user, &id).await?;
    if item.trashed {
        return Err(ApiError::NotFound);
    }
    let video = sqlx::query!(
        "SELECT kind, duration_ms FROM media_items WHERE id = $1",
        item.id
    )
    .fetch_one(&state.db)
    .await?;
    let Some(duration) = video.duration_ms.filter(|_| video.kind == "video") else {
        return Err(ApiError::Invalid(
            "only processed videos have a poster".into(),
        ));
    };
    let time_ms = change.time_ms.map(i32::try_from).transpose().ok().flatten();
    if change.time_ms.is_some() && time_ms.is_some_and(|t| t >= duration.max(1)) {
        return Err(ApiError::Invalid(
            "time_ms: choose a moment within the video".into(),
        ));
    }
    let mut tx = state.db.begin().await?;
    sqlx::query!(
        "UPDATE media_items SET poster_time_ms = $2, updated_at = now() WHERE id = $1",
        item.id,
        time_ms,
    )
    .execute(&mut *tx)
    .await?;
    crate::jobs::queue::enqueue(
        &mut *tx,
        &crate::jobs::queue::NewJob::new(
            crate::uploads::accept::PROCESS_MEDIA,
            serde_json::json!({ "item": item.id }),
        ),
    )
    .await?;
    tx.commit().await?;
    tracing::info!(item = id, by = %user.user_id, "poster moment chosen");
    Ok(StatusCode::ACCEPTED)
}
