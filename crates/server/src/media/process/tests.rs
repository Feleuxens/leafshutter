//! The processing job on generated files (no images are committed).

use std::path::Path;
use std::sync::Arc;

use serde_json::json;
use sqlx::PgPool;

use super::*;
use crate::api::album_tests::{User, set_visibility};
use crate::testing::{self, Fixture, small_fixture, test_image};

/// Writes metadata into a test JPEG with exiftool (outside the sandbox: this
/// is trusted test setup).
fn tag(path: &Path, tags: &[&str]) {
    let mut args = vec!["-overwrite_original", "-q"];
    args.extend_from_slice(tags);
    args.push(path.to_str().unwrap());
    testing::exiftool(&args);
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

/// A video item whose original is `file` (MP4 or MOV, by extension).
async fn video_from(f: &Fixture, album: &str, file: &Path) -> Uuid {
    let format = file.extension().unwrap().to_str().unwrap();
    let path = Storage::random_path(format);
    f.media.storage.put(file, &path).unwrap();
    let short = crate::api::album_tests::add_item(&f.state.db, album, "video", None).await;
    let id: Uuid = sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(&short)
        .fetch_one(&f.state.db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, format, byte_size, storage_target_id, storage_path)
         VALUES ($1, $2, 'original', 1, 1, $3, 1, $4, $5)",
    )
    .bind(crate::db::new_id())
    .bind(id)
    .bind(format)
    .bind(crate::storage::LOCAL_TARGET)
    .bind(&path)
    .execute(&f.state.db)
    .await
    .unwrap();
    id
}

/// Size names and dimensions of an item's derivatives in one generation.
async fn derivatives(db: &PgPool, item: Uuid, generation: i32) -> Vec<(String, i32, i32)> {
    sqlx::query_as(
        "SELECT DISTINCT size, width, height FROM media_files
         WHERE item_id = $1 AND role = 'derivative' AND generation = $2 ORDER BY size",
    )
    .bind(item)
    .bind(generation)
    .fetch_all(db)
    .await
    .unwrap()
}

async fn run_job(f: &Fixture, item: Uuid) -> anyhow::Result<()> {
    let ctx = JobContext::for_tests(f.state.db.clone(), json!({ "item": item }));
    process(ctx, Arc::clone(&f.media)).await
}

