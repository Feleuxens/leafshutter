//! Rendition plans, playlists, and real encodes of generated videos (no
//! videos are committed).

use std::sync::Arc;

use serde_json::json;
use sqlx::PgPool;

use super::*;
use crate::api::album_tests::User;
use crate::testing::{self, Fixture};

fn sizes(width: u32, height: u32) -> Vec<(&'static str, u32, u32)> {
    plan(width, height)
        .into_iter()
        .map(|r| (r.name, r.width, r.height))
        .collect()
}

#[test]
fn renditions_fit_their_box_and_never_upscale() {
    assert_eq!(
        sizes(3840, 2160),
        [
            ("720", 1280, 720),
            ("1080", 1920, 1080),
            ("2160", 3840, 2160)
        ]
    );
    assert_eq!(
        sizes(2160, 3840),
        [
            ("720", 720, 1280),
            ("1080", 1080, 1920),
            ("2160", 2160, 3840)
        ],
        "portrait"
    );
    assert_eq!(
        sizes(1920, 1080),
        [("720", 1280, 720), ("1080", 1920, 1080)]
    );
    assert_eq!(sizes(1280, 720), [("720", 1280, 720)]);
    assert_eq!(sizes(640, 360), [("720", 640, 360)], "small: its own size");
    assert_eq!(
        sizes(3840, 1608),
        [
            ("720", 1280, 536),
            ("1080", 1920, 804),
            ("2160", 3840, 1608)
        ],
        "cinema widescreen keeps its 4K rendition"
    );
    assert_eq!(
        sizes(1440, 1080),
        [("720", 960, 720), ("1080", 1440, 1080)],
        "4:3"
    );
    assert_eq!(
        sizes(4096, 2160)[2],
        ("2160", 3840, 2026),
        "DCI 4K fits 3840 wide"
    );
    for (_, w, h) in sizes(1001, 777) {
        assert!(w % 2 == 0 && h % 2 == 0, "even sizes: {w} × {h}");
    }
}

#[test]
fn levels_follow_size_and_frame_rate() {
    assert_eq!(level(1280, 720, 30.0), 31);
    assert_eq!(level(1280, 720, 60.0), 32);
    assert_eq!(level(1920, 1080, 30.0), 40);
    assert_eq!(level(1920, 1080, 60.0), 42);
    assert_eq!(level(3840, 2160, 30.0), 51);
    assert_eq!(level(3840, 2160, 60.0), 52);
    assert_eq!(level(640, 360, 30.0), 30);
}

#[test]
fn large_sources_get_fewer_threads_under_a_small_memory_limit() {
    let lean = Threads {
        decoder: 2,
        filter: 1,
        encoder: 4,
    };
    let full = |encoder| Threads {
        decoder: 2,
        filter: 2,
        encoder,
    };
    assert_eq!(threads(3840, 2160, 2048, 16), lean);
    assert_eq!(
        threads(2160, 3840, 2048, 2).encoder,
        2,
        "never more than the cores"
    );
    assert_eq!(threads(3840, 2160, 3072, 16), full(8));
    assert_eq!(threads(1920, 1080, 2048, 16), full(8), "1080p fits 2 GiB");
    assert_eq!(threads(1920, 1080, 2048, 4), full(4));
}

#[test]
fn bandwidth_comes_from_segment_sizes() {
    let playlist = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n\
                    #EXTINF:4.000000,\nseg-00000.m4s\n\
                    #EXTINF:4.000000,\nseg-00001.m4s\n\
                    #EXTINF:0.500000,\nseg-00002.m4s\n#EXT-X-ENDLIST\n";
    let size = |name: &str| match name {
        "seg-00000.m4s" => Some(1_000_000),
        "seg-00001.m4s" => Some(2_000_000),
        "seg-00002.m4s" => Some(400_000),
        _ => None,
    };
    let (peak, average) = bandwidth(playlist, size).unwrap();
    assert_eq!(peak, 4_000_000, "the short last segment doesn't count");
    assert_eq!(average, (3_400_000.0 * 8.0 / 8.5f64).ceil() as u64);
    assert_eq!(bandwidth("#EXTM3U\n", size), None);
    assert_eq!(
        bandwidth("#EXTINF:4,\nmissing.m4s\n", size),
        None,
        "a missing segment is an error"
    );
}

