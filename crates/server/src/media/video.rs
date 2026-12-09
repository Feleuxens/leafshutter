//! Videos: what ffprobe says about them, the limits they must keep, and the
//! poster frame. ffprobe and ffmpeg run in the sandbox like every other tool.
//!
//! Both are told the container format, so a file that was accepted as MP4
//! or Matroska can't be read as anything else (playlists or other formats
//! that refer to further files, above all).
//!
//! HDR posters are tone-mapped to SDR, and renditions use the same filter,
//! so a poster matches its video.
//!
//! PQ videos (HDR10, Dolby Vision 8.1 and 5) go through ffmpeg's
//! `libplacebo` filter where it works in the sandbox (an FFmpeg built with
//! it and a Vulkan driver such as Mesa's lavapipe, checked once when the
//! worker starts). Its BT.2390 curve keeps HDR10's reference white near SDR
//! white, so mid-tones are as bright as in Apple's own SDR export, and rolls
//! highlights off up to the mastering display's peak instead of clipping
//! them. It also applies Dolby Vision's colour data, which profile 5 needs to
//! look right.
//!
//! HLG videos (iPhone HDR), and PQ videos where libplacebo doesn't work, are
//! tone-mapped by the scaler's colour management (FFmpeg 8.0 and later) with
//! the perceptual intent. For HLG that is close to Apple's export; for PQ the
//! mid-tones come out darker, and Dolby Vision 5 colours are off. The scaler
//! is told the source's colours, not left to read them from the frames:
//! Dolby Vision profile 5 has no colour tags, and untagged frames would pass
//! through without any tone mapping.

use std::path::{Path, PathBuf};

use anyhow::Context;
use serde_json::Value;

use super::tools::{self, Limits, Run, ToolError, arg};

/// The transfer of a video track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    Sdr,
    /// Hybrid log-gamma, as iPhones record HDR.
    Hlg,
    /// Perceptual quantizer (HDR10, Dolby Vision 8.1).
    Pq,
}

impl Transfer {
    /// ffmpeg's name of the transfer.
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Sdr => "bt709",
            Self::Hlg => "arib-std-b67",
            Self::Pq => "smpte2084",
        }
    }

    /// The value stored in `media_items.hdr_format`; `None` for SDR.
    pub fn hdr_format(self) -> Option<&'static str> {
        match self {
            Self::Sdr => None,
            Self::Hlg => Some("hlg"),
            Self::Pq => Some("pq"),
        }
    }
}

/// What processing needs to know about a video.
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    /// The index of the video track in the file.
    pub stream: u64,
    pub duration_ms: u64,
    /// Stored size, before rotation.
    pub width: u32,
    pub height: u32,
    pub frame_rate: Option<f64>,
    /// Clockwise turn that shows the video upright: 0, 90, 180 or 270.
    pub rotation: u16,
    pub video_codec: String,
    pub audio_codec: Option<String>,
    pub transfer: Transfer,
    /// Whether the track says which YUV matrix it uses.
    pub matrix_known: bool,
    pub dolby_vision_profile: Option<u8>,
}

impl Probe {
    /// The size as shown, after rotation.
    pub fn display_size(&self) -> (u32, u32) {
        if self.rotation % 180 == 90 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    /// The poster moment when none is chosen: one second in, or the first
    /// frame of shorter videos.
    pub fn default_poster_ms(&self) -> u64 {
        if self.duration_ms > 1000 { 1000 } else { 0 }
    }
}

/// The limits a video must keep; admin settings.
#[derive(Debug, Clone, Copy)]
pub struct VideoLimits {
    pub max_minutes: u32,
    pub max_long_edge: u32,
}

impl VideoLimits {
    pub async fn from_settings(settings: &crate::settings::Settings) -> anyhow::Result<Self> {
        Ok(Self {
            max_minutes: settings.get(&crate::settings::MAX_VIDEO_MINUTES).await?,
            max_long_edge: settings.get(&crate::settings::MAX_VIDEO_LONG_EDGE).await?,
        })
    }
}

/// Why a video isn't accepted. The message is shown in the admin area.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Rejected {
    #[error("the file has no video track")]
    NoVideo,
    #[error("ffprobe can't tell how long the video is")]
    NoDuration,
    #[error("ffprobe can't tell the size of the video")]
    NoSize,
    #[error(
        "the video is {minutes} minutes long, longer than the limit of {limit} minutes; \
         shorten it, or raise the limit in the settings (uploads.max_video_minutes)"
    )]
    TooLong { minutes: u64, limit: u32 },
    #[error(
        "the video is {width} × {height} pixels, larger than the limit of {limit} pixels \
         on its long edge; scale it down, or raise the limit in the settings \
         (uploads.max_video_long_edge)"
    )]
    TooLarge { width: u32, height: u32, limit: u32 },
}

