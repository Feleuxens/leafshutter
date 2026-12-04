//! HDR photos: detection on upload and gain-map derivatives (#42).
//!
//! Every HDR photo is delivered as a gain-map JPEG in the ISO 21496-1 /
//! Ultra HDR format: an SDR image that every browser shows, plus a gain map
//! that HDR displays apply on top. The approach comes from the HDR prototype
//! (#38, `scripts/hdr-prototype/`). Everything runs as sandboxed tools:
//! `vips`, `exiftool`, `heif-dec` and `ultrahdr_app`.
//!
//! What arrives, and what [`prepare`] makes of it:
//!
//! - **Apple gain maps** (Photomator and iPhone JPEGs, iPhone HEIC): Apple
//!   applies `sdr * (1 + (H - 1) * g)`, with `g` linearised by the inverse
//!   Rec.709 curve; ISO applies `sdr * H^g'`. The map is re-encoded so both
//!   give the same boost: `g' = ln(1 + (H - 1) * g) / ln(H)`. The headroom `H`
//!   comes from `HDRGainMapHeadroom` (linear, in the XMP of HEIC files or of
//!   the gain map itself), else from maker-note tags 33 and 48 as Apple
//!   documents. libultrahdr can read Apple gain maps too, but uses the ISO
//!   formula on them and reads `HDRGainMapHeadroom` as stops.
//! - **Ultra HDR and ISO 21496-1 JPEGs**: the gain map and its metadata are
//!   taken as they are.
//! - **PQ and HLG images** (HEIC, AVIF) without a gain map: vips converts
//!   them to linear light and libultrahdr computes a tone-mapped SDR image
//!   and a gain map. libultrahdr scales that map for a 10,000-nit peak; it is
//!   rescaled to the image's own peak, so displays apply the full boost.
//!
//! The SDR rendition of every HDR photo is the SDR image of the gain-map
//! file: the original's own base image, or libultrahdr's tone mapping for
//! PQ and HLG. All SDR derivatives are made from it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde_json::Value;

use super::tools::{self, Limits, Run};

/// How the original stores its HDR data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Apple's gain map (JPEG or HEIC).
    Apple,
    /// An Ultra HDR / ISO 21496-1 gain map (JPEG).
    GainMap,
    /// PQ transfer (HEIC, AVIF), no gain map.
    Pq,
    /// HLG transfer (HEIC, AVIF), no gain map.
    Hlg,
}

impl Kind {
    /// The value stored in `media_items.hdr_format`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Apple => "apple",
            Self::GainMap => "gain_map",
            Self::Pq => "pq",
            Self::Hlg => "hlg",
        }
    }
}

/// An HDR photo, ready for its derivatives.
#[derive(Debug, Clone)]
pub struct Hdr {
    pub kind: Kind,
    /// The image whose pixels are the SDR rendition: the original, or a
    /// tone-mapped gain-map JPEG made from a PQ or HLG original.
    pub sdr: PathBuf,
    /// The gain map at full resolution, in ISO encoding, turned like the
    /// autorotated image. An 8-bit TIFF.
    pub gain_map: PathBuf,
    /// The gain-map metadata, as a metadata file for `ultrahdr_app`.
    pub metadata: PathBuf,
    /// The largest boost over the SDR rendition, linear.
    pub headroom: f64,
}

/// Below this boost, a photo isn't treated as HDR: the difference wouldn't
/// show, and the gain map would only cost bytes.
const MIN_HEADROOM: f64 = 1.05;

/// What the metadata says about a file's HDR data, before any tool opens it.
#[derive(Debug, Clone, PartialEq)]
pub enum Candidate {
    /// A JPEG with a second image: maybe a gain map. Decided by looking at it.
    JpegWithSecondImage { orientation: u8 },
    /// A HEIC with Apple's HDR metadata; the gain map is an auxiliary image.
    AppleHeif { headroom: Option<f64> },
    /// A HEIC or AVIF image with a PQ or HLG transfer.
    Transfer(Kind),
}

