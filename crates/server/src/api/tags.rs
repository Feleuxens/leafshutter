//! Tags (#99): their pages for visitors, suggestions for editors, and
//! renaming, merging and deleting for admins. See `crate::tags` for what
//! visitors may see.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use leafshutter_core::permissions::InstanceAction;
use leafshutter_core::tags::TagKind;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::AppState;
use super::albums::PageQuery;
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;
use crate::media::images::Image;
use crate::tags::{self, TagRow};

/// Where a tag comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TagKindName {
    /// Added by an editor.
    Manual,
    /// The camera, from the metadata.
    Camera,
    /// The lens, from the metadata.
    Lens,
}

impl From<TagKind> for TagKindName {
    fn from(kind: TagKind) -> Self {
        match kind {
            TagKind::Manual => Self::Manual,
            TagKind::Camera => Self::Camera,
            TagKind::Lens => Self::Lens,
        }
    }
}

/// A tag on a photo.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Tag {
    /// The tag page is `/t/{slug}`.
    pub slug: String,
    pub name: String,
    pub kind: TagKindName,
}

impl From<&TagRow> for Tag {
    fn from(row: &TagRow) -> Self {
        Self {
            slug: row.slug.clone(),
            name: row.name.clone(),
            kind: row.kind().into(),
        }
    }
}

/// A tag as visitors see it: only with photos from public albums.
#[derive(Debug, Serialize, ToSchema)]
pub struct PublicTag {
    pub slug: String,
    pub name: String,
    pub kind: TagKindName,
    /// Photos and videos from public albums with this tag.
    pub photos: i64,
}

/// A photo or video in a list across albums (tag pages, search).
#[derive(Debug, Serialize, ToSchema)]
pub struct ListedPhoto {
    /// Short ID; the photo page is `/a/{album}/{id}`.
    pub id: String,
    /// `image` or `video`.
    pub kind: String,
    pub title: String,
    pub duration_ms: Option<i32>,
    /// The album's slug.
    pub album: String,
    pub image: Option<Image>,
}

async fn visible_items(
    state: &AppState,
    tag: &TagRow,
    offset: i64,
    limit: Option<i64>,
) -> Result<(Vec<tags::TagItem>, i64), ApiError> {
    let site = state.metadata_default().await?;
    let automatic = state.settings.get(&crate::settings::AUTOMATIC_TAGS).await?;
    Ok(tags::items(&state.db, tag.id, &site, automatic, offset, limit).await?)
}

