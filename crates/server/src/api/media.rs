//! Photos and videos: trash, restore, delete permanently; and the trash view.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use leafshutter_core::ids::ShortId;
use leafshutter_core::permissions::{AlbumAction, InstanceAction};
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

struct ItemRow {
    id: Uuid,
    album_short_id: String,
    trashed: bool,
}

/// Loads a photo for a change through its album: 404 unless the user may see
/// the album, 403 unless they may manage its photos.
async fn item_for(
    state: &AppState,
    user: &SessionUser,
    short_id: &str,
) -> Result<ItemRow, ApiError> {
    ShortId::parse(short_id).map_err(|_| ApiError::NotFound)?;
    let item = sqlx::query_as!(
        ItemRow,
        r#"SELECT m.id, a.short_id AS album_short_id, m.trashed_at IS NOT NULL AS "trashed!"
           FROM media_items m JOIN albums a ON a.id = m.album_id WHERE m.short_id = $1"#,
        short_id
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    album_for(state, user, &item.album_short_id, AlbumAction::ManageMedia).await?;
    Ok(item)
}

/// Moves a photo or video to the trash, or deletes it permanently.
#[utoipa::path(
    delete,
    path = "/api/v1/media/{id}",
    tag = "media",
    params(("id" = String, Path), DeleteQuery, ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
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

/// Restores a photo or video from the trash to its album.
#[utoipa::path(
    post,
    path = "/api/v1/media/{id}/restore",
    tag = "media",
    params(("id" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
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
    /// The album it comes back to: a photo's album, an album's parent (none
    /// for a top-level album).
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
           FROM media_items m JOIN albums a ON a.id = m.album_id
           WHERE m.trashed_at IS NOT NULL AND a.trashed_at IS NULL AND ($2 OR m.owner_id = $1)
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
                Query(DeleteQuery { permanently: true }),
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