fn number(raw: &Value, key: &str) -> Option<f64> {
    match raw.get(key)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Reads the HDR hints from exiftool's metadata (`-json -n -G`).
pub fn candidate(raw: &Value) -> Option<Candidate> {
    let file_type = raw.get("File:FileType").and_then(Value::as_str)?;
    match file_type {
        "JPEG" => {
            let images = number(raw, "MPF:NumberOfImages").unwrap_or(0.0);
            (images >= 2.0).then(|| Candidate::JpegWithSecondImage {
                orientation: number(raw, "EXIF:Orientation")
                    .and_then(|o| u8::try_from(o as i64).ok())
                    .filter(|o| (1..=8).contains(o))
                    .unwrap_or(1),
            })
        }
        "HEIC" | "HEIF" | "AVIF" => {
            match number(raw, "QuickTime:TransferCharacteristics").map(|t| t as i64) {
                Some(16) => return Some(Candidate::Transfer(Kind::Pq)),
                Some(18) => return Some(Candidate::Transfer(Kind::Hlg)),
                _ => {}
            }
            let apple = raw.get("XMP:HDRGainMapVersion").is_some()
                || raw.get("MakerNotes:HDRHeadroom").is_some();
            (apple && file_type != "AVIF").then(|| Candidate::AppleHeif {
                headroom: apple_headroom(
                    number(raw, "XMP:HDRGainMapHeadroom"),
                    number(raw, "MakerNotes:HDRHeadroom"),
                    number(raw, "MakerNotes:HDRGain"),
                ),
            })
        }
        _ => None,
    }
}

/// Apple's headroom: `HDRGainMapHeadroom` when present (linear), else from
/// maker-note tags 33 (`HDRHeadroom`) and 48 (`HDRGain`) by the formula in
/// Apple's "Applying Apple HDR effect to your photos".
pub fn apple_headroom(xmp: Option<f64>, maker33: Option<f64>, maker48: Option<f64>) -> Option<f64> {
    if let Some(h) = xmp.filter(|h| h.is_finite() && *h > 0.0) {
        return Some(h);
    }
    let (m33, m48) = (maker33?, maker48?);
    let stops = if m33 < 1.0 {
        if m48 <= 0.01 {
            -20.0 * m48 + 1.8
        } else {
            -0.101 * m48 + 1.601
        }
    } else if m48 <= 0.01 {
        -70.0 * m48 + 3.0
    } else {
        -0.303 * m48 + 2.303
    };
    Some(2f64.powf(stops.max(0.0)))
}

/// Looks at the file and prepares its gain map. `None` for SDR photos and
/// for HDR data too weak to show.
pub async fn prepare(
    limits: &Limits,
    input: &Path,
    workdir: &Path,
    raw: &Value,
) -> anyhow::Result<Option<Hdr>> {
    let Some(candidate) = candidate(raw) else {
        return Ok(None);
    };
    let dir = workdir.join("hdr");
    std::fs::create_dir_all(&dir)?;
    let t = Tools {
        limits,
        input,
        dir: &dir,
    };
    match candidate {
        Candidate::JpegWithSecondImage { orientation } => t.jpeg(orientation, raw).await,
        Candidate::AppleHeif { headroom } => t.apple_heif(headroom).await,
        Candidate::Transfer(kind) => t.transfer(kind).await,
    }
}

struct Tools<'a> {
    limits: &'a Limits,
    input: &'a Path,
    dir: &'a Path,
}

fn s(path: &Path) -> String {
    path.display().to_string()
}

/// `vips` prints numbers like `3.535058`; the sandbox sets the C locale.
fn parse_number(out: &[u8]) -> anyhow::Result<f64> {
    let text = String::from_utf8_lossy(out);
    text.trim()
        .parse()
        .with_context(|| format!("vips printed {text:?}, not a number"))
}