#[sqlx::test(migrations = "../../migrations")]
async fn processing_reads_and_keeps_all_metadata(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let jpeg = test_image(source.path(), "photo.jpg", 640, 480, &[]);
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

    let (w, h): (Option<i32>, Option<i32>) = sqlx::query_as(
        "SELECT width, height FROM media_files WHERE item_id = $1 AND role = 'original'",
    )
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
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let jpeg = test_image(source.path(), "photo.jpg", 640, 480, &[]);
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
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let jpeg = test_image(source.path(), "photo.jpg", 640, 480, &[]);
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
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    set_visibility(&db, &album, "public").await;
    let source = tempfile::tempdir().unwrap();
    let jpeg = test_image(source.path(), "photo.jpg", 640, 480, &[]);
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
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();

    // EXIF with sub-seconds and an offset.
    let with_offset = test_image(source.path(), "photo.jpg", 640, 480, &[]);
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
    let xmp_only = test_image(dir2.path(), "photo.jpg", 640, 480, &[]);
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
    let no_time = test_image(dir3.path(), "photo.jpg", 640, 480, &[]);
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
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let jpeg = test_image(source.path(), "photo.jpg", 640, 480, &[]);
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
async fn a_shifted_capture_time_stays_when_processed_again(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let jpeg = test_image(source.path(), "photo.jpg", 640, 480, &[]);
    tag(
        &jpeg,
        &[
            "-DateTimeOriginal=2026:05:17 14:30:05",
            "-OffsetTimeOriginal=+02:00",
        ],
    );
    let (id, _) = item_from(&f, &mut anna, &album, &jpeg).await;
    run_job(&f, id).await.unwrap();
    let (read, ..) = capture(&db, id).await;
    // Shifted an hour later, as the batch edit does (#34).
    sqlx::query(
        "UPDATE media_items SET captured_at = captured_at + interval '1 hour',
                capture_shift_seconds = 3600 WHERE id = $1",
    )
    .bind(id)
    .execute(&db)
    .await
    .unwrap();
    // Regeneration and replacement run the same job.
    run_job(&f, id).await.unwrap();
    let (at, _, source, _) = capture(&db, id).await;
    assert_eq!(at.unwrap() - read.unwrap(), time::Duration::hours(1));
    assert_eq!(source.as_deref(), Some("exif"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn bursts_keep_their_order_by_file_name(db: PgPool) {
    let f = small_fixture(&db).await;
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

#[sqlx::test(migrations = "../../migrations")]
async fn a_video_is_probed_and_gets_poster_derivatives(db: PgPool) {
    // Every default format, each checked for leftover metadata below.
    let f = testing::fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_video(source.path(), "clip.mp4", 640, 360, 2.0);
    // Recorded on its side, with an iPhone's QuickTime metadata.
    let video = source.path().join("IMG_0001.mov");
    testing::ffmpeg(&[
        "-display_rotation",
        "90",
        "-i",
        clip.to_str().unwrap(),
        "-c",
        "copy",
        video.to_str().unwrap(),
    ]);
    tag(
        &video,
        &[
            "-Keys:GPSCoordinates=48.137, 11.575, 520",
            "-Keys:Make=Apple",
            "-Keys:Model=iPhone 15 Pro",
            "-Keys:CreationDate=2026:05:17 14:30:05+02:00",
        ],
    );
    let id = video_from(&f, &album, &video).await;
    sqlx::query("UPDATE albums SET copyright_notice = '© Event photos' WHERE short_id = $1")
        .bind(&album)
        .execute(&db)
        .await
        .unwrap();

    run_job(&f, id).await.unwrap();

    #[derive(sqlx::FromRow)]
    struct Stored {
        duration_ms: Option<i32>,
        frame_rate: Option<f64>,
        rotation: Option<i16>,
        video_codec: Option<String>,
        audio_codec: Option<String>,
        hdr_format: Option<String>,
    }
    let Stored {
        duration_ms: duration,
        frame_rate: rate,
        rotation,
        video_codec,
        audio_codec,
        hdr_format: hdr,
    } = sqlx::query_as(
        "SELECT duration_ms, frame_rate, rotation, video_codec, audio_codec, hdr_format
         FROM media_items WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!((1900..=2100).contains(&duration.unwrap()), "{duration:?}");
    assert!((rate.unwrap() - 30.0).abs() < 0.01);
    assert_eq!(rotation, Some(270));
    assert_eq!(video_codec.as_deref(), Some("h264"));
    assert_eq!(audio_codec.as_deref(), Some("aac"));
    assert_eq!(hdr, None);
    let (w, h): (Option<i32>, Option<i32>) = sqlx::query_as(
        "SELECT width, height FROM media_files WHERE item_id = $1 AND role = 'original'",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((w, h), (Some(640), Some(360)), "the stored size");

    // The poster is upright: portrait, like the video is shown.
    let sizes = derivatives(&db, id, 1).await;
    assert!(!sizes.is_empty());
    for (size, width, height) in &sizes {
        assert!(height > width, "{size}: {width} × {height}");
    }
    // The poster's files carry nothing of the video's metadata, but the
    // copyright, like a photo's.
    let paths: Vec<String> = sqlx::query_scalar(
        "SELECT storage_path FROM media_files WHERE item_id = $1 AND role = 'derivative'",
    )
    .bind(id)
    .fetch_all(&db)
    .await
    .unwrap();
    for path in paths {
        let file = f.media.storage.path(&path).unwrap();
        let tags = testing::exiftool(&["-a", "-G", "-s", file.to_str().unwrap()]);
        assert!(
            !tags.contains("GPS") && !tags.contains("48.137") && !tags.contains("iPhone"),
            "{path}: {tags}"
        );
        assert!(
            tags.contains("© Event photos"),
            "{path}: copyright written: {tags}"
        );
    }

    // QuickTime location counts as GPS data, kept private like a photo's.
    let (_, normalized) = crate::db::metadata::stored(&db, id).await.unwrap();
    assert_eq!(normalized["gps"]["latitude"], 48.137);
    assert_eq!(normalized["model"], "iPhone 15 Pro");
    let shown = leafshutter_core::metadata::visible_metadata(
        &crate::db::metadata::stored(&db, id).await.unwrap().0,
        &leafshutter_core::metadata::MetadataPolicy::default(),
    );
    assert_eq!(shown.gps, None, "hidden by default");

    // The capture time comes from Apple's local creation date.
    let (captured, source_kind): (Option<time::OffsetDateTime>, Option<String>) =
        sqlx::query_as("SELECT captured_at, capture_time_source FROM media_items WHERE id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(source_kind.as_deref(), Some("video"));
    assert_eq!(
        captured.unwrap(),
        time::macros::datetime!(2026-05-17 12:30:05 UTC)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_new_poster_moment_replaces_the_derivatives(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_video(source.path(), "clip.mp4", 320, 240, 3.0);
    let id = video_from(&f, &album, &clip).await;
    run_job(&f, id).await.unwrap();
    let old: Vec<String> = sqlx::query_scalar(
        "SELECT storage_path FROM media_files WHERE item_id = $1 AND role = 'derivative'",
    )
    .bind(id)
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(!old.is_empty());

    sqlx::query("UPDATE media_items SET poster_time_ms = 2500 WHERE id = $1")
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    run_job(&f, id).await.unwrap();

    let generation: i32 = sqlx::query_scalar("SELECT generation FROM media_items WHERE id = $1")
        .bind(id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(generation, 2, "new URLs for the new poster");
    assert!(derivatives(&db, id, 1).await.is_empty(), "old records gone");
    assert!(!derivatives(&db, id, 2).await.is_empty());
    for path in old {
        assert!(
            !f.media.storage.path(&path).unwrap().exists(),
            "old file {path} deleted"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn videos_above_the_limits_are_rejected_with_the_reason(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_video(source.path(), "wide.mp4", 1280, 720, 1.0);
    let id = video_from(&f, &album, &clip).await;
    f.media
        .settings
        .set(&crate::settings::MAX_VIDEO_LONG_EDGE, &640, None)
        .await
        .unwrap();

    let error = run_job(&f, id).await.unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains("1280 × 720"), "{message}");
    assert!(message.contains("limit of 640 pixels"), "{message}");
    let (processed, files): (Option<time::OffsetDateTime>, i64) = sqlx::query_as(
        "SELECT processed_at, (SELECT count(*) FROM media_files WHERE item_id = $1 AND role = 'derivative')
         FROM media_items WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(processed.is_none() && files == 0, "nothing made");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_unreadable_video_fails_the_job(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let junk = source.path().join("broken.mp4");
    std::fs::write(&junk, b"\0\0\0\x18ftypmp42 not a video").unwrap();
    let id = video_from(&f, &album, &junk).await;
    let message = format!("{:#}", run_job(&f, id).await.unwrap_err());
    assert!(message.contains("ffprobe"), "{message}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_hlg_video_is_recorded_as_hdr(db: PgPool) {
    if !testing::ffmpeg_tone_maps() {
        return;
    }
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_hlg_video(source.path(), "hdr.mov", 640, 360, 1.5);
    let id = video_from(&f, &album, &clip).await;
    run_job(&f, id).await.unwrap();
    let hdr: Option<String> =
        sqlx::query_scalar("SELECT hdr_format FROM media_items WHERE id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(hdr.as_deref(), Some("hlg"));
    assert!(!derivatives(&db, id, 1).await.is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_processed_video_queues_one_encode(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_video(source.path(), "clip.mp4", 320, 240, 2.0);
    let id = video_from(&f, &album, &clip).await;
    let encodes = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM jobs WHERE kind = 'encode_video' AND payload->>'item' = $1::text",
        )
        .bind(id)
        .fetch_one(&db)
        .await
        .unwrap()
    };

    run_job(&f, id).await.unwrap();
    assert_eq!(encodes().await, 1);

    // A new poster moment runs processing again, but the encode is waiting.
    run_job(&f, id).await.unwrap();
    assert_eq!(encodes().await, 1);

    // Once encoded, a new poster needs no new encode.
    sqlx::query("DELETE FROM jobs").execute(&db).await.unwrap();
    let ctx = JobContext::for_tests(db.clone(), json!({ "item": id }));
    crate::media::encode::encode(ctx, Arc::clone(&f.media))
        .await
        .unwrap();
    run_job(&f, id).await.unwrap();
    assert_eq!(encodes().await, 0);
}
