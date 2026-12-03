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
    /// For photos: the album they come back to.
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
                  NULL::text AS album, a.trashed_at AS "trashed_at!"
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
