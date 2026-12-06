//! What the web app needs to show a processed photo: its derivatives as
//! access-checked URLs, its aspect ratio and a placeholder. Built only from
//! the derivatives table; no metadata.

use std::collections::HashMap;

use base64::Engine;
use serde::Serialize;
use sqlx::PgExecutor;
use utoipa::ToSchema;
use uuid::Uuid;

use super::serve::url;

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ImageSource {
    pub url: String,
    /// The size name: the long edge in pixels, for example `1600`.
    pub size: String,
    /// `avif`, `webp` or `jpeg`.
    pub format: String,
    /// Width in pixels.
    pub width: i32,
    /// An HDR version (with a gain map): offer it only to HDR displays.
    pub hdr: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Image {
    /// Pixel size of the largest derivative; gives the aspect ratio.
    pub width: i32,
    pub height: i32,
    /// ThumbHash, base64: a blurred preview shown while the image loads.
    pub placeholder: Option<String>,
    /// Every size and format, smallest first.
    pub sources: Vec<ImageSource>,
    /// The link preview image: JPEG, 800 px on the long edge by default.
    pub preview: Option<ImageSource>,
}

/// A photo in full resolution (#112): loaded only on request.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct FullImage {
    pub width: i32,
    pub height: i32,
    /// AVIF and JPEG, and the gain-map JPEG for HDR displays.
    pub sources: Vec<ImageSource>,
    /// Size of the JPEG in bytes, so phones can show it before loading.
    pub bytes: i64,
}

/// An item's full-resolution derivative, if it has one.
pub async fn full_resolution(
    db: impl PgExecutor<'_>,
    item: Uuid,
    hdr_delivery: bool,
) -> sqlx::Result<Option<FullImage>> {
    let rows = sqlx::query!(
        r#"SELECT m.media_key, m.version, m.generation, f.format, f.width AS "width!",
                  f.height AS "height!", f.is_hdr, f.byte_size
           FROM media_items m
           JOIN media_files f ON f.item_id = m.id AND f.role = 'derivative' AND f.size = 'full'
                              AND f.item_version = m.version AND f.generation = m.generation
           WHERE m.id = $1 AND f.width IS NOT NULL AND f.height IS NOT NULL
             AND (NOT f.is_hdr OR (m.hdr_enabled AND $2))
           ORDER BY f.is_hdr, f.format"#,
        item,
        hdr_delivery,
    )
    .fetch_all(db)
    .await?;
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let (width, height) = (first.width, first.height);
    let bytes = rows
        .iter()
        .find(|r| r.format == "jpeg" && !r.is_hdr)
        .map_or(0, |r| r.byte_size);
    Ok(Some(FullImage {
        width,
        height,
        bytes,
        sources: rows
            .iter()
            .map(|r| ImageSource {
                url: url(
                    &r.media_key,
                    r.version,
                    r.generation,
                    "full",
                    &r.format,
                    r.is_hdr,
                ),
                size: "full".into(),
                format: r.format.clone(),
                width: r.width,
                hdr: r.is_hdr,
            })
            .collect(),
    }))
}

/// Images of processed items, by item ID. Items without derivatives (not yet
/// processed, or videos) are missing from the result. `hdr_delivery` is the
/// instance's HDR setting; photos can turn HDR off on their own too.
pub async fn for_items(
    db: impl PgExecutor<'_>,
    items: &[Uuid],
    hdr_delivery: bool,
) -> sqlx::Result<HashMap<Uuid, Image>> {
    let rows = sqlx::query!(
        r#"SELECT m.id, m.media_key, m.version, m.generation, m.placeholder,
                  f.size AS "size!", f.format, f.width AS "width!", f.height AS "height!", f.is_hdr
           FROM media_items m
           JOIN media_files f ON f.item_id = m.id AND f.role = 'derivative'
                              AND f.item_version = m.version AND f.generation = m.generation
           WHERE m.id = ANY($1) AND m.processed_at IS NOT NULL
             AND (f.size ~ '^[0-9]+$' OR f.size = 'preview') AND f.width IS NOT NULL AND f.height IS NOT NULL
             -- HDR versions only while HDR delivery is on for the instance and the photo.
             AND (NOT f.is_hdr OR (m.hdr_enabled AND $2))
           ORDER BY m.id, f.width, f.is_hdr, f.format"#,
        items,
        hdr_delivery,
    )
    .fetch_all(db)
    .await?;
    let mut images: HashMap<Uuid, Image> = HashMap::new();
    for row in rows {
        let image = images.entry(row.id).or_insert_with(|| Image {
            width: 0,
            height: 0,
            placeholder: row
                .placeholder
                .as_deref()
                .map(|p| base64::engine::general_purpose::STANDARD.encode(p)),
            sources: Vec::new(),
            preview: None,
        });
        let source = ImageSource {
            url: url(
                &row.media_key,
                row.version,
                row.generation,
                &row.size,
                &row.format,
                row.is_hdr,
            ),
            size: row.size.clone(),
            format: row.format.clone(),
            width: row.width,
            hdr: row.is_hdr,
        };
        if row.size == "preview" {
            image.preview = Some(source);
            continue;
        }
        if row.width >= image.width {
            image.width = row.width;
            image.height = row.height;
        }
        image.sources.push(source);
    }
    Ok(images)
}