/// One ISO BMFF box with a 32-bit size.
fn mp4_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut b = u32::try_from(payload.len() + 8)
        .unwrap()
        .to_be_bytes()
        .to_vec();
    b.extend(kind);
    b.extend(payload);
    b
}

#[test]
fn only_segments_with_a_fragment_and_data_hold_media() {
    let holds = |bytes: Vec<u8>| holds_media(std::io::Cursor::new(bytes)).unwrap();
    let styp = mp4_box(b"styp", b"msdhmsdhmsix");
    let moof = mp4_box(b"moof", &[0; 16]);
    let mdat = mp4_box(b"mdat", &[1; 32]);

    assert!(holds([styp.clone(), moof.clone(), mdat.clone()].concat()));
    // What ffmpeg writes when it runs out of memory: the header alone.
    assert!(!holds(styp.clone()));
    assert!(!holds([styp.clone(), moof.clone()].concat()), "no data");
    assert!(
        !holds([styp.clone(), moof.clone(), mp4_box(b"mdat", &[])].concat()),
        "empty data"
    );
    assert!(!holds(Vec::new()));

    // A 64-bit size, and a size of 0 for "to the end of the file".
    let mut large = 1u32.to_be_bytes().to_vec();
    large.extend(b"mdat");
    large.extend(48u64.to_be_bytes());
    large.extend([1; 32]);
    assert!(holds([moof.clone(), large].concat()));
    let mut open = 0u32.to_be_bytes().to_vec();
    open.extend(b"mdat");
    open.extend([1; 32]);
    assert!(holds([moof.clone(), open].concat()));

    // A box claiming more than the file has.
    let mut cut = [moof, mdat].concat();
    cut.truncate(cut.len() - 1);
    assert!(!holds(cut));
}

#[test]
fn a_rendition_with_an_empty_segment_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let good = [
        mp4_box(b"styp", b"msdh"),
        mp4_box(b"moof", &[0; 16]),
        mp4_box(b"mdat", &[1; 32]),
    ]
    .concat();
    std::fs::write(dir.path().join("seg-00000.m4s"), mp4_box(b"styp", b"msdh")).unwrap();
    std::fs::write(dir.path().join("seg-00001.m4s"), &good).unwrap();
    let playlist = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n\
                    #EXTINF:4.000000,\nseg-00000.m4s\n\
                    #EXTINF:4.000000,\nseg-00001.m4s\n#EXT-X-ENDLIST\n";

    let error = check_segments(dir.path(), playlist).unwrap_err();
    assert!(error.to_string().contains("memory limit"), "{error:#}");

    std::fs::write(dir.path().join("seg-00000.m4s"), &good).unwrap();
    check_segments(dir.path(), playlist).unwrap();
    assert!(
        check_segments(dir.path(), "seg-00002.m4s\n").is_err(),
        "missing"
    );
    assert!(check_segments(dir.path(), "../seg-00000.m4s\n").is_err());
}

fn variant(folder: &str, width: u32, height: u32, level: u8, peak: u64) -> Variant {
    Variant {
        folder: folder.to_owned(),
        width,
        height,
        frame_rate: 29.97,
        range: if folder.ends_with("-hdr") {
            Range::Hlg
        } else {
            Range::Sdr
        },
        level,
        audio: true,
        peak,
        average: peak / 2,
    }
}

