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

/// The SDR derivatives of an item.
async fn derivatives(db: &PgPool, item: Uuid) -> Vec<Derivative> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT size, format, width, height, color_space, storage_path FROM media_files
         WHERE item_id = $1 AND role = 'derivative' AND NOT is_hdr ORDER BY size, format",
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
    for hidden in ["Orientation", "GPS", "SERIAL", "Artist"] {
        assert!(!tags.contains(hidden), "{hidden} in derivative:\n{tags}");
    }
    // The artist became the photo's creator, which travels as copyright
    // (#43), and only there.
    for line in tags.lines().filter(|l| l.contains("Somebody")) {
        assert!(
            line.contains("[XMP]") && line.contains("Creator") || line.contains("By-line"),
            "the creator outside the copyright fields: {line}"
        );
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

// --- HDR -------------------------------------------------------------------

/// Whether this machine has the HDR tools: vips with Ultra HDR and CICP
/// support (8.18 or later), `ultrahdr_app` and `heif-dec`. Without them
/// (Ubuntu 24.04's vips is 8.15), the HDR tests have nothing to run.
fn hdr_tools() -> bool {
    let ok = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .output()
            .map(|o| o.status.success() || !o.stdout.is_empty() || !o.stderr.is_empty())
            .unwrap_or(false)
    };
    let vips_ops = std::process::Command::new("vips")
        .args(["-l"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let found = vips_ops.contains("uhdrsave")
        && vips_ops.contains("CICP2scRGB")
        && ok("ultrahdr_app", &[])
        && ok("heif-dec", &["--version"]);
    if !found {
        eprintln!("skipped: the HDR tools (vips 8.18+, ultrahdr_app, heif-dec) are missing");
    }
    found
}

fn vips_cli(args: &[&str]) {
    let status = std::process::Command::new("vips")
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "vips {args:?}");
}

/// A linear-light (scRGB) image: a ramp from black to 4× SDR white, so the
/// right part has highlights an SDR image can't hold. In vips's own format,
/// which keeps every property.
fn hdr_ramp(dir: &Path) -> std::path::PathBuf {
    let p = |n: &str| dir.join(n).display().to_string();
    vips_cli(&["grey", &p("ramp.v"), "1200", "800"]);
    vips_cli(&["linear", &p("ramp.v"), &p("bright.v"), "4", "0"]);
    vips_cli(&[
        "bandjoin",
        &format!("{} {} {}", p("bright.v"), p("bright.v"), p("bright.v")),
        &p("rgb.v"),
    ]);
    vips_cli(&[
        "copy",
        &p("rgb.v"),
        &p("scrgb.v"),
        "--interpretation",
        "scrgb",
    ]);
    dir.join("scrgb.v")
}

/// The ramp as a PQ or HLG AVIF (10 bit, BT.2020).
fn transfer_avif(dir: &Path, transfer: &str) -> std::path::PathBuf {
    let ramp = hdr_ramp(dir);
    let coded = dir.join(format!("{transfer}.v"));
    let out = dir.join(format!("{transfer}.avif"));
    vips_cli(&[
        "scRGB2CICP",
        ramp.to_str().unwrap(),
        coded.to_str().unwrap(),
        "--colour-primaries",
        "bt2020",
        "--transfer-characteristics",
        transfer,
        "--depth",
        "16",
    ]);
    vips_cli(&[
        "heifsave",
        coded.to_str().unwrap(),
        out.to_str().unwrap(),
        "--compression",
        "av1",
        "--bitdepth",
        "10",
    ]);
    out
}

/// The ramp as an Ultra HDR JPEG.
fn ultra_hdr_jpeg(dir: &Path) -> std::path::PathBuf {
    let ramp = hdr_ramp(dir);
    let out = dir.join("ultra-hdr.jpg");
    vips_cli(&["uhdrsave", ramp.to_str().unwrap(), out.to_str().unwrap()]);
    out
}

/// libultrahdr's metadata for a gain-map JPEG, or `None` if it isn't one.
fn gain_map_metadata(path: &Path) -> Option<String> {
    let out = std::process::Command::new("ultrahdr_app")
        .args(["-m", "1", "-P", "-j", path.to_str().unwrap()])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.contains("Ultra HDR Image: Yes").then_some(text)
}

fn max_boost(metadata: &str) -> f64 {
    metadata
        .lines()
        .find_map(|l| l.trim().strip_prefix("--maxContentBoost "))
        .and_then(|v| v.split_whitespace().next()?.parse().ok())
        .unwrap()
}

/// Checks the HDR outcome of one processed file and returns the largest
/// boost of its HDR versions.
async fn check_hdr(f: &Fixture, item: Uuid, expected: &str) -> f64 {
    let format: Option<String> =
        sqlx::query_scalar("SELECT hdr_format FROM media_items WHERE id = $1")
            .bind(item)
            .fetch_one(&f.state.db)
            .await
            .unwrap();
    assert_eq!(format.as_deref(), Some(expected));
    let rows: Vec<(String, String, bool, String, i32, i32)> = sqlx::query_as(
        "SELECT size, format, is_hdr, storage_path, width, height FROM media_files
         WHERE item_id = $1 AND role = 'derivative' ORDER BY size, is_hdr",
    )
    .bind(item)
    .fetch_all(&f.state.db)
    .await
    .unwrap();
    let sizes: Vec<&str> = rows
        .iter()
        .filter(|r| !r.2 && r.1 == "jpeg" && r.0 != "preview")
        .map(|r| r.0.as_str())
        .collect();
    let hdr: Vec<_> = rows.iter().filter(|r| r.2).collect();
    assert_eq!(
        hdr.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
        sizes,
        "an HDR version for every size"
    );
    let mut boost: f64 = 0.0;
    for (size, format, _, path, width, height) in hdr {
        assert_eq!(format, "jpeg");
        let file = f.media.storage.path(path).unwrap();
        let metadata = gain_map_metadata(&file).unwrap_or_else(|| panic!("{size}: no gain map"));
        boost = boost.max(max_boost(&metadata));
        let sdr = rows
            .iter()
            .find(|r| &r.0 == size && r.1 == "jpeg" && !r.2)
            .unwrap();
        assert_eq!(
            (width, height),
            (&sdr.4, &sdr.5),
            "{size}: same size as the SDR version"
        );
        // Only colour profile and HDR data: no camera, time or position.
        let tags = std::process::Command::new("exiftool")
            .args([
                "-s",
                "-G",
                "-EXIF:all",
                "-XMP-exif:all",
                "-GPS:all",
                "-MakerNotes:all",
            ])
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&tags.stdout).trim().is_empty(),
            "{size}: {}",
            String::from_utf8_lossy(&tags.stdout)
        );
    }
    boost
}

