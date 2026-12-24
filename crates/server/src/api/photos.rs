//! One photo or video in an album, as visitors see it: the photo view (#62).
//!
//! Metadata comes only through `db::metadata::visible`, which applies the
//! album's allowlist (see `docs/privacy-security.md#metadata`). Capture date
//! and time are shown only when the allowlist shows them.

use axum::Json;
use axum::extract::{Path, Query, State};
use leafshutter_core::ids::ShortId;
use leafshutter_core::metadata::{MetadataField, VisibleMetadata};
use serde::Serialize;
use time::{OffsetDateTime, UtcOffset};
use utoipa::ToSchema;
use uuid::Uuid;

use super::AppState;
use super::albums::{AlbumQuery, open_album};
use super::error::{ApiError, ErrorBody};
use crate::auth::MaybeUser;
use crate::media::images::Image;

/// Metadata a visitor may see. Every field the album's policy hides is null.
#[derive(Debug, Serialize, ToSchema)]
pub struct PhotoMetadata {
    pub camera: Option<String>,
    pub lens: Option<String>,
    /// f-number, for example 2.8.
    pub aperture: Option<f64>,
    /// Exposure time in seconds, for example 0.004.
    pub exposure_seconds: Option<f64>,
    pub iso: Option<u32>,
    pub focal_length_mm: Option<f64>,
    /// Shown only when the policy allows the GPS position.
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub camera_serial: Option<String>,
    pub lens_serial: Option<String>,
    pub software: Option<String>,
}

