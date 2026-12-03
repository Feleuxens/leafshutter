//! Derivatives from generated images in every accepted format. No images are
//! committed; the optional fixtures in test-files/ are used when present.

use std::path::Path;
use std::sync::Arc;

use serde_json::json;
use sqlx::PgPool;

use super::*;
use crate::api::AppState;
use crate::api::album_tests::User;
use crate::media::process::{MediaContext, process};
use crate::media::tools::tests::limits;

#[test]
fn sizes_never_exceed_the_original() {
    let configured = [400, 800, 1600, 2400, 3200];
    assert_eq!(sizes_for(6000, &configured), [400, 800, 1600, 2400, 3200]);
    assert_eq!(sizes_for(2000, &configured), [400, 800, 1600]);
    assert_eq!(sizes_for(800, &configured), [400, 800]);
    assert_eq!(
        sizes_for(300, &configured),
        [300],
        "a small image keeps its own size"
    );
    assert_eq!(sizes_for(1000, &[800, 400, 800]), [400, 800]);
}

#[test]
fn colours_stay_or_become_p3() {
    assert_eq!(colour_for(Some("Display P3")), Colour::Keep("Display P3"));
    assert_eq!(colour_for(Some("sP3C")), Colour::Keep("Display P3"));
    assert_eq!(colour_for(Some("sRGB IEC61966-2.1")), Colour::Keep("sRGB"));
    assert_eq!(colour_for(None), Colour::Keep("sRGB"));
    assert_eq!(colour_for(Some("Adobe RGB (1998)")), Colour::ToP3);
    assert_eq!(colour_for(Some("ProPhoto RGB")), Colour::ToP3);
}

/// Makes a test image with vips (trusted setup, outside the sandbox).
fn image(dir: &Path, name: &str, width: u32, height: u32, extra: &[&str]) -> std::path::PathBuf {
    let path = dir.join(name);
    let raw = dir.join(format!("{name}.v"));
    let ok = std::process::Command::new("vips")
        .args([
            "gaussnoise",
            raw.to_str().unwrap(),
            &width.to_string(),
            &height.to_string(),
        ])
        .status()
        .unwrap()
        .success()
        && std::process::Command::new("vips")
            .args([
                "colourspace",
                raw.to_str().unwrap(),
                dir.join(format!("{name}-rgb.v")).to_str().unwrap(),
                "srgb",
            ])
            .status()
            .unwrap()
            .success();
    assert!(ok);
    let rgb = dir.join(format!("{name}-rgb.v"));
    // Three bands from a one-band noise image.
    let three = dir.join(format!("{name}-3.v"));
    assert!(
        std::process::Command::new("vips")
            .args([
                "bandjoin",
                &format!("{} {} {}", rgb.display(), rgb.display(), rgb.display()),
                three.to_str().unwrap()
            ])
            .status()
            .unwrap()
            .success()
    );
    let mut args = vec![
        "copy".to_owned(),
        three.display().to_string(),
        path.display().to_string(),
    ];
    args.extend(extra.iter().map(|s| (*s).to_owned()));
    assert!(
        std::process::Command::new("vips")
            .args(&args)
            .status()
            .unwrap()
            .success(),
        "cannot make {name}"
    );
    path
}

