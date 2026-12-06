//! Accepting finished uploads (#32): type by content, duplicates, external
//! IDs, storage and the processing job.

use std::sync::Arc;

use axum::http::Method;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::tests::{browser_headers, hook};
use crate::api::AppState;
use crate::api::album_tests::User;

const SECRET: &str = "test-hook-secret";

struct Setup {
    state: AppState,
    uploads: tempfile::TempDir,
    media: tempfile::TempDir,
}

fn setup(db: &PgPool) -> Setup {
    let uploads = tempfile::tempdir().unwrap();
    let media = tempfile::tempdir().unwrap();
    let mut state = AppState::for_tests(db.clone());
    state.uploads = Arc::new(crate::uploads::UploadConfig {
        dir: uploads.path().to_owned(),
        hook_secret: Some(SECRET.into()),
    });
    state.storage = Arc::new(crate::storage::Storage {
        root: media.path().to_owned(),
    });
    Setup {
        state,
        uploads,
        media,
    }
}

fn jpeg_bytes(seed: u8) -> Vec<u8> {
    let mut b = b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00".to_vec();
    b.extend(std::iter::repeat_n(seed, 2000));
    b
}

/// Uploads `bytes` the way tusd would and returns tusd's final response body
/// and the upload ID.
async fn upload(
    s: &Setup,
    user: &mut User,
    album: &str,
    filename: &str,
    bytes: &[u8],
    extra: Value,
) -> (Value, String) {
    let headers = browser_headers(user).await;
    let mut meta = json!({ "album": album, "filename": filename, "filetype": "", "lastModified": "1747476000000", "timeZone": "Europe/Berlin" });
    for (k, v) in extra.as_object().unwrap() {
        meta[k] = v.clone();
    }
    let create = json!({ "ID": "", "Size": bytes.len(), "SizeIsDeferred": false, "Offset": 0, "MetaData": meta });
    let (_, body) = hook(&s.state, SECRET, "pre-create", create, headers.clone()).await;
    let id = body["ChangeFileInfo"]["ID"]
        .as_str()
        .unwrap_or_else(|| panic!("refused: {body}"))
        .to_owned();
    std::fs::write(s.uploads.path().join(&id), bytes).unwrap();
    std::fs::write(s.uploads.path().join(format!("{id}.info")), b"{}").unwrap();

    let finished =
        json!({ "ID": id, "Size": bytes.len(), "Offset": bytes.len(), "MetaData": meta });
    let (_, body) = hook(
        &s.state,
        SECRET,
        "pre-finish",
        finished.clone(),
        headers.clone(),
    )
    .await;
    assert_eq!(body["HTTPResponse"]["StatusCode"], 200, "{body}");
    let result: Value =
        serde_json::from_str(body["HTTPResponse"]["Body"].as_str().unwrap()).unwrap();
    hook(&s.state, SECRET, "post-finish", finished, headers).await;
    (result, id)
}

