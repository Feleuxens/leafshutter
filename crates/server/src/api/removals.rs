//! Removal requests (#90): the form on every photo, and the list where
//! admins (and album owners, when the setting allows it) act on them. See
//! `crate::removals`.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use leafshutter_core::permissions::may_handle_removal;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::AppState;
use super::albums::open_album;
use super::error::{ApiError, ErrorBody};
use crate::auth::{ClientIp, CurrentUser, MaybeUser, SessionUser};
use crate::limits::Bucket;
use crate::unlocks::Visit;

const MAX_NAME: usize = 200;
const MAX_CONTACT: usize = 300;
const MAX_REASON: usize = 2000;

/// A visitor's request to take a photo down.
#[derive(Debug, Deserialize, ToSchema)]
pub struct NewRemovalRequest {
    /// The album's short ID.
    pub album: String,
    /// The photo's or video's short ID.
    pub item: String,
    /// The secret from the album's URL, for unlisted albums.
    pub secret: Option<String>,
    /// Who asks, at most 200 characters.
    pub name: String,
    /// How to reply: an email address or a phone number, at most 300
    /// characters.
    pub contact: String,
    /// Why, at most 2000 characters.
    pub reason: String,
}

fn text(field: &str, value: &str, max: usize, lines: bool) -> Result<String, ApiError> {
    let value = value.trim();
    let bad = value
        .chars()
        .any(|c| c.is_control() && !(lines && (c == '\n' || c == '\r' || c == '\t')));
    if value.is_empty() || value.chars().count() > max || bad {
        return Err(ApiError::Invalid(format!(
            "{field}: write 1 to {max} characters"
        )));
    }
    Ok(value.to_owned())
}

/// Sends a removal request for a photo or video the visitor can see. Needs
/// the bot check, and the requests sent are limited per client address. Admins (and the
/// album's owner, when album owners handle requests) get an email when
/// email is set up.
#[utoipa::path(
    post,
    path = "/api/v1/removal-requests",
    tag = "removal requests",
    request_body = NewRemovalRequest,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = CREATED, description = "The request was sent"),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody, description = "The bot check comes first"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
        (status = TOO_MANY_REQUESTS, body = ErrorBody),
    ),
    security((), ("session" = []))
)]
pub async fn create_request(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    visit: Visit,
    ClientIp(ip): ClientIp,
    headers: axum::http::HeaderMap,
    Json(body): Json<NewRemovalRequest>,
) -> Result<StatusCode, ApiError> {
    let album = open_album(
        &state,
        user.as_ref(),
        &visit,
        &body.album,
        body.secret.as_deref(),
    )
    .await?;
    if !crate::check::passed_as(&state, &headers, user.is_some()).await? {
        return Err(ApiError::CheckRequired(None));
    }
    // Only what the visitor can see on the album's page.
    let item = sqlx::query!(
        "SELECT id, coalesce(nullif(title, ''), short_id) AS \"title!\" FROM media_items
         WHERE short_id = $1 AND album_id = $2 AND trashed_at IS NULL
           AND processed_at IS NOT NULL AND hidden_at IS NULL",
        body.item,
        album.row.id,
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    let name = text("name", &body.name, MAX_NAME, false)?;
    let contact = text("contact", &body.contact, MAX_CONTACT, false)?;
    let reason = text("reason", &body.reason, MAX_REASON, true)?;
    // Only requests that would be stored count, so typos don't lock anyone out.
    state.limits.hit(&state, Bucket::Removal, ip).await?;

    let mut tx = state.db.begin().await?;
    sqlx::query!(
        "INSERT INTO removal_requests (id, item_id, album_id, name, contact, reason)
         VALUES ($1, $2, $3, $4, $5, $6)",
        crate::db::new_id(),
        item.id,
        album.row.id,
        name,
        contact,
        reason,
    )
    .execute(&mut *tx)
    .await?;
    let emailed = crate::removals::notify(
        &mut tx,
        &state,
        album.row.owner_id,
        &album.row.title,
        &item.title,
    )
    .await?;
    tx.commit().await?;
    tracing::info!(
        album = album.row.short_id,
        emailed,
        "removal request received"
    );
    Ok(StatusCode::CREATED)
}

/// Where a request stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemovalStatus {
    Open,
    /// The photo was deleted for good; the request keeps only this note.
    Deleted,
    /// The photo was hidden.
    Hidden,
    Dismissed,
}

