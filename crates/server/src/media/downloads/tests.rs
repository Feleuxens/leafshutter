//! Downloads: what albums offer, the files made for them, their names, and
//! who gets them. Generated files; the local iPhone HEIC from test-files/
//! when present.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::*;
use crate::api::album_tests::{User, set_visibility};
use crate::api::auth_tests::Browser;
use crate::jobs::JobContext;
use crate::testing::{self, Fixture, small_fixture, test_image};

#[test]
fn file_names_are_readable_and_safe() {
    assert_eq!(
        file_name("Stadtlauf 2026", "Zieleinlauf", "AbCdEfGhIj", "jpeg"),
        "Stadtlauf 2026 - Zieleinlauf.jpg"
    );
    assert_eq!(
        file_name("A/B: \"x\"", "", "AbCdEfGhIj", "heif"),
        "A B x - AbCdEfGhIj.heic"
    );
    assert!(file_name(&"x".repeat(500), "y", "id", "mp4").len() < 130);
    let d = disposition("Läufe – Ziel.jpg");
    assert!(
        d.starts_with("attachment; filename=\"L_ufe _ Ziel.jpg\""),
        "{d}"
    );
    assert!(
        d.contains("filename*=UTF-8''L%C3%A4ufe%20%E2%80%93%20Ziel.jpg"),
        "{d}"
    );
}

pub(crate) fn tag(path: &Path, tags: &[&str]) {
    let mut args = vec!["-overwrite_original", "-q"];
    args.extend_from_slice(tags);
    args.push(path.to_str().unwrap());
    testing::exiftool(&args);
}

pub(crate) fn tags_of(path: &Path) -> Value {
    let out = testing::exiftool(&["-json", "-G1", "-a", "-n", path.to_str().unwrap()]);
    let mut list: Vec<Value> = serde_json::from_str(&out).unwrap();
    list.remove(0)
}

/// An uploaded and processed photo or video; returns its ID and short ID.
pub(crate) async fn uploaded(f: &Fixture, album: &str, file: &Path) -> (Uuid, String) {
    let format = match file
        .extension()
        .unwrap()
        .to_str()
        .unwrap()
        .to_lowercase()
        .as_str()
    {
        "jpg" => "jpeg".to_owned(),
        "heic" => "heif".to_owned(),
        other => other.to_owned(),
    };
    let video = matches!(format.as_str(), "mp4" | "mov");
    let path = Storage::random_path(&format);
    f.media.storage.put(file, &path).unwrap();
    let short = crate::api::album_tests::add_item(
        &f.state.db,
        album,
        if video { "video" } else { "image" },
        None,
    )
    .await;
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
    .bind(LOCAL_TARGET)
    .bind(&path)
    .execute(&f.state.db)
    .await
    .unwrap();
    let ctx = JobContext::for_tests(f.state.db.clone(), json!({ "item": id }));
    crate::media::process::process(ctx, Arc::clone(&f.media))
        .await
        .unwrap();
    if video {
        let ctx = JobContext::for_tests(f.state.db.clone(), json!({ "item": id }));
        crate::media::encode::encode(ctx, Arc::clone(&f.media))
            .await
            .unwrap();
    }
    (id, short)
}