impl Probe {
    pub fn check(&self, limits: VideoLimits) -> Result<(), Rejected> {
        let limit_ms = u64::from(limits.max_minutes) * 60_000;
        if self.duration_ms > limit_ms {
            return Err(Rejected::TooLong {
                minutes: self.duration_ms.div_ceil(60_000),
                limit: limits.max_minutes,
            });
        }
        if self.width.max(self.height) > limits.max_long_edge {
            return Err(Rejected::TooLarge {
                width: self.width,
                height: self.height,
                limit: limits.max_long_edge,
            });
        }
        Ok(())
    }
}

/// The FFmpeg demuxer for a stored format.
pub fn demuxer(format: &str) -> anyhow::Result<&'static str> {
    match format {
        "mp4" | "mov" => Ok("mov"),
        "mkv" | "webm" => Ok("matroska"),
        other => anyhow::bail!("{other} is not a video format"),
    }
}

/// Runs ffprobe and reads its answer.
pub async fn probe(
    limits: &Limits,
    input: &Path,
    format: &str,
    workdir: &Path,
) -> anyhow::Result<Probe> {
    let out = tools::run(
        limits,
        Run {
            program: "ffprobe",
            args: vec![
                "-v".into(),
                "error".into(),
                "-f".into(),
                demuxer(format)?.into(),
                "-print_format".into(),
                "json".into(),
                "-show_format".into(),
                "-show_streams".into(),
                arg(input),
            ],
            read: vec![input.to_owned()],
            write: workdir,
        },
    )
    .await?;
    let json: Value = serde_json::from_slice(&out).context("ffprobe returned no JSON")?;
    Ok(parse(&json)?)
}

fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|n: &f64| n.is_finite())
}

/// "30000/1001" → 29.97; "0/0" → None.
fn rate(value: Option<&Value>) -> Option<f64> {
    let (num, den) = value?.as_str()?.split_once('/')?;
    let (num, den): (f64, f64) = (num.parse().ok()?, den.parse().ok()?);
    let rate = num / den;
    (rate.is_finite() && rate > 0.0).then_some(rate)
}

/// The clockwise turn from ffprobe's display matrix (counter-clockwise
/// degrees) or an old-style `rotate` tag (clockwise degrees).
fn rotation(stream: &Value) -> u16 {
    let from_matrix = stream
        .get("side_data_list")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|d| d["side_data_type"] == "Display Matrix")
        .and_then(|d| number(d.get("rotation")))
        .map(|ccw| -ccw);
    let clockwise =
        from_matrix.or_else(|| number(stream.get("tags").and_then(|t| t.get("rotate"))));
    let Some(degrees) = clockwise else {
        return 0;
    };
    // To the nearest quarter turn; players ignore anything in between.
    let quarter = (degrees / 90.0).round().rem_euclid(4.0);
    (quarter as u16) * 90
}

fn dolby_vision(stream: &Value) -> Option<u8> {
    stream
        .get("side_data_list")?
        .as_array()?
        .iter()
        .find(|d| d["side_data_type"] == "DOVI configuration record")
        .and_then(|d| d.get("dv_profile")?.as_u64())
        .and_then(|p| u8::try_from(p).ok())
}

