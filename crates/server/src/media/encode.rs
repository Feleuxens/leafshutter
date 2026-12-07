//! The `encode_video` job: HLS renditions of a video for adaptive playback.
//!
//! Each rendition is H.264 High with AAC stereo audio, cut into fMP4
//! segments of four seconds: keyframes every two seconds by the clock, the
//! same in every rendition, so players switch between them at any segment.
//! The renditions fit 1280 × 720, 1920 × 1080 and 3840 × 2160 (turned for
//! portrait videos) and are never larger than the source; a smaller source
//! gets one rendition in its own size.
//!
//! ffmpeg turns the frames upright, so the output has no rotation flag, and
//! tone-maps HDR sources with the same filter as the poster (see
//! [`super::video`]). Renditions keep no metadata from the source: no
//! location, no device names.
//!
//! Every rendition is a separate ffmpeg run, so one run's memory stays small
//! and its failure is reported on its own. Rendition sets have their own
//! generation numbers; a new set replaces the old one only when complete.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use serde_json::Value;
use uuid::Uuid;

use super::process::MediaContext;
use super::tools::{self, Limits, Run, arg};
use super::video::{self, Probe, Transfer};
use crate::jobs::JobContext;
use crate::settings::VIDEO_BITRATES;
use crate::storage::{LOCAL_TARGET, Storage};

pub const ENCODE_VIDEO: &str = "encode_video";

/// Segment length in seconds, and the keyframe interval within it.
const SEGMENT_SECONDS: u32 = 4;
const KEYFRAME_SECONDS: u32 = 2;
/// The highest frame rate encoded; slow-motion sources play at this rate.
const MAX_FRAME_RATE: f64 = 60.0;
const AUDIO_KBPS: u32 = 160;
/// Constant quality target; the bitrate settings cap it.
const CRF: u32 = 21;
/// Wall-clock time each rendition may take per second of video, on top of
/// the tool timeout. 4K software encoding runs at about real time on a
/// fast CPU and several times slower on a small one.
const SECONDS_PER_VIDEO_SECOND: u64 = 30;
/// Threads for one encode. Every thread holds frames, and the per-tool
/// memory limit counts all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Threads {
    pub decoder: usize,
    pub filter: usize,
    pub encoder: usize,
}

/// Address space a source larger than 1080p needs with two filter threads
/// (measured on Linux with a 4K HLG source: 2.3 to 2.5 GiB).
const LARGE_SOURCE_MIB: u64 = 3072;

/// The threads for a source of `width` × `height` under a memory limit.
/// Sources above 1080p get one filter thread when the limit is lower than
/// [`LARGE_SOURCE_MIB`]: that fits 2 GiB, but tone mapping and scaling then
/// run on one core.
pub fn threads(width: u32, height: u32, memory_mib: u64, cores: usize) -> Threads {
    let large = u64::from(width) * u64::from(height) > 1920 * 1088;
    let cores = cores.max(1);
    if large && memory_mib < LARGE_SOURCE_MIB {
        Threads {
            decoder: 2,
            filter: 1,
            encoder: cores.min(4),
        }
    } else {
        Threads {
            decoder: 2,
            filter: 2,
            encoder: cores.min(8),
        }
    }
}

/// One rendition: its name (also its folder) and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendition {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
}

const BOXES: [(&str, u32, u32); 3] = [
    ("720", 1280, 720),
    ("1080", 1920, 1080),
    ("2160", 3840, 2160),
];

fn even(x: f64) -> u32 {
    ((x / 2.0).round() as u32 * 2).max(2)
}

/// The renditions for a video shown at `width` × `height`: each box the
/// video fits into, scaled down, without upscaling and without two of the
/// same size.
pub fn plan(width: u32, height: u32) -> Vec<Rendition> {
    let landscape = width >= height;
    let mut out: Vec<Rendition> = Vec::new();
    for (name, long, short) in BOXES {
        let (bw, bh) = if landscape {
            (long, short)
        } else {
            (short, long)
        };
        let scale = (f64::from(bw) / f64::from(width))
            .min(f64::from(bh) / f64::from(height))
            .min(1.0);
        let (w, h) = (
            even(f64::from(width) * scale),
            even(f64::from(height) * scale),
        );
        if out.last().is_none_or(|r| (r.width, r.height) != (w, h)) {
            out.push(Rendition {
                name,
                width: w,
                height: h,
            });
        }
    }
    out
}

