//! Categories (#98): their pages for visitors, and their management for
//! admins. Editors read the full list to choose categories for albums and
//! photos. See `crate::categories` for what visitors may see.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use leafshutter_core::permissions::InstanceAction;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::AppState;
use super::albums::{PageQuery, present};
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;
use crate::categories::{self as cats, CategoryRow};
use crate::media::images::Image;

/// A category as visitors see it: only with photos from public albums.
#[derive(Debug, Serialize, ToSchema)]
pub struct Category {
    pub slug: String,
    /// Name per UI language, for example `{"en": "Running", "de": "Laufen"}`.
    pub names: BTreeMap<String, String>,
    pub descriptions: BTreeMap<String, String>,
    /// Photos and videos from public albums.
    pub photos: i64,
    pub cover_image: Option<Image>,
}

/// A category in the admin area.
#[derive(Debug, Serialize, ToSchema)]
pub struct ManagedCategory {
    pub slug: String,
    pub names: BTreeMap<String, String>,
    pub descriptions: BTreeMap<String, String>,
    pub position: i32,
    /// Photos and videos in it, whatever their album's visibility.
    pub photos: i64,
    /// Short ID of the chosen cover photo.
    pub cover: Option<String>,
}

/// A photo or video on a category page.
#[derive(Debug, Serialize, ToSchema)]
pub struct CategoryItem {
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

async fn public_categories(
    state: &AppState,
    rows: Vec<CategoryRow>,
) -> Result<Vec<Category>, ApiError> {
    let listings = cats::listings(&state.db).await?;
    let covers: Vec<uuid::Uuid> = listings.values().filter_map(|l| l.cover).collect();
    let mut images =
        crate::media::images::for_items(&state.db, &covers, state.hdr_delivery().await?).await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let listing = listings.get(&row.id)?;
            Some(Category {
                slug: row.slug,
                names: row.names,
                descriptions: row.descriptions,
                photos: listing.photos,
                cover_image: listing.cover.and_then(|c| images.remove(&c)),
            })
        })
        .collect())
}

/// Categories with photos from public albums, in their order.
#[utoipa::path(
    get,
    path = "/api/v1/categories",
    tag = "categories",
    responses((status = OK, body = Vec<Category>)),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn list_categories(
    State(state): State<AppState>,
) -> Result<Json<Vec<Category>>, ApiError> {
    let rows = cats::all(&state.db).await?;
    Ok(Json(public_categories(&state, rows).await?))
}

