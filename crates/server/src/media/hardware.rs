//! Hardware video encoding (#50): VAAPI (Intel and AMD), Intel Quick Sync
//! and NVIDIA NVENC, beside the default software encoding.
//!
//! GPU drivers reserve far more address space than the memory limit per
//! tool run allows, so a hardware encode is two processes:
//!
//! 1. A decoder reads the uploaded file in the sandbox under the usual
//!    limits, scales (and, where the encoder can't, tone-maps) the frames,
//!    encodes the audio, and writes raw frames and AAC as NUT to a pipe.
//! 2. The encoder reads only that pipe, never the upload. It runs in the
//!    sandbox too, with the same time limits and file restrictions, but
//!    may open the graphics devices and has no address-space limit. It
//!    uploads the frames to the GPU, tone-maps there where the encoder
//!    supports it (VAAPI and Quick Sync), encodes and writes the rendition.
//!
//! Keyframes, segments and colour tags are those of software encoding, so
//! hardware and software renditions mix in one set. Hardware encoders give
//! a little less quality per bit: their bitrate cap is [`BITRATE_FACTOR`]
//! times the setting's. When a hardware encode fails, the job encodes that
//! rendition and the rest in software and logs a warning.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::encode::{
    KEYFRAME_SECONDS, Range, Rendition, audio_args, colour_tags, frame_rate, hls_args,
};
use super::video::{Probe, Transfer};

/// Which encoder makes the renditions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Encoder {
    #[default]
    Software,
    /// VAAPI, for Intel and AMD graphics.
    Vaapi,
    /// Intel Quick Sync, through oneVPL.
    Qsv,
    /// NVIDIA NVENC.
    Nvenc,
}

impl Encoder {
    pub const ALL: [Self; 4] = [Self::Software, Self::Vaapi, Self::Qsv, Self::Nvenc];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::Vaapi => "vaapi",
            Self::Qsv => "qsv",
            Self::Nvenc => "nvenc",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.as_str() == text.trim())
    }

    pub fn is_hardware(self) -> bool {
        self != Self::Software
    }

    /// Tone-maps HDR to SDR on the GPU. NVENC has no tone mapping in
    /// FFmpeg without proprietary filters: there it stays in software.
    pub fn tone_maps(self) -> bool {
        matches!(self, Self::Vaapi | Self::Qsv)
    }
}

/// The encoder to use and where its device is.
#[derive(Debug, Clone)]
pub struct Hardware {
    pub encoder: Encoder,
    /// The render node VAAPI and Quick Sync use
    /// (`LEAFSHUTTER_VAAPI_DEVICE`, default `/dev/dri/renderD128`).
    pub vaapi_device: PathBuf,
}

/// The render node when `LEAFSHUTTER_VAAPI_DEVICE` names none.
pub const DEFAULT_VAAPI_DEVICE: &str = "/dev/dri/renderD128";

impl Default for Hardware {
    fn default() -> Self {
        Self {
            encoder: Encoder::Software,
            vaapi_device: PathBuf::from(DEFAULT_VAAPI_DEVICE),
        }
    }
}

impl Hardware {
    /// The devices the encoder process may open.
    pub fn devices(&self) -> Vec<PathBuf> {
        match self.encoder {
            Encoder::Software => Vec::new(),
            Encoder::Vaapi | Encoder::Qsv => vec![
                self.vaapi_device
                    .parent()
                    .map_or_else(|| self.vaapi_device.clone(), Path::to_path_buf),
            ],
            // /dev/nvidia0, /dev/nvidiactl, /dev/nvidia-uvm, …, as the
            // NVIDIA Container Toolkit puts them into the container.
            Encoder::Nvenc => std::fs::read_dir("/dev")
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("nvidia"))
                .map(|e| e.path())
                .collect(),
        }
    }
}

/// How much higher hardware encoders' bitrate cap is than the setting's.
pub const BITRATE_FACTOR: f64 = 1.25;

/// The pixel format of frames on the pipe: 8 or 10 bits.
fn pipe_format(ten_bit: bool) -> &'static str {
    if ten_bit { "p010le" } else { "nv12" }
}

/// Whether the encoder tone-maps this rendition on the GPU.
fn tone_maps_on_gpu(hw: &Hardware, probe: &Probe, r: &Rendition) -> bool {
    hw.encoder.tone_maps() && !r.range.is_hdr() && probe.transfer != Transfer::Sdr
}