/// The H.264 level for a size and frame rate: the lowest whose macroblock
/// limits fit (ITU-T H.264 Table A-1).
pub fn level(width: u32, height: u32, fps: f64) -> u8 {
    const LEVELS: [(u8, f64, u32); 9] = [
        (30, 40_500.0, 1_620),
        (31, 108_000.0, 3_600),
        (32, 216_000.0, 5_120),
        (40, 245_760.0, 8_192),
        (42, 522_240.0, 8_704),
        (50, 589_824.0, 22_080),
        (51, 983_040.0, 36_864),
        (52, 2_073_600.0, 36_864),
        (60, 4_177_920.0, 139_264),
    ];
    let frame = width.div_ceil(16) * height.div_ceil(16);
    let per_second = f64::from(frame) * fps;
    LEVELS
        .iter()
        .find(|(_, mbps, fs)| frame <= *fs && per_second <= *mbps)
        .map_or(60, |(level, _, _)| *level)
}

/// The frame rate to encode at.
fn frame_rate(probe: &Probe) -> f64 {
    probe.frame_rate.unwrap_or(30.0).min(MAX_FRAME_RATE)
}

/// Scaling and colours for one rendition: BT.709, limited range, 8-bit.
pub fn filter(probe: &Probe, r: &Rendition) -> String {
    let fps = match probe.frame_rate {
        Some(rate) if rate > MAX_FRAME_RATE + 0.5 => format!("fps={MAX_FRAME_RATE},"),
        _ => String::new(),
    };
    let size = format!("w={}:h={}", r.width, r.height);
    let colour = match probe.transfer {
        Transfer::Hlg | Transfer::Pq => {
            ":out_primaries=bt709:out_transfer=bt709:intent=perceptual".to_owned()
        }
        Transfer::Sdr if !probe.matrix_known => {
            let matrix = if probe.width.max(probe.height) >= 1280 {
                "bt709"
            } else {
                "bt601"
            };
            format!(":in_color_matrix={matrix}")
        }
        Transfer::Sdr => String::new(),
    };
    // The frames carry BT.709 from here on, also when the source said
    // nothing about its colours.
    format!(
        "{fps}scale={size}{colour}:out_color_matrix=bt709:out_range=tv,format=yuv420p,\
         setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv"
    )
}

