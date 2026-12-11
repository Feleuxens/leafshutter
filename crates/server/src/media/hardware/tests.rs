//! The arguments of hardware encodes (#50). The encoders themselves need
//! the hardware; these tests check what the two processes are told, and
//! that a failing hardware encoder falls back to software.

use std::path::Path;

use super::*;
use crate::media::encode::{hdr_plan, plan};
use crate::media::video::Transfer;

fn probe(transfer: Transfer) -> Probe {
    Probe {
        stream: 0,
        duration_ms: 4000,
        width: 3840,
        height: 2160,
        frame_rate: Some(30.0),
        rotation: 0,
        video_codec: "hevc".into(),
        audio_codec: Some("aac".into()),
        transfer,
        matrix_known: true,
        dolby_vision_profile: None,
    }
}

fn hw(encoder: Encoder) -> Hardware {
    Hardware {
        encoder,
        ..Hardware::default()
    }
}

#[test]
fn encoders_parse_by_name() {
    for encoder in Encoder::ALL {
        assert_eq!(Encoder::parse(encoder.as_str()), Some(encoder));
    }
    assert_eq!(Encoder::parse("videotoolbox"), None);
    assert!(!Encoder::Software.is_hardware());
}

#[test]
fn the_decoder_only_writes_frames_and_audio_to_the_pipe() {
    let p = probe(Transfer::Sdr);
    let r = &plan(3840, 2160)[1];
    let args = decoder_output(&p, r, false).join(" ");
    assert!(args.contains("-c:v rawvideo -pix_fmt nv12"), "{args}");
    assert!(args.contains("-c:a aac"), "{args}");
    assert!(args.ends_with("-f nut pipe:1"), "{args}");
    assert!(args.contains("w=1920:h=1080"), "{args}");
}

#[test]
fn hdr_to_sdr_is_tone_mapped_in_software_for_every_encoder() {
    let hlg = probe(Transfer::Hlg);
    let pq = probe(Transfer::Pq);
    let dv5 = Probe {
        dolby_vision_profile: Some(5),
        ..probe(Transfer::Pq)
    };
    let r = &plan(3840, 2160)[1];
    for p in [&hlg, &pq, &dv5] {
        let decoder = decoder_filter(p, r, false);
        assert!(decoder.contains("intent=perceptual"), "{decoder}");
        assert!(decoder.ends_with("format=nv12"), "{decoder}");
        for encoder in [Encoder::Vaapi, Encoder::Qsv, Encoder::Nvenc] {
            let encoder = encoder_filter(&hw(encoder), r);
            assert!(!encoder.contains("tonemap"), "{encoder}");
            assert!(encoder.contains("color_trc=bt709"), "{encoder}");
        }
    }
}

#[test]
fn hdr_renditions_stay_hdr_on_every_encoder() {
    let p = probe(Transfer::Pq);
    let r = &hdr_plan(&p, &plan(3840, 2160), 4096)[0];
    for encoder in [Encoder::Vaapi, Encoder::Qsv, Encoder::Nvenc] {
        let hw = hw(encoder);
        assert!(decoder_filter(&p, r, false).ends_with("format=yuv420p10le"));
        let filter = encoder_filter(&hw, r);
        assert!(!filter.contains("tonemap"), "{filter}");
        assert!(filter.contains("format=p010le"), "{filter}");
        let codec = encoder_codec(&hw, &p, r, 7000).join(" ");
        assert!(codec.contains("hevc_"), "{codec}");
        assert!(codec.contains("-profile:v main10"), "{codec}");
        assert!(codec.contains("-tag:v hvc1"), "{codec}");
        assert!(codec.contains("-color_trc smpte2084"), "{codec}");
    }
}

#[test]
fn hardware_gets_a_higher_bitrate_cap_and_clock_keyframes() {
    let p = probe(Transfer::Sdr);
    let r = &plan(3840, 2160)[1];
    for encoder in [Encoder::Vaapi, Encoder::Qsv, Encoder::Nvenc] {
        let codec = encoder_codec(&hw(encoder), &p, r, 8000).join(" ");
        assert!(codec.contains("-maxrate 10000k"), "{codec}");
        assert!(codec.contains("-g 60"), "two seconds at 30 fps: {codec}");
        assert!(
            codec.contains("-force_key_frames expr:gte(t,n_forced*2)"),
            "{codec}"
        );
        assert!(codec.contains("-profile:v high"), "{codec}");
    }
}

