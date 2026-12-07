//! Removing metadata from originals, on generated files. The local samples
//! in test-files/ (Apple gain-map JPEG, iPhone HEIC), when present, check
//! that real HDR photos keep their gain maps.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use leafshutter_core::metadata::removal::Removal;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use super::*;
use crate::api::album_tests::{User, set_visibility};
use crate::api::auth_tests::Browser;
use crate::jobs::JobContext;
use crate::testing::{self, Fixture, small_fixture, test_image};

/// Writes tags with exiftool (trusted test setup, outside the sandbox).
fn tag(path: &Path, tags: &[&str]) {
    let mut args = vec!["-overwrite_original", "-q"];
    args.extend_from_slice(tags);
    args.push(path.to_str().unwrap());
    testing::exiftool(&args);
}

/// The tags exiftool finds in a file, with group names.
fn tags_of(path: &Path) -> Value {
    let out = testing::exiftool(&["-json", "-G1", "-a", "-n", path.to_str().unwrap()]);
    let mut list: Vec<Value> = serde_json::from_str(&out).unwrap();
    list.remove(0)
}

const PRIVATE_TAGS: &[&str] = &[
    "-GPSLatitude=50.9375",
    "-GPSLatitudeRef=N",
    "-GPSLongitude=6.9603",
    "-GPSLongitudeRef=E",
    "-XMP-exif:GPSLatitude=50.9375",
    "-SerialNumber=SERIAL-CAMERA-123",
    "-LensSerialNumber=SERIAL-LENS-456",
    "-XMP-aux:SerialNumber=SERIAL-CAMERA-123",
    "-Software=Photomator 3.4.11",
    "-XMP-xmp:CreatorTool=Photomator 3.4.11",
    "-XMP-xmpMM:DocumentID=xmp.did:history-1",
    "-Make=Canon",
    "-Model=Canon EOS R7",
    "-LensModel=RF70-200mm F2.8 L IS USM Z",
    "-FNumber=2.8",
    "-ExposureTime=0.004",
    "-ISO=400",
    "-DateTimeOriginal=2026:05:17 14:30:05",
    "-OffsetTimeOriginal=+02:00",
    "-Orientation#=6",
    "-Artist=Example Studio",
    "-Copyright=© 2026 Example Studio",
    "-ImageDescription=A private note",
];

/// What of each group is still in the tags.
fn found(tags: &Value) -> Vec<&'static str> {
    let text = tags.to_string();
    let mut out = Vec::new();
    if text.contains("50.9375") || tags.as_object().unwrap().keys().any(|k| k.contains("GPS")) {
        out.push("gps");
    }
    if text.contains("SERIAL-") {
        out.push("serial");
    }
    if text.contains("Photomator") || text.contains("xmp.did") {
        out.push("software");
    }
    if text.contains("A private note") {
        out.push("other");
    }
    out
}

/// An item whose original is `file`, as the upload step stores it, and
/// not processed yet.
async fn item_from(f: &Fixture, album: &str, file: &Path) -> Uuid {
    let format = file.extension().unwrap().to_str().unwrap().to_lowercase();
    let format = if format == "jpg" {
        "jpeg".to_owned()
    } else {
        format
    };
    let path = Storage::random_path(&format);
    f.media.storage.put(file, &path).unwrap();
    let kind = if matches!(format.as_str(), "mp4" | "mov" | "mkv" | "webm") {
        "video"
    } else {
        "image"
    };
    let short = crate::api::album_tests::add_item(&f.state.db, album, kind, None).await;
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
    .bind(&format)
    .bind(crate::storage::LOCAL_TARGET)
    .bind(&path)
    .execute(&f.state.db)
    .await
    .unwrap();
    id
}

/// The stored original of the item's current version.
async fn original(f: &Fixture, item: Uuid) -> PathBuf {
    let path: String = sqlx::query_scalar(
        "SELECT f.storage_path FROM media_files f JOIN media_items m ON m.id = f.item_id
         WHERE f.item_id = $1 AND f.role = 'original' AND f.item_version = m.version",
    )
    .bind(item)
    .fetch_one(&f.state.db)
    .await
    .unwrap();
    f.media.storage.path(&path).unwrap()
}