/// ffmpeg's arguments for one rendition into `dir`.
fn arguments(
    input: &Path,
    format: &str,
    probe: &Probe,
    r: &Rendition,
    kbps: u32,
    threads: Threads,
    dir: &Path,
) -> anyhow::Result<Vec<String>> {
    let level = level(r.width, r.height, frame_rate(probe));
    let mut args: Vec<String> = [
        "-nostdin",
        "-v",
        "error",
        "-nostats",
        "-progress",
        "pipe:1",
        "-filter_threads",
        &threads.filter.to_string(),
        "-threads",
        &threads.decoder.to_string(),
        "-f",
        video::demuxer(format)?,
        "-i",
    ]
    .map(str::to_owned)
    .to_vec();
    args.push(arg(input));
    args.extend([
        "-map".to_owned(),
        format!("0:{}", probe.stream),
        "-map".to_owned(),
        "0:a:0?".to_owned(),
        // Nothing from the source's metadata: no location, no device.
        "-map_metadata".to_owned(),
        "-1".to_owned(),
        "-map_chapters".to_owned(),
        "-1".to_owned(),
        "-vf".to_owned(),
        filter(probe, r),
        "-c:v".to_owned(),
        "libx264".to_owned(),
        "-preset".to_owned(),
        "fast".to_owned(),
        "-profile:v".to_owned(),
        "high".to_owned(),
        "-level:v".to_owned(),
        format!("{}.{}", level / 10, level % 10),
        "-threads:v".to_owned(),
        threads.encoder.to_string(),
        "-crf".to_owned(),
        CRF.to_string(),
        "-maxrate".to_owned(),
        format!("{kbps}k"),
        "-bufsize".to_owned(),
        format!("{}k", kbps * 2),
        // Keyframes by the clock, the same in every rendition.
        "-force_key_frames".to_owned(),
        format!("expr:gte(t,n_forced*{KEYFRAME_SECONDS})"),
        "-x264-params".to_owned(),
        "scenecut=0:open-gop=0".to_owned(),
        "-color_primaries".to_owned(),
        "bt709".to_owned(),
        "-color_trc".to_owned(),
        "bt709".to_owned(),
        "-colorspace".to_owned(),
        "bt709".to_owned(),
        "-c:a".to_owned(),
        "aac".to_owned(),
        "-b:a".to_owned(),
        format!("{AUDIO_KBPS}k"),
        "-ac".to_owned(),
        "2".to_owned(),
        "-ar".to_owned(),
        "48000".to_owned(),
        "-f".to_owned(),
        "hls".to_owned(),
        "-hls_time".to_owned(),
        SEGMENT_SECONDS.to_string(),
        "-hls_playlist_type".to_owned(),
        "vod".to_owned(),
        "-hls_segment_type".to_owned(),
        "fmp4".to_owned(),
        "-hls_fmp4_init_filename".to_owned(),
        "init.mp4".to_owned(),
        "-hls_segment_filename".to_owned(),
        arg(&dir.join("seg-%05d.m4s")),
        "-hls_flags".to_owned(),
        "independent_segments".to_owned(),
        "-y".to_owned(),
        arg(&dir.join("index.m3u8")),
    ]);
    Ok(args)
}

/// The peak and average bitrate of a rendition in bit/s, from its playlist
/// and the size of each segment. Segments under a second (the last one,
/// usually) don't count for the peak, unless there is nothing else.
pub fn bandwidth(playlist: &str, size_of: impl Fn(&str) -> Option<u64>) -> Option<(u64, u64)> {
    let mut duration: Option<f64> = None;
    let (mut peak, mut short_peak, mut bytes, mut seconds) = (0.0f64, 0.0f64, 0u64, 0.0f64);
    for line in playlist.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            duration = rest.split(',').next().and_then(|d| d.parse().ok());
        } else if !line.is_empty() && !line.starts_with('#') {
            let d = duration.take().filter(|d| *d > 0.0)?;
            let size = size_of(line)?;
            let rate = size as f64 * 8.0 / d;
            if d >= 1.0 {
                peak = peak.max(rate);
            } else {
                short_peak = short_peak.max(rate);
            }
            bytes += size;
            seconds += d;
        }
    }
    if seconds <= 0.0 {
        return None;
    }
    let peak = if peak > 0.0 { peak } else { short_peak };
    Some((
        peak.ceil() as u64,
        (bytes as f64 * 8.0 / seconds).ceil() as u64,
    ))
}

/// One finished rendition, for the master playlist.
#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    pub frame_rate: f64,
    pub level: u8,
    pub audio: bool,
    pub peak: u64,
    pub average: u64,
}

/// The master playlist, smallest rendition first.
pub fn master_playlist(variants: &[Variant]) -> String {
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    for v in variants {
        let codecs = if v.audio {
            format!("avc1.6400{:02x},mp4a.40.2", v.level)
        } else {
            format!("avc1.6400{:02x}", v.level)
        };
        out.push_str(&format!(
            "#EXT-X-STREAM-INF:BANDWIDTH={},AVERAGE-BANDWIDTH={},RESOLUTION={}x{},\
             FRAME-RATE={:.3},CODECS=\"{codecs}\",VIDEO-RANGE=SDR\n{}/index.m3u8\n",
            v.peak, v.average, v.width, v.height, v.frame_rate, v.name,
        ));
    }
    out
}

/// A file ffmpeg wrote, stored under a random path.
struct Stored {
    name: String,
    role: &'static str,
    format: &'static str,
    width: i32,
    height: i32,
    bytes: i64,
    path: String,
}