/// Reads ffprobe's JSON (`-show_format -show_streams`).
pub fn parse(json: &Value) -> Result<Probe, Rejected> {
    let streams: &[Value] = json
        .get("streams")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    // The first real video track: cover pictures are video streams too.
    let (video, audio) = (
        streams.iter().find(|s| {
            s["codec_type"] == "video" && s["disposition"]["attached_pic"].as_u64() != Some(1)
        }),
        streams.iter().find(|s| s["codec_type"] == "audio"),
    );
    let video = video.ok_or(Rejected::NoVideo)?;
    let seconds = number(json.get("format").and_then(|f| f.get("duration")))
        .or_else(|| number(video.get("duration")))
        .filter(|&s| s >= 0.0)
        .ok_or(Rejected::NoDuration)?;
    let size = |key| {
        video
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0)
    };
    let (width, height) = size("width").zip(size("height")).ok_or(Rejected::NoSize)?;
    let dolby_vision_profile = dolby_vision(video);
    let transfer = match video["color_transfer"].as_str() {
        Some("arib-std-b67") => Transfer::Hlg,
        Some("smpte2084") => Transfer::Pq,
        // Profile 5 signals no transfer; its base layer is PQ-based.
        _ if dolby_vision_profile == Some(5) => Transfer::Pq,
        _ => Transfer::Sdr,
    };
    let text = |s: &Value| {
        s["codec_name"]
            .as_str()
            .map(str::to_owned)
            .filter(|c| !c.is_empty())
    };
    Ok(Probe {
        stream: video["index"].as_u64().unwrap_or(0),
        duration_ms: (seconds * 1000.0).round() as u64,
        width,
        height,
        frame_rate: rate(video.get("avg_frame_rate")).or_else(|| rate(video.get("r_frame_rate"))),
        rotation: rotation(video),
        video_codec: text(video).unwrap_or_else(|| "unknown".into()),
        audio_codec: audio.and_then(text),
        transfer,
        matrix_known: video["color_space"]
            .as_str()
            .is_some_and(|c| !c.is_empty() && c != "unknown"),
        dolby_vision_profile,
    })
}

/// The scaler's options naming an HDR source's colours: BT.2020 in its
/// transfer, and the BT.2020 matrix where the track names none or names
/// Dolby Vision's own (profile 5). Empty for SDR.
pub(crate) fn hdr_input(probe: &Probe) -> String {
    if probe.transfer == Transfer::Sdr {
        return String::new();
    }
    let matrix = if probe.matrix_known && probe.dolby_vision_profile != Some(5) {
        ""
    } else {
        ":in_color_matrix=bt2020nc"
    };
    format!(
        "in_primaries=bt2020:in_transfer={}{matrix}:",
        probe.transfer.ffmpeg_name()
    )
}

/// Whether this video is tone-mapped by the `libplacebo` filter: PQ videos
/// (Dolby Vision 5 included), where the filter works.
pub fn uses_libplacebo(probe: &Probe, libplacebo: bool) -> bool {
    libplacebo && probe.transfer == Transfer::Pq
}

/// ffmpeg's options for the Vulkan device `libplacebo` runs on, before the
/// input; none where the filter isn't used. Named explicitly, so a CPU
/// driver such as lavapipe counts: the filter skips those when it picks a
/// device itself.
pub fn libplacebo_device(probe: &Probe, libplacebo: bool) -> Vec<String> {
    if uses_libplacebo(probe, libplacebo) {
        VULKAN_DEVICE.map(str::to_owned).to_vec()
    } else {
        Vec::new()
    }
}

const VULKAN_DEVICE: [&str; 4] = ["-init_hw_device", "vulkan=vk", "-filter_hw_device", "vk"];

/// The `libplacebo` filter to BT.709 SDR in limited range, 8-bit 4:2:0,
/// scaled to `size` when given: the BT.2390 curve, Dolby Vision's colour
/// data applied, and neither peak detection nor contrast recovery. Both
/// adapt to the picture, so the same signal would come out differently in
/// the poster, in each rendition and from segment to segment.
pub(crate) fn libplacebo_to_sdr(size: Option<(u32, u32)>) -> String {
    let size = size.map_or_else(String::new, |(w, h)| format!("w={w}:h={h}:"));
    format!(
        "libplacebo={size}tonemapping=bt.2390:apply_dolbyvision=1:peak_detect=0:\
         contrast_recovery=0:colorspace=bt709:color_primaries=bt709:color_trc=bt709:\
         range=tv:format=yuv420p"
    )
}

/// The filter that turns a frame into upright sRGB-ready RGB. ffmpeg has
/// already applied the rotation (it does so by default). `libplacebo`: the
/// filter works here (see [`libplacebo_works`]).
pub fn colour_filter(probe: &Probe, libplacebo: bool) -> String {
    if uses_libplacebo(probe, libplacebo) {
        return format!("{},format=rgb24", libplacebo_to_sdr(None));
    }
    match probe.transfer {
        Transfer::Hlg | Transfer::Pq => format!(
            "scale={}out_primaries=bt709:out_transfer=bt709:intent=perceptual,format=rgb24",
            hdr_input(probe)
        ),
        // Untagged video: HD and larger is BT.709, smaller is BT.601, as
        // players assume.
        Transfer::Sdr if !probe.matrix_known => {
            let matrix = if probe.width.max(probe.height) >= 1280 {
                "bt709"
            } else {
                "bt601"
            };
            format!("scale=in_color_matrix={matrix},format=rgb24")
        }
        Transfer::Sdr => "format=rgb24".into(),
    }
}