/// One category. Answers 404 for an unknown slug and for a category without
/// photos from public albums, so its page shows nothing private exists.
#[utoipa::path(
    get,
    path = "/api/v1/categories/{slug}",
    tag = "categories",
    params(("slug" = String, Path)),
    responses((status = OK, body = Category), (status = NOT_FOUND, body = ErrorBody)),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn get_category(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<Category>, ApiError> {
    let row = cats::by_slug(&state.db, &slug)
        .await?
        .ok_or(ApiError::NotFound)?;
    public_categories(&state, vec![row])
        .await?
        .pop()
        .map(Json)
        .ok_or(ApiError::NotFound)
}

/// A category's photos and videos from public albums, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/categories/{slug}/media",
    tag = "categories",
    params(("slug" = String, Path), PageQuery),
    responses(
        (status = OK, body = Vec<CategoryItem>, headers(("x-total-count" = i64, description = "All photos of the category visitors see"))),
        (status = NOT_FOUND, body = ErrorBody),
    ),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn list_category_media(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(page): Query<PageQuery>,
) -> Result<([(&'static str, String); 1], Json<Vec<CategoryItem>>), ApiError> {
    let row = cats::by_slug(&state.db, &slug)
        .await?
        .ok_or(ApiError::NotFound)?;
    let page = page.page();
    let (items, total) = cats::items(&state.db, row.id, page.offset, page.limit).await?;
    let ids: Vec<uuid::Uuid> = items.iter().map(|i| i.id).collect();
    let mut images =
        crate::media::images::for_items(&state.db, &ids, state.hdr_delivery().await?).await?;
    Ok((
        [("x-total-count", total.to_string())],
        Json(
            items
                .into_iter()
                .map(|i| CategoryItem {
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

async fn managed(state: &AppState) -> Result<Vec<ManagedCategory>, ApiError> {
    let counts = cats::all_counts(&state.db).await?;
    let rows = cats::all(&state.db).await?;
    let covers: Vec<uuid::Uuid> = rows.iter().filter_map(|r| r.cover_item_id).collect();
    let short_ids: BTreeMap<uuid::Uuid, String> = sqlx::query!(
        "SELECT id, short_id FROM media_items WHERE id = ANY($1)",
        &covers
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| (r.id, r.short_id))
    .collect();
    Ok(rows
        .into_iter()
        .map(|r| ManagedCategory {
            photos: counts.get(&r.id).copied().unwrap_or(0),
            cover: r.cover_item_id.and_then(|c| short_ids.get(&c).cloned()),
            slug: r.slug,
            names: r.names,
            descriptions: r.descriptions,
            position: r.position,
        })
        .collect())
}

/// Every category, for admins and for editors choosing one.
#[utoipa::path(
    get,
    path = "/api/v1/admin/categories",
    tag = "admin",
    responses((status = OK, body = Vec<ManagedCategory>), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn list_managed_categories(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<ManagedCategory>>, ApiError> {
    user.permit(InstanceAction::CreateAlbum)?;
    Ok(Json(managed(&state).await?))
}

async fn one(state: &AppState, slug: &str) -> Result<ManagedCategory, ApiError> {
    managed(state)
        .await?
        .into_iter()
        .find(|c| c.slug == slug)
        .ok_or(ApiError::NotFound)
}

fn names(input: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, ApiError> {
    let names = cats::clean_texts(input, 60, "names").map_err(ApiError::Invalid)?;
    if names.is_empty() {
        return Err(ApiError::Invalid("names: give the category a name".into()));
    }
    Ok(names)
}

fn descriptions(input: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, ApiError> {
    cats::clean_texts(input, 2000, "descriptions").map_err(ApiError::Invalid)
}

fn slug(input: &str) -> Result<String, ApiError> {
    let slug = leafshutter_core::slug::Slug::parse(input)
        .map(|s| s.as_str().to_owned())
        .map_err(|_| {
            ApiError::Invalid(
                "slug: use lower-case letters, digits and single hyphens, such as running".into(),
            )
        })?;
    // `/api/v1/admin/categories/order` is the order's own address, and
    // `none` means "no category" in photo changes.
    if slug == "order" || slug == "none" {
        return Err(ApiError::Invalid(format!(
            "slug: \"{slug}\" is reserved; choose another"
        )));
    }
    Ok(slug)
}

fn taken(error: sqlx::Error) -> ApiError {
    match &error {
        sqlx::Error::Database(e) if e.is_unique_violation() => {
            ApiError::Conflict("slug: another category has this slug".into())
        }
        _ => error.into(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewCategory {
    /// Name per UI language; at least one.
    pub names: BTreeMap<String, String>,
    #[serde(default)]
    pub descriptions: BTreeMap<String, String>,
    /// Without it, one is made from the name.
    pub slug: Option<String>,
}

/// Creates a category at the end of the order.
#[utoipa::path(
    post,
    path = "/api/v1/admin/categories",
    tag = "admin",
    request_body = NewCategory,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = CREATED, body = ManagedCategory),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "The slug is taken"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    )
)]
pub async fn create_category(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<NewCategory>,
) -> Result<(StatusCode, Json<ManagedCategory>), ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let names = names(&body.names)?;
    let descriptions = descriptions(&body.descriptions)?;
    let slug = match body
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => slug(s)?,
        None => cats::unique_slug(&state.db, &cats::name_in(&names, "en")).await?,
    };
    cats::create(&state.db, &slug, &names, &descriptions)
        .await
        .map_err(taken)?;
    tracing::info!(slug, by = %user.user_id, "category created");
    Ok((StatusCode::CREATED, Json(one(&state, &slug).await?)))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct CategoryChanges {
    pub names: Option<BTreeMap<String, String>>,
    pub descriptions: Option<BTreeMap<String, String>>,
    /// A new slug; the old category page answers 404 afterwards.
    pub slug: Option<String>,
    /// Short ID of the cover photo, or null for the newest public photo.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub cover: Option<Option<String>>,
}

/// Changes a category's names, descriptions, slug or cover.
#[utoipa::path(
    patch,
    path = "/api/v1/admin/categories/{slug}",
    tag = "admin",
    request_body = CategoryChanges,
    params(("slug" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = ManagedCategory),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "The slug is taken"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    )
)]
pub async fn update_category(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(current): Path<String>,
    Json(body): Json<CategoryChanges>,
) -> Result<Json<ManagedCategory>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let row = cats::by_slug(&state.db, &current)
        .await?
        .ok_or(ApiError::NotFound)?;
    let names = body.names.as_ref().map(names).transpose()?;
    let descriptions = body.descriptions.as_ref().map(descriptions).transpose()?;
    let new_slug = body.slug.as_deref().map(slug).transpose()?;
    let cover = match &body.cover {
        None => None,
        Some(None) => Some(None),
        Some(Some(short)) => Some(Some(
            sqlx::query_scalar!(
                "SELECT id FROM media_items WHERE short_id = $1 AND trashed_at IS NULL",
                short
            )
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| ApiError::Invalid("cover: no such photo".into()))?,
        )),
    };
    sqlx::query!(
        "UPDATE categories SET
             names = coalesce($2, names),
             descriptions = coalesce($3, descriptions),
             slug = coalesce($4, slug),
             cover_item_id = CASE WHEN $5 THEN $6 ELSE cover_item_id END
         WHERE id = $1",
        row.id,
        names.map(|n| serde_json::to_value(n).unwrap_or_default()),
        descriptions.map(|d| serde_json::to_value(d).unwrap_or_default()),
        new_slug,
        cover.is_some(),
        cover.flatten(),
    )
    .execute(&state.db)
    .await
    .map_err(taken)?;
    let slug = new_slug.unwrap_or(row.slug);
    tracing::info!(slug, by = %user.user_id, "category changed");
    Ok(Json(one(&state, &slug).await?))
}

/// Deletes a category. Albums lose it as their default; photos that had it
/// set go back to their album's default.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/categories/{slug}",
    tag = "admin",
    params(("slug" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn delete_category(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let deleted = sqlx::query!("DELETE FROM categories WHERE slug = $1", slug)
        .execute(&state.db)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    tracing::info!(slug, by = %user.user_id, "category deleted");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CategoryOrder {
    /// Every category's slug, in the new order.
    pub slugs: Vec<String>,
}

/// Puts the categories in a new order.
#[utoipa::path(
    put,
    path = "/api/v1/admin/categories/order",
    tag = "admin",
    request_body = CategoryOrder,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = Vec<ManagedCategory>),
        (status = FORBIDDEN, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "Not every category, or unknown ones"),
    )
)]
pub async fn order_categories(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<CategoryOrder>,
) -> Result<Json<Vec<ManagedCategory>>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let mut tx = state.db.begin().await?;
    let known: Vec<String> = sqlx::query_scalar!("SELECT slug FROM categories FOR UPDATE")
        .fetch_all(&mut *tx)
        .await?;
    let mut given = body.slugs.clone();
    given.sort();
    let mut all = known.clone();
    all.sort();
    if given != all {
        return Err(ApiError::Invalid(
            "slugs: list every category exactly once".into(),
        ));
    }
    for (position, slug) in body.slugs.iter().enumerate() {
        sqlx::query!(
            "UPDATE categories SET position = $2 WHERE slug = $1",
            slug,
            i32::try_from(position).unwrap_or(i32::MAX),
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Json(managed(&state).await?))
}