/// The files of one rendition folder, by the names ffmpeg gives them.
fn rendition_files(dir: &Path) -> anyhow::Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let known = name == "index.m3u8"
            || name == "init.mp4"
            || (name.starts_with("seg-")
                && name.ends_with(".m4s")
                && name[4..name.len() - 4].bytes().all(|b| b.is_ascii_digit()));
        anyhow::ensure!(known, "ffmpeg wrote an unexpected file {name:?}");
        files.push((name, entry.path()));
    }
    files.sort();
    Ok(files)
}

fn kind_of(name: &str) -> (&'static str, &'static str) {
    match name.rsplit('.').next() {
        Some("m3u8") => ("playlist", "m3u8"),
        Some("m4s") => ("segment", "m4s"),
        _ => ("segment", "mp4"),
    }
}

struct Item {
    storage_path: String,
    format: String,
    version: i32,
}

pub async fn encode(ctx: JobContext, media: Arc<MediaContext>) -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    let item_id: Uuid = ctx
        .payload
        .get("item")
        .and_then(Value::as_str)
        .context("the job has no item")?
        .parse()?;
    let item = sqlx::query_as!(
        Item,
        "SELECT f.storage_path, f.format, m.version FROM media_items m
         JOIN media_files f ON f.item_id = m.id AND f.role = 'original' AND f.item_version = m.version
         WHERE m.id = $1 AND m.kind = 'video'",
        item_id
    )
    .fetch_optional(&ctx.db)
    .await?;
    let Some(item) = item else {
        // Deleted, or not a video: nothing to do.
        return Ok(());
    };
    let input = media.storage.path(&item.storage_path)?;
    let workdir = tempfile::Builder::new()
        .prefix("leafshutter-encode-")
        .tempdir()?;
    let base = media.limits.get();
    let probe = video::probe(&base, &input, &item.format, workdir.path()).await?;
    let (width, height) = probe.display_size();
    let renditions = plan(width, height);
    let rates = media.settings.get(&VIDEO_BITRATES).await?;
    let defaults = (VIDEO_BITRATES.default)();
    let cores = std::thread::available_parallelism().map_or(2, usize::from);
    let threads = threads(probe.width, probe.height, base.memory_mib, cores);
    if threads.filter == 1 {
        tracing::info!(
            item = %item_id,
            "large video under {} MiB per tool run: encoding with fewer threads; \
             {LARGE_SOURCE_MIB} MiB or more is faster",
            base.memory_mib
        );
    }
    let budget = base.timeout
        + Duration::from_secs((probe.duration_ms / 1000 + 1) * SECONDS_PER_VIDEO_SECOND);
    let limits = Limits {
        timeout: budget,
        cpu_seconds: Some(
            budget.as_secs() * (threads.decoder + threads.filter + threads.encoder) as u64,
        ),
        ..base
    };

    let mut stored: Vec<Stored> = Vec::new();
    let result = async {
        let total: f64 = renditions
            .iter()
            .map(|r| f64::from(r.width) * f64::from(r.height))
            .sum();
        let mut done = 0.0;
        let mut variants = Vec::new();
        for r in &renditions {
            let share = f64::from(r.width) * f64::from(r.height) / total;
            let kbps = rates
                .get(r.name)
                .or_else(|| defaults.get(r.name))
                .copied()
                .unwrap_or(5000);
            let dir = workdir.path().join(r.name);
            std::fs::create_dir(&dir)?;
            let args = arguments(&input, &item.format, &probe, r, kbps, threads, &dir)?;
            run_with_progress(
                &ctx,
                &limits,
                &input,
                workdir.path(),
                args,
                &probe,
                done,
                share,
            )
            .await
            .with_context(|| format!("cannot encode the {} rendition", r.name))?;
            done += share;

            let files = rendition_files(&dir)?;
            let playlist = std::fs::read_to_string(dir.join("index.m3u8"))?;
            let (peak, average) = bandwidth(&playlist, |name| {
                std::fs::metadata(dir.join(name)).ok().map(|m| m.len())
            })
            .context("ffmpeg wrote an empty playlist")?;
            for (name, path) in files {
                let (role, format) = kind_of(&name);
                stored.push(put(
                    &media.storage,
                    &path,
                    format!("{}/{name}", r.name),
                    role,
                    format,
                    r,
                )?);
            }
            // The next rendition needs the space.
            std::fs::remove_dir_all(&dir)?;
            variants.push(Variant {
                name: r.name,
                width: r.width,
                height: r.height,
                frame_rate: frame_rate(&probe),
                level: level(r.width, r.height, frame_rate(&probe)),
                audio: probe.audio_codec.is_some(),
                peak,
                average,
            });
        }
        let master = workdir.path().join("master.m3u8");
        std::fs::write(&master, master_playlist(&variants))?;
        let largest = renditions.last().expect("at least one rendition");
        stored.push(put(
            &media.storage,
            &master,
            "master.m3u8".to_owned(),
            "playlist",
            "m3u8",
            largest,
        )?);
        save(&ctx, &media.storage, item_id, item.version, &stored).await
    }
    .await;
    if let Err(error) = result {
        // Files of an unfinished set are useless: remove them.
        for file in &stored {
            if let Err(e) = media.storage.delete(&file.path) {
                tracing::warn!(item = %item_id, "cannot delete {}: {e}", file.path);
            }
        }
        return Err(error);
    }
    crate::imports::record_encoding(&ctx.db, item_id, started.elapsed().as_millis()).await?;
    ctx.set_progress(1.0).await?;
    Ok(())
}