/// The source's range, for frames the GPU tone-maps.
fn source_range(probe: &Probe) -> Range {
    match probe.transfer {
        Transfer::Hlg => Range::Hlg,
        Transfer::Pq => Range::Pq,
        Transfer::Sdr => Range::Sdr,
    }
}

/// The decoder's filter: scaling, and colours unless the GPU tone-maps.
pub fn decoder_filter(hw: &Hardware, probe: &Probe, r: &Rendition) -> String {
    if tone_maps_on_gpu(hw, probe, r) {
        let fps = match probe.frame_rate {
            Some(rate) if rate > 60.5 => "fps=60,".to_owned(),
            _ => String::new(),
        };
        return format!(
            "{fps}scale=w={}:h={}:out_color_matrix=bt2020:out_range=tv,format={}",
            r.width,
            r.height,
            pipe_format(true)
        );
    }
    format!(
        "{},format={}",
        super::encode::filter(probe, r),
        pipe_format(r.range.is_hdr())
    )
}

/// The decoding process's arguments after its source arguments: frames and
/// AAC audio as NUT on standard output.
pub fn decoder_output(hw: &Hardware, probe: &Probe, r: &Rendition) -> Vec<String> {
    let ten_bit = r.range.is_hdr() || tone_maps_on_gpu(hw, probe, r);
    let mut args = vec![
        "-vf".to_owned(),
        decoder_filter(hw, probe, r),
        "-c:v".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        pipe_format(ten_bit).to_owned(),
    ];
    args.extend(audio_args());
    args.extend(["-f".to_owned(), "nut".to_owned(), "pipe:1".to_owned()]);
    args
}

/// The colour tags of the frames on the pipe: NUT doesn't carry them.
fn pipe_tags(range: Range) -> String {
    let (primaries, matrix) = if range.is_hdr() {
        ("bt2020", "bt2020nc")
    } else {
        ("bt709", "bt709")
    };
    format!(
        "setparams=color_primaries={primaries}:color_trc={}:colorspace={matrix}:range=tv",
        range.transfer()
    )
}

/// The encoder process's filter: colour tags, upload to the GPU, and tone
/// mapping there where it applies.
pub fn encoder_filter(hw: &Hardware, probe: &Probe, r: &Rendition) -> String {
    let gpu_tone_map = tone_maps_on_gpu(hw, probe, r);
    let input = if gpu_tone_map {
        source_range(probe)
    } else {
        r.range
    };
    let tags = pipe_tags(input);
    match hw.encoder {
        Encoder::Vaapi => {
            let upload = format!("{tags},hwupload");
            if gpu_tone_map {
                format!(
                    "{upload},tonemap_vaapi=format=nv12:primaries=bt709:transfer=bt709:matrix=bt709"
                )
            } else {
                upload
            }
        }
        Encoder::Qsv => {
            let upload = format!("{tags},hwupload=extra_hw_frames=64");
            if gpu_tone_map {
                format!(
                    "{upload},vpp_qsv=tonemap=1:format=nv12:out_color_matrix=bt709:\
                     out_color_primaries=bt709:out_color_transfer=bt709"
                )
            } else {
                upload
            }
        }
        Encoder::Nvenc | Encoder::Software => tags,
    }
}