#[test]
fn the_encoder_reads_the_pipe_and_opens_its_device() {
    let p = probe(Transfer::Sdr);
    let r = &plan(3840, 2160)[0];
    let args = encoder_args(&hw(Encoder::Qsv), &p, r, 3500, Path::new("/work/720")).join(" ");
    assert!(
        args.contains("-init_hw_device vaapi=va:/dev/dri/renderD128"),
        "{args}"
    );
    assert!(args.contains("-init_hw_device qsv=qs@va"), "{args}");
    assert!(args.contains("-f nut -i pipe:0"), "{args}");
    assert!(args.contains("-c:a copy"), "{args}");
    assert!(args.ends_with("/work/720/index.m3u8"), "{args}");
    assert_eq!(
        hw(Encoder::Vaapi).devices(),
        vec![std::path::PathBuf::from("/dev/dri")]
    );
    assert!(hw(Encoder::Software).devices().is_empty());
}

#[test]
fn quick_sync_on_an_older_processor_says_what_to_choose() {
    let error = || {
        anyhow::anyhow!("[QSV] Error creating a MFX session: -9. · Error parsing global options")
    };
    let message = format!("{:#}", explain(Encoder::Qsv, error()));
    assert!(
        message.starts_with("Intel Quick Sync needs an 11th generation"),
        "{message}"
    );
    assert!(
        message.contains("MFX session: -9"),
        "the details stay: {message}"
    );
    let other = format!("{:#}", explain(Encoder::Vaapi, error()));
    assert!(!other.contains("11th generation"), "{other}");
}

/// NUT doesn't carry every pixel format: P010 comes out as `rgb555le`,
/// which no hardware encoder takes. The frames must arrive as they left.
#[test]
fn frames_keep_their_pixel_format_through_the_pipe() {
    use std::process::{Command, Stdio};
    for ten_bit in [false, true] {
        let format = pipe_format(ten_bit);
        let mut decoder = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("testsrc2=s=64x64:r=30:d=0.1,format={format}"))
            .args([
                "-c:v", "rawvideo", "-pix_fmt", format, "-f", "nut", "pipe:1",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .expect("ffmpeg is installed");
        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=pix_fmt",
                "-of",
                "csv=p=0",
                "-",
            ])
            .stdin(decoder.stdout.take().unwrap())
            .output()
            .expect("ffprobe is installed");
        decoder.wait().unwrap();
        assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), format);
    }
}

// "Test encoder" (#50): through the API to a worker's job and back.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::api::album_tests::User;
use crate::jobs::JobContext;
use crate::testing::fixture;

/// Starts a test through the API and runs its job as a worker would.
async fn test_encoder(
    f: &crate::testing::Fixture,
    owner: &mut User,
    encoder: &str,
) -> serde_json::Value {
    let reply = owner
        .call(
            Method::POST,
            "/api/v1/admin/encoder-tests",
            Some(json!({ "encoder": encoder })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    assert_eq!(reply.body["status"], "queued");
    let id = reply.body["id"].as_str().unwrap().to_owned();
    let payload: serde_json::Value = sqlx::query_scalar("SELECT payload FROM jobs WHERE kind = $1")
        .bind(TEST_ENCODER)
        .fetch_one(&f.state.db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM jobs")
        .execute(&f.state.db)
        .await
        .unwrap();
    test_job(
        JobContext::for_tests(f.state.db.clone(), payload),
        f.media.clone(),
    )
    .await
    .unwrap();
    let reply = owner
        .get(&format!("/api/v1/admin/encoder-tests/{id}"))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.body
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_software_encoder_passes_its_test(db: PgPool) {
    let f = fixture(&db);
    let mut owner = User::new(&f.state, "olga", "owner").await;
    let result = test_encoder(&f, &mut owner, "software").await;
    assert_eq!(result["status"], "passed", "{result}");
    assert_eq!(result["encoder"], "software");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_hardware_encoder_without_its_device_fails_its_test(db: PgPool) {
    let f = fixture(&db);
    let mut limits = f.media.limits.get();
    limits.video.vaapi_device = "/nonexistent/renderD128".into();
    f.media.limits.set(limits);
    let mut owner = User::new(&f.state, "olga", "owner").await;
    let result = test_encoder(&f, &mut owner, "vaapi").await;
    assert_eq!(result["status"], "failed", "{result}");
    assert!(
        result["message"]
            .as_str()
            .unwrap()
            .contains("H.264 doesn't work"),
        "{result}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_admins_test_encoders(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/admin/encoder-tests",
            Some(json!({ "encoder": "software" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}