impl Tools<'_> {
    async fn run(&self, program: &str, args: Vec<String>) -> anyhow::Result<Vec<u8>> {
        Ok(tools::run(
            self.limits,
            Run {
                program,
                args,
                read: vec![self.input.to_owned()],
                write: self.dir,
            },
        )
        .await?)
    }

    async fn vips(&self, args: &[&str]) -> anyhow::Result<Vec<u8>> {
        self.run("vips", args.iter().map(|a| (*a).to_owned()).collect())
            .await
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// The second image of a JPEG (MPF), written to `name`.
    async fn second_image(&self, source: &Path, name: &str) -> anyhow::Result<PathBuf> {
        let bytes = self
            .run("exiftool", vec!["-b".into(), "-MPImage2".into(), s(source)])
            .await?;
        anyhow::ensure!(!bytes.is_empty(), "the JPEG has no second image");
        let path = self.path(name);
        std::fs::write(&path, bytes)?;
        Ok(path)
    }

    /// Metadata of a file as exiftool reports it.
    async fn exif(&self, file: &Path) -> anyhow::Result<Value> {
        let out = self
            .run(
                "exiftool",
                vec!["-json".into(), "-n".into(), "-G".into(), s(file)],
            )
            .await?;
        let mut list: Vec<Value> = serde_json::from_slice(&out)?;
        list.pop().context("exiftool returned nothing")
    }

    /// libultrahdr's view of a gain-map JPEG: its metadata-file lines, or
    /// `None` if it finds no gain map.
    async fn probe(&self, file: &Path) -> anyhow::Result<Option<Vec<String>>> {
        let out = self
            .run(
                "ultrahdr_app",
                vec!["-m".into(), "1".into(), "-P".into(), "-j".into(), s(file)],
            )
            .await;
        // ultrahdr_app fails on JPEGs without a gain map.
        let Ok(out) = out else { return Ok(None) };
        let text = String::from_utf8_lossy(&out);
        if !text.contains("Ultra HDR Image: Yes") {
            return Ok(None);
        }
        let lines: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("--"))
            .map(str::to_owned)
            .collect();
        Ok((!lines.is_empty()).then_some(lines))
    }

    async fn jpeg(&self, orientation: u8, raw: &Value) -> anyhow::Result<Option<Hdr>> {
        let map = self.second_image(self.input, "map.jpg").await?;
        let map_meta = self.exif(&map).await?;
        // The gain map's own XMP says whose it is.
        if map_meta.get("XMP:HDRGainMapVersion").is_some() {
            let Some(headroom) = apple_headroom(
                number(&map_meta, "XMP:HDRGainMapHeadroom"),
                number(raw, "MakerNotes:HDRHeadroom"),
                number(raw, "MakerNotes:HDRGain"),
            ) else {
                anyhow::bail!("an Apple gain map without headroom");
            };
            let oriented = self.orient(&map, orientation).await?;
            return self.apple(&oriented, headroom).await;
        }
        let Some(lines) = self.probe(self.input).await? else {
            return Ok(None); // A second image, but not a gain map.
        };
        let headroom = value_of(&lines, "--hdrCapacityMax")
            .or_else(|| value_of(&lines, "--maxContentBoost"))
            .context("gain-map metadata without a maximum")?;
        if headroom < MIN_HEADROOM {
            return Ok(None);
        }
        let oriented = self.orient(&map, orientation).await?;
        let gain_map = self.path("gain-map.tif");
        self.vips(&["copy", &s(&oriented), &s(&gain_map)]).await?;
        self.finish(
            Kind::GainMap,
            self.input.to_owned(),
            gain_map,
            &lines,
            headroom,
        )
    }

    /// Turns a JPEG's gain map like vips turns the image (the map carries no
    /// orientation of its own).
    async fn orient(&self, map: &Path, orientation: u8) -> anyhow::Result<PathBuf> {
        // EXIF orientation: flip horizontally first, then turn clockwise.
        let (flip, angle) = match orientation {
            2 => (true, None),
            3 => (false, Some("d180")),
            4 => (true, Some("d180")),
            5 => (true, Some("d270")),
            6 => (false, Some("d90")),
            7 => (true, Some("d90")),
            8 => (false, Some("d270")),
            _ => (false, None),
        };
        let mut current = map.to_owned();
        if flip {
            let out = self.path("map-flipped.tif");
            self.vips(&["flip", &s(&current), &s(&out), "horizontal"])
                .await?;
            current = out;
        }
        if let Some(angle) = angle {
            let out = self.path("map-turned.tif");
            self.vips(&["rot", &s(&current), &s(&out), angle]).await?;
            current = out;
        }
        Ok(current)
    }

    async fn apple_heif(&self, headroom: Option<f64>) -> anyhow::Result<Option<Hdr>> {
        let headroom = headroom.context("an Apple HEIC without headroom")?;
        // heif-dec writes the primary image and every auxiliary image, turned
        // like the primary; Apple's gain map is one of them.
        self.run(
            "heif-dec",
            vec![
                "--with-aux".into(),
                "--no-colons".into(),
                s(self.input),
                s(&self.path("heif.png")),
            ],
        )
        .await?;
        let map = std::fs::read_dir(self.dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains("hdrgainmap"))
            });
        // Older iPhones wrote HDR metadata without a gain map: SDR then.
        let Some(map) = map else { return Ok(None) };
        self.apple(&map, headroom).await
    }

    /// Re-encodes an Apple gain map for the ISO formula (see the module
    /// documentation).
    async fn apple(&self, map: &Path, headroom: f64) -> anyhow::Result<Option<Hdr>> {
        if headroom < MIN_HEADROOM {
            return Ok(None);
        }
        let p = |n: &str| s(&self.path(n));
        let ln_h = headroom.ln();
        let steps: Vec<Vec<String>> = vec![
            vec!["extract_band".into(), s(map), p("g.tif"), "0".into()],
            // 0..255 → 0..1
            vec![
                "linear".into(),
                p("g.tif"),
                p("n.tif"),
                num(1.0 / 255.0),
                "0".into(),
            ],
            // Inverse Rec.709: v < 0.081 ? v / 4.5 : ((v + 0.099) / 1.099) ^ (1 / 0.45)
            vec![
                "linear".into(),
                p("n.tif"),
                p("low.tif"),
                num(1.0 / 4.5),
                "0".into(),
            ],
            vec![
                "linear".into(),
                p("n.tif"),
                p("high0.tif"),
                num(1.0 / 1.099),
                num(0.099 / 1.099),
            ],
            vec![
                "math2_const".into(),
                p("high0.tif"),
                p("high.tif"),
                "pow".into(),
                num(1.0 / 0.45),
            ],
            vec![
                "relational_const".into(),
                p("n.tif"),
                p("dark.tif"),
                "less".into(),
                "0.081".into(),
            ],
            vec![
                "ifthenelse".into(),
                p("dark.tif"),
                p("low.tif"),
                p("high.tif"),
                p("lin.tif"),
            ],
            // ln(1 + (H - 1) * lin) / ln(H), back to 0..255
            vec![
                "linear".into(),
                p("lin.tif"),
                p("boost.tif"),
                num(headroom - 1.0),
                "1".into(),
            ],
            vec!["math".into(), p("boost.tif"), p("ln.tif"), "log".into()],
            vec![
                "linear".into(),
                p("ln.tif"),
                p("iso.tif"),
                num(255.0 / ln_h),
                "0.5".into(),
            ],
            vec![
                "cast".into(),
                p("iso.tif"),
                p("gain-map.tif"),
                "uchar".into(),
            ],
        ];
        for args in steps {
            self.run("vips", args).await?;
        }
        let lines = iso_lines(headroom, true);
        self.finish(
            Kind::Apple,
            self.input.to_owned(),
            self.path("gain-map.tif"),
            &lines,
            headroom,
        )
    }

    async fn transfer(&self, kind: Kind) -> anyhow::Result<Option<Hdr>> {
        let p = |n: &str| s(&self.path(n));
        // Linear light, 1.0 = SDR white.
        self.vips(&["CICP2scRGB", &s(self.input), &p("linear.tif")])
            .await?;
        let peak = parse_number(&self.vips(&["max", &p("linear.tif")]).await?)?;
        if peak < MIN_HEADROOM {
            return Ok(None);
        }
        // libultrahdr tone-maps the SDR image and computes the gain map.
        self.vips(&[
            "uhdrsave",
            &p("linear.tif"),
            &p("tone-mapped.jpg"),
            "--Q",
            "95",
            "--gainmap-scale-factor",
            "1",
            "--keep",
            "icc,gainmap",
        ])
        .await?;
        let sdr = self.path("tone-mapped.jpg");
        let lines = self
            .probe(&sdr)
            .await?
            .context("libultrahdr wrote no gain map")?;
        let scale = value_of(&lines, "--maxContentBoost").context("no maximum boost")?;
        let min = value_of(&lines, "--minContentBoost").unwrap_or(1.0);
        anyhow::ensure!(
            (min - 1.0).abs() < 1e-3 && scale > 1.0,
            "unexpected gain-map metadata: {lines:?}"
        );
        // The map is scaled for a 10,000-nit peak: rescale it to the
        // largest boost it actually holds.
        let map = self.second_image(&sdr, "map.jpg").await?;
        self.vips(&["extract_band", &s(&map), &p("g.tif"), "0"])
            .await?;
        let top = parse_number(&self.vips(&["max", &p("g.tif")]).await?)?;
        let headroom = (top / 255.0 * scale.ln()).exp();
        if top < 1.0 || headroom < MIN_HEADROOM {
            return Ok(None);
        }
        self.run(
            "vips",
            vec![
                "linear".into(),
                p("g.tif"),
                p("rescaled.tif"),
                num(255.0 / top),
                "0.5".into(),
            ],
        )
        .await?;
        self.vips(&["cast", &p("rescaled.tif"), &p("gain-map.tif"), "uchar"])
            .await?;
        let lines = iso_lines(headroom, true);
        self.finish(kind, sdr, self.path("gain-map.tif"), &lines, headroom)
    }

    fn finish(
        &self,
        kind: Kind,
        sdr: PathBuf,
        gain_map: PathBuf,
        lines: &[String],
        headroom: f64,
    ) -> anyhow::Result<Option<Hdr>> {
        let metadata = self.path("gain-map.cfg");
        std::fs::write(&metadata, lines.join("\n") + "\n")?;
        Ok(Some(Hdr {
            kind,
            sdr,
            gain_map,
            metadata,
            headroom,
        }))
    }
}

