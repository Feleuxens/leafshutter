//! The only module that touches the `media_metadata` table.
//!
//! Stored metadata includes GPS positions, serial numbers and editing history.
//! Reading it always goes through the metadata policy from crates/core, so a
//! hidden field can't end up in a response. A test below fails if any other
//! source file mentions the table.

use leafshutter_core::metadata::{MetadataPolicy, VisibleMetadata};
use serde_json::Value;
use sqlx::PgExecutor;
use sqlx::types::Json;
use uuid::Uuid;

/// Stores everything extracted from an upload and the fields normalized from
/// it, replacing earlier metadata.
pub async fn store(
    db: impl PgExecutor<'_>,
    item_id: Uuid,
    raw: &Value,
    normalized: &leafshutter_core::metadata::Normalized,
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO media_metadata (item_id, raw, normalized) VALUES ($1, $2, $3)
         ON CONFLICT (item_id) DO UPDATE
         SET raw = excluded.raw, normalized = excluded.normalized, extracted_at = now()",
        item_id,
        Json(raw) as _,
        Json(normalized) as _,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Replaces an item's stored metadata after fields were removed from its
/// original: what exiftool reads from the cleaned file, plus the fields
/// sorting and display keep (see `stored_after_removal`). Everything else
/// that was stored before is gone, as from the file.
pub async fn replace_after_removal(
    db: &mut sqlx::PgConnection,
    item_id: Uuid,
    after: &Value,
) -> sqlx::Result<()> {
    let before = sqlx::query_scalar!(
        r#"SELECT raw AS "raw: Json<Value>" FROM media_metadata WHERE item_id = $1 FOR UPDATE"#,
        item_id
    )
    .fetch_optional(&mut *db)
    .await?
    .map_or(Value::Null, |Json(raw)| raw);
    let raw = leafshutter_core::metadata::removal::stored_after_removal(&before, after.clone());
    let normalized = leafshutter_core::metadata::normalize(&raw);
    store(&mut *db, item_id, &raw, &normalized).await
}

/// The metadata of an item that the policy allows visitors to see, or `None`
/// when nothing was extracted.
pub async fn visible(
    db: impl PgExecutor<'_>,
    item_id: Uuid,
    policy: &MetadataPolicy,
) -> sqlx::Result<Option<VisibleMetadata>> {
    let raw = sqlx::query_scalar!(
        r#"SELECT raw AS "raw: Json<Value>" FROM media_metadata WHERE item_id = $1"#,
        item_id
    )
    .fetch_optional(db)
    .await?;
    Ok(raw.map(|Json(raw)| leafshutter_core::metadata::visible_metadata(&raw, policy)))
}

/// The camera and lens of items, as automatic tags are made from them: the
/// view model with a policy that shows nothing else.
pub async fn camera_and_lens(
    db: impl PgExecutor<'_>,
    items: &[Uuid],
) -> sqlx::Result<Vec<(Uuid, VisibleMetadata)>> {
    let policy = leafshutter_core::tags::automatic_tag_policy();
    let rows = sqlx::query!(
        r#"SELECT item_id, raw AS "raw: Json<Value>" FROM media_metadata WHERE item_id = ANY($1)"#,
        items
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r.item_id,
                leafshutter_core::metadata::visible_metadata(&r.raw.0, &policy),
            )
        })
        .collect())
}

/// The cameras that took an album's photos and videos (not those in the
/// trash), for shifting capture times per camera (#34). Serial numbers only
/// tell bodies apart and stay here; see `leafshutter_core::metadata::camera_groups`.
/// Items are short IDs, in capture order.
pub async fn camera_groups(
    db: impl PgExecutor<'_>,
    album: Uuid,
) -> sqlx::Result<Vec<leafshutter_core::metadata::CameraGroup<String>>> {
    let rows = sqlx::query!(
        r#"SELECT m.short_id, mm.raw AS "raw: Json<Value>"
           FROM media_items m JOIN media_metadata mm ON mm.item_id = m.id
           WHERE m.album_id = $1 AND m.trashed_at IS NULL
           ORDER BY m.captured_at ASC NULLS LAST, m.created_at, m.id"#,
        album
    )
    .fetch_all(db)
    .await?;
    let items: Vec<(String, leafshutter_core::metadata::Normalized)> = rows
        .into_iter()
        .map(|r| (r.short_id, leafshutter_core::metadata::normalize(&r.raw.0)))
        .collect();
    Ok(leafshutter_core::metadata::camera_groups(&items))
}

/// The stored raw and normalized metadata, for tests that check what was
/// kept. Never used outside tests.
#[cfg(test)]
pub async fn stored(db: impl PgExecutor<'_>, item_id: Uuid) -> sqlx::Result<(Value, Value)> {
    sqlx::query_as("SELECT raw, normalized FROM media_metadata WHERE item_id = $1")
        .bind(item_id)
        .fetch_one(db)
        .await
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use leafshutter_core::metadata::MetadataField;
    use serde_json::json;
    use sqlx::PgPool;

    use super::*;
    use crate::db::testing::Fixture;

    fn source_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                source_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn no_other_module_reads_stored_metadata() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let this_file = src.join("db/metadata.rs");
        let mut files = Vec::new();
        source_files(&src, &mut files);
        assert!(
            files.len() > 5,
            "found too few source files in {}",
            src.display()
        );
        for file in files {
            if file == this_file {
                continue;
            }
            let content = std::fs::read_to_string(&file).unwrap();
            assert!(
                !content.contains("media_metadata"),
                "{} mentions media_metadata; read metadata only through db::metadata",
                file.display()
            );
        }
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn stored_metadata_comes_back_filtered(db: PgPool) {
        let fixture = Fixture::create(&db).await;
        let raw = json!({
            "EXIF:Model": "Canon EOS R7",
            "Composite:GPSLatitude": 50.9375,
            "Composite:GPSLongitude": 6.9603,
            "EXIF:SerialNumber": "SERIAL-123",
        });
        store(
            &db,
            fixture.item_id,
            &raw,
            &leafshutter_core::metadata::normalize(&raw),
        )
        .await
        .unwrap();

        let shown = visible(&db, fixture.item_id, &MetadataPolicy::default())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(shown.camera.as_deref(), Some("Canon EOS R7"));
        assert_eq!(shown.gps, None);
        assert_eq!(shown.camera_serial, None);

        let with_gps = MetadataPolicy::showing([MetadataField::GpsPosition]);
        let shown = visible(&db, fixture.item_id, &with_gps)
            .await
            .unwrap()
            .unwrap();
        assert!(shown.gps.is_some());
        assert_eq!(shown.camera, None);
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn items_without_metadata_return_none(db: PgPool) {
        let fixture = Fixture::create(&db).await;
        let result = visible(&db, fixture.item_id, &MetadataPolicy::default())
            .await
            .unwrap();
        assert_eq!(result, None);
    }
}
