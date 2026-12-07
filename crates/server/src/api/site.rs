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
    /// Palette and fonts.
    pub theme: SiteTheme,
    /// Banner, tiles, grid, pagination and colour mode.
    pub layout: settings::Layout,
    /// Search engines may index the overview (the site's default allows
    /// them, and at least one engine is allowed).
    pub indexable: bool,
    /// robots.txt asks AI crawlers to stay away.
    pub block_ai_crawlers: bool,
    /// Visitors see view counts, so the start page may list albums by how
    /// often they were viewed.
    pub most_viewed: bool,
    /// Maintenance mode is on: visitors see the maintenance page (#106).
    pub maintenance: bool,
    /// The maintenance page's message per language; empty for the standard
    /// text.
    pub maintenance_message: BTreeMap<String, String>,
    /// HTML snippets, custom JavaScript and the other servers they may load
    /// from, for public pages only (#82). The script is left out while
    /// custom JavaScript is off.
    pub custom_code: settings::CustomCode,
}

/// The site's name, logo, icons, texts and links, for every page. Changes
/// take effect on the next page view.
#[utoipa::path(
    get,
    path = "/api/v1/site",
    tag = "site",
    responses((status = OK, body = SiteInfo)),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn site_info(State(state): State<AppState>) -> Result<Json<SiteInfo>, ApiError> {
    // Every page asks for this: one query for all settings.
    let s = state.settings.snapshot().await?;
    let assets = branding::ready(&state.db).await?;
    Ok(Json(SiteInfo {
        name: s.get(&settings::SITE_NAME),
        subtitle: s.get(&settings::SITE_SUBTITLE),
        language: s.get(&settings::SITE_LANGUAGE),
        logo: assets
            .logo
            .map(|(url, width, height)| SiteLogo { url, width, height }),
        icons: assets.icons,
        copyright_notice: s.get(&settings::COPYRIGHT_NOTICE),
        copyright_url: s.get(&settings::COPYRIGHT_URL),
        intro: s.get(&settings::SITE_INTRO),
        header_links: s.get(&settings::HEADER_LINKS),
        footer_links: s.get(&settings::FOOTER_LINKS),
        legal_notice_url: s.get(&settings::LEGAL_NOTICE_URL),
        privacy_url: s.get(&settings::PRIVACY_URL),
        theme: theme(&state, &s).await?,
        layout: s.get(&settings::SITE_LAYOUT),
        indexable: s.get(&settings::SEARCH_ENGINES_DEFAULT)
            && (s.get(&settings::SEARCH_ENGINE_GOOGLE) || s.get(&settings::SEARCH_ENGINE_BING)),
        block_ai_crawlers: s.get(&settings::BLOCK_AI_CRAWLERS),
        most_viewed: s.get(&settings::COUNTS_PUBLIC_VIEWS),
        maintenance: s.get(&settings::MAINTENANCE),
        maintenance_message: s.get(&settings::MAINTENANCE_MESSAGE),
        custom_code: {
            let mut code = s.get(&settings::CUSTOM_CODE);
            if !code.script_enabled {
                code.script.clear();
            }
            code
        },
    }))
}