/// The hardware video encoder's arguments: H.264 High for SDR, HEVC Main 10
/// for HDR, keyframes every two seconds by the clock and nowhere else.
pub fn encoder_codec(hw: &Hardware, probe: &Probe, r: &Rendition, kbps: u32) -> Vec<String> {
    let fps = frame_rate(probe);
    let cap = (f64::from(kbps) * BITRATE_FACTOR).round() as u32;
    let target = (f64::from(cap) * 0.75).round() as u32;
    let gop = ((f64::from(KEYFRAME_SECONDS) * fps).round() as u32).max(1);
    let hevc = r.range.is_hdr();
    let name = match (hw.encoder, hevc) {
        (Encoder::Vaapi, false) => "h264_vaapi",
        (Encoder::Vaapi, true) => "hevc_vaapi",
        (Encoder::Qsv, false) => "h264_qsv",
        (Encoder::Qsv, true) => "hevc_qsv",
        (Encoder::Nvenc | Encoder::Software, false) => "h264_nvenc",
        (Encoder::Nvenc | Encoder::Software, true) => "hevc_nvenc",
    };
    let mut args = vec![
        "-c:v".to_owned(),
        name.to_owned(),
        "-profile:v".to_owned(),
        if hevc { "main10" } else { "high" }.to_owned(),
    ];
    match hw.encoder {
        Encoder::Vaapi => args.extend([
            "-rc_mode".to_owned(),
            "VBR".to_owned(),
            "-b:v".to_owned(),
            format!("{target}k"),
        ]),
        Encoder::Qsv => args.extend([
            "-preset".to_owned(),
            "medium".to_owned(),
            "-b:v".to_owned(),
            format!("{target}k"),
            "-forced_idr".to_owned(),
            "1".to_owned(),
        ]),
        Encoder::Nvenc | Encoder::Software => args.extend([
            "-preset".to_owned(),
            "p5".to_owned(),
            "-tune".to_owned(),
            "hq".to_owned(),
            "-rc".to_owned(),
            "vbr".to_owned(),
            "-cq".to_owned(),
            if hevc { "25" } else { "23" }.to_owned(),
            "-b:v".to_owned(),
            "0".to_owned(),
            "-forced-idr".to_owned(),
            "1".to_owned(),
            "-no-scenecut".to_owned(),
            "1".to_owned(),
        ]),
    }
    args.extend([
        "-maxrate".to_owned(),
        format!("{cap}k"),
        "-bufsize".to_owned(),
        format!("{}k", cap * 2),
        "-g".to_owned(),
        gop.to_string(),
        "-force_key_frames".to_owned(),
        format!("expr:gte(t,n_forced*{KEYFRAME_SECONDS})"),
    ]);
    if hevc {
        // Apple's players need the parameter sets in the sample entry.
        args.extend(["-tag:v".to_owned(), "hvc1".to_owned()]);
    }
    args.extend(colour_tags(r.range));
    args
}

/// The encoder process's arguments: the GPU, the pipe as input, and the
/// rendition into `dir`.
pub fn encoder_args(
    hw: &Hardware,
    probe: &Probe,
    r: &Rendition,
    kbps: u32,
    dir: &Path,
) -> Vec<String> {
    let mut args = super::encode::quiet_with_progress();
    let device = hw.vaapi_device.display();
    match hw.encoder {
        Encoder::Vaapi => args.extend([
            "-init_hw_device".to_owned(),
            format!("vaapi=va:{device}"),
            "-filter_hw_device".to_owned(),
            "va".to_owned(),
        ]),
        Encoder::Qsv => args.extend([
            "-init_hw_device".to_owned(),
            format!("vaapi=va:{device}"),
            "-init_hw_device".to_owned(),
            "qsv=qs@va".to_owned(),
            "-filter_hw_device".to_owned(),
            "qs".to_owned(),
        ]),
        Encoder::Nvenc | Encoder::Software => {}
    }
    args.extend(
        [
            "-f", "nut", "-i", "pipe:0", "-map", "0:v", "-map", "0:a?", "-vf",
        ]
        .map(str::to_owned),
    );
    args.push(encoder_filter(hw, probe, r));
    args.extend(encoder_codec(hw, probe, r, kbps));
    args.extend(["-c:a".to_owned(), "copy".to_owned()]);
    args.extend(hls_args(dir));
    args
}

/// The job that tests an encoder (#50).
pub const TEST_ENCODER: &str = "test_video_encoder";

/// Tests the encoder an `encoder_tests` row names: a generated clip (no
/// uploaded file) through it, as H.264 and as HEVC Main 10, the way
/// renditions are made. The outcome goes into the row; the job itself
/// never fails.
pub async fn test_job(
    ctx: crate::jobs::JobContext,
    media: std::sync::Arc<super::process::MediaContext>,
) -> anyhow::Result<()> {
    use anyhow::Context;
    let id: uuid::Uuid = ctx
        .payload
        .get("test")
        .and_then(serde_json::Value::as_str)
        .context("the job names no test")?
        .parse()?;
    let Some(name) = sqlx::query_scalar!("SELECT encoder FROM encoder_tests WHERE id = $1", id)
        .fetch_optional(&ctx.db)
        .await?
    else {
        return Ok(());
    };
    let encoder = Encoder::parse(&name).unwrap_or_default();
    let mut limits = media.limits.get();
    limits.video.encoder = encoder;
    let outcome = run_test(&limits).await;
    let (status, message) = match &outcome {
        Ok(()) => ("passed", None),
        Err(error) => ("failed", Some(format!("{error:#}"))),
    };
    if let Err(error) = &outcome {
        tracing::warn!(encoder = encoder.as_str(), "encoder test failed: {error:#}");
    }
    sqlx::query!(
        "UPDATE encoder_tests SET status = $2, message = $3, finished_at = now() WHERE id = $1",
        id,
        status,
        message,
    )
    .execute(&ctx.db)
    .await?;
    Ok(())
}