#[test]
fn the_master_playlist_lists_each_rendition() {
    let master = master_playlist(&[
        variant("720", 1280, 720, 31, 3_000_000),
        variant("1080", 1920, 1080, 40, 6_000_000),
    ]);
    assert_eq!(
        master,
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n\
         #EXT-X-STREAM-INF:BANDWIDTH=3000000,AVERAGE-BANDWIDTH=1500000,RESOLUTION=1280x720,FRAME-RATE=29.970,CODECS=\"avc1.64001f,mp4a.40.2\",VIDEO-RANGE=SDR\n720/index.m3u8\n\
         #EXT-X-STREAM-INF:BANDWIDTH=6000000,AVERAGE-BANDWIDTH=3000000,RESOLUTION=1920x1080,FRAME-RATE=29.970,CODECS=\"avc1.640028,mp4a.40.2\",VIDEO-RANGE=SDR\n1080/index.m3u8\n"
    );
    let silent = Variant {
        audio: false,
        ..variant("720", 1280, 720, 31, 1)
    };
    assert!(master_playlist(&[silent]).contains("CODECS=\"avc1.64001f\""));
}

#[test]
fn hdr_sources_are_tone_mapped_and_fast_ones_slowed() {
    let probe = hlg_probe();
    let r = &plan(3840, 2160)[0];
    let f = filter(&probe, r, false);
    assert!(f.starts_with("fps=60,"), "{f}");
    assert!(f.contains("w=1280:h=720"), "{f}");
    assert!(f.contains("intent=perceptual"), "{f}");
    assert!(
        f.contains(
            "out_color_matrix=bt709:out_range=tv,format=yuv420p,setparams=color_primaries=bt709"
        ),
        "{f}"
    );
    let sdr = Probe {
        transfer: Transfer::Sdr,
        frame_rate: Some(29.97),
        ..probe
    };
    assert!(!filter(&sdr, r, false).contains("intent"));
    assert!(!filter(&sdr, r, false).starts_with("fps"));
}

#[test]
fn pq_sources_use_libplacebo_where_it_works() {
    let hdr10 = Probe {
        transfer: Transfer::Pq,
        ..hlg_probe()
    };
    let dv5 = Probe {
        matrix_known: false,
        dolby_vision_profile: Some(5),
        ..hdr10.clone()
    };
    let r = &plan(3840, 2160)[1];
    let f = filter(&dv5, r, false);
    assert!(
        f.contains("in_primaries=bt2020:in_transfer=smpte2084:in_color_matrix=bt2020nc:"),
        "{f}"
    );
    for p in [&hdr10, &dv5] {
        let f = filter(p, r, true);
        assert!(
            f.contains("libplacebo=w=1920:h=1080:tonemapping=bt.2390:apply_dolbyvision=1"),
            "{f}"
        );
        assert!(f.contains("peak_detect=0:contrast_recovery=0"), "{f}");
        assert!(f.ends_with("colorspace=bt709:range=tv"), "{f}");
    }
    // HLG keeps the scaler.
    assert!(filter(&hlg_probe(), r, true).contains("intent=perceptual"));
}

fn hlg_probe() -> Probe {
    Probe {
        stream: 0,
        duration_ms: 1000,
        width: 3840,
        height: 2160,
        frame_rate: Some(240.0),
        rotation: 0,
        video_codec: "hevc".into(),
        audio_codec: None,
        transfer: Transfer::Hlg,
        matrix_known: true,
        dolby_vision_profile: Some(8),
    }
}

#[test]
fn hdr_sources_get_hdr_renditions_of_the_large_sizes() {
    let probe = hlg_probe();
    let hdr = hdr_plan(&probe, &plan(3840, 2160), 4096);
    let folders: Vec<String> = hdr.iter().map(Rendition::folder).collect();
    assert_eq!(folders, ["1080-hdr", "2160-hdr"]);
    // 4K HEVC doesn't fit the default memory limit per tool run.
    let small = hdr_plan(&probe, &plan(3840, 2160), 2048);
    assert_eq!(
        small.iter().map(Rendition::folder).collect::<Vec<_>>(),
        ["1080-hdr"]
    );
    assert!(hdr.iter().all(|r| r.range == Range::Hlg));
    assert_eq!((hdr[1].width, hdr[1].height), (3840, 2160));

    let pq = Probe {
        transfer: Transfer::Pq,
        dolby_vision_profile: None,
        ..hlg_probe()
    };
    assert!(
        hdr_plan(&pq, &plan(1920, 1080), 2048)
            .iter()
            .all(|r| r.range == Range::Pq)
    );
    // Too small for 1080 and 2160, SDR, or Dolby Vision without a base layer.
    assert!(hdr_plan(&probe, &plan(1280, 720), 4096).is_empty());
    let sdr = Probe {
        transfer: Transfer::Sdr,
        ..hlg_probe()
    };
    assert!(hdr_plan(&sdr, &plan(3840, 2160), 4096).is_empty());
    let profile_5 = Probe {
        transfer: Transfer::Pq,
        dolby_vision_profile: Some(5),
        ..hlg_probe()
    };
    assert!(hdr_plan(&profile_5, &plan(3840, 2160), 4096).is_empty());
}

