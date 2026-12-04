//! One photo or video in an album, as visitors see it: the photo view (#62).
//!
//! Metadata comes only through `db::metadata::visible`, which applies the
//! allowlist (see `docs/privacy-security.md#metadata`). Capture date and time
//! are shown only when the allowlist shows them.

use axum::Json;
use axum::extract::{Path, Query, State};
use leafshutter_core::ids::ShortId;
use leafshutter_core::metadata::{MetadataField, MetadataPolicy, VisibleMetadata};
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
    pub image: Option<Image>,
    /// Position in the album, from 1.
    pub position: i64,
    pub total: i64,
    /// Short IDs of the neighbours in the album's order.
    pub previous: Option<String>,
    pub next: Option<String>,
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
    )
)]
pub async fn get_photo(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Path((id, item)): Path<(String, String)>,
    Query(query): Query<AlbumQuery>,
) -> Result<Json<Photo>, ApiError> {
    ShortId::parse(&item).map_err(|_| ApiError::NotFound)?;
    let album = open_album(&state, user.as_ref(), &id, query.secret.as_deref()).await?;

    // The album's order, as the grid shows it to this visitor.
    let order: Vec<(Uuid, String)> = sqlx::query!(
        r#"SELECT m.id, m.short_id
           FROM media_items m
           WHERE m.album_id = $1 AND m.trashed_at IS NULL AND ($2 OR m.processed_at IS NOT NULL)
           ORDER BY
               CASE WHEN $3 = 'manual' THEN m.manual_sort_key END ASC NULLS LAST,
               CASE WHEN $3 = 'capture_desc' THEN m.captured_at END DESC NULLS LAST,
               CASE WHEN $3 = 'capture_desc' THEN m.original_filename END DESC,
               m.captured_at ASC NULLS LAST, m.original_filename, m.created_at, m.id"#,
        album.row.id,
        album.can_edit,
        album.row.sort_order,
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
        r#"SELECT kind, title, description, alt_text, captured_at, capture_offset_minutes,
                  copyright_creator, copyright_notice, copyright_usage_terms
           FROM media_items WHERE id = $1"#,
        item_id
    )
    .fetch_one(&state.db)
    .await?;

    // Album metadata policies come later; until then, the default allowlist.
    let policy = MetadataPolicy::default();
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
    let image = crate::media::images::for_items(&state.db, &[item_id])
        .await?
        .remove(&item_id);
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
        copyright: Copyright {
            creator: row.copyright_creator,
            notice: match row.copyright_notice.filter(|n| !n.trim().is_empty()) {
                Some(notice) => Some(notice),
                // The site's notice is the fallback for photos without one.
                None => Some(
                    state
                        .settings
                        .get(&crate::settings::COPYRIGHT_NOTICE)
                        .await?,
                )
                .filter(|n| !n.trim().is_empty()),
            },
            usage_terms: row.copyright_usage_terms,
        },
        image,
        position: i64::try_from(index).unwrap_or(0) + 1,
        total: i64::try_from(order.len()).unwrap_or(0),
        previous: index
            .checked_sub(1)
            .and_then(|i| order.get(i))
            .map(|(_, s)| s.clone()),
        next: order.get(index + 1).map(|(_, s)| s.clone()),
    }))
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