impl RemovalStatus {
    fn parse(value: &str) -> Self {
        match value {
            "deleted" => Self::Deleted,
            "hidden" => Self::Hidden,
            "dismissed" => Self::Dismissed,
            _ => Self::Open,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RemovalAlbum {
    /// Short ID.
    pub id: String,
    pub slug: String,
    pub title: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RemovalPhoto {
    /// Short ID.
    pub id: String,
    pub title: String,
    /// `image` or `video`.
    pub kind: String,
    /// Hidden from everyone but the album's owner and admins.
    pub hidden: bool,
    pub in_trash: bool,
    pub image: Option<crate::media::images::Image>,
}

/// A removal request, for those who handle it.
#[derive(Debug, Serialize, ToSchema)]
pub struct RemovalRequest {
    pub id: Uuid,
    pub status: RemovalStatus,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub closed_at: Option<OffsetDateTime>,
    /// Display name of who closed it.
    pub closed_by: Option<String>,
    pub name: String,
    pub contact: String,
    pub reason: String,
    /// Null once the album is gone.
    pub album: Option<RemovalAlbum>,
    /// Null once the photo is deleted.
    pub photo: Option<RemovalPhoto>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct RemovalListQuery {
    /// Closed requests instead of open ones.
    #[serde(default)]
    pub closed: bool,
}

struct Row {
    id: Uuid,
    status: String,
    created_at: OffsetDateTime,
    closed_at: Option<OffsetDateTime>,
    closed_by: Option<String>,
    name: String,
    contact: String,
    reason: String,
    album_owner: Option<Uuid>,
    album_short_id: Option<String>,
    album_slug: Option<String>,
    album_title: Option<String>,
    item_id: Option<Uuid>,
    item_short_id: Option<String>,
    item_title: Option<String>,
    item_kind: Option<String>,
    item_hidden: Option<bool>,
    item_trashed: Option<bool>,
}

macro_rules! select_requests {
    ($where:literal $(, $arg:expr)* $(,)?) => {
        sqlx::query_as!(
            Row,
            r#"SELECT r.id, r.status, r.created_at, r.closed_at, cu.display_name AS "closed_by?",
                      r.name, r.contact, r.reason,
                      a.owner_id AS "album_owner?", a.short_id AS "album_short_id?",
                      a.slug AS "album_slug?", a.title AS "album_title?",
                      m.id AS "item_id?", m.short_id AS "item_short_id?", m.title AS "item_title?",
                      m.kind AS "item_kind?", (m.hidden_at IS NOT NULL) AS "item_hidden?",
                      (m.trashed_at IS NOT NULL) AS "item_trashed?"
               FROM removal_requests r
               LEFT JOIN albums a ON a.id = r.album_id
               LEFT JOIN media_items m ON m.id = r.item_id
               LEFT JOIN users cu ON cu.id = r.closed_by "# + $where,
            $($arg),*
        )
    };
}

async fn respond(state: &AppState, rows: Vec<Row>) -> Result<Vec<RemovalRequest>, ApiError> {
    let ids: Vec<Uuid> = rows.iter().filter_map(|r| r.item_id).collect();
    let mut images =
        crate::media::images::for_items(&state.db, &ids, state.hdr_delivery().await?).await?;
    Ok(rows
        .into_iter()
        .map(|r| RemovalRequest {
            id: r.id,
            status: RemovalStatus::parse(&r.status),
            created_at: r.created_at,
            closed_at: r.closed_at,
            closed_by: r.closed_by,
            name: r.name,
            contact: r.contact,
            reason: r.reason,
            album: match (r.album_short_id, r.album_slug, r.album_title) {
                (Some(id), Some(slug), Some(title)) => Some(RemovalAlbum { id, slug, title }),
                _ => None,
            },
            photo: match (r.item_id, r.item_short_id, r.item_kind) {
                (Some(item), Some(id), Some(kind)) => Some(RemovalPhoto {
                    id,
                    title: r.item_title.unwrap_or_default(),
                    kind,
                    hidden: r.item_hidden.unwrap_or(false),
                    in_trash: r.item_trashed.unwrap_or(false),
                    image: images.remove(&item),
                }),
                _ => None,
            },
        })
        .collect())
}

/// The user may see the requests page; admins see every request, album
/// owners (when they handle requests) those for their own albums.
async fn handler(state: &AppState, user: &SessionUser) -> Result<bool, ApiError> {
    if !crate::removals::handles(state, user).await? {
        return Err(ApiError::Forbidden);
    }
    Ok(user.actor()?.role.is_admin())
}

/// Open (or closed) removal requests, newest first, at most 200.
#[utoipa::path(
    get,
    path = "/api/v1/admin/removal-requests",
    tag = "removal requests",
    params(RemovalListQuery),
    responses((status = OK, body = Vec<RemovalRequest>), (status = FORBIDDEN, body = ErrorBody)),
    security(("session" = []))
)]
pub async fn list_requests(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Query(query): Query<RemovalListQuery>,
) -> Result<Json<Vec<RemovalRequest>>, ApiError> {
    let admin = handler(&state, &user).await?;
    let rows = select_requests!(
        "WHERE (r.status = 'open') = NOT $1 AND ($2 OR a.owner_id = $3)
         ORDER BY coalesce(r.closed_at, r.created_at) DESC, r.id
         LIMIT 200",
        query.closed,
        admin,
        user.user_id,
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(respond(&state, rows).await?))
}

/// What to do about a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemovalActionKind {
    /// Delete the photo for good, skipping the trash. Every open request
    /// for it is closed with it.
    Delete,
    /// Hide the photo from everyone but the album's owner and admins, with
    /// a new media key. Every open request for it is closed with it.
    Hide,
    /// Close the request and leave the photo as it is.
    Dismiss,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RemovalAction {
    pub action: RemovalActionKind,
}

/// Acts on an open removal request.
#[utoipa::path(
    post,
    path = "/api/v1/admin/removal-requests/{id}",
    tag = "removal requests",
    request_body = RemovalAction,
    params(("id" = Uuid, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = RemovalRequest),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "The request is closed, or its photo is gone"),
    ),
    security(("session" = []))
)]
pub async fn act_on_request(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Json(body): Json<RemovalAction>,
) -> Result<Json<RemovalRequest>, ApiError> {
    handler(&state, &user).await?;
    let request = select_requests!("WHERE r.id = $1", id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let allowed = may_handle_removal(
        &user.actor()?,
        request.album_owner.as_ref(),
        crate::removals::album_owners_allowed(&state).await?,
    );
    if !allowed {
        return Err(ApiError::NotFound);
    }
    if request.status != "open" {
        return Err(ApiError::Conflict("this request is already closed".into()));
    }
    let item = request.item_id;
    if item.is_none() && body.action != RemovalActionKind::Dismiss {
        return Err(ApiError::Conflict(
            "the photo no longer exists; dismiss the request".into(),
        ));
    }
    match (body.action, item) {
        (RemovalActionKind::Delete, Some(item)) => {
            let open: Vec<Uuid> = sqlx::query_scalar!(
                "SELECT id FROM removal_requests WHERE item_id = $1 AND status = 'open'",
                item
            )
            .fetch_all(&state.db)
            .await?;
            crate::trash::purge_items(&state.db, &state.storage, &[item]).await?;
            close(&state, &open, "deleted", user.user_id).await?;
        }
        (RemovalActionKind::Hide, Some(item)) => {
            let mut tx = state.db.begin().await?;
            crate::removals::set_hidden(&mut tx, item, true).await?;
            sqlx::query!(
                "UPDATE removal_requests SET status = 'hidden', closed_at = now(), closed_by = $2
                 WHERE item_id = $1 AND status = 'open'",
                item,
                user.user_id,
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }
        _ => close(&state, &[id], "dismissed", user.user_id).await?,
    }
    tracing::info!(request = %id, action = ?body.action, by = %user.user_id, "removal request handled");
    let row = select_requests!("WHERE r.id = $1", id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(
        respond(&state, vec![row])
            .await?
            .pop()
            .ok_or(ApiError::NotFound)?,
    ))
}

async fn close(state: &AppState, ids: &[Uuid], status: &str, by: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE removal_requests SET status = $2, closed_at = now(), closed_by = $3
         WHERE id = ANY($1) AND status = 'open'",
        ids,
        status,
        by,
    )
    .execute(&state.db)
    .await?;
    Ok(())
}
