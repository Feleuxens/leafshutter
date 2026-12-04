//! The processing job on generated files (no images are committed).

use std::path::Path;
use std::sync::Arc;

use serde_json::json;
use sqlx::PgPool;

use super::*;
use crate::api::AppState;
use crate::api::album_tests::{User, set_visibility};
use crate::media::tools::tests::{limits, make_jpeg};

/// Writes metadata into a test JPEG with exiftool (outside the sandbox: this
/// is trusted test setup).
fn tag(path: &Path, tags: &[&str]) {
    let status = std::process::Command::new("exiftool")
        .args(["-overwrite_original", "-q"])
        .args(tags)
        .arg(path)
        .status()
        .expect("exiftool is installed");
    assert!(status.success());
}

struct Fixture {
    state: AppState,
    media: Arc<MediaContext>,
    _dir: tempfile::TempDir,
}

/// An item whose original is `file`, stored as the upload step would.
async fn item_from(f: &Fixture, user: &mut User, album: &str, file: &Path) -> (Uuid, String) {
    let path = Storage::random_path("jpeg");
    f.media.storage.put(file, &path).unwrap();
    let short = crate::api::album_tests::add_item(&f.state.db, album, "image", None).await;
    let id: Uuid = sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(&short)
        .fetch_one(&f.state.db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, format, byte_size, storage_target_id, storage_path)
         VALUES ($1, $2, 'original', 1, 1, 'jpeg', 1, $3, $4)",
    )
    .bind(crate::db::new_id())
    .bind(id)
    .bind(crate::storage::LOCAL_TARGET)
    .bind(&path)
    .execute(&f.state.db)
    .await
    .unwrap();
    let _ = user;
    (id, short)
}

fn fixture(db: &PgPool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let media = Arc::new(MediaContext {
        storage: Storage {
            root: dir.path().join("media"),
        },
        limits: crate::media::tools::LiveLimits::new(limits()),
        settings: crate::settings::Settings::new(
            db.clone(),
            crate::settings::cipher::test_cipher(),
        ),
        public_url: None,
    });
    Fixture {
        state: AppState::for_tests(db.clone()),
        media,
        _dir: dir,
    }
}

async fn run_job(f: &Fixture, item: Uuid) -> anyhow::Result<()> {
    let ctx = JobContext::for_tests(f.state.db.clone(), json!({ "item": item }));
    process(ctx, Arc::clone(&f.media)).await
}

