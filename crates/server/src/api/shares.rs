//! Sharing private albums with users (#28): the album owner's list of
//! shares, and the "Shared with me" list.
//!
//! Who may share is the album's Edit permission (owner and admins); shared
//! editors manage photos but never sharing. What a share allows is decided
//! in `leafshutter_core::permissions`.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use leafshutter_core::permissions::{AlbumAction, Role, ShareRole};
use leafshutter_core::visibility::Visibility;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::AppState;
use super::albums::{Album, ShareRoleName, album_for};
use super::error::{ApiError, ErrorBody, Notice};
use crate::auth::CurrentUser;

/// One user an album is shared with.
#[derive(Debug, Serialize, ToSchema)]
pub struct Share {
    pub username: String,
    /// Their display name.
    pub name: String,
    pub role: ShareRoleName,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// Who an album is shared with.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlbumShares {
    /// The album is effectively private, so its shares count. Public and
    /// unlisted albums keep their shares, which count again once the album
    /// is private.
    pub active: bool,
    /// Users the album itself is shared with. Shares of a parent album
    /// cover it too, unless it is shared with the same user itself.
    pub shares: Vec<Share>,
}

async fn shares_response(
    state: &AppState,
    album: Uuid,
    effective: Visibility,
) -> Result<AlbumShares, ApiError> {
    let rows = crate::shares::list(&state.db, album).await?;
    Ok(AlbumShares {
        active: effective == Visibility::Private,
        shares: rows
            .into_iter()
            .map(|r| Share {
                username: r.username,
                name: r.display_name,
                role: r.role.into(),
                created_at: r.created_at,
            })
            .collect(),
    })
}

/// Who an album is shared with. For those who may change the album.
#[utoipa::path(
    get,
    path = "/api/v1/albums/{id}/shares",
    tag = "albums",
    params(("id" = String, Path)),
    responses(
        (status = OK, body = AlbumShares),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:read"]))
)]
pub async fn list_shares(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<AlbumShares>, ApiError> {
    let album = album_for(&state, &user, &id, AlbumAction::Edit).await?;
    Ok(Json(
        shares_response(&state, album.row.id, album.effective.visibility).await?,
    ))
}

/// The role to share an album with.
#[derive(Debug, Deserialize, ToSchema)]
pub struct SetShare {
    pub role: ShareRoleName,
}

/// Shares a private album with a user, or changes their role. The share
/// covers the album's child albums too, unless one is shared with the same
/// user itself. Viewers see the album; editors also upload and edit its
/// photos and videos, but never change its settings, visibility or sharing,
/// or delete it.
#[utoipa::path(
    put,
    path = "/api/v1/albums/{id}/shares/{username}",
    tag = "albums",
    request_body = SetShare,
    params(("id" = String, Path), ("username" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = AlbumShares),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody,
         description = "`share_not_private`, `share_unknown_user`, `share_own_album` or `share_viewer_role`"),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn set_share(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((id, username)): Path<(String, String)>,
    Json(body): Json<SetShare>,
) -> Result<Json<AlbumShares>, ApiError> {
    let album = album_for(&state, &user, &id, AlbumAction::Edit).await?;
    if album.effective.visibility != Visibility::Private {
        return Err(ApiError::Refused(Notice::new(
            "share_not_private",
            "Only private albums can be shared. Make the album private first.",
            &[],
        )));
    }
    let target = sqlx::query!(
        "SELECT id, role FROM users WHERE lower(username) = lower($1) AND NOT deactivated",
        username.trim(),
    )
    .fetch_optional(&state.db)
    .await?;
    let Some(target) = target else {
        return Err(ApiError::Refused(Notice::new(
            "share_unknown_user",
            format!("No active account has the username {username}."),
            &[("username", &username)],
        )));
    };
    if target.id == album.row.owner_id {
        return Err(ApiError::Refused(Notice::new(
            "share_own_album",
            "The album belongs to this user already.",
            &[],
        )));
    }
    let role: ShareRole = body.role.into();
    let target_role: Role = target
        .role
        .parse()
        .map_err(|e: String| ApiError::Internal(anyhow::anyhow!(e)))?;
    // Viewers change nothing anywhere; a share doesn't change that.
    if role == ShareRole::Editor && target_role < Role::Editor {
        return Err(ApiError::Refused(Notice::new(
            "share_viewer_role",
            "This user has the role Viewer and can't edit photos. Share the album as viewer, or give them the role Editor first.",
            &[("username", &username)],
        )));
    }
    crate::shares::set(&state.db, album.row.id, target.id, role, user.user_id).await?;
    tracing::info!(album = album.row.short_id, user = %target.id, role = role.as_str(), by = %user.user_id, "album shared");
    Ok(Json(
        shares_response(&state, album.row.id, album.effective.visibility).await?,
    ))
}

/// Stops sharing an album with a user. Takes effect with their next
/// request, media files and running videos included.
#[utoipa::path(
    delete,
    path = "/api/v1/albums/{id}/shares/{username}",
    tag = "albums",
    params(("id" = String, Path), ("username" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = NOT_FOUND, body = ErrorBody, description = "No such album or share"),
        (status = FORBIDDEN, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:write"]))
)]
pub async fn remove_share(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((id, username)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let album = album_for(&state, &user, &id, AlbumAction::Edit).await?;
    let target = sqlx::query_scalar!(
        "SELECT id FROM users WHERE lower(username) = lower($1)",
        username.trim(),
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    if !crate::shares::remove(&state.db, album.row.id, target).await? {
        return Err(ApiError::NotFound);
    }
    tracing::info!(album = album.row.short_id, user = %target, by = %user.user_id, "album share removed");
    Ok(StatusCode::NO_CONTENT)
}

/// Private albums shared with the signed-in user, newest event first.
/// Albums inside them appear in their parent.
#[utoipa::path(
    get,
    path = "/api/v1/shared-albums",
    tag = "albums",
    responses((status = OK, body = Vec<Album>), (status = UNAUTHORIZED, body = ErrorBody)),
    security(("session" = []), ("token" = ["albums:read"]))
)]
pub async fn shared_with_me(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<Album>>, ApiError> {
    let ids = crate::shares::shared_with(&state.db, user.user_id).await?;
    let rows = crate::albums::by_ids(&state.db, &ids).await?;
    let all = crate::shares::all_for_user(&state.db, user.user_id).await?;
    let stats = crate::albums::stats(&state.db, &ids, state.hdr_delivery().await?).await?;
    let site_metadata = state.metadata_default().await?;
    let admin = user.actor()?.role.is_admin();
    let editor = user.actor()?.role >= Role::Editor;
    Ok(Json(
        rows.iter()
            .map(|row| {
                let share = all.get(&row.id).copied();
                let mut album =
                    super::albums::album_response(row, stats.get(&row.id), admin, &site_metadata);
                album.shared_as = share.map(Into::into);
                album.can_manage_media = admin || (editor && share == Some(ShareRole::Editor));
                album
            })
            .collect(),
    ))
}