/// Whether ffmpeg's `libplacebo` filter works in the sandbox under
/// `limits`: it needs an FFmpeg built with libplacebo and a Vulkan driver
/// the limited process can use without graphics devices, such as Mesa's
/// lavapipe. The worker checks this once at start.
pub async fn libplacebo_works(limits: &Limits) -> bool {
    let Ok(work) = tempfile::Builder::new()
        .prefix("leafshutter-libplacebo-")
        .tempdir()
    else {
        return false;
    };
    let source = "color=c=gray:s=64x64:d=0.1,format=yuv420p10le,\
                  setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv";
    let mut args: Vec<String> = ["-nostdin", "-v", "error"].map(str::to_owned).to_vec();
    args.extend(VULKAN_DEVICE.map(str::to_owned));
    args.extend(
        [
            "-f",
            "lavfi",
            "-i",
            source,
            "-vf",
            &libplacebo_to_sdr(Some((32, 32))),
            "-frames:v",
            "1",
            "-f",
            "null",
            "-",
        ]
        .map(str::to_owned),
    );
    let result = tools::run(
        limits,
        Run {
            program: "ffmpeg",
            args,
            read: Vec::new(),
            write: work.path(),
        },
    )
    .await;
    match result {
        Ok(_) => true,
        Err(error) => {
            tracing::debug!("libplacebo isn't usable: {error}");
            false
        }
    }
}

/// Takes the frame at `at_ms` (clamped to the video) as an upright PNG in
/// `workdir`, tone-mapped to SDR for HDR videos.
pub async fn poster(
    limits: &Limits,
    input: &Path,
    format: &str,
    probe: &Probe,
    at_ms: u64,
    workdir: &Path,
) -> anyhow::Result<PathBuf> {
    let output = workdir.join("poster.png");
    let at_ms = at_ms.min(probe.duration_ms.saturating_sub(1));
    let mut result = extract(limits, input, format, probe, at_ms, &output).await;
    // Seeking can land past the last decodable frame of a damaged or
    // oddly timed file; the first frame is always there.
    if at_ms > 0 && (result.is_err() || !output.exists()) {
        tracing::info!("no frame at {at_ms} ms; using the first frame");
        result = extract(limits, input, format, probe, 0, &output).await;
    }
    if probe.transfer != Transfer::Sdr {
        result = result.map_err(|error| match error {
            ToolError::Failed { tool, message } => ToolError::Failed {
                tool,
                message: format!("{message} (tone-mapping HDR video needs FFmpeg 8.0 or later)"),
            },
            other => other,
        });
    }
    result?;
    if !output.exists() {
        anyhow::bail!("ffmpeg found no frame in the video");
    }
    Ok(output)
}

async fn extract(
    limits: &Limits,
    input: &Path,
    format: &str,
    probe: &Probe,
    at_ms: u64,
    output: &Path,
) -> Result<(), ToolError> {
    let mut args: Vec<String> = vec!["-nostdin".into(), "-v".into(), "error".into()];
    args.extend(libplacebo_device(probe, limits.libplacebo));
    args.extend([
        // A few threads: one frame is decoded, and every thread costs
        // address space under the memory limit.
        "-threads".into(),
        "2".into(),
        "-ss".into(),
        format!("{}.{:03}", at_ms / 1000, at_ms % 1000),
        "-f".into(),
        demuxer(format).unwrap_or("mov").into(),
        "-i".into(),
        arg(input),
        "-map".into(),
        format!("0:{}", probe.stream),
        "-frames:v".into(),
        "1".into(),
        "-an".into(),
        "-sn".into(),
        "-dn".into(),
        "-vf".into(),
        colour_filter(probe, limits.libplacebo),
        "-f".into(),
        "image2".into(),
        "-update".into(),
        "1".into(),
        "-c:v".into(),
        "png".into(),
        "-y".into(),
        arg(output),
    ]);
    tools::run(
        limits,
        Run {
            program: "ffmpeg",
            args,
            read: vec![input.to_owned()],
            write: output.parent().expect("a file in the work directory"),
        },
    )
    .await
    .map(|_| ())
}

#[cfg(test)]
pub(crate) mod tests;
