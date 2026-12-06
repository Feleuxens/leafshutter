//! Helpers shared by the tests: an app with media storage in a temporary
//! folder, stored photos, test images and the media tools (run directly, as
//! trusted test setup).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sqlx::PgPool;

use crate::api::AppState;
use crate::api::album_tests::add_item;
use crate::media::process::MediaContext;
use crate::storage::{LOCAL_TARGET, Storage};

/// The app and the worker's media context, sharing one storage folder.
pub struct Fixture {
    pub state: AppState,
    pub media: Arc<MediaContext>,
    _dir: tempfile::TempDir,
}

pub fn fixture(db: &PgPool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::for_tests(db.clone());
    state.storage = Arc::new(Storage::new(dir.path()).unwrap());
    let media = Arc::new(MediaContext {
        storage: Storage::new(dir.path()).unwrap(),
        limits: crate::media::tools::LiveLimits::new(crate::media::tools::tests::limits()),
        settings: state.settings.clone(),
        public_url: None,
        chevereto: crate::config::CheveretoSource::default(),
    });
    Fixture {
        state,
        media,
        _dir: dir,
    }
}

/// A [`fixture`] whose processing makes two sizes in JPEG only, for tests
/// that need processed photos but don't check the set of derivatives (that
/// is `media/derivatives/tests.rs`). Two sizes, so "the largest size" still
/// means something. AVIF encoding of every default size would otherwise
/// take most of the test run.
pub async fn small_fixture(db: &PgPool) -> Fixture {
    let f = fixture(db);
    let settings = &f.state.settings;
    settings
        .set(&crate::settings::DERIVATIVE_SIZES, &vec![400, 800], None)
        .await
        .unwrap();
    settings
        .set(
            &crate::settings::DERIVATIVE_FORMATS,
            &vec!["jpeg".to_owned()],
            None,
        )
        .await
        .unwrap();
    f
}

/// The content of the files [`stored_photo`] stores.
pub const BYTES: &[u8] = b"0123456789abcdefghij";

/// A photo in `album` with a stored original and one 400 px JPEG derivative.
/// Returns its short ID and the stored files (original, derivative).
pub async fn stored_photo(
    state: &AppState,
    album: &str,
    captured: Option<&str>,
) -> (String, Vec<PathBuf>) {
    let short = add_item(&state.db, album, "image", captured).await;
    let mut paths = Vec::new();
    for role in ["original", "derivative"] {
        let relative = Storage::random_path("jpeg");
        let source = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(source.path(), BYTES).unwrap();
        state.storage.put(source.path(), &relative).unwrap();
        sqlx::query(
            "INSERT INTO media_files (id, item_id, role, item_version, generation, size, format, byte_size, storage_target_id, storage_path)
             SELECT $1, id, $2, 1, 1, CASE WHEN $2 = 'derivative' THEN '400' END, 'jpeg', $3, $4, $5 FROM media_items WHERE short_id = $6",
        )
        .bind(crate::db::new_id())
        .bind(role)
        .bind(BYTES.len() as i64)
        .bind(LOCAL_TARGET)
        .bind(&relative)
        .bind(&short)
        .execute(&state.db)
        .await
        .unwrap();
        paths.push(state.storage.path(&relative).unwrap());
    }
    (short, paths)
}

/// Runs vips and fails the test if it fails.
pub fn vips(args: &[&str]) {
    let ok = std::process::Command::new("vips")
        .args(args)
        .status()
        .expect("vips is installed");
    assert!(ok.success(), "vips {args:?}");
}

/// Runs exiftool and returns what it prints; fails the test if it fails.
pub fn exiftool(args: &[&str]) -> String {
    let out = std::process::Command::new("exiftool")
        .args(args)
        .output()
        .expect("exiftool is installed");
    assert!(
        out.status.success(),
        "exiftool {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A colour noise image of `width` × `height`, in the format of `name`'s
/// extension; `extra` are save options for vips, such as `--Q 90`.
pub fn test_image(dir: &Path, name: &str, width: u32, height: u32, extra: &[&str]) -> PathBuf {
    let p = |suffix: &str| dir.join(format!("{name}{suffix}")).display().to_string();
    let (noise, grey, rgb, path) = (p("-noise.v"), p("-grey.v"), p("-rgb.v"), p(""));
    vips(&[
        "gaussnoise",
        &noise,
        &width.to_string(),
        &height.to_string(),
    ]);
    vips(&["colourspace", &noise, &grey, "srgb"]);
    // Three bands from the one-band noise.
    vips(&["bandjoin", &format!("{grey} {grey} {grey}"), &rgb]);
    let mut args = vec!["copy", rgb.as_str(), path.as_str()];
    args.extend_from_slice(extra);
    vips(&args);
    PathBuf::from(path)
}

/// Runs ffmpeg (trusted test setup, outside the sandbox) and fails the test
/// if it fails.
pub fn ffmpeg(args: &[&str]) {
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-v", "error", "-y"])
        .args(args)
        .output()
        .expect("ffmpeg is installed");
    assert!(
        out.status.success(),
        "ffmpeg {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Whether the installed ffmpeg can tone-map HDR video (FFmpeg 8.0 and
/// later). HDR video tests are skipped without it.
pub fn ffmpeg_tone_maps() -> bool {
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-h", "filter=scale"])
        .output()
        .expect("ffmpeg is installed");
    let found = String::from_utf8_lossy(&out.stdout).contains("intent");
    if !found {
        eprintln!("skipped: ffmpeg is older than 8.0 and can't tone-map HDR video");
    }
    found
}

/// A test-pattern video of `seconds` with a tone, as H.264 in MP4 or MOV
/// (from `name`'s extension). `extra` are output options, such as
/// `-display_rotation` metadata or HDR colour tags.
pub fn test_video(dir: &Path, name: &str, width: u32, height: u32, seconds: f64) -> PathBuf {
    let path = dir.join(name);
    let pattern = format!("testsrc2=s={width}x{height}:r=30:d={seconds}");
    let tone = format!("sine=d={seconds}");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        &pattern,
        "-f",
        "lavfi",
        "-i",
        &tone,
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-shortest",
        path.to_str().unwrap(),
    ]);
    path
}

/// A 10-bit HEVC video tagged as HLG BT.2020, like an iPhone's HDR video.
pub fn test_hlg_video(dir: &Path, name: &str, width: u32, height: u32, seconds: f64) -> PathBuf {
    let path = dir.join(name);
    let pattern = format!(
        "smptehdbars=s={width}x{height}:r=30:d={seconds},format=yuv420p10le,\
         setparams=color_primaries=bt2020:color_trc=arib-std-b67:colorspace=bt2020nc:range=tv"
    );
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        &pattern,
        "-c:v",
        "libx265",
        "-preset",
        "ultrafast",
        "-x265-params",
        "log-level=error",
        "-tag:v",
        "hvc1",
        "-color_primaries",
        "bt2020",
        "-color_trc",
        "arib-std-b67",
        "-colorspace",
        "bt2020nc",
        path.to_str().unwrap(),
    ]);
    path
}