/// A number for a tool's command line.
fn num(value: f64) -> String {
    format!("{value:.9}")
}

/// The value after `name` in metadata-file lines (`--maxContentBoost 3.48`).
/// For per-channel values, the largest.
fn value_of(lines: &[String], name: &str) -> Option<f64> {
    let line = lines
        .iter()
        .find(|l| l.split_whitespace().next() == Some(name))?;
    line.split_whitespace()
        .skip(1)
        .filter_map(|v| v.parse::<f64>().ok())
        .reduce(f64::max)
}

/// Metadata for a one-channel ISO gain map from 1× to `headroom`×, with
/// gamma 1 and no offsets.
pub fn iso_lines(headroom: f64, use_base_colour_space: bool) -> Vec<String> {
    let mut text = String::new();
    let _ = write!(
        text,
        "--maxContentBoost {headroom}\n--minContentBoost 1\n--gamma 1\n--offsetSdr 0\n\
         --offsetHdr 0\n--hdrCapacityMin 1\n--hdrCapacityMax {headroom}\n--useBaseColorSpace {}",
        u8::from(use_base_colour_space)
    );
    text.lines().map(str::to_owned).collect()
}

/// Makes the HDR version of one size: the SDR JPEG of that size, joined with
/// the gain map at half its size. Returns the file.
pub async fn derivative(
    limits: &Limits,
    hdr: &Hdr,
    sdr_jpeg: &Path,
    (width, height): (u64, u64),
    quality: u32,
    workdir: &Path,
    name: &str,
) -> anyhow::Result<PathBuf> {
    let map_tif = workdir.join(format!("{name}-map.tif"));
    let map_jpg = workdir.join(format!("{name}-map.jpg"));
    let out = workdir.join(format!("{name}-hdr.jpeg"));
    let (map_w, map_h) = (width.div_ceil(2).max(1), height.div_ceil(2).max(1));
    let read = vec![
        hdr.gain_map.clone(),
        sdr_jpeg.to_owned(),
        hdr.metadata.clone(),
    ];
    let run = |program: &'static str, args: Vec<String>| {
        tools::run(
            limits,
            Run {
                program,
                args,
                read: read.clone(),
                write: workdir,
            },
        )
    };
    run(
        "vips",
        vec![
            "thumbnail".into(),
            s(&hdr.gain_map),
            s(&map_tif),
            map_w.to_string(),
            "--height".into(),
            map_h.to_string(),
            "--size".into(),
            "force".into(),
        ],
    )
    .await?;
    run(
        "vips",
        vec![
            "jpegsave".into(),
            s(&map_tif),
            s(&map_jpg),
            "--Q".into(),
            quality.to_string(),
            "--keep".into(),
            "none".into(),
        ],
    )
    .await?;
    run(
        "ultrahdr_app",
        vec![
            "-m".into(),
            "0".into(),
            "-i".into(),
            s(sdr_jpeg),
            "-g".into(),
            s(&map_jpg),
            "-f".into(),
            s(&hdr.metadata),
            "-z".into(),
            s(&out),
        ],
    )
    .await?;
    anyhow::ensure!(out.exists(), "ultrahdr_app wrote no file");
    Ok(out)
}

#[cfg(test)]
mod tests;
