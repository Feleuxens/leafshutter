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
    });
    Fixture {
        state,
        media,
        _dir: dir,
    }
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