/// The test clip's size. An instance tests at 1080p, the size HDR
/// renditions are made at, so a hardware encoder is tested the way it is
/// used. Unit tests only check that the pipeline works, and a small clip
/// keeps x265 within the test limits on a busy machine.
#[cfg(not(test))]
const TEST_CLIP: (u32, u32) = (1920, 1080);
#[cfg(test)]
const TEST_CLIP: (u32, u32) = (320, 180);

/// Two seconds of a test pattern with a tone, through the encoder.
async fn run_test(limits: &super::tools::Limits) -> anyhow::Result<()> {
    use anyhow::Context;
    let workdir = tempfile::Builder::new()
        .prefix("leafshutter-encoder-test-")
        .tempdir()?;
    let (width, height) = TEST_CLIP;
    let probe = Probe {
        stream: 0,
        duration_ms: 2000,
        width,
        height,
        frame_rate: Some(30.0),
        rotation: 0,
        video_codec: "rawvideo".into(),
        audio_codec: Some("aac".into()),
        transfer: Transfer::Hlg,
        matrix_known: true,
        dolby_vision_profile: None,
    };
    let sdr_probe = Probe {
        transfer: Transfer::Sdr,
        ..probe.clone()
    };
    let sdr = Rendition {
        name: "1080",
        width,
        height,
        range: Range::Sdr,
    };
    let hdr = Rendition {
        range: Range::Hlg,
        ..sdr.clone()
    };
    for (label, probe, rendition) in [("H.264", &sdr_probe, &sdr), ("HEVC Main 10", &probe, &hdr)] {
        let dir = workdir.path().join(rendition.folder());
        std::fs::create_dir(&dir)?;
        test_one(limits, probe, rendition, workdir.path(), &dir)
            .await
            .with_context(|| format!("{label} doesn't work"))?;
        anyhow::ensure!(
            dir.join("index.m3u8").exists(),
            "{label}: the encoder wrote no playlist"
        );
    }
    Ok(())
}

async fn test_one(
    limits: &super::tools::Limits,
    probe: &Probe,
    r: &Rendition,
    workdir: &Path,
    dir: &Path,
) -> anyhow::Result<()> {
    let hw = &limits.video;
    let ten_bit = r.range.is_hdr();
    // Software encoders take planar frames; hardware uploads take NV12/P010.
    let pix_fmt = match (hw.encoder.is_hardware(), ten_bit) {
        (true, _) => pipe_format(ten_bit),
        (false, false) => "yuv420p",
        (false, true) => "yuv420p10le",
    };
    let pattern = format!(
        "testsrc2=s={}x{}:r=30:d=2,format={pix_fmt}",
        r.width, r.height
    );
    let mut decode: Vec<String> = [
        "-nostdin",
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        &pattern,
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=2",
        "-c:v",
        "rawvideo",
    ]
    .map(str::to_owned)
    .to_vec();
    decode.extend(audio_args());
    decode.extend(["-f".to_owned(), "nut".to_owned(), "pipe:1".to_owned()]);
    let kbps = 5000;
    let encode = if hw.encoder.is_hardware() {
        encoder_args(hw, probe, r, kbps, dir)
    } else {
        let mut args = super::encode::quiet_with_progress();
        args.extend(["-f", "nut", "-i", "pipe:0", "-vf"].map(str::to_owned));
        args.push(pipe_tags(r.range));
        args.extend(super::encode::video_codec(
            probe,
            r,
            kbps,
            super::encode::threads(r.width, r.height, limits.memory_mib, 2),
        ));
        args.extend(["-c:a".to_owned(), "copy".to_owned()]);
        args.extend(hls_args(dir));
        args
    };
    let (sender, _lines) = tokio::sync::mpsc::unbounded_channel();
    super::tools::run_piped(
        limits,
        super::tools::Run {
            program: "ffmpeg",
            args: decode,
            read: Vec::new(),
            write: workdir,
        },
        super::tools::Run {
            program: "ffmpeg",
            args: encode,
            read: Vec::new(),
            write: workdir,
        },
        &hw.devices(),
        sender,
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