impl From<VisibleMetadata> for PhotoMetadata {
    fn from(v: VisibleMetadata) -> Self {
        Self {
            camera: v.camera,
            lens: v.lens,
            aperture: v.aperture,
            exposure_seconds: v.exposure_seconds,
            iso: v.iso,
            focal_length_mm: v.focal_length_mm,
            latitude: v.gps.map(|g| g.latitude),
            longitude: v.gps.map(|g| g.longitude),
            camera_serial: v.camera_serial,
            lens_serial: v.lens_serial,
            software: v.software,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Copyright {
    pub creator: Option<String>,
    pub notice: Option<String>,
    pub usage_terms: Option<String>,
}

/// A photo's effective category, with its names for the visitor's language.
#[derive(Debug, Serialize, ToSchema)]
pub struct PhotoCategory {
    /// The category page is `/c/{slug}`.
    pub slug: String,
    pub names: std::collections::BTreeMap<String, String>,
}

/// A video's HLS stream.
#[derive(Debug, Serialize, ToSchema)]
pub struct VideoStream {
    /// The master playlist; its renditions and segments are relative to it.
    pub playlist: String,
    /// The playlist offers HDR renditions too, which players choose on HDR
    /// displays (#51). Only while HDR delivery is on for the site and the
    /// video.
    pub hdr: bool,
    /// Size of the largest rendition, as shown (upright).
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Photo {
    /// Short ID used in API paths and page URLs.
    pub id: String,
    /// `image` or `video`.
    pub kind: String,
    pub title: String,
    pub description: String,
    /// The text for screen readers: alt text, otherwise title, otherwise empty.
    pub alt: String,
    /// Local capture date where it was taken, `YYYY-MM-DD`, when shown.
    pub captured_date: Option<String>,
    /// Local capture time, `HH:MM`, when shown.
    pub captured_time: Option<String>,
    pub metadata: PhotoMetadata,
    pub copyright: Copyright,
    /// Videos: length in milliseconds.
    pub duration_ms: Option<i32>,
    /// Its own category, otherwise its album's.
    pub category: Option<PhotoCategory>,
    /// Its tags: editors' first, then camera and lens where the album's
    /// metadata policy shows them.
    pub tags: Vec<super::tags::Tag>,
    /// What visitors may download, as the album allows; empty for none.
    pub downloads: Vec<crate::media::downloads::Offer>,
    /// The photo in full resolution, to load on request: only for large
    /// photos in albums that allow full-resolution downloads.
    pub full_resolution: Option<crate::media::images::FullImage>,
    /// Videos, once encoded: the HLS stream.
    pub video: Option<VideoStream>,
    /// For videos, the poster frame.
    pub image: Option<Image>,
    /// Position in the album, from 1.
    pub position: i64,
    pub total: i64,
    /// Short IDs of the neighbours in the album's order.
    pub previous: Option<String>,
    pub next: Option<String>,
    /// Its counts, all time, as far as visitors see them; null when the
    /// album shows none.
    pub counts: Option<super::counts::PublicCounts>,
}

/// One photo or video of an album, with the metadata the album shows and its
/// neighbours. Answers 404 when the visitor may not open the album, or the
/// item isn't (or no longer) in it.
#[utoipa::path(
    get,
    path = "/api/v1/albums/{id}/media/{item}",
    tag = "albums",
    params(("id" = String, Path), ("item" = String, Path), AlbumQuery),
    responses(
        (status = OK, body = Photo),
        (status = NOT_FOUND, body = ErrorBody),
        (status = UNAUTHORIZED, body = ErrorBody, description = "The album needs a password"),
    ),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn get_photo(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    crate::auth::ClientIp(ip): crate::auth::ClientIp,
    Path((id, item)): Path<(String, String)>,
    Query(query): Query<AlbumQuery>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Photo>, ApiError> {
    ShortId::parse(&item).map_err(|_| ApiError::NotFound)?;
    let visit = crate::unlocks::Visit::from_headers(&headers);
    let album = open_album(&state, user.as_ref(), &visit, &id, query.secret.as_deref()).await?;
    if !crate::check::passed_as(&state, &headers, user.is_some()).await? {
        let error = check_required(&state, &album, &item).await?;
        state
            .counters
            .record_check_asked(ip, crate::counters::user_agent(&headers));
        return Err(error);
    }

    // The album's order, as the grid shows it to this visitor.
    let order: Vec<(Uuid, String)> = sqlx::query!(
        r#"SELECT m.id, m.short_id
           FROM media_items m JOIN media_item_order o ON o.item_id = m.id AND o.album_id = $1
           WHERE m.album_id = $1 AND ($2 OR m.processed_at IS NOT NULL)
             -- Hidden after a removal request: for the album's owner and admins.
             AND ($3 OR m.hidden_at IS NULL)
           ORDER BY o.position"#,
        album.row.id,
        album.can_manage_media,
        album.can_edit,
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| (r.id, r.short_id))
    .collect();
    let index = order
        .iter()
        .position(|(_, short)| *short == item)
        .ok_or(ApiError::NotFound)?;
    let item_id = order[index].0;

    let row = sqlx::query!(
        r#"SELECT kind, title, description, alt_text, captured_at, capture_offset_minutes, duration_ms,
                  media_key, version, hdr_enabled
           FROM media_items WHERE id = $1"#,
        item_id
    )
    .fetch_one(&state.db)
    .await?;

    // The album's policy: its own, its nearest ancestor's, or the site's.
    let policy = album.row.metadata_policy(&state.metadata_default().await?);
    let metadata = crate::db::metadata::visible(&state.db, item_id, &policy)
        .await?
        .unwrap_or_default();
    let local = row
        .captured_at
        .map(|at| local_time(at, row.capture_offset_minutes));
    let captured_date = local
        .filter(|_| policy.shows(MetadataField::CaptureDate))
        .map(|t| format!("{:04}-{:02}-{:02}", t.year(), u8::from(t.month()), t.day()));
    let captured_time = local
        .filter(|_| policy.shows(MetadataField::CaptureTime))
        .map(|t| format!("{:02}:{:02}", t.hour(), t.minute()));
    let image = crate::media::images::for_items(&state.db, &[item_id], state.hdr_delivery().await?)
        .await?
        .remove(&item_id);
    let downloads =
        crate::media::downloads::offers(&state.db, item_id, &album.row.downloads).await?;
    // Whoever can view the file can save it: only where full-resolution
    // downloads are allowed anyway.
    let full_resolution = if album.row.downloads == "full" {
        crate::media::images::full_resolution(&state.db, item_id, state.hdr_delivery().await?)
            .await?
    } else {
        None
    };
    let automatic = state.settings.get(&crate::settings::AUTOMATIC_TAGS).await?;
    let tags = crate::tags::visible_on_item(&state.db, item_id, &policy, automatic)
        .await?
        .iter()
        .map(Into::into)
        .collect();
    let category = sqlx::query!(
        r#"SELECT c.slug, c.names FROM media_items m JOIN albums a ON a.id = m.album_id
           JOIN categories c ON c.id = coalesce(m.category_id, CASE WHEN m.category_none THEN NULL ELSE a.default_category_id END)
           WHERE m.id = $1"#,
        item_id
    )
    .fetch_optional(&state.db)
    .await?
    .map(|c| PhotoCategory {
        slug: c.slug,
        names: serde_json::from_value(c.names).unwrap_or_default(),
    });
    // The newest complete rendition set of the current version, with its
    // HDR renditions while HDR delivery is on.
    let hdr_delivery = row.hdr_enabled && state.hdr_delivery().await?;
    let video = sqlx::query!(
        r#"SELECT f.generation, f.width AS "width!", f.height AS "height!",
                  EXISTS (SELECT 1 FROM media_files h
                          WHERE h.item_id = f.item_id AND h.item_version = f.item_version
                            AND h.generation = f.generation AND h.name = 'master-hdr.m3u8')
                  AS "hdr!"
           FROM media_files f
           WHERE f.item_id = $1 AND f.item_version = $2 AND f.name = 'master.m3u8'
             AND f.width IS NOT NULL AND f.height IS NOT NULL
           ORDER BY f.generation DESC LIMIT 1"#,
        item_id,
        row.version,
    )
    .fetch_optional(&state.db)
    .await?
    .filter(|_| row.kind == "video")
    .map(|set| {
        let hdr = set.hdr && hdr_delivery;
        VideoStream {
            playlist: crate::media::hls::url(&row.media_key, row.version, set.generation, hdr),
            hdr,
            width: set.width,
            height: set.height,
        }
    });
    let alt = if row.alt_text.trim().is_empty() {
        row.title.clone()
    } else {
        row.alt_text
    };

    Ok(Json(Photo {
        id: item,
        kind: row.kind,
        title: row.title,
        description: row.description,
        alt,
        captured_date,
        captured_time,
        metadata: metadata.into(),
        // The same values the photo's files carry: photo, album, site.
        copyright: {
            let c = crate::media::copyright::for_item(&state.db, &state.settings, None, item_id)
                .await?;
            Copyright {
                creator: c.creator,
                notice: c.notice,
                usage_terms: c.usage_terms,
            }
        },
        duration_ms: row.duration_ms,
        category,
        tags,
        downloads,
        full_resolution,
        video,
        image,
        position: i64::try_from(index).unwrap_or(0) + 1,
        total: i64::try_from(order.len()).unwrap_or(0),
        previous: index
            .checked_sub(1)
            .and_then(|i| order.get(i))
            .map(|(_, s)| s.clone()),
        next: order.get(index + 1).map(|(_, s)| s.clone()),
        counts: super::counts::public_counts(
            &state,
            &album.row,
            crate::counters::Target::Item(item_id),
        )
        .await?,
    }))
}

/// How long a download request waits for its file before answering
/// `ready: false`, and how often it looks meanwhile.
pub const DOWNLOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(4);
const DOWNLOAD_CHECK: std::time::Duration = std::time::Duration::from_millis(100);

/// Whether a download is ready, with its address.
#[derive(Debug, Serialize, ToSchema)]
pub struct DownloadState {
    /// The file is made; `url` loads it.
    pub ready: bool,
    pub url: Option<String>,
    /// The file can't be made, for example because it would lose HDR data.
    /// Asking again gives the same answer until an admin tries again.
    pub failed: bool,
}

/// Asks for a download. Files are made on the first request, in the
/// background. The answer waits up to a few seconds for the file; while it
/// isn't made, the answer is `ready: false`: ask again right away.
/// `failed: true` means it won't be ready; stop asking.
#[utoipa::path(
    get,
    path = "/api/v1/albums/{id}/media/{item}/downloads/{kind}",
    tag = "albums",
    params(("id" = String, Path), ("item" = String, Path), ("kind" = crate::media::downloads::Kind, Path), AlbumQuery),
    responses(
        (status = OK, body = DownloadState),
        (status = NOT_FOUND, body = ErrorBody, description = "No such photo, or the album doesn't offer this download"),
        (status = FORBIDDEN, body = ErrorBody, description = "The bot check comes first"),
        (status = TOO_MANY_REQUESTS, body = ErrorBody),
    ),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn request_download(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    crate::auth::ClientIp(ip): crate::auth::ClientIp,
    Path((id, item, kind)): Path<(String, String, String)>,
    Query(query): Query<AlbumQuery>,
    headers: axum::http::HeaderMap,
) -> Result<Json<DownloadState>, ApiError> {
    use crate::media::downloads::{self as dl, Kind};
    ShortId::parse(&item).map_err(|_| ApiError::NotFound)?;
    let kind = Kind::parse(&kind).ok_or(ApiError::NotFound)?;
    let visit = crate::unlocks::Visit::from_headers(&headers);
    let album = open_album(&state, user.as_ref(), &visit, &id, query.secret.as_deref()).await?;
    if !crate::check::passed_as(&state, &headers, user.is_some()).await? {
        return Err(ApiError::CheckRequired(None));
    }
    let row = sqlx::query!(
        "SELECT id, media_key, version, generation FROM media_items
         WHERE short_id = $1 AND album_id = $2 AND trashed_at IS NULL AND processed_at IS NOT NULL
           AND hidden_at IS NULL",
        item,
        album.row.id
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    let offered = dl::offers(&state.db, row.id, &album.row.downloads).await?;
    if !offered.iter().any(|o| o.kind == kind) {
        return Err(ApiError::NotFound);
    }
    state
        .limits
        .hit(&state, crate::limits::Bucket::Downloads, ip)
        .await?;
    let policy = album.row.metadata_policy(&state.metadata_default().await?);
    let key = dl::key_for(kind, &policy);
    // Most files are made within a few seconds: wait for them here, so the
    // download starts as soon as the file exists, without the browser
    // polling (and spending the visitor's download allowance).
    let deadline = tokio::time::Instant::now() + state.download_wait;
    loop {
        if dl::ready(&state.db, row.id, kind, &key).await?.is_some() {
            return Ok(Json(DownloadState {
                ready: true,
                url: Some(format!(
                    "/media/{}/{}-{}/download/{}",
                    row.media_key,
                    row.version,
                    row.generation,
                    kind.as_str()
                )),
                failed: false,
            }));
        }
        let requested = dl::request(&state.db, row.id, kind, &policy).await?;
        if requested == dl::Requested::Failed || tokio::time::Instant::now() >= deadline {
            return Ok(Json(DownloadState {
                ready: false,
                url: None,
                failed: requested == dl::Requested::Failed,
            }));
        }
        tokio::time::sleep(DOWNLOAD_CHECK).await;
    }
}

/// `check_required` with the photo's link preview: its title (or the
/// album's) and preview image. Only for photos in the album; private albums
/// get none.
async fn check_required(
    state: &AppState,
    album: &super::albums::Opened,
    item: &str,
) -> Result<ApiError, ApiError> {
    if album.effective.visibility == leafshutter_core::visibility::Visibility::Private {
        return Ok(ApiError::CheckRequired(None));
    }
    let row = sqlx::query!(
        "SELECT id, title, description FROM media_items
         WHERE short_id = $1 AND album_id = $2 AND trashed_at IS NULL AND processed_at IS NOT NULL
           AND hidden_at IS NULL",
        item,
        album.row.id
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    let image = crate::media::images::for_items(&state.db, &[row.id], state.hdr_delivery().await?)
        .await?
        .remove(&row.id)
        .and_then(|i| i.preview);
    Ok(ApiError::CheckRequired(Some(Box::new(
        super::error::CheckPreview {
            title: if row.title.is_empty() {
                album.row.title.clone()
            } else {
                row.title
            },
            description: if row.description.is_empty() {
                album.row.title.clone()
            } else {
                row.description
            },
            image,
        },
    ))))
}

/// The wall-clock time where the photo was taken.
fn local_time(at: OffsetDateTime, offset_minutes: Option<i16>) -> OffsetDateTime {
    let offset = offset_minutes
        .and_then(|m| UtcOffset::from_whole_seconds(i32::from(m) * 60).ok())
        .unwrap_or(UtcOffset::UTC);
    at.to_offset(offset)
}

#[cfg(test)]
mod tests;
