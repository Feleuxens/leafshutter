//! Replacing a photo (#35): through the tusd hooks and the processing job,
//! on generated images.

use std::path::Path;
use std::sync::Arc;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use super::tests::{browser_headers, hook};
use crate::api::album_tests::{User, set_visibility};
use crate::jobs::JobContext;
use crate::testing::{self, Fixture, small_fixture, test_image};

const SECRET: &str = "test-hook-secret";

/// A fixture whose uploads land in `uploads`.
async fn setup(db: &PgPool, uploads: &Path) -> Fixture {
    let mut f = small_fixture(db).await;
    f.state.uploads = Arc::new(crate::uploads::UploadConfig {
        dir: uploads.to_owned(),
        hook_secret: Some(SECRET.into()),
    });
    f
}

/// Uploads `file` the way tusd would, with `meta` (album or replace,
/// options). Returns the pre-create refusal, or the upload's result.
async fn upload(
    f: &Fixture,
    uploads: &Path,
    user: &mut User,
    file: &Path,
    meta: Value,
) -> Result<Value, Value> {
    let bytes = std::fs::read(file).unwrap();
    let headers = browser_headers(user).await;
    let mut metadata = json!({
        "filename": file.file_name().unwrap().to_str().unwrap(),
        "filetype": "image/jpeg",
        "lastModified": "1747476000000",
    });
    for (k, v) in meta.as_object().unwrap() {
        metadata[k] = v.clone();
    }
    let create = json!({ "ID": "", "Size": bytes.len(), "SizeIsDeferred": false, "Offset": 0, "MetaData": metadata });
    let (_, body) = hook(&f.state, SECRET, "pre-create", create, headers.clone()).await;
    let Some(id) = body["ChangeFileInfo"]["ID"].as_str().map(str::to_owned) else {
        return Err(body);
    };
    std::fs::write(uploads.join(&id), &bytes).unwrap();
    let finished =
        json!({ "ID": id, "Size": bytes.len(), "Offset": bytes.len(), "MetaData": metadata });
    let (_, body) = hook(&f.state, SECRET, "pre-finish", finished, headers).await;
    Ok(serde_json::from_str(body["HTTPResponse"]["Body"].as_str().unwrap()).unwrap())
}