async fn originals(f: &Fixture, item: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT storage_path FROM media_files WHERE item_id = $1 AND role = 'original'",
    )
    .bind(item)
    .fetch_all(&f.state.db)
    .await
    .unwrap()
}

async fn version(db: &PgPool, item: Uuid) -> i32 {
    sqlx::query_scalar("SELECT version FROM media_items WHERE id = $1")
        .bind(item)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn process_with(f: &Fixture, item: Uuid, remove: &[Removal]) -> anyhow::Result<()> {
    let request = Request {
        remove: remove.to_vec(),
        version: Some(1),
    };
    let ctx = JobContext::for_tests(f.state.db.clone(), request.payload(item));
    crate::media::process::process(ctx, Arc::clone(&f.media)).await
}

async fn remove_now(f: &Fixture, item: Uuid, remove: &[Removal]) -> anyhow::Result<()> {
    let request = Request {
        remove: remove.to_vec(),
        version: Some(version(&f.state.db, item).await),
    };
    let ctx = JobContext::for_tests(f.state.db.clone(), request.payload(item));
    job(ctx, Arc::clone(&f.media)).await
}

#[sqlx::test(migrations = "../../migrations")]
async fn each_group_is_removed_before_processing_reads_the_file(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let src = tempfile::tempdir().unwrap();
    let cases: [(&[Removal], &[&str]); 4] = [
        (&[Removal::GpsPosition], &["serial", "software", "other"]),
        (&[Removal::SerialNumbers], &["gps", "software", "other"]),
        (
            &[Removal::Software, Removal::GpsPosition],
            &["serial", "other"],
        ),
        (&[Removal::Everything], &[]),
    ];
    for (i, (remove, left)) in cases.into_iter().enumerate() {
        let file = test_image(src.path(), &format!("p{i}.jpg"), 900, 600, &[]);
        tag(&file, PRIVATE_TAGS);
        let item = item_from(&f, &album, &file).await;
        let uploaded = originals(&f, item).await;
        process_with(&f, item, remove).await.unwrap();

        let stored = original(&f, item).await;
        let tags = tags_of(&stored);
        assert_eq!(found(&tags), left, "{remove:?} in the file");
        // Camera, exposure, capture time, orientation and copyright stay.
        assert_eq!(tags["IFD0:Model"], "Canon EOS R7", "{remove:?}");
        assert_eq!(tags["ExifIFD:FNumber"], 2.8, "{remove:?}");
        assert_eq!(
            tags["ExifIFD:DateTimeOriginal"], "2026:05:17 14:30:05",
            "{remove:?}"
        );
        assert_eq!(tags["IFD0:Orientation"], 6, "{remove:?}");
        assert_eq!(tags["IFD0:Artist"], "Example Studio", "{remove:?}");

        // The database never saw the removed fields.
        let (raw, normalized) = crate::db::metadata::stored(&db, item).await.unwrap();
        assert_eq!(found(&raw), left, "{remove:?} in the database");
        assert!(normalized.to_string().contains("Canon EOS R7"));

        // The uploaded file is gone; the cleaned one is version 2.
        assert_eq!(version(&db, item).await, 2);
        let now = originals(&f, item).await;
        assert_eq!(now.len(), 1);
        assert!(!f.media.storage.path(&uploaded[0]).unwrap().exists());
        let captured: Option<time::OffsetDateTime> =
            sqlx::query_scalar("SELECT captured_at FROM media_items WHERE id = $1")
                .bind(item)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(captured.is_some(), "{remove:?}: the capture time is read");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn removing_later_keeps_derivatives_under_a_new_version(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    set_visibility(&db, &album, "public").await;
    let src = tempfile::tempdir().unwrap();
    let file = test_image(src.path(), "later.jpg", 900, 600, &[]);
    tag(&file, PRIVATE_TAGS);
    let item = item_from(&f, &album, &file).await;
    process_with(&f, item, &[]).await.unwrap();
    let derivatives_before: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM media_files WHERE item_id = $1 AND role = 'derivative'",
    )
    .bind(item)
    .fetch_one(&db)
    .await
    .unwrap();
    let images = crate::media::images::for_items(&db, &[item], true)
        .await
        .unwrap();
    let old_url = images[&item].sources[0].url.clone();
    assert!(old_url.contains("/1-1/"), "{old_url}");
    let (raw, _) = crate::db::metadata::stored(&db, item).await.unwrap();
    assert_eq!(found(&raw), ["gps", "serial", "software", "other"]);

    remove_now(&f, item, &[Removal::Everything]).await.unwrap();

    assert_eq!(version(&db, item).await, 2);
    assert_eq!(
        found(&tags_of(&original(&f, item).await)),
        Vec::<&str>::new()
    );
    let (raw, normalized) = crate::db::metadata::stored(&db, item).await.unwrap();
    assert_eq!(found(&raw), Vec::<&str>::new(), "gone from the database");
    assert_eq!(normalized["model"], "Canon EOS R7");
    assert_eq!(normalized["time"]["exif_original"], "2026:05:17 14:30:05");
    let derivatives_after: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM media_files WHERE item_id = $1 AND role = 'derivative' AND item_version = 2",
    )
    .bind(item)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        derivatives_after, derivatives_before,
        "no derivative was made again"
    );

    // New URLs; the old ones stop working.
    let images = crate::media::images::for_items(&db, &[item], true)
        .await
        .unwrap();
    let new_url = images[&item].sources[0].url.clone();
    assert!(new_url.contains("/2-1/"), "{new_url}");
    let mut visitor = Browser::from_address(f.state.clone(), "10.32.0.1:1000");
    assert_eq!(
        visitor.get(&new_url).await.status,
        axum::http::StatusCode::OK
    );
    assert_eq!(
        visitor.get(&old_url).await.status,
        axum::http::StatusCode::NOT_FOUND
    );

    // Running the same job again changes nothing.
    let request = Request {
        remove: vec![Removal::Everything],
        version: Some(1),
    };
    job(
        JobContext::for_tests(db.clone(), request.payload(item)),
        Arc::clone(&f.media),
    )
    .await
    .unwrap();
    assert_eq!(version(&db, item).await, 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_capture_time_stays_even_when_the_file_loses_it(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let src = tempfile::tempdir().unwrap();
    // XMP is the only place with the capture time and lens; "everything"
    // keeps EXIF's, not every XMP field.
    let file = test_image(src.path(), "xmp.jpg", 600, 400, &[]);
    tag(
        &file,
        &[
            "-XMP:DateTimeOriginal=2026:05:17 14:30:05",
            "-XMP-aux:Lens=EF 50mm f/1.4",
            "-GPSLatitude=50.9",
            "-GPSLatitudeRef=N",
        ],
    );
    let item = item_from(&f, &album, &file).await;
    process_with(&f, item, &[]).await.unwrap();
    remove_now(&f, item, &[Removal::Everything]).await.unwrap();
    let (raw, normalized) = crate::db::metadata::stored(&db, item).await.unwrap();
    assert_eq!(
        normalized["time"]["xmp_created"], "2026:05:17 14:30:05",
        "{raw}"
    );
    assert!(raw.get("Composite:GPSLatitude").is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_photo_format_can_be_cleaned(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Formats").await;
    let src = tempfile::tempdir().unwrap();
    for name in ["f.png", "f.webp", "f.tif", "f.avif"] {
        let file = test_image(src.path(), name, 600, 400, &[]);
        tag(
            &file,
            &[
                "-GPSLatitude=50.9375",
                "-GPSLatitudeRef=N",
                "-Model=Canon EOS R7",
            ],
        );
        assert!(found(&tags_of(&file)).contains(&"gps"), "{name}: tagged");
        let item = item_from(&f, &album, &file).await;
        process_with(&f, item, &[Removal::Everything])
            .await
            .unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let tags = tags_of(&original(&f, item).await);
        assert!(!found(&tags).contains(&"gps"), "{name}: {tags}");
        assert_eq!(version(&db, item).await, 2, "{name}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn videos_lose_their_location_and_keep_their_data(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Clips").await;
    let src = tempfile::tempdir().unwrap();
    let file = testing::test_video(src.path(), "clip.mov", 320, 240, 1.0);
    tag(
        &file,
        &[
            "-Keys:GPSCoordinates=48.137 11.575 520",
            "-Keys:Make=Apple",
            "-Keys:Model=iPhone 15 Pro",
            "-Keys:Software=18.1",
        ],
    );
    let item = item_from(&f, &album, &file).await;
    process_with(&f, item, &[Removal::GpsPosition, Removal::Software])
        .await
        .unwrap();
    let tags = tags_of(&original(&f, item).await);
    let text = tags.to_string();
    assert!(!text.contains("48.137") && !text.contains("18.1"), "{text}");
    assert_eq!(tags["Keys:Model"], "iPhone 15 Pro");
}

#[sqlx::test(migrations = "../../migrations")]
async fn matroska_files_are_refused_with_a_reason(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Clips").await;
    let src = tempfile::tempdir().unwrap();
    let file = testing::test_video(src.path(), "clip.mkv", 320, 240, 1.0);
    let item = item_from(&f, &album, &file).await;
    let error = process_with(&f, item, &[Removal::GpsPosition])
        .await
        .unwrap_err();
    assert!(error.to_string().contains("MP4 or MOV"), "{error:#}");
    assert_eq!(version(&db, item).await, 1, "the original stays");
}

#[tokio::test]
async fn a_changed_image_is_never_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    // The original anywhere; the cleaned copy in the work directory.
    let a = test_image(dir.path(), "a.png", 64, 64, &[]);
    let b = test_image(work.path(), "b.png", 64, 64, &[]);
    let same = work.path().join("same.png");
    std::fs::copy(&a, &same).unwrap();
    let limits = crate::media::tools::tests::limits();
    let check = Check {
        limits: &limits,
        workdir: work.path(),
    };
    check.same_pixels(&a, &same).await.unwrap();
    let error = check.same_pixels(&a, &b).await.unwrap_err();
    assert!(error.to_string().contains("pixels differ"), "{error:#}");
}

// --- HDR -------------------------------------------------------------------

/// The gain-map image of a JPEG, as exiftool extracts it.
fn second_image(path: &Path) -> Vec<u8> {
    std::process::Command::new("exiftool")
        .args(["-b", "-MPImage2", path.to_str().unwrap()])
        .output()
        .unwrap()
        .stdout
}

/// A generated Ultra HDR JPEG with private tags, through each group. vips
/// writes ISO 21496-1 only: removing everything would delete the primary
/// image's announcement of the gain map, which browsers need, so it is
/// refused and the original stays as it was. With `hdrgm` XMP as well, as
/// phones write it, browsers find the gain map without it.
#[sqlx::test(migrations = "../../migrations")]
async fn ultra_hdr_jpegs_keep_their_gain_map(db: PgPool) {
    if !testing::has_uhdrsave() {
        return;
    }
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("HDR").await;
    let src = tempfile::tempdir().unwrap();
    let p = |n: &str| src.path().join(n).display().to_string();
    testing::vips(&["grey", &p("ramp.v"), "900", "600"]);
    testing::vips(&["linear", &p("ramp.v"), &p("bright.v"), "4", "0"]);
    testing::vips(&[
        "bandjoin",
        &format!("{} {} {}", p("bright.v"), p("bright.v"), p("bright.v")),
        &p("rgb.v"),
    ]);
    testing::vips(&[
        "copy",
        &p("rgb.v"),
        &p("scrgb.v"),
        "--interpretation",
        "scrgb",
    ]);
    testing::vips(&["uhdrsave", &p("scrgb.v"), &p("uhdr.jpg")]);
    let source = src.path().join("uhdr.jpg");
    tag(&source, PRIVATE_TAGS);
    let gain_map = second_image(&source);
    assert!(!gain_map.is_empty(), "the generated file has a gain map");

    for remove in Removal::ALL {
        let item = item_from(&f, &album, &source).await;
        let result = process_with(&f, item, &[remove]).await;
        let stored = original(&f, item).await;
        if remove == Removal::Everything {
            let error = format!("{:#}", result.unwrap_err());
            assert!(error.contains("HDR data would be lost"), "{error}");
            assert_eq!(
                std::fs::read(&stored).unwrap(),
                std::fs::read(&source).unwrap(),
                "the original stays as it was"
            );
            continue;
        }
        result.unwrap();
        assert_eq!(second_image(&stored), gain_map, "{remove:?}");
        let hdr: Option<String> =
            sqlx::query_scalar("SELECT hdr_format FROM media_items WHERE id = $1")
                .bind(item)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(hdr.as_deref(), Some("gain_map"), "{remove:?}: still HDR");
    }

    tag(&source, &["-XMP-hdrgm:Version=1.0"]);
    let item = item_from(&f, &album, &source).await;
    process_with(&f, item, &[Removal::Everything])
        .await
        .unwrap();
    let stored = original(&f, item).await;
    assert_eq!(second_image(&stored), gain_map);
    let tags = tags_of(&stored);
    assert_eq!(tags["XMP-hdrgm:Version"], 1.0, "{tags}");
}

/// A gain-map JPEG with Apple's gain curve after the MPF index, as
/// Photomator writes it: the curve and the gain map stay, through each group.
/// Only the MPF structure matters, so the gain map is a plain second JPEG.
#[sqlx::test(migrations = "../../migrations")]
async fn apple_gain_curves_after_the_gain_map_index_stay(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Photomator").await;
    let src = tempfile::tempdir().unwrap();
    let source = testing::test_mpf_jpeg(src.path(), "curve.jpg", 900, 600);
    tag(&source, PRIVATE_TAGS);
    testing::add_apple_gain_curve(&source);
    let gain_map = second_image(&source);
    assert!(!gain_map.is_empty(), "the generated file has a gain map");
    let curve = tags_of(&source)["AROT:HDRGainCurveSize"].clone();
    assert_eq!(
        curve, 8,
        "exiftool 13.28 or later reads the generated curve"
    );

    for remove in Removal::ALL {
        let item = item_from(&f, &album, &source).await;
        process_with(&f, item, &[remove]).await.unwrap();
        let stored = original(&f, item).await;
        assert_eq!(second_image(&stored), gain_map, "{remove:?}");
        assert_eq!(
            tags_of(&stored)["AROT:HDRGainCurveSize"],
            curve,
            "{remove:?}"
        );
    }
}

/// The Apple samples from the HDR prototype, when present locally: a
/// Photomator JPEG with the headroom in maker notes and an iPhone HEIC.
#[sqlx::test(migrations = "../../migrations")]
async fn apple_gain_maps_survive_removing_everything(db: PgPool) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-files");
    let samples: Vec<PathBuf> = ["IMG_7267.jpg", "IMG_8021.HEIC"]
        .iter()
        .map(|n| root.join(n))
        .filter(|p| p.exists())
        .collect();
    if samples.is_empty() {
        eprintln!("skipped: the Apple samples in test-files/ are missing");
        return;
    }
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Apple").await;
    let src = tempfile::tempdir().unwrap();
    for sample in samples {
        // A copy with a lower-case extension, as the upload stores it.
        let name = sample.file_name().unwrap().to_str().unwrap().to_lowercase();
        let name = name.replace(".heic", ".heif");
        let file = src.path().join(&name);
        std::fs::copy(&sample, &file).unwrap();
        let before = tags_of(&file);
        let item = item_from(&f, &album, &file).await;
        process_with(&f, item, &[Removal::Everything])
            .await
            .unwrap();
        let after = tags_of(&original(&f, item).await);
        for key in [
            "Apple:HDRHeadroom",
            "Apple:HDRGain",
            "ICC_Profile:ProfileDescription",
        ] {
            assert_eq!(after[key], before[key], "{name}: {key}");
        }
        assert!(!after.to_string().contains("GPS"), "{name}");
        assert!(after.get("ExifIFD:SerialNumber").is_none(), "{name}");
        let hdr: Option<String> =
            sqlx::query_scalar("SELECT hdr_format FROM media_items WHERE id = $1")
                .bind(item)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(hdr.as_deref(), Some("apple"), "{name}");
        if name.ends_with(".jpg") {
            assert_eq!(second_image(&original(&f, item).await), second_image(&file));
        }
    }
}