#[test]
fn hdr_renditions_keep_their_transfer_in_ten_bits() {
    let probe = hlg_probe();
    let r = &hdr_plan(&probe, &plan(3840, 2160), 2048)[0];
    let f = filter(&probe, r, false);
    assert!(!f.contains("intent"), "never tone-mapped: {f}");
    assert!(f.contains("w=1920:h=1080"), "{f}");
    assert!(f.contains("format=yuv420p10le"), "{f}");
    assert!(
        f.contains("color_primaries=bt2020:color_trc=arib-std-b67:colorspace=bt2020nc"),
        "{f}"
    );
    let args = video_codec(&probe, r, 7000, threads(3840, 2160, 2048, 8)).join(" ");
    assert!(args.contains("-c:v libx265"), "{args}");
    assert!(args.contains("-profile:v main10"), "{args}");
    assert!(args.contains("-tag:v hvc1"), "{args}");
    assert!(
        args.contains("level-idc=4.1"),
        "1080p60 at 7 Mbit/s: {args}"
    );
    assert!(
        args.contains("frame-threads=1"),
        "a 4K source under 2 GiB: {args}"
    );
    assert!(args.contains("-color_trc arib-std-b67"), "{args}");
}

#[test]
fn hevc_levels_follow_size_rate_and_bitrate() {
    assert_eq!(hevc_level(1920, 1080, 30.0, 7000), 40);
    assert_eq!(hevc_level(1920, 1080, 60.0, 7000), 41);
    assert_eq!(hevc_level(1920, 1080, 30.0, 15_000), 41);
    assert_eq!(hevc_level(3840, 2160, 30.0, 16_000), 50);
    assert_eq!(hevc_level(3840, 2160, 60.0, 16_000), 51);
    assert_eq!(hevc_level(3840, 2160, 30.0, 50_000), 52);
}

#[test]
fn the_hdr_master_lists_hdr_first_and_marks_each_range() {
    let variants = [
        variant("720", 1280, 720, 31, 3_000_000),
        variant("1080", 1920, 1080, 40, 6_000_000),
        variant("1080-hdr", 1920, 1080, 41, 5_000_000),
    ];
    let (sdr, hdr) = master_playlists(&variants);
    assert!(!sdr.contains("hdr") && !sdr.contains("hvc1"), "{sdr}");
    assert_eq!(sdr.matches("#EXT-X-STREAM-INF").count(), 2);
    let hdr = hdr.unwrap();
    assert_eq!(hdr.matches("#EXT-X-STREAM-INF").count(), 3);
    assert!(
        hdr.contains("CODECS=\"hvc1.2.4.L123.B0,mp4a.40.2\",VIDEO-RANGE=HLG\n1080-hdr/index.m3u8"),
        "{hdr}"
    );
    assert!(
        hdr.find("1080-hdr/").unwrap() < hdr.find("720/").unwrap(),
        "{hdr}"
    );
    assert!(hdr.contains("VIDEO-RANGE=SDR\n720/index.m3u8"), "{hdr}");

    let (_, none) = master_playlists(&variants[..2]);
    assert_eq!(none, None, "no HDR renditions, no HDR master");
}

