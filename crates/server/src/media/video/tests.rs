//! Reading ffprobe's answer, the limits, and posters from generated videos
//! (no videos are committed).

use serde_json::json;

use super::*;
use crate::media::tools::tests::limits;
use crate::testing::{ffmpeg, ffmpeg_tone_maps, test_hlg_video, test_pq_video, test_video};

fn stream(extra: Value) -> Value {
    let mut s = json!({
        "index": 0,
        "codec_type": "video",
        "codec_name": "hevc",
        "width": 3840,
        "height": 2160,
        "avg_frame_rate": "30000/1001",
        "disposition": { "attached_pic": 0 },
    });
    s.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    s
}

fn probe_of(streams: Vec<Value>) -> Result<Probe, Rejected> {
    parse(&json!({ "streams": streams, "format": { "duration": "12.345678" } }))
}

#[test]
fn an_iphone_hdr_video_is_read() {
    let p = probe_of(vec![
        stream(json!({
            "color_transfer": "arib-std-b67",
            "color_space": "bt2020nc",
            "side_data_list": [
                { "side_data_type": "DOVI configuration record", "dv_profile": 8, "dv_bl_signal_compatibility_id": 4 },
                { "side_data_type": "Display Matrix", "rotation": -90 },
            ],
        })),
        json!({ "index": 1, "codec_type": "audio", "codec_name": "aac" }),
    ])
    .unwrap();
    assert_eq!(p.duration_ms, 12_346);
    assert_eq!((p.width, p.height), (3840, 2160));
    assert_eq!(p.display_size(), (2160, 3840), "portrait after rotation");
    assert_eq!(
        p.rotation, 90,
        "-90° counter-clockwise is a clockwise quarter turn"
    );
    assert!((p.frame_rate.unwrap() - 29.97).abs() < 0.01);
    assert_eq!(p.video_codec, "hevc");
    assert_eq!(p.audio_codec.as_deref(), Some("aac"));
    assert_eq!(p.transfer, Transfer::Hlg);
    assert_eq!(p.dolby_vision_profile, Some(8));
    assert!(p.matrix_known);
}

#[test]
fn transfers_and_rotations_are_recognized() {
    let transfer = |extra| probe_of(vec![stream(extra)]).unwrap().transfer;
    assert_eq!(
        transfer(json!({ "color_transfer": "smpte2084" })),
        Transfer::Pq
    );
    assert_eq!(
        transfer(json!({ "color_transfer": "bt709" })),
        Transfer::Sdr
    );
    assert_eq!(transfer(json!({})), Transfer::Sdr);
    assert_eq!(
        transfer(
            json!({ "side_data_list": [{ "side_data_type": "DOVI configuration record", "dv_profile": 5 }] })
        ),
        Transfer::Pq,
        "Dolby Vision 5 has no transfer tag"
    );

    let rotation = |extra| probe_of(vec![stream(extra)]).unwrap().rotation;
    let matrix = |degrees: f64| json!({ "side_data_list": [{ "side_data_type": "Display Matrix", "rotation": degrees }] });
    assert_eq!(rotation(matrix(90.0)), 270);
    assert_eq!(rotation(matrix(-90.0)), 90);
    assert_eq!(rotation(matrix(180.0)), 180);
    assert_eq!(rotation(matrix(-180.0)), 180);
    assert_eq!(rotation(matrix(0.0)), 0);
    assert_eq!(
        rotation(json!({ "tags": { "rotate": "90" } })),
        90,
        "old clockwise tag"
    );
    assert_eq!(rotation(json!({})), 0);
}