fn put(
    storage: &Storage,
    path: &Path,
    name: String,
    role: &'static str,
    format: &'static str,
    r: &Rendition,
) -> anyhow::Result<Stored> {
    let bytes = i64::try_from(std::fs::metadata(path)?.len())?;
    let target = Storage::random_path(format);
    storage.put(path, &target)?;
    Ok(Stored {
        name,
        role,
        format,
        width: i32::try_from(r.width)?,
        height: i32::try_from(r.height)?,
        bytes,
        path: target,
    })
}

/// Runs one ffmpeg encode and reports its progress as part of the job's.
#[allow(clippy::too_many_arguments)]
async fn run_with_progress(
    ctx: &JobContext,
    limits: &Limits,
    input: &Path,
    workdir: &Path,
    args: Vec<String>,
    probe: &Probe,
    done: f64,
    share: f64,
) -> anyhow::Result<()> {
    let (sender, mut lines) = tokio::sync::mpsc::unbounded_channel();
    let encode = tools::run_streaming(
        limits,
        Run {
            program: "ffmpeg",
            args,
            read: vec![input.to_owned()],
            write: workdir,
        },
        sender,
    );
    let duration_us = (probe.duration_ms.max(1) * 1000) as f64;
    let report = async {
        let mut last = std::time::Instant::now();
        while let Some(line) = lines.recv().await {
            let Some(us) = line
                .strip_prefix("out_time_us=")
                .and_then(|v| v.parse::<f64>().ok())
            else {
                continue;
            };
            if last.elapsed() >= Duration::from_secs(2) {
                last = std::time::Instant::now();
                let fraction = (us / duration_us).clamp(0.0, 1.0);
                // Progress is for display; a failed update doesn't stop the encode.
                let _ = ctx
                    .set_progress((done + share * fraction) as f32 * 0.99)
                    .await;
            }
        }
    };
    let (result, ()) = tokio::join!(encode, report);
    result?;
    Ok(())
}

