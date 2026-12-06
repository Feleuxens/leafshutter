//! The newest albums for other websites (#107): a JSON feed that the web
//! app also turns into an Atom feed and the embed script.
//!
//! The feed crosses albums, so it holds public albums only
//! (`leafshutter_core::visibility::in_cross_album_lists`), and only those
//! anyone can open: no password, not in the trash. Its covers are the
//! preview size and the sizes below it, which load without the bot check.
//! Browsers on the websites in `feeds.allowed_origins` may read it from
//! scripts (CORS); nothing else about it differs for them.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use leafshutter_core::visibility::{Effective, in_cross_album_lists};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};

use super::AppState;
use super::error::ApiError;
use crate::albums::{self, parse_visibility};
use crate::media::images::Image;
use crate::settings;

/// Albums in a feed unless the request asks for another number.
const DEFAULT_LIMIT: u32 = 12;
/// The most albums a feed holds.
const MAX_LIMIT: u32 = 50;

const DATE_FORMAT: &[time::format_description::FormatItem<'static>] =
    time::macros::format_description!("[year]-[month]-[day]");

#[derive(Debug, Deserialize, IntoParams)]
pub struct FeedQuery {
    /// How many albums, 1 to 50; 12 when not given.
    pub limit: Option<u32>,
    /// Only albums with photos of this category (its slug), as on the start
    /// page. An unknown category gives an empty feed.
    pub category: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AlbumFeed {
    /// The site's name.
    pub title: String,
    /// The site's address: absolute when `LEAFSHUTTER_PUBLIC_URL` is set,
    /// otherwise `/`.
    pub url: String,
    /// Newest first, in the start page's order.
    pub albums: Vec<FeedAlbum>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FeedAlbum {
    /// The album's slug; stays the same while the album keeps its address.
    pub id: String,
    pub title: String,
    pub description: String,
    /// The album's page: absolute when `LEAFSHUTTER_PUBLIC_URL` is set,
    /// otherwise a path on the site.
    pub url: String,
    /// `YYYY-MM-DD`: the album's date, else the day it was created.
    pub date: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub photo_count: i64,
    pub video_count: i64,
    /// The cover, once it is processed.
    pub cover: Option<FeedCover>,
}

/// An album's cover, in the sizes that load without the bot check.
#[derive(Debug, Serialize, ToSchema)]
pub struct FeedCover {
    /// The preview: a JPEG, 800 px on the long edge by default.
    pub url: String,
    pub width: i32,
    pub height: i32,
    /// ThumbHash, base64: a blurred preview shown while the image loads.
    pub placeholder: Option<String>,
    /// Smaller sizes in every format, smallest first, for `srcset`.
    pub sources: Vec<FeedImage>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FeedImage {
    pub url: String,
    /// `avif`, `webp` or `jpeg`.
    pub format: String,
    /// Width in pixels.
    pub width: i32,
}

/// The newest public albums, for other websites: title, date, counts, cover
/// and link. Browsers on the websites listed in the settings
/// (`feeds.allowed_origins`) may read it from scripts. The same albums as
/// `/feed.atom`.
#[utoipa::path(
    get,
    path = "/api/v1/feeds/albums",
    tag = "site",
    params(FeedQuery),
    responses(
        (status = OK, body = AlbumFeed),
        (status = UNPROCESSABLE_ENTITY, body = super::error::ErrorBody, description = "`limit` outside 1 to 50"),
    ),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn album_feed(
    State(state): State<AppState>,
    Query(query): Query<FeedQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(ApiError::Invalid(format!(
            "limit: use a number from 1 to {MAX_LIMIT}"
        )));
    }
    let s = state.settings.snapshot().await?;
    let only = match query.category.as_deref().filter(|c| !c.is_empty()) {
        Some(slug) => Some(match crate::categories::by_slug(&state.db, slug).await? {
            Some(category) => albums::top_level_with_category(&state.db, category.id).await?,
            None => Vec::new(),
        }),
        None => None,
    };
    let rows = albums::for_feed(&state.db, only.as_deref(), i64::from(limit)).await?;
    // The query asks for exactly these; the rule from crates/core decides.
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|row| {
            let effective = Effective::<uuid::Uuid> {
                visibility: parse_visibility(&row.effective_visibility),
                secret_of: None,
                passwords: Vec::new(),
            };
            in_cross_album_lists(&effective) && !row.effective_locked && row.trashed_at.is_none()
        })
        .collect();
    let ids: Vec<_> = rows.iter().map(|r| r.id).collect();
    let mut stats = albums::stats(&state.db, &ids, s.get(&settings::HDR_DELIVERY)).await?;
    let preview_size = s.get(&settings::PREVIEW_SIZE);
    let base = state.public_url.as_deref().unwrap_or("");
    let albums = rows
        .into_iter()
        .map(|row| {
            let stats = stats.remove(&row.id);
            let date = row.event_date.unwrap_or_else(|| row.created_at.date());
            FeedAlbum {
                url: format!("{base}/a/{}", row.slug),
                id: row.slug,
                title: row.title,
                description: row.description,
                date: date.format(DATE_FORMAT).unwrap_or_default(),
                updated_at: row.updated_at,
                photo_count: stats.as_ref().map_or(0, |s| s.photo_count),
                video_count: stats.as_ref().map_or(0, |s| s.video_count),
                cover: stats
                    .and_then(|s| s.cover_image)
                    .and_then(|image| cover(image, preview_size, base)),
            }
        })
        .collect();
    let feed = AlbumFeed {
        title: s.get(&settings::SITE_NAME),
        url: if base.is_empty() {
            "/".to_owned()
        } else {
            base.to_owned()
        },
        albums,
    };
    let mut response = Json(feed).into_response();
    let out = response.headers_mut();
    // A few minutes in caches: new albums show up soon.
    out.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    out.insert(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = allowed_origin(&headers, &s.get(&settings::FEED_ORIGINS)) {
        out.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    Ok(response)
}

/// The request's `Origin`, when it is one of the allowed websites.
fn allowed_origin(headers: &HeaderMap, allowed: &[String]) -> Option<HeaderValue> {
    let origin = headers.get(header::ORIGIN)?;
    let text = origin.to_str().ok()?;
    allowed
        .iter()
        .any(|a| a.eq_ignore_ascii_case(text))
        .then(|| origin.clone())
}

/// The cover in the sizes anyone may load: the preview, and SDR sizes up to
/// the preview size. `None` without a preview.
fn cover(image: Image, preview_size: u32, base: &str) -> Option<FeedCover> {
    let preview = image.preview?;
    let height = if image.width > 0 {
        let h = i64::from(preview.width) * i64::from(image.height) / i64::from(image.width);
        i32::try_from(h).unwrap_or(preview.width)
    } else {
        preview.width
    };
    let sources = image
        .sources
        .into_iter()
        .filter(|s| !s.hdr && !crate::check::size_needs_check(&s.size, preview_size))
        .map(|s| FeedImage {
            url: format!("{base}{}", s.url),
            format: s.format,
            width: s.width,
        })
        .collect();
    Some(FeedCover {
        url: format!("{base}{}", preview.url),
        width: preview.width,
        height,
        placeholder: image.placeholder,
        sources,
    })
}

#[cfg(test)]
mod tests;