pub(crate) async fn set_downloads(anna: &mut User, album: &str, setting: &str) {
    let reply = anna
        .call(
            Method::PATCH,
            &format!("/api/v1/albums/{album}"),
            Some(json!({ "downloads": setting })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}

/// Asks for a download until it is ready, running the queued jobs between;
/// returns its URL.
async fn download_url(
    f: &Fixture,
    visitor: &mut Browser,
    album: &str,
    item: &str,
    kind: &str,
) -> String {
    let path = format!("/api/v1/albums/{album}/media/{item}/downloads/{kind}");
    for _ in 0..3 {
        let reply = visitor.get(&path).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        if reply.body["ready"] == true {
            return reply.body["url"].as_str().unwrap().to_owned();
        }
        let payloads: Vec<Value> = sqlx::query_scalar(
            "DELETE FROM jobs WHERE kind = 'prepare_download' RETURNING payload",
        )
        .fetch_all(&f.state.db)
        .await
        .unwrap();
        assert!(!payloads.is_empty(), "a job is queued");
        for payload in payloads {
            job(
                JobContext::for_tests(f.state.db.clone(), payload),
                Arc::clone(&f.media),
            )
            .await
            .unwrap();
        }
    }
    panic!("{kind} never got ready");
}

/// Runs the queued download jobs once. A job that fails is marked failed,
/// as if it ran out of attempts; returns the errors.
async fn run_download_jobs(f: &Fixture) -> Vec<String> {
    let jobs: Vec<(Uuid, Value)> = sqlx::query_as(
        "SELECT id, payload FROM jobs WHERE kind = 'prepare_download' AND status = 'queued'",
    )
    .fetch_all(&f.state.db)
    .await
    .unwrap();
    let mut errors = Vec::new();
    for (id, payload) in jobs {
        let ctx = JobContext::for_tests(f.state.db.clone(), payload);
        match job(ctx, Arc::clone(&f.media)).await {
            Ok(()) => {
                sqlx::query("DELETE FROM jobs WHERE id = $1")
                    .bind(id)
                    .execute(&f.state.db)
                    .await
                    .unwrap();
            }
            Err(error) => {
                let message = format!("{error:#}");
                sqlx::query("UPDATE jobs SET status = 'failed', last_error = $2 WHERE id = $1")
                    .bind(id)
                    .bind(&message)
                    .execute(&f.state.db)
                    .await
                    .unwrap();
                errors.push(message);
            }
        }
    }
    errors
}

async fn queued_downloads(db: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM jobs WHERE kind = 'prepare_download' AND status = 'queued'",
    )
    .fetch_one(db)
    .await
    .unwrap()
}

/// A download whose job ran out of attempts: the visitor learns at once,
/// and asking again doesn't queue another job, until an admin tries again.
#[sqlx::test(migrations = "../../migrations")]
async fn failed_downloads_are_reported_and_not_queued_again(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Broken").await;
    set_visibility(&db, &album, "public").await;
    set_downloads(&mut anna, &album, "full").await;
    let src = tempfile::tempdir().unwrap();
    let file = test_image(src.path(), "photo.jpg", 4000, 3000, &[]);
    let (item, short) = uploaded(&f, &album, &file).await;
    let mut visitor = Browser::new(f.state.clone());
    let path = format!("/api/v1/albums/{album}/media/{short}/downloads/original");

    let reply = visitor.get(&path).await;
    assert_eq!(reply.body["ready"], false, "{}", reply.body);
    assert_eq!(reply.body["failed"], false, "{}", reply.body);
    // The original goes missing, so the job fails.
    let stored: String = sqlx::query_scalar(
        "SELECT storage_path FROM media_files WHERE item_id = $1 AND role = 'original'",
    )
    .bind(item)
    .fetch_one(&db)
    .await
    .unwrap();
    std::fs::remove_file(f.media.storage.path(&stored).unwrap()).unwrap();
    assert_eq!(run_download_jobs(&f).await.len(), 1);

    for _ in 0..2 {
        let reply = visitor.get(&path).await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.body["failed"], true, "{}", reply.body);
        assert_eq!(reply.body["ready"], false, "{}", reply.body);
    }
    assert_eq!(queued_downloads(&db).await, 0, "no new job");

    // An admin tries again: the download is being prepared again.
    let failed: Uuid = sqlx::query_scalar("SELECT id FROM jobs WHERE kind = 'prepare_download'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(crate::jobs::queue::retry_failed(&db, failed).await.unwrap());
    let reply = visitor.get(&path).await;
    assert_eq!(reply.body["failed"], false, "{}", reply.body);
    assert_eq!(queued_downloads(&db).await, 1);
}

/// Loads a download and keeps it as a file.
async fn fetch(f: &Fixture, url: &str, dir: &Path, name: &str) -> (Value, PathBuf) {
    let reply = crate::media::serve::tests::fetch(f, None, url, &[]).await;
    assert_eq!(reply.status, StatusCode::OK, "{url}");
    let path = dir.join(name);
    std::fs::write(&path, &reply.body).unwrap();
    let headers = json!({
        "type": reply.headers["content-type"].to_str().unwrap(),
        "disposition": reply.headers["content-disposition"].to_str().unwrap(),
    });
    (headers, path)
}

pub(crate) const PRIVATE: &[&str] = &[
    "-GPSLatitude=50.9375",
    "-GPSLatitudeRef=N",
    "-SerialNumber=SERIAL-123",
    "-Software=Photomator",
    "-ImageDescription=A private note",
    "-Make=Canon",
    "-Model=Canon EOS R7",
    "-LensModel=RF 50mm F1.2L USM",
    "-DateTimeOriginal=2026:05:17 14:30:05",
    "-Artist=Example Studio",
];

#[sqlx::test(migrations = "../../migrations")]
async fn originals_lose_what_the_album_hides(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let src = tempfile::tempdir().unwrap();
    let file = test_image(src.path(), "photo.jpg", 4000, 3000, &[]);
    tag(&file, PRIVATE);
    let (item, short) = uploaded(&f, &album, &file).await;
    let mut visitor = Browser::new(f.state.clone());
    let photo = format!("/api/v1/albums/{album}/media/{short}");

    // Off by default: nothing on offer, and nothing to fetch.
    assert_eq!(visitor.get(&photo).await.body["downloads"], json!([]));
    assert_eq!(
        visitor
            .get(&format!("{photo}/downloads/original"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    set_downloads(&mut anna, &album, "full").await;
    let offers = visitor.get(&photo).await.body["downloads"].clone();
    let kinds: Vec<&str> = offers
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["original", "web"]);
    assert_eq!(offers[0]["width"], 4000);

    let url = download_url(&f, &mut visitor, &album, &short, "original").await;
    let (headers, path) = fetch(&f, &url, src.path(), "original.jpg").await;
    assert_eq!(headers["type"], "image/jpeg");

    // A visitor's download counts once (#101); the owner's doesn't.
    for _ in 0..2 {
        assert_eq!(visitor.get(&url).await.status, StatusCode::OK);
    }
    assert_eq!(anna.get(&url).await.status, StatusCode::OK);
    let target = crate::counters::Target::Item(item);
    let mut downloads = 0;
    for _ in 0..100 {
        downloads = f
            .state
            .counters
            .pending()
            .get(&target)
            .map_or(0, |t| t.downloads);
        if downloads > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(downloads, 1);
    assert_eq!(f.state.counters.pending()[&target].downloads, 1);
    assert!(
        headers["disposition"].as_str().unwrap().contains("Race"),
        "{headers}"
    );
    let tags = tags_of(&path);
    let text = tags.to_string();
    for hidden in ["50.9375", "SERIAL-123", "Photomator", "A private note"] {
        assert!(!text.contains(hidden), "{hidden} in the download");
    }
    assert_eq!(
        tags["IFD0:Model"], "Canon EOS R7",
        "the default policy shows the camera"
    );
    assert_eq!(tags["IFD0:Artist"], "Example Studio", "copyright stays");
    assert_eq!(tags["ExifIFD:DateTimeOriginal"], "2026:05:17 14:30:05");

    // A stricter policy makes a new file.
    let reply = anna
        .call(
            Method::PATCH,
            &format!("/api/v1/albums/{album}"),
            Some(json!({ "metadata_shown": ["lens"] })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        crate::media::serve::tests::fetch(&f, None, &url, &[])
            .await
            .status,
        StatusCode::NOT_FOUND,
        "the old file isn't handed out under the new policy"
    );
    let url = download_url(&f, &mut visitor, &album, &short, "original").await;
    let (_, path) = fetch(&f, &url, src.path(), "strict.jpg").await;
    let tags = tags_of(&path);
    assert!(tags.get("IFD0:Model").is_none());
    assert!(tags.get("ExifIFD:DateTimeOriginal").is_none());
    assert_eq!(tags["ExifIFD:LensModel"], "RF 50mm F1.2L USM");

    // The web size is the largest derivative, ready at once.
    let web = visitor.get(&format!("{photo}/downloads/web")).await.body;
    assert_eq!(web["ready"], true, "{web}");

    // Web only: no original; and the setting holds for links handed out.
    set_downloads(&mut anna, &album, "web").await;
    assert_eq!(
        visitor
            .get(&format!("{photo}/downloads/original"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        crate::media::serve::tests::fetch(&f, None, &url, &[])
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // Without the bot check, nothing.
    let mut script = Browser::without_check(f.state.clone(), "10.80.0.1:1000");
    assert_eq!(
        script.get(&format!("{photo}/downloads/web")).await.status,
        StatusCode::FORBIDDEN
    );
}

/// Whether libultrahdr sees a gain map, and its largest boost.
fn gain_map(path: &Path) -> Option<f64> {
    let out = std::process::Command::new("ultrahdr_app")
        .args(["-m", "1", "-P", "-j", path.to_str().unwrap()])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if !text.contains("Ultra HDR Image: Yes") {
        return None;
    }
    text.lines()
        .find_map(|l| l.trim().strip_prefix("--maxContentBoost "))
        .and_then(|v| v.split_whitespace().next()?.parse().ok())
}

/// The mean of an image's pixels, as vips reports it.
fn mean(path: &Path) -> f64 {
    let out = std::process::Command::new("vips")
        .args(["avg", path.to_str().unwrap()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .replace(',', ".")
        .parse()
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn hdr_downloads_lift_highlights_and_keep_a_gain_map(db: PgPool) {
    if !testing::has_uhdrsave() {
        return;
    }
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("HDR").await;
    set_visibility(&db, &album, "public").await;
    set_downloads(&mut anna, &album, "full").await;
    let src = tempfile::tempdir().unwrap();
    let p = |n: &str| src.path().join(n).display().to_string();
    testing::vips(&["grey", &p("ramp.v"), "3600", "2400"]);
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
    let original = src.path().join("uhdr.jpg");
    let original_boost = gain_map(&original).expect("the generated file has a gain map");
    let (_, short) = uploaded(&f, &album, &original).await;
    let mut visitor = Browser::new(f.state.clone());

    let url = download_url(&f, &mut visitor, &album, &short, "web").await;
    let (_, web) = fetch(&f, &url, src.path(), "web.jpg").await;
    let boost = gain_map(&web).expect("the web download keeps a gain map");
    assert!(
        boost < original_boost,
        "boost {boost} moved into the SDR image ({original_boost})"
    );
    // The site's own SDR derivative of the same size, for comparison.
    let derivative: String = sqlx::query_scalar(
        "SELECT storage_path FROM media_files f JOIN media_items m ON m.id = f.item_id
         WHERE m.short_id = $1 AND f.role = 'derivative' AND f.format = 'jpeg' AND NOT f.is_hdr
           AND f.size <> 'preview' ORDER BY f.width DESC LIMIT 1",
    )
    .bind(&short)
    .fetch_one(&db)
    .await
    .unwrap();
    let site = f.media.storage.path(&derivative).unwrap();
    assert!(
        mean(&web) > mean(&site) + 1.0,
        "highlights lifted: {} vs {}",
        mean(&web),
        mean(&site)
    );
    // vips writes ISO 21496-1 only. Without metadata, the original would
    // lose the primary image's announcement of the gain map, which browsers
    // need: it is refused, and the visitor is told.
    let path = format!("/api/v1/albums/{album}/media/{short}/downloads/original");
    assert_eq!(visitor.get(&path).await.body["failed"], false);
    let errors = run_download_jobs(&f).await;
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0].contains("HDR data would be lost"),
        "{}",
        errors[0]
    );
    assert_eq!(visitor.get(&path).await.body["failed"], true);
}

/// A Photomator-style JPEG: Apple's gain curve (APP10) after the MPF index.
/// The full-resolution download loses the hidden fields and keeps the gain
/// map and the curve.
#[sqlx::test(migrations = "../../migrations")]
async fn full_downloads_keep_apple_gain_curves_and_the_gain_map(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Photomator").await;
    set_visibility(&db, &album, "public").await;
    set_downloads(&mut anna, &album, "full").await;
    let src = tempfile::tempdir().unwrap();
    let original = testing::test_mpf_jpeg(src.path(), "curve.jpg", 1200, 800);
    tag(&original, PRIVATE);
    testing::add_apple_gain_curve(&original);
    let second = |path: &Path| {
        std::process::Command::new("exiftool")
            .args(["-b", "-MPImage2", path.to_str().unwrap()])
            .output()
            .unwrap()
            .stdout
    };
    let gain_map = second(&original);
    assert!(!gain_map.is_empty(), "the generated file has a gain map");
    let (_, short) = uploaded(&f, &album, &original).await;
    let mut visitor = Browser::new(f.state.clone());

    let url = download_url(&f, &mut visitor, &album, &short, "original").await;
    let (_, full) = fetch(&f, &url, src.path(), "full.jpg").await;
    assert_eq!(second(&full), gain_map);
    let tags = tags_of(&full);
    assert_eq!(tags["AROT:HDRGainCurveSize"], 8, "{tags}");
    assert!(!tags.to_string().contains("SERIAL-123"), "{tags}");
}

/// The iPhone HEIC from the HDR prototype, when present locally.
#[sqlx::test(migrations = "../../migrations")]
async fn heic_photos_also_offer_a_full_size_gain_map_jpeg(db: PgPool) {
    let heic = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-files/IMG_8021.HEIC");
    if !heic.exists() || !testing::has_uhdrsave() {
        eprintln!("skipped: test-files/IMG_8021.HEIC or the HDR tools are missing");
        return;
    }
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("iPhone").await;
    set_visibility(&db, &album, "public").await;
    set_downloads(&mut anna, &album, "full").await;
    let src = tempfile::tempdir().unwrap();
    let file = src.path().join("photo.heic");
    std::fs::copy(&heic, &file).unwrap();
    let (_, short) = uploaded(&f, &album, &file).await;
    let mut visitor = Browser::new(f.state.clone());
    let offers = visitor
        .get(&format!("/api/v1/albums/{album}/media/{short}"))
        .await
        .body["downloads"]
        .clone();
    let kinds: Vec<&str> = offers
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["original", "jpeg", "web"]);

    let url = download_url(&f, &mut visitor, &album, &short, "jpeg").await;
    let (headers, jpeg) = fetch(&f, &url, src.path(), "full.jpg").await;
    assert_eq!(headers["type"], "image/jpeg");
    assert!(gain_map(&jpeg).is_some(), "a gain-map JPEG");
    let tags = tags_of(&jpeg);
    assert!(
        !tags.to_string().contains("GPS"),
        "a derivative: no location"
    );
    let url = download_url(&f, &mut visitor, &album, &short, "original").await;
    let (headers, _) = fetch(&f, &url, src.path(), "original.heic").await;
    assert_eq!(headers["type"], "image/heic");
}

#[sqlx::test(migrations = "../../migrations")]
async fn videos_download_as_one_file(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Clips").await;
    set_visibility(&db, &album, "public").await;
    set_downloads(&mut anna, &album, "full").await;
    let src = tempfile::tempdir().unwrap();
    let file = testing::test_video(src.path(), "clip.mov", 640, 360, 3.0);
    tag(
        &file,
        &[
            "-Keys:GPSCoordinates=48.137 11.575 520",
            "-Keys:Model=iPhone 15 Pro",
        ],
    );
    let (_, short) = uploaded(&f, &album, &file).await;
    let mut visitor = Browser::new(f.state.clone());

    let url = download_url(&f, &mut visitor, &album, &short, "web").await;
    let (headers, web) = fetch(&f, &url, src.path(), "web.mp4").await;
    assert_eq!(headers["type"], "video/mp4");
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(&web)
        .output()
        .unwrap();
    let duration: f64 = String::from_utf8_lossy(&probe.stdout)
        .trim()
        .parse()
        .unwrap();
    assert!((duration - 3.0).abs() < 0.2, "{duration}");
    assert!(!tags_of(&web).to_string().contains("48.137"));

    let url = download_url(&f, &mut visitor, &album, &short, "original").await;
    let (headers, original) = fetch(&f, &url, src.path(), "original.mov").await;
    assert_eq!(headers["type"], "video/quicktime");
    let tags = tags_of(&original);
    assert!(!tags.to_string().contains("48.137"), "{tags}");
    assert_eq!(tags["Keys:Model"], "iPhone 15 Pro");
}

#[sqlx::test(migrations = "../../migrations")]
async fn large_photos_load_in_full_resolution_where_downloads_allow_it(db: PgPool) {
    // The default sizes: full resolution starts above the largest.
    let f = testing::fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Panorama").await;
    set_visibility(&db, &album, "public").await;
    let src = tempfile::tempdir().unwrap();
    // Larger than the largest web size (3200 px).
    let big = test_image(src.path(), "big.jpg", 4000, 1500, &[]);
    let small = test_image(src.path(), "small.jpg", 2000, 1500, &[]);
    let (_, big) = uploaded(&f, &album, &big).await;
    let (_, small) = uploaded(&f, &album, &small).await;
    let mut visitor = Browser::new(f.state.clone());
    let photo = |item: &str| format!("/api/v1/albums/{album}/media/{item}");

    let body = visitor.get(&photo(&big)).await.body;
    assert!(body["full_resolution"].is_null(), "downloads are off");
    let sources = body["image"]["sources"].as_array().unwrap();
    assert!(
        sources.iter().all(|s| s["size"] != "full"),
        "never among the sizes browsers pick from"
    );
    let full_url = format!(
        "{}full.jpeg",
        sources[0]["url"]
            .as_str()
            .unwrap()
            .rsplit_once('/')
            .unwrap()
            .0
            .to_owned()
            + "/"
    );
    assert_eq!(
        crate::media::serve::tests::fetch(&f, None, &full_url, &[])
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    set_downloads(&mut anna, &album, "full").await;
    let body = visitor.get(&photo(&big)).await.body;
    let full = &body["full_resolution"];
    assert_eq!(full["width"], 4000, "{body}");
    let formats: Vec<&str> = full["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["format"].as_str().unwrap())
        .collect();
    assert_eq!(formats, ["avif", "jpeg"]);
    assert!(full["bytes"].as_i64().unwrap() > 0);
    let reply = crate::media::serve::tests::fetch(&f, None, &full_url, &[]).await;
    assert_eq!(reply.status, StatusCode::OK);
    // Only colour profile and copyright, like every derivative.
    let path = src.path().join("full.jpg");
    std::fs::write(&path, &reply.body).unwrap();
    assert!(tags_of(&path).get("IFD0:Model").is_none());

    // Small photos have none: the largest web size already shows them whole.
    assert!(visitor.get(&photo(&small)).await.body["full_resolution"].is_null());
    // And the web-size download stays the web size.
    let offers = visitor.get(&photo(&big)).await.body["downloads"].clone();
    let web = offers
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["kind"] == "web")
        .unwrap();
    assert_eq!(web["width"], 3200);
}

/// The request waits for a file the worker makes meanwhile: one request,
/// and the download starts as soon as the file exists.
#[sqlx::test(migrations = "../../migrations")]
async fn a_download_request_waits_for_its_file(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Waiting").await;
    set_visibility(&db, &album, "public").await;
    set_downloads(&mut anna, &album, "full").await;
    let src = tempfile::tempdir().unwrap();
    let file = test_image(src.path(), "photo.jpg", 2000, 1500, &[]);
    let (_, short) = uploaded(&f, &album, &file).await;
    let mut state = f.state.clone();
    state.download_wait = std::time::Duration::from_secs(10);
    let mut visitor = Browser::new(state);
    let path = format!("/api/v1/albums/{album}/media/{short}/downloads/original");

    // The worker, half a second after the request.
    let worker = {
        let f_db = db.clone();
        let media = Arc::clone(&f.media);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                let payloads: Vec<Value> = sqlx::query_scalar(
                    "DELETE FROM jobs WHERE kind = 'prepare_download' RETURNING payload",
                )
                .fetch_all(&f_db)
                .await
                .unwrap();
                for payload in &payloads {
                    job(
                        JobContext::for_tests(f_db.clone(), payload.clone()),
                        Arc::clone(&media),
                    )
                    .await
                    .unwrap();
                }
                if !payloads.is_empty() {
                    return;
                }
            }
        })
    };
    let started = std::time::Instant::now();
    let reply = visitor.get(&path).await;
    assert_eq!(reply.body["ready"], true, "{}", reply.body);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(8),
        "answered when ready, not at the deadline: {:?}",
        started.elapsed()
    );
    worker.await.unwrap();
}