#[test]
fn cover_pictures_and_broken_answers_are_not_videos() {
    let cover = stream(json!({ "codec_name": "mjpeg", "disposition": { "attached_pic": 1 } }));
    assert_eq!(probe_of(vec![cover.clone()]), Err(Rejected::NoVideo));
    let mut real = stream(json!({ "index": 1 }));
    real["codec_name"] = json!("h264");
    let p = probe_of(vec![cover, real]).unwrap();
    assert_eq!((p.stream, p.video_codec.as_str()), (1, "h264"));

    assert_eq!(probe_of(vec![]), Err(Rejected::NoVideo));
    assert_eq!(
        probe_of(vec![json!({ "codec_type": "audio", "codec_name": "aac" })]),
        Err(Rejected::NoVideo)
    );
    assert_eq!(
        parse(&json!({ "streams": [stream(json!({}))], "format": {} })),
        Err(Rejected::NoDuration)
    );
    assert_eq!(
        probe_of(vec![stream(json!({ "width": 0 }))]),
        Err(Rejected::NoSize)
    );
    assert_eq!(parse(&json!("nonsense")), Err(Rejected::NoVideo));
}

#[test]
fn limits_reject_long_and_large_videos() {
    let limits = VideoLimits {
        max_minutes: 15,
        max_long_edge: 4096,
    };
    let mut p = probe_of(vec![stream(json!({}))]).unwrap();
    assert_eq!(p.check(limits), Ok(()));
    p.duration_ms = 15 * 60_000;
    assert_eq!(p.check(limits), Ok(()), "exactly the limit is fine");
    p.duration_ms = 15 * 60_000 + 1;
    let error = p.check(limits).unwrap_err();
    assert_eq!(
        error,
        Rejected::TooLong {
            minutes: 16,
            limit: 15
        }
    );
    assert!(error.to_string().contains("limit of 15 minutes"));

    p.duration_ms = 1000;
    (p.width, p.height) = (7680, 4320);
    let error = p.check(limits).unwrap_err();
    assert!(error.to_string().contains("7680 × 4320"), "{error}");
    (p.width, p.height) = (2160, 4096);
    assert_eq!(p.check(limits), Ok(()), "portrait 4K");
}

#[test]
fn the_default_poster_is_one_second_in() {
    let mut p = probe_of(vec![stream(json!({}))]).unwrap();
    assert_eq!(p.default_poster_ms(), 1000);
    p.duration_ms = 1000;
    assert_eq!(p.default_poster_ms(), 0);
    p.duration_ms = 400;
    assert_eq!(p.default_poster_ms(), 0);
}

#[test]
fn hdr_is_tone_mapped_and_untagged_sdr_gets_a_matrix() {
    let mut p = probe_of(vec![stream(
        json!({ "color_transfer": "arib-std-b67", "color_space": "bt2020nc" }),
    )])
    .unwrap();
    assert!(colour_filter(&p, false).contains("intent=perceptual"));
    p.transfer = Transfer::Sdr;
    assert_eq!(colour_filter(&p, false), "format=rgb24");
    p.matrix_known = false;
    assert!(colour_filter(&p, false).contains("in_color_matrix=bt709"));
    (p.width, p.height) = (640, 480);
    assert!(colour_filter(&p, false).contains("in_color_matrix=bt601"));
}

#[test]
fn hdr_sources_name_their_colours_for_the_scaler() {
    let hlg = probe_of(vec![stream(
        json!({ "color_transfer": "arib-std-b67", "color_space": "bt2020nc" }),
    )])
    .unwrap();
    let f = colour_filter(&hlg, true);
    assert!(
        f.starts_with("scale=in_primaries=bt2020:in_transfer=arib-std-b67:out_primaries"),
        "{f}"
    );
    // Dolby Vision 5: no tags, so ffmpeg must be told; libplacebo where it
    // works, as for every PQ video.
    let dv5 = probe_of(vec![stream(json!({ "side_data_list": [
        { "side_data_type": "DOVI configuration record", "dv_profile": 5 }
    ] }))])
    .unwrap();
    let f = colour_filter(&dv5, false);
    assert!(
        f.contains("in_transfer=smpte2084:in_color_matrix=bt2020nc:"),
        "{f}"
    );
    assert!(f.contains("intent=perceptual"), "{f}");
    assert!(libplacebo_device(&dv5, false).is_empty());
    assert!(libplacebo_device(&hlg, true).is_empty());
    assert_eq!(
        libplacebo_device(&dv5, true).join(" "),
        "-init_hw_device vulkan=vk -filter_hw_device vk"
    );
    let f = colour_filter(&dv5, true);
    assert!(f.starts_with("libplacebo="), "{f}");
    assert!(f.contains("apply_dolbyvision=1"), "{f}");
    assert!(f.ends_with("format=rgb24"), "{f}");
    let hdr10 = probe_of(vec![stream(
        json!({ "color_transfer": "smpte2084", "color_space": "bt2020nc" }),
    )])
    .unwrap();
    assert!(colour_filter(&hdr10, true).starts_with("libplacebo="));
    assert!(colour_filter(&hdr10, false).contains("intent=perceptual"));
}

