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

/// Whether vips can write Ultra HDR JPEGs (8.18 and later); tests that need
/// one are skipped without it.
pub fn has_uhdrsave() -> bool {
    let ops = std::process::Command::new("vips")
        .arg("-l")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let found = ops.contains("uhdrsave");
    if !found {
        eprintln!("skipped: vips can't write Ultra HDR JPEGs (8.18 or later needed)");
    }
    found
}

/// A JPEG with a second image indexed by MPF, the way gain-map JPEGs store
/// their gain map: a noise image of `width` × `height` and a half-size one.
/// Needs only vips, unlike a real gain map.
pub fn test_mpf_jpeg(dir: &Path, name: &str, width: u32, height: u32) -> PathBuf {
    let primary = test_image(dir, &format!("{name}-primary.jpg"), width, height, &[]);
    let second = test_image(
        dir,
        &format!("{name}-second.jpg"),
        width / 2,
        height / 2,
        &[],
    );
    let (primary, second) = (
        std::fs::read(primary).unwrap(),
        std::fs::read(second).unwrap(),
    );
    // The index goes after the JFIF and EXIF segments, where cameras put it:
    // exiftool doesn't move MPF offsets, so the segments it rewrites must come
    // first. "MPF\0", then a big-endian TIFF structure with version, image
    // count and two 16-byte entries; its offsets count from its header.
    const SEGMENT: usize = 90;
    let mut at = 2;
    while matches!(primary[at + 1], 0xE0 | 0xE1) {
        at += 2 + usize::from(u16::from_be_bytes([primary[at + 2], primary[at + 3]]));
    }
    let tiff_start = at + 4 + 4;
    let primary_size = u32::try_from(primary.len() + SEGMENT).unwrap();
    let second_size = u32::try_from(second.len()).unwrap();
    let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
    tiff.extend_from_slice(&3u16.to_be_bytes());
    let entry = |tiff: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: [u8; 4]| {
        tiff.extend_from_slice(&tag.to_be_bytes());
        tiff.extend_from_slice(&kind.to_be_bytes());
        tiff.extend_from_slice(&count.to_be_bytes());
        tiff.extend_from_slice(&value);
    };
    entry(&mut tiff, 0xB000, 7, 4, *b"0100");
    entry(&mut tiff, 0xB001, 4, 1, 2u32.to_be_bytes());
    entry(&mut tiff, 0xB002, 7, 32, 50u32.to_be_bytes());
    tiff.extend_from_slice(&0u32.to_be_bytes());
    for (attributes, size, offset) in [
        // Baseline MP primary image, then a dependent image.
        (0x0003_0000u32, primary_size, 0u32),
        (
            0,
            second_size,
            primary_size - u32::try_from(tiff_start).unwrap(),
        ),
    ] {
        tiff.extend_from_slice(&attributes.to_be_bytes());
        tiff.extend_from_slice(&size.to_be_bytes());
        tiff.extend_from_slice(&offset.to_be_bytes());
        tiff.extend_from_slice(&[0; 4]);
    }
    let mut segment = vec![0xFF, 0xE2];
    segment.extend_from_slice(&u16::try_from(SEGMENT - 2).unwrap().to_be_bytes());
    segment.extend_from_slice(b"MPF\0");
    segment.extend_from_slice(&tiff);
    assert_eq!(segment.len(), SEGMENT);
    let mut bytes = primary[..at].to_vec();
    bytes.extend_from_slice(&segment);
    bytes.extend_from_slice(&primary[at..]);
    bytes.extend_from_slice(&second);
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Adds Apple's gain curve to a gain-map JPEG, as Photomator writes it: an
/// APP10 segment (`AROT`) right after the MPF index, with the index's
/// offsets moved past it. exiftool 13.25 (Debian 13) deleted this segment
/// when removing metadata without moving the offsets, so the gain map was
/// lost.
pub fn add_apple_gain_curve(path: &Path) {
    let mut bytes = std::fs::read(path).unwrap();
    // The curve: "AROT\0\0", a count, then that many values.
    let mut payload = b"AROT\0\0".to_vec();
    let curve: [u32; 8] = [0, 4_000, 9_000, 16_000, 25_000, 36_000, 49_000, 64_000];
    payload.extend_from_slice(&(curve.len() as u32).to_be_bytes());
    for value in curve {
        payload.extend_from_slice(&value.to_be_bytes());
    }
    let mut segment = vec![0xFF, 0xEA];
    segment.extend_from_slice(&u16::try_from(payload.len() + 2).unwrap().to_be_bytes());
    segment.extend_from_slice(&payload);
    let added = u32::try_from(segment.len()).unwrap();

    // Find the APP2 segment with the MPF index.
    let mut at = 2;
    let mpf = loop {
        assert_eq!(bytes[at], 0xFF, "a JPEG marker at {at}");
        let marker = bytes[at + 1];
        assert_ne!(marker, 0xDA, "the JPEG has no MPF index");
        let length = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        if marker == 0xE2 && bytes[at + 4..].starts_with(b"MPF\0") {
            break at;
        }
        at += 2 + length;
    };
    let end = mpf + 2 + usize::from(u16::from_be_bytes([bytes[mpf + 2], bytes[mpf + 3]]));

    // The index is a TIFF structure; its offsets count from its header.
    let tiff = mpf + 8;
    let big = &bytes[tiff..tiff + 2] == b"MM";
    let u16_at = |b: &[u8], i: usize| {
        let v = [b[i], b[i + 1]];
        if big {
            u16::from_be_bytes(v)
        } else {
            u16::from_le_bytes(v)
        }
    };
    let u32_at = |b: &[u8], i: usize| {
        let v = [b[i], b[i + 1], b[i + 2], b[i + 3]];
        if big {
            u32::from_be_bytes(v)
        } else {
            u32::from_le_bytes(v)
        }
    };
    let put = |b: &mut [u8], i: usize, v: u32| {
        let v = if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        b[i..i + 4].copy_from_slice(&v);
    };
    let ifd = tiff + u32_at(&bytes, tiff + 4) as usize;
    let entries = (0..usize::from(u16_at(&bytes, ifd)))
        .map(|n| ifd + 2 + 12 * n)
        .find(|&e| u16_at(&bytes, e) == 0xB002)
        .expect("an MP entry list");
    let (count, list) = (
        u32_at(&bytes, entries + 4) as usize / 16,
        tiff + u32_at(&bytes, entries + 8) as usize,
    );
    for n in 0..count {
        // Each entry: attributes, size, offset, two dependent images.
        let entry = list + 16 * n;
        if n == 0 {
            // The primary image now includes the new segment.
            let size = u32_at(&bytes, entry + 4);
            put(&mut bytes, entry + 4, size + added);
        } else {
            let offset = u32_at(&bytes, entry + 8);
            put(&mut bytes, entry + 8, offset + added);
        }
    }
    bytes.splice(end..end, segment);
    std::fs::write(path, bytes).unwrap();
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

/// A 10-bit HEVC HDR10 video: PQ BT.2020, with a mastering display of
/// `mastering_nits` when given. Untagged (`tagged` false), it carries the
/// same pixels without colour tags, as ffprobe shows Dolby Vision profile 5.
pub fn test_pq_video(
    dir: &Path,
    name: &str,
    (width, height): (u32, u32),
    seconds: f64,
    tagged: bool,
    mastering_nits: Option<u32>,
) -> PathBuf {
    let path = dir.join(name);
    let mut pattern = format!("smptehdbars=s={width}x{height}:r=30:d={seconds},format=yuv420p10le");
    let mut params = "log-level=error".to_owned();
    let mut args: Vec<String> = Vec::new();
    if tagged {
        pattern.push_str(
            ",setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv",
        );
        args.extend(
            [
                "-color_primaries",
                "bt2020",
                "-color_trc",
                "smpte2084",
                "-colorspace",
                "bt2020nc",
            ]
            .map(str::to_owned),
        );
    }
    if let Some(nits) = mastering_nits {
        params.push_str(&format!(
            ":hdr10=1:master-display=G(13250,34500)B(7500,3000)R(34000,16000)\
             WP(15635,16450)L({},1):max-cll={nits},400",
            nits * 10_000
        ));
    }
    let mut all: Vec<String> = ["-f", "lavfi", "-i"].map(str::to_owned).to_vec();
    all.push(pattern);
    all.extend(["-c:v", "libx265", "-preset", "ultrafast", "-x265-params"].map(str::to_owned));
    all.push(params);
    all.extend(["-tag:v", "hvc1"].map(str::to_owned));
    all.extend(args);
    all.push(path.to_str().unwrap().to_owned());
    ffmpeg(&all.iter().map(String::as_str).collect::<Vec<_>>());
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