/// Runs the newest processing job, as the worker would.
async fn process_newest(f: &Fixture) -> anyhow::Result<()> {
    let payload: Value = sqlx::query_scalar(
        "SELECT payload FROM jobs WHERE kind = 'process_media' ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .fetch_one(&f.state.db)
    .await
    .unwrap();
    let ctx = JobContext::for_tests(f.state.db.clone(), payload);
    crate::media::process::process(ctx, Arc::clone(&f.media)).await
}

#[derive(Debug, sqlx::FromRow)]
struct State {
    id: Uuid,
    media_key: String,
    version: i32,
    generation: i32,
    title: String,
    original_sha256: Vec<u8>,
    captured_at: Option<time::OffsetDateTime>,
    manual_sort_key: Option<String>,
}

async fn state_of(db: &PgPool, short_id: &str) -> State {
    sqlx::query_as(
        "SELECT id, media_key, version, generation, title, original_sha256, captured_at,
                manual_sort_key
         FROM media_items WHERE short_id = $1",
    )
    .bind(short_id)
    .fetch_one(db)
    .await
    .unwrap()
}

/// Storage paths of an item's files with this role.
async fn files(db: &PgPool, item: Uuid, role: &str) -> Vec<(String, i32)> {
    sqlx::query_as(
        "SELECT storage_path, item_version FROM media_files WHERE item_id = $1 AND role = $2",
    )
    .bind(item)
    .bind(role)
    .fetch_all(db)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_replaced_photo_keeps_its_place_and_gets_new_files(db: PgPool) {
    let uploads = tempfile::tempdir().unwrap();
    let f = setup(&db, uploads.path()).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;
    let source = tempfile::tempdir().unwrap();

    let first = test_image(source.path(), "first.jpg", 600, 400, &[]);
    testing::exiftool(&[
        "-overwrite_original",
        "-q",
        "-DateTimeOriginal=2026:05:17 10:00:00",
        "-OffsetTimeOriginal=+02:00",
        first.to_str().unwrap(),
    ]);
    let result = upload(
        &f,
        uploads.path(),
        &mut anna,
        &first,
        json!({ "album": album }),
    )
    .await
    .unwrap();
    assert_eq!(result["status"], "accepted", "{result}");
    let short = result["item"].as_str().unwrap().to_owned();
    process_newest(&f).await.unwrap();
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [short], "changes": { "title": "Finish line" } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let before = state_of(&db, &short).await;
    let old_originals = files(&db, before.id, "original").await;
    let old_derivatives = files(&db, before.id, "derivative").await;
    assert!(!old_derivatives.is_empty());
    let old_url = crate::media::serve::url(
        &before.media_key,
        before.version,
        before.generation,
        "400",
        "jpeg",
        false,
    );
    let mut visitor = crate::api::auth_tests::Browser::new(f.state.clone());
    assert_eq!(visitor.get(&old_url).await.status, StatusCode::OK);

    // The replacement: re-edited, with a location the photographer removes.
    let second = test_image(source.path(), "second.jpg", 800, 600, &[]);
    testing::exiftool(&[
        "-overwrite_original",
        "-q",
        "-DateTimeOriginal=2026:05:17 10:05:00",
        "-OffsetTimeOriginal=+02:00",
        "-GPSLatitude=50.9375",
        "-GPSLatitudeRef=N",
        "-GPSLongitude=6.9603",
        "-GPSLongitudeRef=E",
        second.to_str().unwrap(),
    ]);
    let new_sha = Sha256::digest(std::fs::read(&second).unwrap()).to_vec();
    let result = upload(
        &f,
        uploads.path(),
        &mut anna,
        &second,
        json!({ "replace": short, "removeMetadata": "gps_position" }),
    )
    .await
    .unwrap();
    assert_eq!(result["status"], "accepted", "{result}");
    assert_eq!(result["item"], short, "the same item");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media_items")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 1, "no new item");

    // Until it is processed, visitors see the previous version.
    assert_eq!(state_of(&db, &short).await.version, before.version);
    assert_eq!(visitor.get(&old_url).await.status, StatusCode::OK);

    process_newest(&f).await.unwrap();
    let after = state_of(&db, &short).await;
    assert_eq!(after.id, before.id);
    assert_eq!(after.media_key, before.media_key);
    assert_eq!(after.title, "Finish line");
    assert_eq!(after.manual_sort_key, before.manual_sort_key);
    assert_eq!(after.version, before.version + 1, "new media URLs");
    assert!(after.generation > before.generation);
    assert_eq!(
        after.original_sha256, new_sha,
        "the checksum is the new file's"
    );
    assert_ne!(after.original_sha256, before.original_sha256);
    assert_eq!(
        after.captured_at.map(|t| t.unix_timestamp()),
        before.captured_at.map(|t| t.unix_timestamp() + 300),
        "the capture time comes from the new file"
    );

    // One original, the new one, without the location; the old files are gone.
    let originals = files(&db, after.id, "original").await;
    assert_eq!(originals.len(), 1);
    assert_eq!(originals[0].1, after.version);
    let stored = f.media.storage.path(&originals[0].0).unwrap();
    let tags = testing::exiftool(&["-json", "-n", "-GPS:all", stored.to_str().unwrap()]);
    assert!(!tags.contains("50.9375"), "{tags}");
    let width: i32 = sqlx::query_scalar(
        "SELECT width FROM media_files WHERE item_id = $1 AND role = 'original'",
    )
    .bind(after.id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(width, 800);
    let (raw, _) = crate::db::metadata::stored(&db, after.id).await.unwrap();
    assert!(!raw.to_string().contains("GPS"), "no location stored");
    for (path, _) in old_originals.iter().chain(&old_derivatives) {
        assert!(
            !f.media.storage.path(path).unwrap().exists(),
            "old file {path} deleted"
        );
    }
    let derivatives = files(&db, after.id, "derivative").await;
    assert!(!derivatives.is_empty());
    assert!(derivatives.iter().all(|(_, v)| *v == after.version));
    assert!(files(&db, after.id, "replacement").await.is_empty());

    // Old URLs are gone; the new ones work.
    assert_eq!(visitor.get(&old_url).await.status, StatusCode::NOT_FOUND);
    let new_url = crate::media::serve::url(
        &after.media_key,
        after.version,
        after.generation,
        "400",
        "jpeg",
        false,
    );
    assert_eq!(visitor.get(&new_url).await.status, StatusCode::OK);
}

#[sqlx::test(migrations = "../../migrations")]
async fn replacements_are_checked_like_uploads(db: PgPool) {
    let uploads = tempfile::tempdir().unwrap();
    let f = setup(&db, uploads.path()).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut ben = User::new(&f.state, "ben", "editor").await;
    let album = anna.album("Stadtlauf").await;
    let source = tempfile::tempdir().unwrap();
    let first = test_image(source.path(), "first.jpg", 300, 200, &[]);
    let result = upload(
        &f,
        uploads.path(),
        &mut anna,
        &first,
        json!({ "album": album }),
    )
    .await
    .unwrap();
    let short = result["item"].as_str().unwrap().to_owned();
    process_newest(&f).await.unwrap();
    sqlx::query(
        "UPDATE media_items SET captured_at = '2020-01-01T00:00:00Z', capture_time_source = 'manual'
         WHERE short_id = $1",
    )
    .bind(&short)
    .execute(&db)
    .await
    .unwrap();

    // A video for a photo is refused, by its declared type and by content.
    let refused = upload(
        &f,
        uploads.path(),
        &mut anna,
        &first,
        json!({ "replace": short, "filetype": "video/mp4", "filename": "clip.mp4" }),
    )
    .await
    .unwrap_err();
    assert!(refused.to_string().contains("replace_kind"), "{refused}");
    let clip = testing::test_video(source.path(), "clip.mp4", 160, 120, 1.0);
    let result = upload(
        &f,
        uploads.path(),
        &mut anna,
        &clip,
        json!({ "replace": short, "filetype": "image/jpeg", "filename": "clip.jpg" }),
    )
    .await
    .unwrap();
    assert_eq!(result["code"], "replace_kind", "{result}");

    // The same file again changes nothing.
    let result = upload(
        &f,
        uploads.path(),
        &mut anna,
        &first,
        json!({ "replace": short }),
    )
    .await
    .unwrap();
    assert_eq!(result["code"], "replace_same", "{result}");

    // Others can't replace the photo, and a damaged file fails the job
    // while the photo keeps its current version.
    let other = upload(
        &f,
        uploads.path(),
        &mut ben,
        &first,
        json!({ "replace": short }),
    )
    .await
    .unwrap_err();
    assert!(other.to_string().contains("not_found"), "{other}");
    let broken = source.path().join("broken.jpg");
    let mut bytes = std::fs::read(&first).unwrap();
    bytes.truncate(400);
    std::fs::write(&broken, bytes).unwrap();
    let result = upload(
        &f,
        uploads.path(),
        &mut anna,
        &broken,
        json!({ "replace": short }),
    )
    .await
    .unwrap();
    assert_eq!(result["status"], "accepted", "{result}");
    assert!(process_newest(&f).await.is_err());
    let state = state_of(&db, &short).await;
    assert_eq!(state.version, 1, "still the previous version");

    // A newer replacement supersedes the broken one; a time set by hand stays.
    let second = test_image(source.path(), "second.jpg", 320, 200, &[]);
    testing::exiftool(&[
        "-overwrite_original",
        "-q",
        "-DateTimeOriginal=2026:05:17 10:05:00",
        second.to_str().unwrap(),
    ]);
    upload(
        &f,
        uploads.path(),
        &mut anna,
        &second,
        json!({ "replace": short }),
    )
    .await
    .unwrap();
    assert_eq!(files(&db, state.id, "replacement").await.len(), 1);
    process_newest(&f).await.unwrap();
    let after = state_of(&db, &short).await;
    assert_eq!(after.version, 2);
    assert_eq!(
        after.captured_at.map(|t| t.unix_timestamp()),
        state.captured_at.map(|t| t.unix_timestamp()),
        "a capture time set by hand stays"
    );
}