#[sqlx::test(migrations = "../../migrations")]
async fn ultra_hdr_jpegs_get_hdr_versions(db: PgPool) {
    if !hdr_tools() {
        return;
    }
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Sunset").await;
    let src = tempfile::tempdir().unwrap();
    let input = ultra_hdr_jpeg(src.path());
    let original = max_boost(&gain_map_metadata(&input).unwrap());
    let item = process_file(&f, &album, &input).await;
    let boost = check_hdr(&f, item, "gain_map").await;
    assert!(
        (boost - original).abs() < 1e-3,
        "{boost} vs {original}: metadata taken over"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn pq_and_hlg_images_get_a_tone_mapped_sdr_version_and_a_gain_map(db: PgPool) {
    if !hdr_tools() {
        return;
    }
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Sunset").await;
    for (transfer, kind) in [("pq", "pq"), ("hlg", "hlg")] {
        let src = tempfile::tempdir().unwrap();
        let input = transfer_avif(src.path(), transfer);
        let item = process_file(&f, &album, &input).await;
        let boost = check_hdr(&f, item, kind).await;
        // The ramp peaks at 4× SDR white. The boost over the tone-mapped SDR
        // image is a little more, never libultrahdr's 49× for 10,000 nits.
        assert!((3.0..12.0).contains(&boost), "{transfer}: boost {boost}");
        // Tone-mapped, not clipped: the bright end of the SDR version isn't
        // a flat white band.
        let made = derivatives(&db, item).await;
        let jpeg = made
            .iter()
            .find(|d| d.size == "800" && d.format == "jpeg")
            .unwrap();
        let path = f.media.storage.path(&jpeg.path).unwrap();
        let p = |n: &str| src.path().join(n).display().to_string();
        vips_cli(&[
            "extract_area",
            path.to_str().unwrap(),
            &p("a.v"),
            "600",
            "0",
            "50",
            "50",
        ]);
        vips_cli(&[
            "extract_area",
            path.to_str().unwrap(),
            &p("b.v"),
            "740",
            "0",
            "50",
            "50",
        ]);
        let mean = |file: &str| -> f64 {
            let out = std::process::Command::new("vips")
                .args(["avg", file])
                .env("LANG", "C")
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
        };
        let (a, b) = (mean(&p("a.v")), mean(&p("b.v")));
        assert!(b > a + 3.0, "{transfer}: highlights clipped ({a} → {b})");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn sdr_photos_get_no_hdr_versions(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let src = tempfile::tempdir().unwrap();
    let jpeg = image(src.path(), "photo.jpg", 1200, 800, &[]);
    let item = process_file(&f, &album, &jpeg).await;
    let (format, hdr_files): (Option<String>, i64) = sqlx::query_as(
        "SELECT m.hdr_format, (SELECT count(*) FROM media_files f WHERE f.item_id = m.id AND f.is_hdr)
         FROM media_items m WHERE m.id = $1",
    )
    .bind(item)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((format, hdr_files), (None, 0));
}

/// The Apple samples from the HDR prototype (#38), when present locally.
#[sqlx::test(migrations = "../../migrations")]
async fn apple_gain_maps_become_iso_gain_maps(db: PgPool) {
    if !hdr_tools() {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-files");
    // Photomator JPEG (headroom 3.48 from the maker notes) and iPhone HEIC
    // (headroom 2.975 from XMP).
    let samples = [("IMG_7267.jpg", 3.4826), ("IMG_8021.HEIC", 2.9752)];
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Apple").await;
    for (name, headroom) in samples {
        let input = root.join(name);
        if !input.exists() {
            continue;
        }
        let item = process_file(&f, &album, &input).await;
        let boost = check_hdr(&f, item, "apple").await;
        assert!((boost - headroom).abs() < 1e-3, "{name}: {boost}");
    }
}

// --- Copyright -------------------------------------------------------------

/// Copyright fields of a file as exiftool reads them back.
fn copyright_tags(path: &Path) -> serde_json::Value {
    let out = std::process::Command::new("exiftool")
        .args([
            "-json",
            "-G1",
            "-XMP-dc:Creator",
            "-XMP-dc:Rights",
            "-XMP-xmpRights:UsageTerms",
            "-XMP-xmpRights:WebStatement",
            "-IPTC:By-line",
            "-IPTC:CopyrightNotice",
        ])
        .arg(path)
        .output()
        .unwrap();
    let list: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    list.into_iter().next().unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn copyright_travels_with_every_file(db: PgPool) {
    let mut f = fixture(&db);
    Arc::get_mut(&mut f.media).unwrap().public_url = Some("https://photos.example.com".into());
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    sqlx::query(
        "UPDATE albums SET copyright_creator = 'Anna Müller', copyright_notice = '© 2026 Anna Müller',
                copyright_usage_terms = 'Ask before reuse' WHERE short_id = $1",
    )
    .bind(&album)
    .execute(&db)
    .await
    .unwrap();
    let src = tempfile::tempdir().unwrap();
    let mut inputs = vec![image(src.path(), "photo.jpg", 1000, 700, &[])];
    if hdr_tools() {
        inputs.push(ultra_hdr_jpeg(src.path()));
    }
    for input in inputs {
        let item = process_file(&f, &album, &input).await;
        let files: Vec<(String, String, bool, String)> = sqlx::query_as(
            "SELECT size, format, is_hdr, storage_path FROM media_files
             WHERE item_id = $1 AND role = 'derivative'",
        )
        .bind(item)
        .fetch_all(&db)
        .await
        .unwrap();
        assert!(files.len() > 4);
        for (size, format, hdr, path) in files {
            let file = f.media.storage.path(&path).unwrap();
            let tags = copyright_tags(&file);
            let what = format!("{size} {format} hdr={hdr}");
            assert_eq!(tags["XMP-dc:Creator"], "Anna Müller", "{what}");
            assert_eq!(tags["XMP-dc:Rights"], "© 2026 Anna Müller", "{what}");
            assert_eq!(
                tags["XMP-xmpRights:UsageTerms"], "Ask before reuse",
                "{what}"
            );
            assert_eq!(
                tags["XMP-xmpRights:WebStatement"], "https://photos.example.com",
                "{what}: the site's address, not the photo's page"
            );
            if format == "jpeg" {
                assert_eq!(tags["IPTC:By-line"], "Anna Müller", "{what}");
                assert_eq!(tags["IPTC:CopyrightNotice"], "© 2026 Anna Müller", "{what}");
            }
            if hdr {
                assert!(gain_map_metadata(&file).is_some(), "{what}: gain map kept");
            }
        }
    }
}
