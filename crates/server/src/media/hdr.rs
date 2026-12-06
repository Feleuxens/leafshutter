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

use std::path::{Path, PathBuf};

use anyhow::Context;
use serde_json::Value;

use super::derivatives::Colour;
use super::tools::{self, Limits, arg};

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
    /// The colour space of `sdr` when it isn't the original's.
    pub sdr_colour: Option<Colour>,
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

/// `vips` prints numbers like `3.535058`; the sandbox sets the C locale.
pub(crate) fn parse_number(out: &[u8]) -> anyhow::Result<f64> {
    let text = String::from_utf8_lossy(out);
    text.trim()
        .parse()
        .with_context(|| format!("vips printed {text:?}, not a number"))
}

impl Tools<'_> {
    async fn run(&self, program: &str, args: &[&str]) -> anyhow::Result<Vec<u8>> {
        Ok(tools::tool(self.limits, program, args, self.input, self.dir).await?)
    }

    async fn vips(&self, args: &[&str]) -> anyhow::Result<Vec<u8>> {
        self.run("vips", args).await
    }

    /// A file in the HDR work directory, as a path and as a tool argument.
    fn file(&self, name: &str) -> (PathBuf, String) {
        let path = self.dir.join(name);
        let arg = arg(&path);
        (path, arg)
    }

    /// The second image of a JPEG (MPF), written to `name`.
    async fn second_image(&self, source: &Path, name: &str) -> anyhow::Result<PathBuf> {
        let bytes = self
            .run("exiftool", &["-b", "-MPImage2", &arg(source)])
            .await?;
        anyhow::ensure!(!bytes.is_empty(), "the JPEG has no second image");
        let (path, _) = self.file(name);
        std::fs::write(&path, bytes)?;
        Ok(path)
    }

    /// Metadata of a file as exiftool reports it.
    async fn exif(&self, file: &Path) -> anyhow::Result<Value> {
        let out = self
            .run("exiftool", &["-json", "-n", "-G", &arg(file)])
            .await?;
        let mut list: Vec<Value> = serde_json::from_slice(&out)?;
        list.pop().context("exiftool returned nothing")
    }

    /// libultrahdr's view of a gain-map JPEG: its metadata-file lines, or
    /// `None` if it finds no gain map.
    async fn probe(&self, file: &Path) -> Option<Vec<String>> {
        // ultrahdr_app fails on JPEGs without a gain map.
        let out = self
            .run("ultrahdr_app", &["-m", "1", "-P", "-j", &arg(file)])
            .await
            .ok()?;
        let text = String::from_utf8_lossy(&out);
        if !text.contains("Ultra HDR Image: Yes") {
            return None;
        }
        let lines: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("--"))
            .map(str::to_owned)
            .collect();
        (!lines.is_empty()).then_some(lines)
    }

    async fn jpeg(&self, orientation: u8, raw: &Value) -> anyhow::Result<Option<Hdr>> {
        let map = self.second_image(self.input, "map.jpg").await?;
        let map_meta = self.exif(&map).await?;
        // The gain map's own XMP says whose it is.
        if map_meta.get("XMP:HDRGainMapVersion").is_some() {
            let headroom = apple_headroom(
                number(&map_meta, "XMP:HDRGainMapHeadroom"),
                number(raw, "MakerNotes:HDRHeadroom"),
                number(raw, "MakerNotes:HDRGain"),
            )
            .context("an Apple gain map without headroom")?;
            let oriented = self.orient(&map, orientation).await?;
            return self.apple(&oriented, headroom).await;
        }
        let Some(lines) = self.probe(self.input).await else {
            return Ok(None); // A second image, but not a gain map.
        };
        let headroom = value_of(&lines, "--hdrCapacityMax")
            .or_else(|| value_of(&lines, "--maxContentBoost"))
            .context("gain-map metadata without a maximum")?;
        if headroom < MIN_HEADROOM {
            return Ok(None);
        }
        let gain_map = self.orient(&map, orientation).await?;
        self.finish(
            Kind::GainMap,
            self.input.to_owned(),
            gain_map,
            lines.join("\n"),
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
            let (out, out_arg) = self.file("map-flipped.tif");
            self.vips(&["flip", &arg(&current), &out_arg, "horizontal"])
                .await?;
            current = out;
        }
        if let Some(angle) = angle {
            let (out, out_arg) = self.file("map-turned.tif");
            self.vips(&["rot", &arg(&current), &out_arg, angle]).await?;
            current = out;
        }
        Ok(current)
    }

    async fn apple_heif(&self, headroom: Option<f64>) -> anyhow::Result<Option<Hdr>> {
        let headroom = headroom.context("an Apple HEIC without headroom")?;
        // heif-dec writes the primary image and every auxiliary image, turned
        // like the primary; Apple's gain map is one of them.
        let (_, out) = self.file("heif.png");
        self.run(
            "heif-dec",
            &["--with-aux", "--no-colons", &arg(self.input), &out],
        )
        .await?;
        let map = std::fs::read_dir(self.dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.to_string_lossy().contains("hdrgainmap"));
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
        let p = |name: &str| self.file(name).1;
        let (g, n, low, high0, high, dark, lin, boost, ln, iso) = (
            p("g.tif"),
            p("n.tif"),
            p("low.tif"),
            p("high0.tif"),
            p("high.tif"),
            p("dark.tif"),
            p("lin.tif"),
            p("boost.tif"),
            p("ln.tif"),
            p("iso.tif"),
        );
        let (gain_map, gain_map_arg) = self.file("gain-map.tif");
        let steps: [&[&str]; 11] = [
            &["extract_band", &arg(map), &g, "0"],
            // 0..255 → 0..1
            &["linear", &g, &n, &num(1.0 / 255.0), "0"],
            // Inverse Rec.709: v < 0.081 ? v / 4.5 : ((v + 0.099) / 1.099) ^ (1 / 0.45)
            &["linear", &n, &low, &num(1.0 / 4.5), "0"],
            &["linear", &n, &high0, &num(1.0 / 1.099), &num(0.099 / 1.099)],
            &["math2_const", &high0, &high, "pow", &num(1.0 / 0.45)],
            &["relational_const", &n, &dark, "less", "0.081"],
            &["ifthenelse", &dark, &low, &high, &lin],
            // ln(1 + (H - 1) * lin) / ln(H), back to 0..255
            &["linear", &lin, &boost, &num(headroom - 1.0), "1"],
            &["math", &boost, &ln, "log"],
            &["linear", &ln, &iso, &num(255.0 / headroom.ln()), "0.5"],
            &["cast", &iso, &gain_map_arg, "uchar"],
        ];
        for args in steps {
            self.vips(args).await?;
        }
        self.finish(
            Kind::Apple,
            self.input.to_owned(),
            gain_map,
            iso_metadata(headroom),
            headroom,
        )
    }

    async fn transfer(&self, kind: Kind) -> anyhow::Result<Option<Hdr>> {
        let (_, linear) = self.file("linear.tif");
        let (sdr, sdr_arg) = self.file("tone-mapped.jpg");
        let (_, g) = self.file("g.tif");
        let (_, rescaled) = self.file("rescaled.tif");
        let (gain_map, gain_map_arg) = self.file("gain-map.tif");
        // Linear light, 1.0 = SDR white.
        self.vips(&["CICP2scRGB", &arg(self.input), &linear])
            .await?;
        if parse_number(&self.vips(&["max", &linear]).await?)? < MIN_HEADROOM {
            return Ok(None);
        }
        // libultrahdr tone-maps the SDR image and computes the gain map.
        self.vips(&[
            "uhdrsave",
            &linear,
            &sdr_arg,
            "--Q",
            "95",
            "--gainmap-scale-factor",
            "1",
            "--keep",
            "icc,gainmap",
        ])
        .await?;
        let lines = self
            .probe(&sdr)
            .await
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
        self.vips(&["extract_band", &arg(&map), &g, "0"]).await?;
        let top = parse_number(&self.vips(&["max", &g]).await?)?;
        let headroom = (top / 255.0 * scale.ln()).exp();
        if top < 1.0 || headroom < MIN_HEADROOM {
            return Ok(None);
        }
        self.vips(&["linear", &g, &rescaled, &num(255.0 / top), "0.5"])
            .await?;
        self.vips(&["cast", &rescaled, &gain_map_arg, "uchar"])
            .await?;
        let mut hdr = self.finish(kind, sdr, gain_map, iso_metadata(headroom), headroom)?;
        if let Some(hdr) = &mut hdr {
            // libultrahdr's tone-mapped SDR image is Display P3.
            hdr.sdr_colour = Some(Colour::Keep("Display P3"));
        }
        Ok(hdr)
    }

    fn finish(
        &self,
        kind: Kind,
        sdr: PathBuf,
        gain_map: PathBuf,
        metadata_text: String,
        headroom: f64,
    ) -> anyhow::Result<Option<Hdr>> {
        let (metadata, _) = self.file("gain-map.cfg");
        std::fs::write(&metadata, metadata_text + "\n")?;
        Ok(Some(Hdr {
            kind,
            sdr,
            sdr_colour: None,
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

/// The metadata file for a one-channel ISO gain map from 1× to
/// `headroom`×, with gamma 1 and no offsets.
pub fn iso_metadata(headroom: f64) -> String {
    format!(
        "--maxContentBoost {headroom}\n--minContentBoost 1\n--gamma 1\n--offsetSdr 0\n\
         --offsetHdr 0\n--hdrCapacityMin 1\n--hdrCapacityMax {headroom}\n--useBaseColorSpace 1"
    )
}

/// Makes the HDR version of one size: the SDR JPEG of that size, joined with
/// the gain map at half its size. Returns the file.
pub async fn derivative(
    limits: &Limits,
    hdr: &Hdr,
    sdr_jpeg: &Path,
    (width, height): (i32, i32),
    quality: u32,
    workdir: &Path,
) -> anyhow::Result<PathBuf> {
    let name = sdr_jpeg
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("hdr");
    let map = workdir.join(format!("{name}-map.jpg"));
    let out = workdir.join(format!("{name}-hdr.jpeg"));
    let (map_w, map_h) = ((width + 1) / 2, (height + 1) / 2);
    let run = async |program, args: &[&str]| {
        tools::tool(limits, program, args, &hdr.gain_map, workdir).await
    };
    run(
        "vips",
        &[
            "thumbnail",
            &arg(&hdr.gain_map),
            &format!("{}[Q={quality},keep=none]", arg(&map)),
            &map_w.max(1).to_string(),
            "--height",
            &map_h.max(1).to_string(),
            "--size",
            "force",
        ],
    )
    .await?;
    run(
        "ultrahdr_app",
        &[
            "-m",
            "0",
            "-i",
            &arg(sdr_jpeg),
            "-g",
            &arg(&map),
            "-f",
            &arg(&hdr.metadata),
            "-z",
            &arg(&out),
        ],
    )
    .await?;
    anyhow::ensure!(out.exists(), "ultrahdr_app wrote no file");
    Ok(out)
}

/// Where the SDR image of a download starts rolling highlights off into
/// white, in linear light (SDR white = 1).
const KNEE: f64 = 0.8;

/// A gain-map JPEG for downloads (#56): an SDR image adapted to the HDR
/// version, for apps that ignore gain maps, and a gain map recalculated so
/// HDR displays still show the same picture.
///
/// In linear light, the HDR picture is `sdr * boost`. The new SDR image is
/// that picture with its brightest channel `m` mapped through a curve that
/// leaves everything up to [`KNEE`] alone and rolls brighter values off
/// towards white: `f(m) = k + (1 - k) (1 - e^(-(m - k) / (1 - k)))`. Every
/// channel is scaled by `f(m) / m`, which keeps hues. The new gain map is
/// `m / f(m)`, so the HDR picture is unchanged: highlights the original SDR
/// image clipped come back brighter in SDR, and the boost on HDR displays
/// gets smaller by as much.
///
/// `sdr_jpeg` is the original SDR image at the download's size; the result
/// is the gain-map JPEG, or an SDR JPEG when no boost is left.
pub async fn adapted(
    limits: &Limits,
    hdr: &Hdr,
    sdr_jpeg: &Path,
    quality: u32,
    workdir: &Path,
) -> anyhow::Result<PathBuf> {
    // The job's work directory, which also holds the gain map: tools may
    // read their input and the directory they write to.
    let dir = workdir.to_owned();
    let t = Tools {
        limits,
        input: sdr_jpeg,
        dir: &dir,
    };
    let p = |name: &str| t.file(&format!("ad-{name}")).1;
    let (width, height) = tools::dimensions(limits, sdr_jpeg, &dir).await?;
    let k = KNEE;
    // Linear light, and the boost at the image's size.
    let steps: [&[&str]; 4] = [
        &["colourspace", &arg(sdr_jpeg), &p("lin.tif"), "scrgb"],
        &[
            "thumbnail",
            &arg(&hdr.gain_map),
            &p("map.tif"),
            &width.to_string(),
            "--height",
            &height.to_string(),
            "--size",
            "force",
        ],
        &[
            "linear",
            &p("map.tif"),
            &p("log-boost.tif"),
            &num(hdr.headroom.ln() / 255.0),
            "0",
        ],
        &["math", &p("log-boost.tif"), &p("boost.tif"), "exp"],
    ];
    for args in steps {
        t.vips(args).await?;
    }
    let steps: [&[&str]; 19] = [
        // The HDR picture; keep three bands (drop alpha if any).
        &[
            "extract_band",
            &p("lin.tif"),
            &p("rgb.tif"),
            "0",
            "--n",
            "3",
        ],
        &["extract_band", &p("boost.tif"), &p("boost1.tif"), "0"],
        &["multiply", &p("rgb.tif"), &p("boost1.tif"), &p("hdr.tif")],
        // m: the brightest channel.
        &["extract_band", &p("hdr.tif"), &p("r.tif"), "0"],
        &["extract_band", &p("hdr.tif"), &p("g.tif"), "1"],
        &["extract_band", &p("hdr.tif"), &p("b.tif"), "2"],
        &[
            "relational",
            &p("r.tif"),
            &p("g.tif"),
            &p("rg-mask.tif"),
            "more",
        ],
        &[
            "ifthenelse",
            &p("rg-mask.tif"),
            &p("r.tif"),
            &p("g.tif"),
            &p("rg.tif"),
        ],
        &[
            "relational",
            &p("rg.tif"),
            &p("b.tif"),
            &p("m-mask.tif"),
            "more",
        ],
        &[
            "ifthenelse",
            &p("m-mask.tif"),
            &p("rg.tif"),
            &p("b.tif"),
            &p("m0.tif"),
        ],
        // Never zero, so the ratios below are defined.
        &["linear", &p("m0.tif"), &p("m.tif"), "1", "0.000001"],
        // f(m) above the knee.
        // `--` ends the options: the factor is negative.
        &[
            "linear",
            "--",
            &p("m.tif"),
            &p("t.tif"),
            &num(-1.0 / (1.0 - k)),
            &num(k / (1.0 - k)),
        ],
        &["math", &p("t.tif"), &p("e.tif"), "exp"],
        &[
            "linear",
            "--",
            &p("e.tif"),
            &p("roll.tif"),
            &num(-(1.0 - k)),
            "1",
        ],
        &[
            "relational_const",
            &p("m.tif"),
            &p("above.tif"),
            "more",
            &num(k),
        ],
        &[
            "ifthenelse",
            &p("above.tif"),
            &p("roll.tif"),
            &p("m.tif"),
            &p("fm.tif"),
        ],
        // The new SDR image: every channel times f(m) / m.
        &["divide", &p("fm.tif"), &p("m.tif"), &p("ratio.tif")],
        &[
            "multiply",
            &p("hdr.tif"),
            &p("ratio.tif"),
            &p("sdr-lin.tif"),
        ],
        // The new boost: m / f(m), at least 1.
        &["divide", &p("m.tif"), &p("fm.tif"), &p("new-boost.tif")],
    ];
    for args in steps {
        t.vips(args).await?;
    }
    let new_headroom = parse_number(&t.vips(&["max", &p("new-boost.tif")]).await?)?;

    // The SDR JPEG, with the original's colour profile (sRGB and Display P3
    // share the transfer curve, so scRGB's conversion fits both).
    let (sdr_out, sdr_out_arg) = t.file("adapted-sdr.jpg");
    t.vips(&[
        "copy",
        &p("sdr-lin.tif"),
        &p("sdr-lin-scrgb.tif"),
        "--interpretation",
        "scrgb",
    ])
    .await?;
    t.vips(&[
        "colourspace",
        &p("sdr-lin-scrgb.tif"),
        &p("sdr.tif"),
        "srgb",
    ])
    .await?;
    t.vips(&[
        "copy",
        &p("sdr.tif"),
        &format!("{sdr_out_arg}[Q={quality},keep=none,optimize_coding]"),
    ])
    .await?;
    t.run(
        "exiftool",
        &[
            "-q",
            "-q",
            "-overwrite_original",
            "-tagsfromfile",
            &arg(sdr_jpeg),
            "-icc_profile",
            &sdr_out_arg,
        ],
    )
    .await?;
    if new_headroom < MIN_HEADROOM {
        return Ok(sdr_out);
    }
    // The new gain map, in ISO encoding: 255 * ln(boost) / ln(headroom).
    let (map, map_arg) = t.file("adapted-map.tif");
    t.vips(&["math", &p("new-boost.tif"), &p("new-log.tif"), "log"])
        .await?;
    t.vips(&[
        "linear",
        &p("new-log.tif"),
        &p("new-map.tif"),
        &num(255.0 / new_headroom.ln()),
        "0.5",
    ])
    .await?;
    t.vips(&["cast", &p("new-map.tif"), &map_arg, "uchar"])
        .await?;
    let (metadata, _) = t.file("adapted.cfg");
    std::fs::write(&metadata, iso_metadata(new_headroom) + "\n")?;
    let new = Hdr {
        kind: hdr.kind,
        sdr: sdr_out.clone(),
        sdr_colour: hdr.sdr_colour,
        gain_map: map,
        metadata,
        headroom: new_headroom,
    };
    let size = (i32::try_from(width)?, i32::try_from(height)?);
    derivative(limits, &new, &sdr_out, size, quality, &dir).await
}

#[cfg(test)]
mod tests;