#[sqlx::test(migrations = "../../migrations")]
async fn processing_reads_and_keeps_all_metadata(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let jpeg = make_jpeg(source.path());
    tag(
        &jpeg,
        &[
            "-Make=Canon",
            "-Model=Canon EOS R7",
            "-LensModel=RF70-200mm F2.8 L IS USM Z",
            "-FNumber=2.8",
            "-ExposureTime=0.004",
            "-ISO=400",
            "-GPSLatitude=50.9375",
            "-GPSLatitudeRef=N",
            "-GPSLongitude=6.9603",
            "-GPSLongitudeRef=E",
            "-SerialNumber=SERIAL-CAMERA-123",
            "-XMP-aux:LensSerialNumber=SERIAL-LENS-456",
            "-Artist=Anna Schmidt",
            "-Copyright=(c) 2026 Anna Schmidt",
        ],
    );
    let (id, _) = item_from(&f, &mut anna, &album, &jpeg).await;

    run_job(&f, id).await.unwrap();

    let (raw, normalized) = crate::db::metadata::stored(&db, id).await.unwrap();
    assert_eq!(raw["EXIF:Make"], "Canon");
    assert!(
        raw.get("SourceFile").is_none() && raw.get("File:Directory").is_none(),
        "no storage path kept"
    );
    assert!(
        !raw.to_string()
            .contains(&f.media.storage.root.display().to_string())
    );
    assert_eq!(normalized["lens"], "RF 70-200mm F2.8L IS USM Z");
    assert_eq!(
        normalized["lens_serial"], "SERIAL-LENS-456",
        "found in XMP-aux"
    );
    assert_eq!(normalized["camera_serial"], "SERIAL-CAMERA-123");
    assert_eq!(normalized["gps"]["latitude"], 50.9375);

    let (w, h): (Option<i32>, Option<i32>) =
        sqlx::query_as("SELECT width, height FROM media_files WHERE item_id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!((w, h), (Some(640), Some(480)));
    let (creator, notice, processed): (
        Option<String>,
        Option<String>,
        Option<time::OffsetDateTime>,
    ) = sqlx::query_as(
        "SELECT copyright_creator, copyright_notice, processed_at FROM media_items WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        creator.as_deref(),
        Some("Anna Schmidt"),
        "offered as default copyright"
    );
    assert_eq!(notice.as_deref(), Some("(c) 2026 Anna Schmidt"));
    assert!(processed.is_some());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_copyright_set_by_the_photographer_stays(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let jpeg = make_jpeg(source.path());
    tag(&jpeg, &["-Artist=From the file"]);
    let (id, _) = item_from(&f, &mut anna, &album, &jpeg).await;
    sqlx::query("UPDATE media_items SET copyright_creator = 'Set by hand' WHERE id = $1")
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    run_job(&f, id).await.unwrap();
    let creator: Option<String> =
        sqlx::query_scalar("SELECT copyright_creator FROM media_items WHERE id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(creator.as_deref(), Some("Set by hand"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_damaged_file_fails_the_job_cleanly(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let jpeg = make_jpeg(source.path());
    let bytes = std::fs::read(&jpeg).unwrap();
    std::fs::write(&jpeg, &bytes[..bytes.len() / 3]).unwrap();
    let (id, _) = item_from(&f, &mut anna, &album, &jpeg).await;

    let error = run_job(&f, id).await.unwrap_err();
    assert!(error.to_string().contains("vips failed"), "{error}");
    let processed: Option<time::OffsetDateTime> =
        sqlx::query_scalar("SELECT processed_at FROM media_items WHERE id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(processed.is_none());
}

/// Raw metadata (GPS, serial numbers) must never appear in a response. This
/// calls every route that returns albums or photos after processing a photo
/// that has them.
#[sqlx::test(migrations = "../../migrations")]
async fn no_route_returns_raw_metadata(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    set_visibility(&db, &album, "public").await;
    let source = tempfile::tempdir().unwrap();
    let jpeg = make_jpeg(source.path());
    tag(
        &jpeg,
        &[
            "-GPSLatitude=50.9375",
            "-GPSLatitudeRef=N",
            "-GPSLongitude=6.9603",
            "-GPSLongitudeRef=E",
            "-SerialNumber=SERIAL-CAMERA-123",
            "-XMP-aux:LensSerialNumber=SERIAL-LENS-456",
        ],
    );
    let (id, short) = item_from(&f, &mut anna, &album, &jpeg).await;
    run_job(&f, id).await.unwrap();

    let mut visitor = crate::api::auth_tests::Browser::new(f.state.clone());
    let mut bodies = Vec::new();
    for path in [
        format!("/api/v1/albums/{album}"),
        "/api/v1/albums".to_owned(),
        format!("/api/v1/resolve?slug=event&photo={short}"),
    ] {
        bodies.push(visitor.get(&path).await.body.to_string());
        bodies.push(anna.get(&path).await.body.to_string());
    }
    bodies.push(anna.get("/api/v1/admin/albums").await.body.to_string());
    for body in bodies {
        for secret in ["50.9375", "6.9603", "SERIAL-CAMERA", "SERIAL-LENS"] {
            assert!(!body.contains(secret), "{secret} in {body}");
        }
    }
}

async fn capture(
    db: &PgPool,
    item: Uuid,
) -> (
    Option<time::OffsetDateTime>,
    Option<i16>,
    Option<String>,
    Option<String>,
) {
    sqlx::query_as("SELECT captured_at, capture_offset_minutes, capture_time_source, capture_zone_source FROM media_items WHERE id = $1")
        .bind(item)
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_capture_time_comes_from_the_file_and_the_zones(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();

    // EXIF with sub-seconds and an offset.
    let with_offset = make_jpeg(source.path());
    tag(
        &with_offset,
        &[
            "-DateTimeOriginal=2026:05:17 14:30:05",
            "-SubSecTimeOriginal=25",
            "-OffsetTimeOriginal=+02:00",
        ],
    );
    let (a, _) = item_from(&f, &mut anna, &album, &with_offset).await;
    run_job(&f, a).await.unwrap();
    let (at, offset, time_source, zone) = capture(&db, a).await;
    assert_eq!(at.unwrap().to_string(), "2026-05-17 12:30:05.25 +00:00:00");
    assert_eq!(
        (offset, time_source.as_deref(), zone.as_deref()),
        (Some(120), Some("exif"), Some("file"))
    );

    // XMP DateCreated without offset (the Photomator case): the upload's zone.
    let dir2 = tempfile::tempdir().unwrap();
    let xmp_only = make_jpeg(dir2.path());
    tag(
        &xmp_only,
        &["-XMP-photoshop:DateCreated=2026:11:29 17:45:02"],
    );
    let (b, _) = item_from(&f, &mut anna, &album, &xmp_only).await;
    sqlx::query("UPDATE media_items SET upload_time_zone = 'Europe/Berlin' WHERE id = $1")
        .bind(b)
        .execute(&db)
        .await
        .unwrap();
    run_job(&f, b).await.unwrap();
    let (at, offset, time_source, zone) = capture(&db, b).await;
    assert_eq!(at.unwrap().to_string(), "2026-11-29 16:45:02.0 +00:00:00");
    assert_eq!(
        (offset, time_source.as_deref(), zone.as_deref()),
        (Some(60), Some("xmp"), Some("upload"))
    );

    // No time in the file: the file time, marked as such; the instance zone.
    f.state
        .settings
        .set(
            &crate::settings::SITE_TIME_ZONE,
            &"Asia/Kolkata".to_owned(),
            None,
        )
        .await
        .unwrap();
    let dir3 = tempfile::tempdir().unwrap();
    let no_time = make_jpeg(dir3.path());
    let (c, _) = item_from(&f, &mut anna, &album, &no_time).await;
    sqlx::query("UPDATE media_items SET file_modified_at = '2026-05-17T08:00:00Z' WHERE id = $1")
        .bind(c)
        .execute(&db)
        .await
        .unwrap();
    run_job(&f, c).await.unwrap();
    let (at, offset, time_source, zone) = capture(&db, c).await;
    assert_eq!(at.unwrap().unix_timestamp(), 1_779_004_800);
    assert_eq!(
        (offset, time_source.as_deref(), zone.as_deref()),
        (Some(330), Some("file_modified"), Some("instance"))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_capture_time_set_by_hand_stays(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let jpeg = make_jpeg(source.path());
    tag(
        &jpeg,
        &[
            "-DateTimeOriginal=2026:05:17 14:30:05",
            "-OffsetTimeOriginal=+02:00",
        ],
    );
    let (id, _) = item_from(&f, &mut anna, &album, &jpeg).await;
    sqlx::query("UPDATE media_items SET captured_at = '2020-01-01T00:00:00Z', capture_time_source = 'manual' WHERE id = $1")
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    run_job(&f, id).await.unwrap();
    let (at, _, source, _) = capture(&db, id).await;
    assert_eq!(
        (at.unwrap().year(), source.as_deref()),
        (2020, Some("manual"))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn bursts_keep_their_order_by_file_name(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Burst").await;
    let mut shorts = Vec::new();
    for name in ["IMG_0003.JPG", "IMG_0001.JPG", "IMG_0002.JPG"] {
        let short =
            crate::api::album_tests::add_item(&db, &album, "image", Some("2026-05-17T12:30:05Z"))
                .await;
        sqlx::query("UPDATE media_items SET original_filename = $2 WHERE short_id = $1")
            .bind(&short)
            .bind(name)
            .execute(&db)
            .await
            .unwrap();
        shorts.push((name, short));
    }
    let first = shorts
        .iter()
        .find(|(n, _)| *n == "IMG_0001.JPG")
        .unwrap()
        .1
        .clone();
    assert_eq!(
        anna.get(&format!("/api/v1/albums/{album}")).await.body["cover"],
        first.as_str()
    );
}
