//! Untrusted files must fail cleanly. Test files are generated here; no
//! images are committed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;

/// The built `leafshutter` binary provides the sandbox. `just test-rust`
/// builds it before the tests.
pub(crate) fn limits() -> Limits {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    let sandbox = target.join("debug/leafshutter");
    assert!(
        sandbox.exists(),
        "{} is missing; run `cargo build --bin leafshutter` first",
        sandbox.display()
    );
    Limits {
        timeout: Duration::from_secs(20),
        memory_mib: 1024,
        max_pixels: 50_000_000,
        cpu_seconds: None,
        sandbox,
        video: crate::media::hardware::Hardware::default(),
        libplacebo: false,
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    chunk.extend_from_slice(&body);
    chunk.extend_from_slice(&crc32(&body).to_be_bytes());
    chunk
}

/// A tiny PNG whose header claims 60,000 × 60,000 pixels.
fn make_bomb(dir: &Path) -> PathBuf {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&60_000u32.to_be_bytes());
    ihdr.extend_from_slice(&60_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend(png_chunk(b"IHDR", &ihdr));
    png.extend(png_chunk(
        b"IDAT",
        &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    ));
    png.extend(png_chunk(b"IEND", &[]));
    let path = dir.join("bomb.png");
    std::fs::write(&path, png).unwrap();
    path
}

#[tokio::test]
async fn a_valid_image_reports_its_size_and_decodes() {
    let dir = tempfile::tempdir().unwrap();
    let jpeg = crate::testing::test_image(dir.path(), "photo.jpg", 640, 480, &[]);
    let work = tempfile::tempdir().unwrap();
    assert_eq!(
        check_pixels(&limits(), &jpeg, work.path()).await.unwrap(),
        (640, 480)
    );
    check_decodes(&limits(), &jpeg, work.path()).await.unwrap();
}

#[tokio::test]
async fn a_truncated_file_fails_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let jpeg = crate::testing::test_image(dir.path(), "photo.jpg", 640, 480, &[]);
    let bytes = std::fs::read(&jpeg).unwrap();
    let truncated = dir.path().join("truncated.jpg");
    std::fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
    let work = tempfile::tempdir().unwrap();

    // The header is intact, so the size is known; decoding fails.
    assert_eq!(
        check_pixels(&limits(), &truncated, work.path())
            .await
            .unwrap(),
        (640, 480)
    );
    let error = check_decodes(&limits(), &truncated, work.path())
        .await
        .unwrap_err();
    assert!(matches!(error, ToolError::Failed { .. }), "{error}");
}

#[tokio::test]
async fn a_decompression_bomb_is_rejected_before_decoding() {
    let dir = tempfile::tempdir().unwrap();
    let bomb = make_bomb(dir.path());
    let work = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let error = check_pixels(&limits(), &bomb, work.path())
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            ToolError::TooManyPixels {
                pixels: 3_600_000_000,
                ..
            }
        ),
        "{error}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "only the header was read"
    );
}

#[tokio::test]
async fn a_file_with_a_wrong_extension_fails_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("holiday.jpg");
    std::fs::write(&fake, "this is not an image, whatever the name says").unwrap();
    let work = tempfile::tempdir().unwrap();
    let error = check_pixels(&limits(), &fake, work.path())
        .await
        .unwrap_err();
    assert!(matches!(error, ToolError::Failed { .. }), "{error}");
}

/// The hardware encoder's pipe (#50), with software codecs: the first
/// tool's output reaches the second, whose progress lines come back.
#[tokio::test]
async fn piped_tools_pass_frames_and_report_progress() {
    let work = tempfile::tempdir().unwrap();
    let out = work.path().join("out.mp4");
    let first = Run {
        program: "ffmpeg",
        args: [
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x240:r=25:d=1",
            "-c:v",
            "rawvideo",
            "-pix_fmt",
            "nv12",
            "-f",
            "nut",
            "pipe:1",
        ]
        .map(str::to_owned)
        .to_vec(),
        read: vec![],
        write: work.path(),
    };
    let second = Run {
        program: "ffmpeg",
        args: [
            "-nostdin",
            "-v",
            "error",
            "-nostats",
            "-progress",
            "pipe:1",
            "-f",
            "nut",
            "-i",
            "pipe:0",
            "-c:v",
            "libx264",
            "-y",
        ]
        .map(str::to_owned)
        .into_iter()
        .chain([out.display().to_string()])
        .collect(),
        read: vec![],
        write: work.path(),
    };
    let (sender, mut lines) = tokio::sync::mpsc::unbounded_channel();
    run_piped(&limits(), first, second, &[], sender)
        .await
        .unwrap();
    let mut progress = Vec::new();
    while let Ok(line) = lines.try_recv() {
        progress.push(line);
    }
    assert!(progress.iter().any(|l| l == "progress=end"), "{progress:?}");
    assert!(std::fs::metadata(&out).unwrap().len() > 0);
}