async fn item_count(db: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM media_items")
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_accepted_file_becomes_an_item_in_storage_with_a_job(db: PgPool) {
    let s = setup(&db);
    let mut anna = User::new(&s.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let bytes = jpeg_bytes(1);

    let (result, id) = upload(&s, &mut anna, &album, "IMG_0001.JPG", &bytes, json!({})).await;
    assert_eq!(result["status"], "accepted", "{result}");
    let item = result["item"].as_str().unwrap();
    assert_eq!(result["link"], format!("/a/event/{item}"));

    let row: (String, Vec<u8>, String, Option<String>, Option<time::OffsetDateTime>) = sqlx::query_as(
        "SELECT kind, original_sha256, original_filename, upload_time_zone, file_modified_at FROM media_items WHERE short_id = $1",
    )
    .bind(item)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(row.0, "image");
    use sha2::Digest;
    assert_eq!(row.1, sha2::Sha256::digest(&bytes).to_vec());
    assert_eq!(row.2, "IMG_0001.JPG");
    assert_eq!(row.3.as_deref(), Some("Europe/Berlin"));
    assert_eq!(row.4.unwrap().unix_timestamp(), 1_747_476_000);

    // The original is in storage under a random path, with the same bytes.
    let (path, format, size): (String, String, i64) = sqlx::query_as(
        "SELECT f.storage_path, f.format, f.byte_size FROM media_files f JOIN media_items m ON m.id = f.item_id
         WHERE m.short_id = $1 AND f.role = 'original'",
    )
    .bind(item)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((format.as_str(), size), ("jpeg", bytes.len() as i64));
    assert!(
        !path.contains("IMG") && !path.contains(item),
        "no names or IDs in storage paths: {path}"
    );
    assert_eq!(std::fs::read(s.media.path().join(&path)).unwrap(), bytes);

    // A processing job is queued, and tusd's copy is gone.
    let job: Value = sqlx::query_scalar("SELECT payload FROM jobs WHERE kind = 'process_media'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(job["item"].is_string());
    assert!(
        !s.uploads.path().join(&id).exists()
            && !s.uploads.path().join(format!("{id}.info")).exists()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_type_comes_from_the_content_not_the_name(db: PgPool) {
    let s = setup(&db);
    let mut anna = User::new(&s.state, "anna", "editor").await;
    let album = anna.album("Event").await;

    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR rest of a png".to_vec();
    let (result, _) = upload(&s, &mut anna, &album, "named-like-a.jpg", &png, json!({})).await;
    assert_eq!(result["status"], "accepted");
    let format: String = sqlx::query_scalar("SELECT format FROM media_files")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(format, "png");

    let cases: [(&str, &[u8], &str); 3] = [
        (
            "drawing.jpg",
            b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
            "svg_not_accepted",
        ),
        (
            "photo.jpg",
            b"II*\0\x10\0\0\0CR\x02\0\0\0\0\0\0\0\0\0\0\0\0\0",
            "raw_not_accepted",
        ),
        (
            "photo.jpg",
            b"just some text pretending to be a photo",
            "unsupported_type",
        ),
    ];
    for (name, bytes, expected) in cases {
        let (result, _) = upload(&s, &mut anna, &album, name, bytes, json!({})).await;
        assert_eq!(result["status"], "rejected", "{name}");
        assert_eq!(result["code"], expected, "{result}");
        assert_eq!(result["params"]["filename"], name, "{result}");
        assert!(
            result["message"].as_str().unwrap().starts_with(name),
            "{result}"
        );
    }
    assert_eq!(item_count(&db).await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn identical_files_are_skipped_unless_the_upload_says_otherwise(db: PgPool) {
    let s = setup(&db);
    let mut anna = User::new(&s.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let other = anna.album("Other").await;
    let bytes = jpeg_bytes(7);

    let (first, _) = upload(&s, &mut anna, &album, "a.jpg", &bytes, json!({})).await;
    let (second, _) = upload(&s, &mut anna, &album, "copy.jpg", &bytes, json!({})).await;
    assert_eq!(second["status"], "duplicate");
    assert_eq!(second["code"], "duplicate_file", "{second}");
    assert!(second["params"]["filename"].is_string(), "{second}");
    assert_eq!(second["item"], first["item"]);
    assert_eq!(second["link"], first["link"]);

    let (third, _) = upload(
        &s,
        &mut anna,
        &album,
        "copy.jpg",
        &bytes,
        json!({ "duplicates": "add" }),
    )
    .await;
    assert_eq!(third["status"], "accepted", "added on purpose");
    let (elsewhere, _) = upload(&s, &mut anna, &other, "a.jpg", &bytes, json!({})).await;
    assert_eq!(elsewhere["status"], "accepted", "other albums don't count");
    assert_eq!(item_count(&db).await, 3);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_repeated_external_id_returns_the_existing_item(db: PgPool) {
    let s = setup(&db);
    let mut anna = User::new(&s.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let other = anna.album("Other").await;

    let (first, _) = upload(
        &s,
        &mut anna,
        &album,
        "a.jpg",
        &jpeg_bytes(1),
        json!({ "externalId": "lr-1234" }),
    )
    .await;
    let (again, _) = upload(
        &s,
        &mut anna,
        &other,
        "a-edited.jpg",
        &jpeg_bytes(2),
        json!({ "externalId": "lr-1234" }),
    )
    .await;
    assert_eq!(again["status"], "duplicate", "{again}");
    assert_eq!(again["item"], first["item"]);
    assert_eq!(item_count(&db).await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_real_type_decides_the_size_limit(db: PgPool) {
    let s = setup(&db);
    s.state
        .settings
        .set(&crate::settings::MAX_IMAGE_MEGABYTES, &1, None)
        .await
        .unwrap();
    let mut anna = User::new(&s.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let mut big = jpeg_bytes(3);
    big.resize(1024 * 1024 + 10, 0);

    // Declared as a video (larger limit), but it's a JPEG.
    let (result, _) = upload(&s, &mut anna, &album, "clip.mov", &big, json!({})).await;
    assert_eq!(result["status"], "rejected");
    assert_eq!(result["code"], "too_large", "{result}");
    assert_eq!(result["params"]["limit"], "1", "{result}");
    assert_eq!(result["params"]["kind"], "photo", "{result}");
    assert!(
        result["message"]
            .as_str()
            .unwrap()
            .contains("limit of 1 MB"),
        "{result}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn results_can_be_fetched_again_and_finishing_twice_changes_nothing(db: PgPool) {
    let s = setup(&db);
    let mut anna = User::new(&s.state, "anna", "editor").await;
    let mut ben = User::new(&s.state, "ben", "editor").await;
    let album = anna.album("Event").await;
    let (result, id) = upload(&s, &mut anna, &album, "a.jpg", &jpeg_bytes(5), json!({})).await;

    let reply = anna.get(&format!("/api/v1/uploads/{id}")).await;
    assert_eq!(reply.body, result);
    assert_eq!(
        ben.get(&format!("/api/v1/uploads/{id}")).await.status,
        axum::http::StatusCode::NOT_FOUND
    );

    // tusd retrying the pre-finish hook gets the same answer.
    let headers = browser_headers(&mut anna).await;
    let finished = json!({ "ID": id, "Size": 1, "Offset": 1, "MetaData": {} });
    let (_, body) = hook(&s.state, SECRET, "pre-finish", finished, headers).await;
    let again: Value =
        serde_json::from_str(body["HTTPResponse"]["Body"].as_str().unwrap()).unwrap();
    assert_eq!(again, result);
    assert_eq!(item_count(&db).await, 1);
    let _ = anna.call(Method::GET, "/api/v1/auth/session", None).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_metadata_to_remove_travels_to_the_processing_job(db: PgPool) {
    let s = setup(&db);
    let mut anna = User::new(&s.state, "anna", "editor").await;
    let album = anna.album("Event").await;

    let extra = json!({ "removeMetadata": "gps_position, serial_numbers" });
    let (result, _) = upload(&s, &mut anna, &album, "a.jpg", &jpeg_bytes(7), extra).await;
    assert_eq!(result["status"], "accepted", "{result}");
    let job: Value = sqlx::query_scalar("SELECT payload FROM jobs WHERE kind = 'process_media'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(job["remove"], json!(["gps_position", "serial_numbers"]));
    assert_eq!(job["version"], 1);

    // Anything else is refused before the upload starts.
    let headers = browser_headers(&mut anna).await;
    let create = json!({ "ID": "", "Size": 10, "SizeIsDeferred": false, "Offset": 0,
        "MetaData": { "album": album, "filename": "b.jpg", "filetype": "", "removeMetadata": "owner_name" } });
    let (_, body) = hook(&s.state, SECRET, "pre-create", create, headers).await;
    assert_eq!(body["RejectUpload"], true, "{body}");
}