/// Records the new set, then deletes earlier sets, records and files.
async fn save(
    ctx: &JobContext,
    storage: &Storage,
    item_id: Uuid,
    version: i32,
    files: &[Stored],
) -> anyhow::Result<()> {
    let mut tx = ctx.db.begin().await?;
    // The item row is locked, so two encodes of one video can't take the
    // same generation.
    sqlx::query!(
        "SELECT id FROM media_items WHERE id = $1 FOR UPDATE",
        item_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .context("the video was deleted while it was encoded")?;
    let generation: i32 = sqlx::query_scalar!(
        r#"SELECT coalesce(max(generation), 0) + 1 AS "generation!" FROM media_files
           WHERE item_id = $1 AND role IN ('playlist', 'segment')"#,
        item_id
    )
    .fetch_one(&mut *tx)
    .await?;
    let ids: Vec<Uuid> = files.iter().map(|_| crate::db::new_id()).collect();
    let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
    let roles: Vec<String> = files.iter().map(|f| f.role.to_owned()).collect();
    let formats: Vec<String> = files.iter().map(|f| f.format.to_owned()).collect();
    let widths: Vec<i32> = files.iter().map(|f| f.width).collect();
    let heights: Vec<i32> = files.iter().map(|f| f.height).collect();
    let bytes: Vec<i64> = files.iter().map(|f| f.bytes).collect();
    let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    sqlx::query!(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, name, width, height,
                                  format, byte_size, storage_target_id, storage_path)
         SELECT f.id, $1, f.role, $2, $3, f.name, f.width, f.height, f.format, f.bytes, $4, f.path
         FROM unnest($5::uuid[], $6::text[], $7::text[], $8::text[], $9::int[], $10::int[],
                     $11::bigint[], $12::text[])
              AS f(id, name, role, format, width, height, bytes, path)",
        item_id,
        version,
        generation,
        LOCAL_TARGET,
        &ids,
        &names,
        &roles,
        &formats,
        &widths,
        &heights,
        &bytes,
        &paths,
    )
    .execute(&mut *tx)
    .await?;
    let old = sqlx::query!(
        "DELETE FROM media_files
         WHERE item_id = $1 AND role IN ('playlist', 'segment') AND generation < $2
         RETURNING storage_path",
        item_id,
        generation,
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    for file in old {
        if let Err(e) = storage.delete(&file.storage_path) {
            tracing::warn!(item = %item_id, "cannot delete {}: {e}", file.storage_path);
        }
    }
    tracing::info!(item = %item_id, generation, files = files.len(), "video encoded");
    Ok(())
}

/// Queues the encode of a processed video, unless its current version is
/// already encoded or an encode is waiting or running.
pub async fn queue(db: &sqlx::PgPool, item_id: Uuid) -> anyhow::Result<()> {
    let needed = sqlx::query_scalar!(
        r#"SELECT NOT EXISTS (SELECT 1 FROM media_files f JOIN media_items m ON m.id = f.item_id
                              WHERE f.item_id = $1 AND f.name = 'master.m3u8' AND f.item_version = m.version)
              AND NOT EXISTS (SELECT 1 FROM jobs WHERE kind = $2 AND payload->>'item' = $1::text
                              AND status IN ('queued', 'running'))
           AS "needed!""#,
        item_id,
        ENCODE_VIDEO,
    )
    .fetch_one(db)
    .await?;
    if needed {
        let job = crate::jobs::queue::enqueue(
            db,
            &crate::jobs::queue::NewJob::new(ENCODE_VIDEO, serde_json::json!({ "item": item_id })),
        )
        .await?;
        // Its import is paused: the encode waits for the resume.
        if crate::imports::paused_for(db, item_id).await? {
            sqlx::query!("UPDATE jobs SET status = 'held' WHERE id = $1", job)
                .execute(db)
                .await?;
        }
    }
    Ok(())
}

/// Queues a new encode even when the video has renditions, unless one is
/// queued or running: for regeneration (#44), at its `priority`. The old
/// set plays until the new one is complete.
pub async fn queue_again(db: &sqlx::PgPool, item_id: Uuid, priority: i16) -> anyhow::Result<()> {
    let pending = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM jobs WHERE kind = $2 AND payload->>'item' = $1
                          AND status IN ('queued', 'running', 'held')) AS "pending!""#,
        item_id.to_string(),
        ENCODE_VIDEO,
    )
    .fetch_one(db)
    .await?;
    if !pending {
        crate::jobs::queue::enqueue(
            db,
            &crate::jobs::queue::NewJob {
                kind: ENCODE_VIDEO,
                payload: serde_json::json!({ "item": item_id }),
                priority,
                run_after: None,
            },
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
