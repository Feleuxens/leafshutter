//! Pages (#83): read by everyone at `/p/{slug}`, written by admins. The
//! Markdown is stored as written; the web app renders it without raw HTML.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use leafshutter_core::permissions::InstanceAction;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;
use crate::categories::clean_texts;
use crate::pages::{self, MAX_BODY, MAX_TITLE, PageRow};

/// A page, with its title and Markdown text per UI language.
#[derive(Debug, Serialize, ToSchema)]
pub struct Page {
    /// The page is at `/p/{slug}`.
    pub slug: String,
    /// Title per UI language, for example `{"en": "Legal notice", "de": "Impressum"}`.
    pub titles: BTreeMap<String, String>,
    /// Markdown per UI language. Raw HTML in it is shown as text.
    pub bodies: BTreeMap<String, String>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// The address asked for is an old slug of this page: send visitors to
    /// `/p/{slug}`.
    pub redirect: bool,
}

fn present(row: PageRow, redirect: bool) -> Page {
    Page {
        slug: row.slug,
        titles: row.titles,
        bodies: row.bodies,
        updated_at: row.updated_at,
        redirect,
    }
}

/// One page, by its slug or an old one.
#[utoipa::path(
    get,
    path = "/api/v1/pages/{slug}",
    tag = "pages",
    params(("slug" = String, Path)),
    responses((status = OK, body = Page), (status = NOT_FOUND, body = ErrorBody)),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn get_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<Page>, ApiError> {
    if let Some(row) = pages::by_slug(&state.db, &slug).await? {
        return Ok(Json(present(row, false)));
    }
    let row = pages::by_old_slug(&state.db, &slug)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(present(row, true)))
}

/// Every page, for admins.
#[utoipa::path(
    get,
    path = "/api/v1/admin/pages",
    tag = "admin",
    responses((status = OK, body = Vec<Page>), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn list_pages(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<Page>>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let rows = pages::all(&state.db).await?;
    Ok(Json(rows.into_iter().map(|r| present(r, false)).collect()))
}

fn titles(input: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, ApiError> {
    let titles = clean_texts(input, MAX_TITLE, "titles").map_err(ApiError::Invalid)?;
    if titles.is_empty() {
        return Err(ApiError::Invalid("titles: give the page a title".into()));
    }
    Ok(titles)
}

fn bodies(input: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, ApiError> {
    clean_texts(input, MAX_BODY, "bodies").map_err(ApiError::Invalid)
}

fn slug(input: &str) -> Result<String, ApiError> {
    leafshutter_core::slug::Slug::parse(input.trim())
        .map(|s| s.as_str().to_owned())
        .map_err(|_| {
            ApiError::Invalid(
                "slug: use lower-case letters, digits and single hyphens, such as legal-notice"
                    .into(),
            )
        })
}

fn taken(error: sqlx::Error) -> ApiError {
    match &error {
        sqlx::Error::Database(e) if e.is_unique_violation() => {
            ApiError::Conflict("slug: another page has this slug".into())
        }
        _ => error.into(),
    }
}

async fn one(state: &AppState, slug: &str) -> Result<Page, ApiError> {
    pages::by_slug(&state.db, slug)
        .await?
        .map(|r| present(r, false))
        .ok_or(ApiError::NotFound)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewPage {
    /// Title per UI language; at least one.
    pub titles: BTreeMap<String, String>,
    /// Markdown per UI language.
    #[serde(default)]
    pub bodies: BTreeMap<String, String>,
    /// Without it, one is made from the English title.
    pub slug: Option<String>,
}

/// Creates a page.
#[utoipa::path(
    post,
    path = "/api/v1/admin/pages",
    tag = "admin",
    request_body = NewPage,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = CREATED, body = Page),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "The slug is taken"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    )
)]
pub async fn create_page(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<NewPage>,
) -> Result<(StatusCode, Json<Page>), ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let titles = titles(&body.titles)?;
    let bodies = bodies(&body.bodies)?;
    let slug = match body
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => slug(s)?,
        None => {
            let title = titles
                .get("en")
                .or_else(|| titles.values().next())
                .cloned()
                .unwrap_or_default();
            pages::unique_slug(&state.db, &title).await?
        }
    };
    let mut tx = state.db.begin().await?;
    pages::create(&mut tx, &slug, &titles, &bodies)
        .await
        .map_err(taken)?;
    tx.commit().await?;
    tracing::info!(slug, by = %user.user_id, "page created");
    Ok((StatusCode::CREATED, Json(one(&state, &slug).await?)))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct PageChanges {
    pub titles: Option<BTreeMap<String, String>>,
    pub bodies: Option<BTreeMap<String, String>>,
    /// A new slug; the old address redirects to the new one.
    pub slug: Option<String>,
}

/// Changes a page's titles, texts or slug.
#[utoipa::path(
    patch,
    path = "/api/v1/admin/pages/{slug}",
    tag = "admin",
    request_body = PageChanges,
    params(("slug" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = Page),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "The slug is taken"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
    )
)]
pub async fn update_page(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(current): Path<String>,
    Json(body): Json<PageChanges>,
) -> Result<Json<Page>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let titles = body.titles.as_ref().map(titles).transpose()?;
    let bodies = body.bodies.as_ref().map(bodies).transpose()?;
    let new_slug = body.slug.as_deref().map(slug).transpose()?;
    let mut tx = state.db.begin().await?;
    let row = pages::by_slug(&mut *tx, &current)
        .await?
        .ok_or(ApiError::NotFound)?;
    pages::update(
        &mut tx,
        &row,
        new_slug.as_deref(),
        titles.as_ref(),
        bodies.as_ref(),
    )
    .await
    .map_err(taken)?;
    tx.commit().await?;
    let slug = new_slug.unwrap_or(row.slug);
    tracing::info!(slug, by = %user.user_id, "page changed");
    Ok(Json(one(&state, &slug).await?))
}

/// Deletes a page and the redirects to it. Links to it then lead to the
/// "not found" page.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/pages/{slug}",
    tag = "admin",
    params(("slug" = String, Path), ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = ErrorBody), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn delete_page(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    if !pages::delete(&state.db, &slug).await? {
        return Err(ApiError::NotFound);
    }
    tracing::info!(slug, by = %user.user_id, "page deleted");
    Ok(StatusCode::NO_CONTENT)
}