/// A video item as the upload step stores it, processed already.
async fn video_item(f: &Fixture, album: &str, file: &Path) -> Uuid {
    let format = file.extension().unwrap().to_str().unwrap();
    let path = Storage::random_path(format);
    f.media.storage.put(file, &path).unwrap();
    let short = crate::api::album_tests::add_item(&f.state.db, album, "video", None).await;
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
    .bind(format)
    .bind(LOCAL_TARGET)
    .bind(&path)
    .execute(&f.state.db)
    .await
    .unwrap();
    id
}

/// A fixture whose tools get the default memory limit per tool run, as a
/// worker does. The tests' usual 1024 MiB is too tight for 1080p: x264
/// then fails, crashes or (ffmpeg 6.1) silently writes an empty segment.
fn encode_fixture(db: &PgPool) -> Fixture {
    let f = testing::fixture(db);
    let mut limits = f.media.limits.get();
    limits.memory_mib = u64::from((crate::settings::TOOL_MEMORY_MIB.default)());
    f.media.limits.set(limits);
    f
}

async fn run_encode(f: &Fixture, item: Uuid) -> anyhow::Result<()> {
    let ctx = JobContext::for_tests(f.state.db.clone(), json!({ "item": item }));
    encode(ctx, Arc::clone(&f.media)).await
}

/// The stored rendition files: name → storage path.
async fn files(db: &PgPool, item: Uuid) -> Vec<(String, String, i32)> {
    sqlx::query_as(
        "SELECT name, storage_path, generation FROM media_files
         WHERE item_id = $1 AND name IS NOT NULL ORDER BY name",
    )
    .bind(item)
    .fetch_all(db)
    .await
    .unwrap()
}

/// Reads a stored file as text.
fn text(f: &Fixture, files: &[(String, String, i32)], name: &str) -> String {
    let (_, path, _) = files.iter().find(|(n, _, _)| n == name).unwrap();
    std::fs::read_to_string(f.media.storage.path(path).unwrap()).unwrap()
}

/// A rendition's init segment and first segment joined: a playable file.
fn first_segment(
    f: &Fixture,
    files: &[(String, String, i32)],
    rendition: &str,
    dir: &Path,
) -> PathBuf {
    let read = |name: String| {
        let (_, path, _) = files.iter().find(|(n, _, _)| *n == name).unwrap();
        std::fs::read(f.media.storage.path(path).unwrap()).unwrap()
    };
    let mut bytes = read(format!("{rendition}/init.mp4"));
    bytes.extend(read(format!("{rendition}/seg-00000.m4s")));
    let out = dir.join(format!("{rendition}.mp4"));
    std::fs::write(&out, bytes).unwrap();
    out
}