/// A page in the sitemap.
#[derive(Debug, Serialize, ToSchema)]
pub struct SitemapAlbum {
    pub slug: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: time::OffsetDateTime,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Sitemap {
    /// The overview is listed.
    pub overview: bool,
    /// Albums search engines may index: public, without a password,
    /// allowed by their own choice or the site's default.
    pub albums: Vec<SitemapAlbum>,
}

/// What `sitemap.xml` lists: only pages search engines may index.
#[utoipa::path(
    get,
    path = "/api/v1/sitemap",
    tag = "site",
    responses((status = OK, body = Sitemap))
)]
pub async fn sitemap(State(state): State<AppState>) -> Result<Json<Sitemap>, ApiError> {
    let site_default = state
        .settings
        .get(&settings::SEARCH_ENGINES_DEFAULT)
        .await?;
    if crate::crawlers::enabled(&state.settings).await?.is_empty() {
        return Ok(Json(Sitemap {
            overview: false,
            albums: vec![],
        }));
    }
    // The rule of crate::crawlers::indexable, as a query.
    let albums = sqlx::query_as!(
        SitemapAlbum,
        "SELECT slug, updated_at FROM albums
         WHERE effective_visibility = 'public' AND NOT effective_locked AND NOT effective_trashed
           AND coalesce(search_engines, $1)
         ORDER BY updated_at DESC
         LIMIT 50000",
        site_default
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(Sitemap {
        overview: site_default,
        albums,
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

// --- Theme and fonts -------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct UploadedFont {
    pub id: uuid::Uuid,
    /// The name the admin gave it.
    pub name: String,
    pub url: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SiteTheme {
    /// `darkroom`, `paper`, `slate`, `forest` or `custom`.
    pub palette: String,
    /// The custom palette's colours, used when `palette` is `custom`.
    pub custom_palette: settings::CustomPalette,
    pub fonts: settings::ThemeFonts,
    pub uploaded_fonts: Vec<UploadedFont>,
}

pub(super) async fn theme(state: &AppState, s: &settings::Snapshot) -> Result<SiteTheme, ApiError> {
    let uploaded_fonts = sqlx::query!("SELECT id, name FROM site_fonts ORDER BY created_at")
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .map(|f| UploadedFont {
            url: font_url(f.id),
            id: f.id,
            name: f.name,
        })
        .collect();
    Ok(SiteTheme {
        palette: s.get(&settings::THEME_PALETTE),
        custom_palette: s.get(&settings::THEME_CUSTOM_PALETTE),
        fonts: s.get(&settings::THEME_FONTS),
        uploaded_fonts,
    })
}

fn font_url(id: uuid::Uuid) -> String {
    format!("/media/site/fonts/{}.woff2", id.simple())
}

/// Largest font upload, in bytes.
const MAX_FONT: usize = 2 * 1024 * 1024;

#[derive(Debug, serde::Deserialize, utoipa::IntoParams)]
pub struct FontQuery {
    /// The name shown in the admin area, for example "Studio Sans".
    pub name: String,
}

/// Uploads a font as the raw request body: WOFF2, at most 2 MB. It is
/// served by this instance; visitors' browsers never fetch fonts elsewhere.
#[utoipa::path(
    post,
    path = "/api/v1/admin/fonts",
    tag = "site",
    params(FontQuery, ("X-CSRF-Token" = String, Header)),
    request_body(content = Vec<u8>, content_type = "font/woff2"),
    responses(
        (status = CREATED, body = UploadedFont),
        (status = FORBIDDEN, body = ErrorBody),
        (status = PAYLOAD_TOO_LARGE, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "Not a WOFF2 font, or no name"),
    )
)]
pub async fn upload_font(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    axum::extract::Query(query): axum::extract::Query<FontQuery>,
    body: Body,
) -> Result<(StatusCode, Json<UploadedFont>), ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let name = query.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(ApiError::Invalid(
            "give the font a name of up to 60 characters".into(),
        ));
    }
    let bytes = axum::body::to_bytes(body, MAX_FONT)
        .await
        .map_err(|_| ApiError::TooLarge("the font is larger than 2 MB".into()))?;
    // Every WOFF2 file starts with this signature.
    if !bytes.starts_with(b"wOF2") {
        return Err(ApiError::Invalid("upload the font as WOFF2".into()));
    }
    let staged = tempfile::NamedTempFile::new().map_err(anyhow::Error::from)?;
    std::fs::write(staged.path(), &bytes).map_err(anyhow::Error::from)?;
    let relative = crate::storage::Storage::random_path("woff2");
    state
        .storage
        .put(staged.path(), &relative)
        .map_err(anyhow::Error::from)?;
    let id = crate::db::new_id();
    sqlx::query!(
        "INSERT INTO site_fonts (id, name, storage_path, byte_size) VALUES ($1, $2, $3, $4)",
        id,
        name,
        relative,
        i32::try_from(bytes.len()).unwrap_or(i32::MAX),
    )
    .execute(&state.db)
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(UploadedFont {
            url: font_url(id),
            id,
            name,
        }),
    ))
}

/// Deletes an uploaded font. Refused while the site uses it.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/fonts/{id}",
    tag = "site",
    params(("id" = uuid::Uuid, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = FORBIDDEN, body = ErrorBody),
        (status = NOT_FOUND, body = ErrorBody),
        (status = CONFLICT, body = ErrorBody, description = "The site uses this font"),
    )
)]
pub async fn delete_font(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<uuid::Uuid>,
) -> Result<StatusCode, ApiError> {
    user.permit(InstanceAction::ManageSettings)?;
    let fonts = state.settings.get(&settings::THEME_FONTS).await?;
    let reference = format!("upload:{id}");
    if fonts.heading == reference || fonts.text == reference {
        return Err(ApiError::Conflict(
            "the site uses this font; choose another one first".into(),
        ));
    }
    let path: Option<String> = sqlx::query_scalar!(
        "DELETE FROM site_fonts WHERE id = $1 RETURNING storage_path",
        id
    )
    .fetch_optional(&state.db)
    .await?;
    let path = path.ok_or(ApiError::NotFound)?;
    state.storage.delete(&path).map_err(anyhow::Error::from)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /media/site/fonts/{id}.woff2`: an uploaded font.
pub async fn serve_font(
    State(state): State<AppState>,
    Path(file): Path<String>,
) -> axum::response::Response {
    use axum::http::{HeaderValue, header};
    use axum::response::IntoResponse;
    let Some(id) = file
        .strip_suffix(".woff2")
        .and_then(|id| uuid::Uuid::try_parse(id).ok())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path: Option<String> =
        sqlx::query_scalar!("SELECT storage_path FROM site_fonts WHERE id = $1", id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    let Some(bytes) = (match path.and_then(|p| state.storage.path(&p).ok()) {
        Some(full) => tokio::fs::read(full).await.ok(),
        None => None,
    }) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut response = (StatusCode::OK, Body::from(bytes)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("font/woff2"));
    // The address names the file for good: a new upload gets a new one.
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}