fn exif_profile(path: &Path) -> String {
    let out = std::process::Command::new("exiftool")
        .args(["-s3", "-ICC_Profile:ProfileDescription"])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

struct Fixture {
    state: AppState,
    media: Arc<MediaContext>,
    _dir: tempfile::TempDir,
}

fn fixture(db: &PgPool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let media = Arc::new(MediaContext {
        storage: Storage::new(&dir.path().join("media")).unwrap(),
        limits: limits(),
        settings: crate::settings::Settings::new(
            db.clone(),
            crate::settings::cipher::test_cipher(),
        ),
    });
    Fixture {
        state: AppState::for_tests(db.clone()),
        media,
        _dir: dir,
    }
}

/// Stores `file` as an item's original and runs the processing job.
async fn process_file(f: &Fixture, album: &str, file: &Path) -> Uuid {
    let path = Storage::random_path("img");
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
    .bind(LOCAL_TARGET)
    .bind(&path)
    .execute(&f.state.db)
    .await
    .unwrap();
    let ctx = crate::jobs::JobContext::for_tests(f.state.db.clone(), json!({ "item": id }));
    process(ctx, Arc::clone(&f.media)).await.unwrap();
    id
}

struct Derivative {
    size: String,
    format: String,
    width: i32,
    height: i32,
    color_space: String,
    path: String,
}

type Row = (
    Option<String>,
    String,
    Option<i32>,
    Option<i32>,
    Option<String>,
    String,
);

async fn derivatives(db: &PgPool, item: Uuid) -> Vec<Derivative> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT size, format, width, height, color_space, storage_path FROM media_files
         WHERE item_id = $1 AND role = 'derivative' ORDER BY size, format",
    )
    .bind(item)
    .fetch_all(db)
    .await
    .unwrap();
    rows.into_iter()
        .map(|r| Derivative {
            size: r.0.unwrap(),
            format: r.1,
            width: r.2.unwrap(),
            height: r.3.unwrap(),
            color_space: r.4.unwrap(),
            path: r.5,
        })
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_jpeg_gets_every_size_and_format_a_preview_and_a_placeholder(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let src = tempfile::tempdir().unwrap();
    let jpeg = image(src.path(), "photo.jpg", 2000, 1200, &[]);

    let item = process_file(&f, &album, &jpeg).await;
    let made = derivatives(&db, item).await;
    let sizes: std::collections::BTreeSet<&str> = made.iter().map(|d| d.size.as_str()).collect();
    assert_eq!(
        sizes,
        ["1600", "400", "800", "preview"].into_iter().collect(),
        "never larger than 2000 px"
    );
    for size in ["400", "800", "1600"] {
        let formats: Vec<&str> = made
            .iter()
            .filter(|d| d.size == size)
            .map(|d| d.format.as_str())
            .collect();
        assert_eq!(formats, ["avif", "jpeg", "webp"], "size {size}");
    }
    let large = made
        .iter()
        .find(|d| d.size == "1600" && d.format == "jpeg")
        .unwrap();
    assert_eq!((large.width, large.height), (1600, 960));
    let preview = made.iter().find(|d| d.size == "preview").unwrap();
    assert_eq!((preview.format.as_str(), preview.width), ("jpeg", 800));
    for d in &made {
        assert!(
            f.media.storage.path(&d.path).unwrap().exists(),
            "{} {}",
            d.size,
            d.format
        );
    }
    let placeholder: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT placeholder FROM media_items WHERE id = $1")
            .bind(item)
            .fetch_one(&db)
            .await
            .unwrap();
    let placeholder = placeholder.unwrap();
    assert!((5..=64).contains(&placeholder.len()));
    let ratio = thumbhash::thumb_hash_to_approximate_aspect_ratio(&placeholder).unwrap();
    assert!((ratio - 2000.0 / 1200.0).abs() < 0.2, "{ratio}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn orientation_is_applied_and_metadata_dropped(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let src = tempfile::tempdir().unwrap();
    let jpeg = image(src.path(), "rotated.jpg", 1200, 800, &[]);
    let tagged = std::process::Command::new("exiftool")
        .args([
            "-overwrite_original",
            "-q",
            "-n",
            "-Orientation=6",
            "-GPSLatitude=50.9",
            "-GPSLatitudeRef=N",
            "-SerialNumber=SERIAL-1",
            "-Artist=Somebody",
        ])
        .arg(&jpeg)
        .status()
        .unwrap();
    assert!(tagged.success());

    let item = process_file(&f, &album, &jpeg).await;
    let made = derivatives(&db, item).await;
    let d = made
        .iter()
        .find(|d| d.size == "800" && d.format == "jpeg")
        .unwrap();
    assert_eq!((d.width, d.height), (533, 800), "turned upright");
    let path = f.media.storage.path(&d.path).unwrap();
    let out = std::process::Command::new("exiftool")
        .args(["-s", "-a", "-G"])
        .arg(&path)
        .output()
        .unwrap();
    let tags = String::from_utf8_lossy(&out.stdout);
    for hidden in ["Orientation", "GPS", "SERIAL", "Somebody"] {
        assert!(!tags.contains(hidden), "{hidden} in derivative:\n{tags}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn colour_profiles_stay_or_become_p3(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let src = tempfile::tempdir().unwrap();

    // sRGB stays sRGB; P3 stays P3.
    let srgb_source = image(src.path(), "srgb.jpg", 900, 600, &[]);
    let srgb = src.path().join("srgb-tagged.jpg");
    assert!(
        std::process::Command::new("vips")
            .args([
                "icc_transform",
                srgb_source.to_str().unwrap(),
                srgb.to_str().unwrap(),
                "srgb"
            ])
            .status()
            .unwrap()
            .success()
    );
    let p3 = src.path().join("p3.jpg");
    assert!(
        std::process::Command::new("vips")
            .args([
                "icc_transform",
                srgb_source.to_str().unwrap(),
                p3.to_str().unwrap(),
                "p3"
            ])
            .status()
            .unwrap()
            .success()
    );

    for (file, label) in [(&srgb, "sRGB"), (&p3, "Display P3")] {
        let item = process_file(&f, &album, file).await;
        let made = derivatives(&db, item).await;
        assert!(made.iter().all(|d| d.color_space == label), "{label}");
        let jpeg = made
            .iter()
            .find(|d| d.format == "jpeg" && d.size == "400")
            .unwrap();
        let profile = exif_profile(&f.media.storage.path(&jpeg.path).unwrap());
        assert!(!profile.is_empty(), "{label}: the profile is embedded");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_accepted_input_format_gives_the_same_set(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let src = tempfile::tempdir().unwrap();
    let mut inputs = vec![
        image(src.path(), "a.png", 1000, 700, &[]),
        image(src.path(), "a.webp", 1000, 700, &[]),
        image(src.path(), "a.tif", 1000, 700, &[]),
        image(src.path(), "a.avif", 1000, 700, &[]),
    ];
    // HEIC can't be encoded by every vips build; the local fixture covers it.
    let heic = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-files/IMG_8021.HEIC");
    if heic.exists() {
        inputs.push(heic);
    }
    for input in inputs {
        let item = process_file(&f, &album, &input).await;
        let made = derivatives(&db, item).await;
        let set: Vec<(String, String)> = made
            .iter()
            .filter(|d| d.size == "400")
            .map(|d| (d.size.clone(), d.format.clone()))
            .take(3)
            .collect();
        assert_eq!(
            set,
            [
                ("400".into(), "avif".into()),
                ("400".into(), "jpeg".into()),
                ("400".into(), "webp".into())
            ],
            "{}",
            input.display()
        );
        assert!(
            made.iter().any(|d| d.size == "preview"),
            "{}",
            input.display()
        );
    }
}

/// The average of each band, as vips reports it per band through `stats`.
fn band_means(path: &Path) -> Vec<f64> {
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("stats.csv");
    assert!(
        std::process::Command::new("vips")
            .args(["stats", path.to_str().unwrap(), csv.to_str().unwrap()])
            .status()
            .unwrap()
            .success()
    );
    let text = std::fs::read_to_string(csv).unwrap();
    // Rows: all bands, then band 1, 2, 3; column 5 is the mean.
    text.lines()
        .skip(1)
        .map(|line| line.split_whitespace().nth(4).unwrap().parse().unwrap())
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn p3_colours_come_through_unchanged(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let src = tempfile::tempdir().unwrap();
    let base = image(src.path(), "base.jpg", 1000, 800, &[]);
    let p3 = src.path().join("p3.jpg");
    assert!(
        std::process::Command::new("vips")
            .args([
                "icc_transform",
                base.to_str().unwrap(),
                &format!("{}[Q=98]", p3.display()),
                "p3"
            ])
            .status()
            .unwrap()
            .success()
    );

    let item = process_file(&f, &album, &p3).await;
    let made = derivatives(&db, item).await;
    let derivative = made
        .iter()
        .find(|d| d.size == "800" && d.format == "jpeg")
        .unwrap();
    let before = band_means(&p3);
    let after = band_means(&f.media.storage.path(&derivative.path).unwrap());
    for (b, a) in before.iter().zip(&after) {
        assert!(
            (b - a).abs() < 3.0,
            "colour shifted: {before:?} → {after:?}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn adobe_rgb_becomes_p3(db: PgPool) {
    let adobe = Path::new("/System/Library/ColorSync/Profiles/AdobeRGB1998.icc");
    if !adobe.exists() {
        // macOS ships this profile; elsewhere the test has nothing to embed.
        return;
    }
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let src = tempfile::tempdir().unwrap();
    let base = image(src.path(), "base.jpg", 1000, 800, &[]);
    let tagged = src.path().join("adobe.jpg");
    assert!(
        std::process::Command::new("vips")
            .args([
                "icc_transform",
                base.to_str().unwrap(),
                tagged.to_str().unwrap(),
                adobe.to_str().unwrap()
            ])
            .status()
            .unwrap()
            .success()
    );
    assert!(exif_profile(&tagged).contains("Adobe"));

    let item = process_file(&f, &album, &tagged).await;
    let made = derivatives(&db, item).await;
    assert!(made.iter().all(|d| d.color_space == "Display P3"));
    let jpeg = made
        .iter()
        .find(|d| d.size == "400" && d.format == "jpeg")
        .unwrap();
    let profile = exif_profile(&f.media.storage.path(&jpeg.path).unwrap());
    assert!(
        !profile.contains("Adobe") && !profile.is_empty(),
        "embedded: {profile}"
    );
}