/// ffprobe's view of a file (trusted test check, outside the sandbox).
fn probe_file(path: &Path) -> Value {
    let out = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(path)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_video_becomes_aligned_hls_renditions_without_metadata(db: PgPool) {
    let f = encode_fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_video(source.path(), "clip.mp4", 1920, 1080, 9.0);
    // Recorded on its side, with a location.
    let video = source.path().join("turned.mov");
    testing::ffmpeg(&[
        "-display_rotation",
        "90",
        "-i",
        clip.to_str().unwrap(),
        "-c",
        "copy",
        "-metadata",
        "location=+48.1370+011.5750/",
        video.to_str().unwrap(),
    ]);
    let id = video_item(&f, &album, &video).await;

    run_encode(&f, id).await.unwrap();

    let stored = files(&db, id).await;
    let names: Vec<&str> = stored.iter().map(|(n, _, _)| n.as_str()).collect();
    for name in [
        "master.m3u8",
        "720/index.m3u8",
        "720/init.mp4",
        "720/seg-00000.m4s",
        "1080/index.m3u8",
        "1080/init.mp4",
    ] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    assert!(stored.iter().all(|(_, _, g)| *g == 1));

    let master = text(&f, &stored, "master.m3u8");
    assert!(master.contains("RESOLUTION=720x1280"), "portrait: {master}");
    assert!(master.contains("RESOLUTION=1080x1920"), "{master}");
    assert!(master.contains("mp4a.40.2"), "{master}");
    let first = master.find("720/index.m3u8").unwrap();
    assert!(
        first < master.find("1080/index.m3u8").unwrap(),
        "smallest first"
    );

    // The same segment boundaries in every rendition.
    let durations = |name: &str| -> Vec<String> {
        text(&f, &stored, name)
            .lines()
            .filter(|l| l.starts_with("#EXTINF"))
            .map(str::to_owned)
            .collect()
    };
    let small = durations("720/index.m3u8");
    assert_eq!(small, durations("1080/index.m3u8"));
    assert_eq!(small.len(), 3, "9 s in segments of 4 s: {small:?}");
    assert!(small[0].starts_with("#EXTINF:4.0"), "{small:?}");
    assert!(text(&f, &stored, "720/index.m3u8").contains("#EXT-X-MAP:URI=\"init.mp4\""));

    // Upright, BT.709, no rotation flag, nothing from the source's metadata.
    let init = first_segment(&f, &stored, "1080", source.path());
    let info = probe_file(&init);
    let v = &info["streams"][0];
    assert_eq!(
        (v["width"].as_u64(), v["height"].as_u64()),
        (Some(1080), Some(1920))
    );
    assert_eq!(v["codec_name"], "h264");
    assert_eq!(v["profile"], "High");
    assert_eq!(v["color_transfer"], "bt709");
    assert!(v.get("side_data_list").is_none(), "no display matrix: {v}");
    // Laid out by their names, the playlists play: every variant decodes.
    let layout = tempfile::tempdir().unwrap();
    for (name, path, _) in &stored {
        let target = layout.path().join(name);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(f.media.storage.path(path).unwrap(), target).unwrap();
    }
    let master_path = layout.path().join("master.m3u8");
    testing::ffmpeg(&[
        "-allowed_extensions",
        "ALL",
        "-i",
        master_path.to_str().unwrap(),
        "-map",
        "0",
        "-f",
        "null",
        "-",
    ]);
    let tags = testing::exiftool(&["-a", "-G", "-s", init.to_str().unwrap()]);
    assert!(!tags.contains("GPS") && !tags.contains("48.137"), "{tags}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_new_encode_replaces_the_old_set(db: PgPool) {
    let f = encode_fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_video(source.path(), "clip.mp4", 640, 360, 2.0);
    let id = video_item(&f, &album, &clip).await;
    run_encode(&f, id).await.unwrap();
    let first = files(&db, id).await;
    assert!(first.iter().any(|(n, _, _)| n == "720/index.m3u8"));

    run_encode(&f, id).await.unwrap();
    let second = files(&db, id).await;
    assert!(second.iter().all(|(_, _, g)| *g == 2), "{second:?}");
    assert_eq!(first.len(), second.len());
    for (name, path, _) in first {
        assert!(
            !f.media.storage.path(&path).unwrap().exists(),
            "old {name} deleted"
        );
    }
}

/// How many files the storage holds, in all its folders.
fn stored_files(f: &Fixture) -> usize {
    std::fs::read_dir(&f.media.storage.root)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|d| std::fs::read_dir(d.path()).unwrap().count())
        .sum()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_failed_encode_leaves_no_files(db: PgPool) {
    let f = encode_fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    // Readable by ffprobe, but its video breaks off after the header.
    let clip = testing::test_video(source.path(), "clip.mp4", 1920, 1080, 6.0);
    let bytes = std::fs::read(&clip).unwrap();
    let broken = source.path().join("broken.mp4");
    std::fs::write(&broken, &bytes[..bytes.len() / 3]).unwrap();
    let id = video_item(&f, &album, &broken).await;
    let before = stored_files(&f);

    let result = run_encode(&f, id).await;

    assert!(files(&db, id).await.is_empty());
    if result.is_err() {
        assert_eq!(before, stored_files(&f), "no stored files left behind");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_hlg_video_is_encoded_as_sdr(db: PgPool) {
    if !testing::ffmpeg_tone_maps() {
        return;
    }
    let f = encode_fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_hlg_video(source.path(), "hdr.mov", 1280, 720, 2.0);
    let id = video_item(&f, &album, &clip).await;
    run_encode(&f, id).await.unwrap();
    let stored = files(&db, id).await;
    let info = probe_file(&first_segment(&f, &stored, "720", source.path()));
    let v = &info["streams"][0];
    assert_eq!(v["color_transfer"], "bt709");
    assert_eq!(v["color_primaries"], "bt709");
    assert_eq!(v["pix_fmt"], "yuv420p");
    let master = text(&f, &stored, "master.m3u8");
    assert!(
        !master.contains("mp4a"),
        "no audio track, no audio codec: {master}"
    );
    assert!(
        stored.iter().all(|(n, _, _)| n != "master-hdr.m3u8"),
        "720p gets no HDR rendition"
    );
}

/// The first frame of `video` as PNG, through `filter` (a trusted test step).
fn frame(video: &Path, filter: &str, out: &Path) -> PathBuf {
    testing::ffmpeg(&[
        "-i",
        video.to_str().unwrap(),
        "-vf",
        filter,
        "-frames:v",
        "1",
        out.to_str().unwrap(),
    ]);
    out.to_owned()
}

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
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .and_then(|v| v.parse().ok())
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_pq_video_is_tone_mapped_like_its_poster(db: PgPool) {
    if !testing::ffmpeg_tone_maps() {
        return;
    }
    let f = encode_fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_pq_video(
        source.path(),
        "hdr10.mov",
        (1280, 720),
        2.0,
        true,
        Some(1000),
    );
    let id = video_item(&f, &album, &clip).await;
    run_encode(&f, id).await.unwrap();
    let stored = files(&db, id).await;
    let segment = first_segment(&f, &stored, "720", source.path());
    let v = &probe_file(&segment)["streams"][0];
    assert_eq!(v["color_transfer"], "bt709");

    // The poster's filter on the source, and the rendition as a player
    // shows it: the same levels, so the ramp is tone-mapped, not clipped.
    let poster_filter = "scale=in_primaries=bt2020:in_transfer=smpte2084:\
                         out_primaries=bt709:out_transfer=bt709:intent=perceptual,format=rgb24";
    let expected = frame(&clip, poster_filter, &source.path().join("poster.png"));
    let got = frame(
        &segment,
        "format=rgb24",
        &source.path().join("rendition.png"),
    );
    // Along the ramp (black to HDR peak) and on the grey and white bars.
    for (x, y) in [
        (480, 510),
        (640, 510),
        (800, 510),
        (960, 510),
        (40, 200),
        (200, 200),
    ] {
        let (e, g) = (pixel(&expected, x, y), pixel(&got, x, y));
        assert!(
            (e - g).abs() <= 4.0,
            "at {x},{y}: poster {e}, rendition {g}"
        );
    }
    let ramp: Vec<f64> = [640, 800, 960]
        .iter()
        .map(|&x| pixel(&got, x, 510))
        .collect();
    assert!(
        ramp[0] < ramp[1] && ramp[1] < ramp[2],
        "ramp keeps rising: {ramp:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_1080p_hlg_video_gets_an_hevc_hdr_rendition(db: PgPool) {
    if !testing::ffmpeg_tone_maps() {
        return;
    }
    let f = encode_fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_hlg_video(source.path(), "hdr.mov", 1920, 1080, 5.0);
    let id = video_item(&f, &album, &clip).await;
    run_encode(&f, id).await.unwrap();
    let stored = files(&db, id).await;

    // SDR as before; the HDR rendition beside it, in HLG and 10 bits.
    let sdr = probe_file(&first_segment(&f, &stored, "1080", source.path()));
    assert_eq!(sdr["streams"][0]["codec_name"], "h264");
    assert_eq!(sdr["streams"][0]["color_transfer"], "bt709");
    let hdr = probe_file(&first_segment(&f, &stored, "1080-hdr", source.path()));
    let v = &hdr["streams"][0];
    assert_eq!(v["codec_name"], "hevc");
    assert_eq!(v["codec_tag_string"], "hvc1");
    assert_eq!(v["profile"], "Main 10");
    assert_eq!(v["pix_fmt"], "yuv420p10le");
    assert_eq!(v["color_transfer"], "arib-std-b67");
    assert_eq!(v["color_primaries"], "bt2020");
    assert_eq!(v["color_space"], "bt2020nc");

    let master = text(&f, &stored, "master.m3u8");
    assert!(
        !master.contains("-hdr") && !master.contains("hvc1"),
        "{master}"
    );
    let with_hdr = text(&f, &stored, "master-hdr.m3u8");
    assert!(with_hdr.contains("1080-hdr/index.m3u8"), "{with_hdr}");
    assert!(with_hdr.contains("VIDEO-RANGE=HLG"), "{with_hdr}");
    assert!(with_hdr.contains("hvc1.2.4.L"), "{with_hdr}");
    // The same segment boundaries as the SDR renditions, so players can
    // switch between them.
    let durations = |name: &str| -> Vec<String> {
        text(&f, &stored, name)
            .lines()
            .filter(|l| l.starts_with("#EXTINF"))
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        durations("1080/index.m3u8"),
        durations("1080-hdr/index.m3u8")
    );

    let hdr_rows: Vec<(String, bool)> = sqlx::query_as(
        "SELECT name, is_hdr FROM media_files WHERE item_id = $1 AND name IS NOT NULL",
    )
    .bind(id)
    .fetch_all(&db)
    .await
    .unwrap();
    for (name, is_hdr) in hdr_rows {
        assert_eq!(is_hdr, crate::media::hls::is_hdr_file(&name), "{name}");
    }
}

/// A 4K HDR source through every rendition under the default memory limit
/// per tool run. Slow, so not part of every test run:
/// `cargo test --bin leafshutter four_k -- --ignored`.
#[sqlx::test(migrations = "../../migrations")]
#[ignore = "encodes 4K video for a while"]
async fn four_k_hdr_fits_the_default_memory_limit(db: PgPool) {
    if !testing::ffmpeg_tone_maps() {
        return;
    }
    let f = encode_fixture(&db);
    let mut limits = f.media.limits.get();
    limits.timeout = Duration::from_secs(600);
    f.media.limits.set(limits);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_hlg_video(source.path(), "uhd.mov", 3840, 2160, 3.0);
    let id = video_item(&f, &album, &clip).await;
    let started = std::time::Instant::now();
    run_encode(&f, id).await.unwrap();
    eprintln!("4K HDR, 3 s, three renditions: {:?}", started.elapsed());
    let master = text(&f, &files(&db, id).await, "master.m3u8");
    assert!(master.contains("RESOLUTION=3840x2160"), "{master}");
}

/// A hardware encoder that doesn't work (here: no such device) costs
/// nothing but time: every rendition is encoded in software (#50).
#[sqlx::test(migrations = "../../migrations")]
async fn a_failing_hardware_encoder_falls_back_to_software(db: PgPool) {
    let f = encode_fixture(&db);
    let mut limits = f.media.limits.get();
    limits.video = crate::media::hardware::Hardware {
        encoder: crate::media::hardware::Encoder::Vaapi,
        vaapi_device: "/nonexistent/renderD128".into(),
    };
    f.media.limits.set(limits);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let source = tempfile::tempdir().unwrap();
    let clip = testing::test_video(source.path(), "clip.mp4", 1280, 720, 2.0);
    let id = video_item(&f, &album, &clip).await;

    run_encode(&f, id).await.unwrap();

    let stored = files(&db, id).await;
    let info = probe_file(&first_segment(&f, &stored, "720", source.path()));
    assert_eq!(info["streams"][0]["codec_name"], "h264");
    assert!(text(&f, &stored, "master.m3u8").contains("720/index.m3u8"));
}
