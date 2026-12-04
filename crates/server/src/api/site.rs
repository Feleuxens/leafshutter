//! The site's identity for every page, and the admin's logo and favicon
//! uploads.

use std::collections::BTreeMap;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use leafshutter_core::permissions::InstanceAction;
use serde::Serialize;
use utoipa::ToSchema;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;
use crate::branding::{self, Kind};
use crate::settings::{self, Intro, SiteLink};

#[derive(Debug, Serialize, ToSchema)]
pub struct SiteLogo {
    pub url: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SiteInfo {
    pub name: String,
    pub subtitle: String,
    /// The default language: `en` or `de`.
    pub language: String,
    /// An uploaded logo; without one, the name is the logo.
    pub logo: Option<SiteLogo>,
    /// Favicon and touch icons by size in pixels; empty for the default icon.
    pub icons: BTreeMap<u32, String>,
    /// The footer's copyright line, and the fallback for photos without one.
    pub copyright_notice: String,
    /// Where downloaded files point for licensing; empty means the site.
    pub copyright_url: String,
    /// The start page's intro per language.
    pub intro: BTreeMap<String, Intro>,
    pub header_links: Vec<SiteLink>,
    pub footer_links: Vec<SiteLink>,
    pub legal_notice_url: String,
    pub privacy_url: String,
}

/// The site's name, logo, icons, texts and links, for every page. Changes
/// take effect on the next page view.
#[utoipa::path(
    get,
    path = "/api/v1/site",
    tag = "site",
    responses((status = OK, body = SiteInfo))
)]
pub async fn site_info(State(state): State<AppState>) -> Result<Json<SiteInfo>, ApiError> {
    let s = &state.settings;
    let assets = branding::ready(&state.db).await?;
    Ok(Json(SiteInfo {
        name: s.get(&settings::SITE_NAME).await?,
        subtitle: s.get(&settings::SITE_SUBTITLE).await?,
        language: s.get(&settings::SITE_LANGUAGE).await?,
        logo: assets
            .logo
            .map(|(url, width, height)| SiteLogo { url, width, height }),
        icons: assets.icons,
        copyright_notice: s.get(&settings::COPYRIGHT_NOTICE).await?,
        copyright_url: s.get(&settings::COPYRIGHT_URL).await?,
        intro: s.get(&settings::SITE_INTRO).await?,
        header_links: s.get(&settings::HEADER_LINKS).await?,
        footer_links: s.get(&settings::FOOTER_LINKS).await?,
        legal_notice_url: s.get(&settings::LEGAL_NOTICE_URL).await?,
        privacy_url: s.get(&settings::PRIVACY_URL).await?,
    }))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BrandingAsset {
    /// `logo` or `favicon`.
    pub kind: String,
    /// `processing`, `ready` or `failed`.
    pub status: String,
    /// Why processing failed.
    pub error: Option<String>,
}

/// The state of the uploaded logo and favicon.
#[utoipa::path(
    get,
    path = "/api/v1/admin/branding",
    tag = "site",
    responses((status = OK, body = Vec<BrandingAsset>), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn branding_status(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<BrandingAsset>>, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let rows = sqlx::query_as!(
        BrandingAsset,
        "SELECT kind, status, error FROM site_assets ORDER BY kind"
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

fn kind(value: &str) -> Result<Kind, ApiError> {
    Kind::parse(value).ok_or(ApiError::NotFound)
}

/// Uploads a new logo (PNG, WebP or SVG) or favicon (PNG or WebP), at most
/// 5 MB, as the raw request body. The worker processes it; until then the
/// old one stays.
#[utoipa::path(
    put,
    path = "/api/v1/admin/branding/{kind}",
    tag = "site",
    params(("kind" = String, Path, description = "`logo` or `favicon`"), ("X-CSRF-Token" = String, Header)),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = ACCEPTED),
        (status = FORBIDDEN, body = ErrorBody),
        (status = PAYLOAD_TOO_LARGE, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "Not a file type the asset accepts"),
    )
)]
pub async fn upload_branding(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(which): Path<String>,
    body: Body,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let kind = kind(&which)?;
    let bytes = axum::body::to_bytes(body, branding::MAX_UPLOAD)
        .await
        .map_err(|_| ApiError::TooLarge("the file is larger than 5 MB".into()))?;
    if let Err(message) = branding::recognize(kind, &bytes[..bytes.len().min(8192)]) {
        return Err(ApiError::Invalid(message.into()));
    }
    branding::accept(&state, kind, &bytes)
        .await
        .map_err(ApiError::from)?;
    Ok(StatusCode::ACCEPTED)
}

/// Removes the logo or favicon; the site goes back to its default.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/branding/{kind}",
    tag = "site",
    params(("kind" = String, Path, description = "`logo` or `favicon`"), ("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = FORBIDDEN, body = ErrorBody))
)]
pub async fn remove_branding(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(which): Path<String>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    branding::remove(&state, kind(&which)?)
        .await
        .map_err(ApiError::from)?;
    Ok(StatusCode::NO_CONTENT)
}