/// One tag. Answers 404 for an unknown slug and for a tag without photos
/// visitors may see, so its page shows nothing private exists.
#[utoipa::path(
    get,
    path = "/api/v1/tags/{slug}",
    tag = "tags",
    params(("slug" = String, Path)),
    responses((status = OK, body = PublicTag), (status = NOT_FOUND, body = ErrorBody)),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn get_tag(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<PublicTag>, ApiError> {
    let tag = tags::by_slug(&state.db, &slug)
        .await?
        .ok_or(ApiError::NotFound)?;
    let (_, photos) = visible_items(&state, &tag, 0, Some(0)).await?;
    if photos == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(Json(PublicTag {
        kind: tag.kind().into(),
        slug: tag.slug,
        name: tag.name,
        photos,
    }))
}

/// A tag's photos and videos from public albums, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/tags/{slug}/media",
    tag = "tags",
    params(("slug" = String, Path), PageQuery),
    responses(
        (status = OK, body = Vec<ListedPhoto>, headers(("x-total-count" = i64, description = "All photos with the tag visitors see"))),
        (status = NOT_FOUND, body = ErrorBody),
    ),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn list_tag_media(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(page): Query<PageQuery>,
) -> Result<([(&'static str, String); 1], Json<Vec<ListedPhoto>>), ApiError> {
    let tag = tags::by_slug(&state.db, &slug)
        .await?
        .ok_or(ApiError::NotFound)?;
    let page = page.page();
    let (items, total) = visible_items(&state, &tag, page.offset, page.limit).await?;
    let ids: Vec<uuid::Uuid> = items.iter().map(|i| i.id).collect();
    let mut images =
        crate::media::images::for_items(&state.db, &ids, state.hdr_delivery().await?).await?;
    Ok((
        [("x-total-count", total.to_string())],
        Json(
            items
                .into_iter()
                .map(|i| ListedPhoto {
                    image: images.remove(&i.id),
                    id: i.short_id,
                    kind: i.kind,
                    title: i.title,
                    duration_ms: i.duration_ms,
                    album: i.album_slug,
                })
                .collect(),
        ),
    ))
}

/// A tag in the admin area, with every photo counted.
#[derive(Debug, Serialize, ToSchema)]
pub struct ManagedTag {
    pub slug: String,
    pub name: String,
    pub kind: TagKindName,
    /// Photos and videos with this tag, whatever their album's visibility.
    pub photos: i64,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct TagFilter {
    /// Only manual tags, for suggestions while typing.
    #[serde(default)]
    pub manual: bool,
}

/// Every tag, for admins and for editors' suggestions.
#[utoipa::path(
    get,
    path = "/api/v1/admin/tags",
    tag = "admin",
    params(TagFilter),
    responses((status = OK, body = Vec<ManagedTag>), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn list_managed_tags(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Query(filter): Query<TagFilter>,
) -> Result<Json<Vec<ManagedTag>>, ApiError> {
    user.permit(InstanceAction::CreateAlbum)?;
    Ok(Json(
        tags::all_with_counts(&state.db)
            .await?
            .into_iter()
            .filter(|(t, _)| !filter.manual || t.kind() == TagKind::Manual)
            .map(|(t, photos)| ManagedTag {
                kind: t.kind().into(),
                slug: t.slug,
                name: t.name,
                photos,
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TagChanges {
    pub name: Option<String>,
    /// A new address: `/t/{slug}`.
    pub slug: Option<String>,
}

/// Renames a tag. Camera and lens tags keep following their camera or
/// lens: new photos from it get the renamed tag.
#[utoipa::path(
    patch,
    path = "/api/v1/admin/tags/{slug}",
    tag = "admin",
    request_body = TagChanges,
    params(("slug" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = ManagedTag),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "Another tag has this slug"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    )
)]
pub async fn update_tag(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(current): Path<String>,
    Json(body): Json<TagChanges>,
) -> Result<Json<ManagedTag>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let tag = tags::by_slug(&state.db, &current)
        .await?
        .ok_or(ApiError::NotFound)?;
    let name = body
        .name
        .as_deref()
        .map(leafshutter_core::tags::clean_name)
        .transpose()
        .map_err(|e| ApiError::Invalid(format!("name: {e}")))?;
    let slug = body
        .slug
        .as_deref()
        .map(|s| {
            leafshutter_core::slug::Slug::parse(s)
                .map(|s| s.as_str().to_owned())
                .map_err(|_| {
                    ApiError::Invalid(
                        "slug: use lower-case letters, digits and single hyphens".into(),
                    )
                })
        })
        .transpose()?;
    if slug.as_deref() == Some("merge") {
        return Err(ApiError::Invalid("slug: \"merge\" is reserved".into()));
    }
    sqlx::query!(
        "UPDATE tags SET name = coalesce($2, name), slug = coalesce($3, slug) WHERE id = $1",
        tag.id,
        name,
        slug,
    )
    .execute(&state.db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::Conflict("slug: another tag has this slug".into())
        }
        _ => e.into(),
    })?;
    let slug = slug.unwrap_or(tag.slug);
    tracing::info!(slug, by = %user.user_id, "tag changed");
    one(&state, &slug).await.map(Json)
}

async fn one(state: &AppState, slug: &str) -> Result<ManagedTag, ApiError> {
    tags::all_with_counts(&state.db)
        .await?
        .into_iter()
        .find(|(t, _)| t.slug == slug)
        .map(|(t, photos)| ManagedTag {
            kind: t.kind().into(),
            slug: t.slug,
            name: t.name,
            photos,
        })
        .ok_or(ApiError::NotFound)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TagMerge {
    /// The slug of the tag the photos move to. Both tags must be of the same
    /// kind.
    pub into: String,
}

/// Merges a tag into another, for example two spellings of the same lens:
/// its photos get the other tag, and it is deleted. Camera and lens names
/// that led to it lead to the other tag from now on.
#[utoipa::path(
    post,
    path = "/api/v1/admin/tags/{slug}/merge",
    tag = "admin",
    request_body = TagMerge,
    params(("slug" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = ManagedTag),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "Different kinds, or the same tag"),
    )
)]
pub async fn merge_tag(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
    Json(body): Json<TagMerge>,
) -> Result<Json<ManagedTag>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let from = tags::by_slug(&state.db, &slug)
        .await?
        .ok_or(ApiError::NotFound)?;
    let into = tags::by_slug(&state.db, &body.into)
        .await?
        .ok_or_else(|| ApiError::Invalid(format!("into: there is no tag {:?}", body.into)))?;
    if from.id == into.id {
        return Err(ApiError::Invalid("into: choose another tag".into()));
    }
    if from.kind != into.kind {
        return Err(ApiError::Invalid(
            "into: merge tags of the same kind: manual, camera or lens".into(),
        ));
    }
    let mut tx = state.db.begin().await?;
    tags::merge(&mut tx, from.id, into.id).await?;
    tx.commit().await?;
    tracing::info!(from = from.slug, into = into.slug, by = %user.user_id, "tags merged");
    one(&state, &into.slug).await.map(Json)
}

/// Deletes a tag from every photo. Camera and lens tags come back with the
/// next photo from that camera or lens, as long as automatic tags are on.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/tags/{slug}",
    tag = "admin",
    params(("slug" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn delete_tag(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let deleted = sqlx::query!("DELETE FROM tags WHERE slug = $1", slug)
        .execute(&state.db)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tracing::info!(slug, by = %user.user_id, "tag deleted");
    Ok(StatusCode::NO_CONTENT)
}