#[test]
fn only_video_containers_have_a_demuxer() {
    assert_eq!(demuxer("mp4").unwrap(), "mov");
    assert_eq!(demuxer("mov").unwrap(), "mov");
    assert_eq!(demuxer("webm").unwrap(), "matroska");
    assert!(demuxer("jpeg").is_err());
}

#[tokio::test]
async fn a_generated_video_is_probed_and_gets_an_upright_poster() {
    let dir = tempfile::tempdir().unwrap();
    let plain = test_video(dir.path(), "clip.mp4", 320, 240, 2.0);
    // The same video recorded "on its side": stored landscape, shown portrait.
    let turned = dir.path().join("turned.mov");
    ffmpeg(&[
        "-display_rotation",
        "90",
        "-i",
        plain.to_str().unwrap(),
        "-c",
        "copy",
        turned.to_str().unwrap(),
    ]);
    let work = tempfile::tempdir().unwrap();

    let p = probe(&limits(), &plain, "mp4", work.path()).await.unwrap();
    assert_eq!((p.width, p.height, p.rotation), (320, 240, 0));
    assert!((1900..=2100).contains(&p.duration_ms), "{}", p.duration_ms);
    assert_eq!(p.video_codec, "h264");
    assert_eq!(p.audio_codec.as_deref(), Some("aac"));
    assert_eq!(p.transfer, Transfer::Sdr);

    let t = probe(&limits(), &turned, "mov", work.path()).await.unwrap();
    assert_eq!(t.rotation, 270);
    assert_eq!(t.display_size(), (240, 320));
    let png = poster(&limits(), &turned, "mov", &t, 1000, work.path())
        .await
        .unwrap();
    let (w, h) = tools::dimensions(&limits(), &png, work.path())
        .await
        .unwrap();
    assert_eq!((w, h), (240, 320), "rotation applied");
}

#[tokio::test]
async fn a_poster_past_the_end_falls_back_to_the_video() {
    let dir = tempfile::tempdir().unwrap();
    let clip = test_video(dir.path(), "short.mp4", 160, 120, 0.5);
    let work = tempfile::tempdir().unwrap();
    let p = probe(&limits(), &clip, "mp4", work.path()).await.unwrap();
    let png = poster(&limits(), &clip, "mp4", &p, 60_000, work.path())
        .await
        .unwrap();
    assert!(png.exists());
}

#[tokio::test]
async fn files_ffprobe_cannot_read_fail_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let junk = dir.path().join("junk.mp4");
    std::fs::write(&junk, b"\0\0\0\x18ftypmp42 this is not a video at all").unwrap();
    let work = tempfile::tempdir().unwrap();
    let error = probe(&limits(), &junk, "mp4", work.path())
        .await
        .unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains("ffprobe"), "{message}");
}

#[tokio::test]
async fn an_hlg_poster_is_tone_mapped_not_clipped() {
    if !ffmpeg_tone_maps() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let clip = test_hlg_video(dir.path(), "hlg.mov", 640, 360, 1.5);
    let work = tempfile::tempdir().unwrap();
    let p = probe(&limits(), &clip, "mov", work.path()).await.unwrap();
    assert_eq!(p.transfer, Transfer::Hlg);
    assert_eq!(p.transfer.hdr_format(), Some("hlg"));
    let png = poster(&limits(), &clip, "mov", &p, 1000, work.path())
        .await
        .unwrap();

    // The SMPTE bars' ramp runs from black to HLG peak: a clipped
    // conversion turns its upper part flat white, a tone map keeps it rising.
    let level = |x: u32| {
        let out = std::process::Command::new("vips")
            .args(["getpoint", png.to_str().unwrap(), &x.to_string(), "255"])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        text.split_whitespace()
            .next()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap()
    };
    let (a, b, c) = (level(380), level(470), level(540));
    assert!(a < b && b < c, "ramp keeps rising: {a} {b} {c}");
}