/// A failing second tool is the error, not the first one's broken pipe.
#[tokio::test]
async fn the_failing_end_of_a_pipe_is_reported() {
    let work = tempfile::tempdir().unwrap();
    let first = Run {
        program: "ffmpeg",
        args: [
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x240:r=25:d=30",
            "-c:v",
            "rawvideo",
            "-f",
            "nut",
            "pipe:1",
        ]
        .map(str::to_owned)
        .to_vec(),
        read: vec![],
        write: work.path(),
    };
    let second = Run {
        program: "ffmpeg",
        args: [
            "-nostdin",
            "-v",
            "error",
            "-f",
            "nut",
            "-i",
            "pipe:0",
            "-c:v",
            "no_such_codec",
            "-f",
            "null",
            "-",
        ]
        .map(str::to_owned)
        .to_vec(),
        read: vec![],
        write: work.path(),
    };
    let (sender, _lines) = tokio::sync::mpsc::unbounded_channel();
    let error = run_piped(&limits(), first, second, &[], sender)
        .await
        .unwrap_err();
    assert!(
        matches!(&error, ToolError::Failed { tool, .. } if tool.contains("hardware encoding")),
        "{error}"
    );
}

#[tokio::test]
async fn a_tool_that_runs_too_long_is_stopped() {
    let work = tempfile::tempdir().unwrap();
    let limits = Limits {
        timeout: Duration::from_secs(1),
        ..limits()
    };
    let started = Instant::now();
    let error = run(
        &limits,
        Run {
            program: "sleep",
            args: vec!["30".into()],
            read: vec![],
            write: work.path(),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(error, ToolError::TimedOut { .. }), "{error}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// File access and memory are restricted on Linux only (Landlock and
/// RLIMIT_AS); these run in CI.
#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    async fn shell(
        limits: &Limits,
        script: &str,
        read: Vec<PathBuf>,
        write: &Path,
    ) -> Result<Vec<u8>, ToolError> {
        run(
            limits,
            Run {
                program: "sh",
                args: vec!["-c".into(), script.into()],
                read,
                write,
            },
        )
        .await
    }

    #[tokio::test]
    async fn tools_read_only_their_input_and_write_only_their_directory() {
        let work = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let input = elsewhere.path().join("input.txt");
        let secret = elsewhere.path().join("secret.txt");
        std::fs::write(&input, "input").unwrap();
        std::fs::write(&secret, "secret").unwrap();
        let limits = limits();

        let out = shell(
            &limits,
            &format!("cat {}", input.display()),
            vec![input.clone()],
            work.path(),
        )
        .await
        .unwrap();
        assert_eq!(out, b"input");
        assert!(
            shell(
                &limits,
                &format!("cat {}", secret.display()),
                vec![input.clone()],
                work.path()
            )
            .await
            .is_err()
        );
        shell(
            &limits,
            &format!("echo ok > {}/out.txt", work.path().display()),
            vec![],
            work.path(),
        )
        .await
        .unwrap();
        let outside = elsewhere.path().join("written.txt");
        assert!(
            shell(
                &limits,
                &format!("echo no > {}", outside.display()),
                vec![],
                work.path()
            )
            .await
            .is_err()
        );
        assert!(!outside.exists());
    }

    #[tokio::test]
    async fn tools_that_exceed_the_memory_limit_fail() {
        let work = tempfile::tempdir().unwrap();
        let limits = Limits {
            memory_mib: 200,
            ..limits()
        };
        let result = run(
            &limits,
            Run {
                program: "python3",
                args: vec!["-c".into(), "bytearray(1_000_000_000)".into()],
                read: vec![],
                write: work.path(),
            },
        )
        .await;
        assert!(
            result.is_err(),
            "allocating 1 GB under a 200 MiB limit must fail"
        );
    }
}

#[test]
fn failure_messages_keep_the_lines_that_say_what_failed() {
    let qsv = b"[QSV @ 0x556f5111b840] Error creating a MFX session: -9.\n\
Device creation failed: -1313558101.\n\
Failed to set value 'qsv=qs@va' for option 'init_hw_device': Unknown error occurred\n\
Error parsing global options: Unknown error occurred\n";
    assert_eq!(
        super::error_summary(qsv),
        "[QSV] Error creating a MFX session: -9. · Device creation failed: -1313558101. · \
         Failed to set value 'qsv=qs@va' for option 'init_hw_device': Unknown error occurred · \
         Error parsing global options: Unknown error occurred"
    );
    let repeated = b"a\nb\nb\n    Last message repeated 1 times\nc\nd\ne\n";
    assert_eq!(super::error_summary(repeated), "b · c · d · e");
    assert_eq!(super::error_summary(b" \n"), "no error message");
    let long = "x".repeat(2000);
    let summary = super::error_summary(long.as_bytes());
    assert!(
        summary.starts_with('…') && summary.chars().count() == 601,
        "{summary}"
    );
    assert_eq!(super::error_summary(b"a @ 0xzz"), "a @ 0xzz");
}