/// A pixel's first channel, read with vips (a trusted test check).
fn pixel(png: &Path, x: u32, y: u32) -> f64 {
    let out = std::process::Command::new("vips")
        .args([
            "getpoint",
            png.to_str().unwrap(),
            &x.to_string(),
            &y.to_string(),
        ])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    text.split_whitespace()
        .next()
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap()
}

/// Points along the SMPTE bars' ramp, from dark to HDR peak, and the 40 %
/// grey and 75 % white bars above it, in a 640 × 360 frame.
const POINTS: [(u32, u32); 7] = [
    (240, 255),
    (320, 255),
    (400, 255),
    (440, 255),
    (480, 255),
    (20, 100),
    (100, 100),
];

async fn poster_levels(clip: &Path, p: &Probe, work: &Path) -> Vec<f64> {
    let png = poster(&limits(), clip, "mov", p, 1000, work).await.unwrap();
    let levels = POINTS.iter().map(|&(x, y)| pixel(&png, x, y)).collect();
    std::fs::remove_file(png).unwrap();
    levels
}

#[tokio::test]
async fn a_dolby_vision_5_poster_is_tone_mapped_without_colour_tags() {
    if !ffmpeg_tone_maps() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tagged = test_pq_video(dir.path(), "pq.mov", (640, 360), 1.5, true, None);
    let untagged = test_pq_video(dir.path(), "dv5.mov", (640, 360), 1.5, false, None);
    let pq = probe(&limits(), &tagged, "mov", work.path()).await.unwrap();
    assert_eq!(pq.transfer, Transfer::Pq);
    let bare = probe(&limits(), &untagged, "mov", work.path())
        .await
        .unwrap();
    assert_eq!(bare.transfer, Transfer::Sdr, "no tags: looks like SDR");
    // As ffprobe reports profile 5: no tags, only the configuration record.
    let dv5 = Probe {
        dolby_vision_profile: Some(5),
        transfer: Transfer::Pq,
        ..bare.clone()
    };

    let expected = poster_levels(&tagged, &pq, work.path()).await;
    let got = poster_levels(&untagged, &dv5, work.path()).await;
    for (e, g) in expected.iter().zip(&got) {
        assert!((e - g).abs() <= 2.0, "like HDR10: {expected:?} {got:?}");
    }
    // Without the named colours the frames would pass through unchanged.
    let raw = poster_levels(&untagged, &bare, work.path()).await;
    assert!(
        raw.iter().zip(&got).any(|(r, g)| (r - g).abs() > 10.0),
        "tone-mapped, not passed through: {raw:?} {got:?}"
    );
}

#[tokio::test]
async fn a_pq_poster_follows_its_mastering_display() {
    if !ffmpeg_tone_maps() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let bright = test_pq_video(dir.path(), "4000.mov", (640, 360), 1.5, true, Some(4000));
    let dim = test_pq_video(dir.path(), "1000.mov", (640, 360), 1.5, true, Some(1000));
    let p = probe(&limits(), &bright, "mov", work.path()).await.unwrap();
    let at_4000 = poster_levels(&bright, &p, work.path()).await;
    let at_1000 = poster_levels(&dim, &p, work.path()).await;
    // The ramp's middle (about 300 nits): a 1000-nit master needs less
    // compression, so it is brighter in SDR than the same signal from a
    // 4000-nit master.
    assert!(at_1000[2] > at_4000[2] + 10.0, "{at_1000:?} {at_4000:?}");
}

#[tokio::test]
async fn libplacebo_counts_only_where_ffmpeg_has_it() {
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-filters"])
        .output()
        .unwrap();
    let built_in = String::from_utf8_lossy(&out.stdout).contains(" libplacebo ");
    let works = libplacebo_works(&limits()).await;
    // With the filter, whether it works depends on the Vulkan drivers.
    assert!(
        built_in || !works,
        "libplacebo works without being built in"
    );
}
