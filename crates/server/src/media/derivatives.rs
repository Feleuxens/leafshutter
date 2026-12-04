//! SDR derivatives: the sizes and formats visitors load, a preview for link
//! previews, and a tiny blurred placeholder. Everything is made by vips in
//! the sandbox and can be regenerated from the original at any time.
//!
//! Colours: Display P3 stays P3 and sRGB stays sRGB, each with its profile
//! embedded; other wide-gamut profiles (Adobe RGB, ProPhoto) become P3.
//! Derivatives keep only the colour profile; orientation is applied.
//!
//! HDR photos (see [`super::hdr`]) also get a gain-map JPEG in every size,
//! built on the SDR JPEG of that size. Every file gets the photo's copyright
//! (see [`super::copyright`]) before it is stored.

use std::path::{Path, PathBuf};

use anyhow::Context;
use sqlx::PgPool;
use uuid::Uuid;

use super::copyright::{self, Copyright};
use super::hdr::{self, Hdr};
use super::tools::{self, Limits, Run};
use crate::settings::{
    DERIVATIVE_FORMATS, DERIVATIVE_SIZES, PREVIEW_SIZE, QUALITY_AVIF, QUALITY_JPEG, QUALITY_WEBP,
    Settings,
};
use crate::storage::{LOCAL_TARGET, Storage};

/// The sizes to make for an image whose long edge is `long_edge` pixels:
/// the configured sizes that aren't larger than the original, or the
/// original's own size when all of them are.
pub fn sizes_for(long_edge: u32, configured: &[u32]) -> Vec<u32> {
    let mut sizes: Vec<u32> = configured
        .iter()
        .copied()
        .filter(|&s| s <= long_edge)
        .collect();
    sizes.sort_unstable();
    sizes.dedup();
    if sizes.is_empty() {
        sizes.push(long_edge.max(1));
    }
    sizes
}

/// What to do with an image's colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colour {
    /// Keep the colours and the embedded profile (sRGB, Display P3, or none,
    /// which browsers treat as sRGB).
    Keep(&'static str),
    /// Convert to Display P3 (Adobe RGB, ProPhoto and other wide gamuts).
    ToP3,
}

impl Colour {
    pub fn label(self) -> &'static str {
        match self {
            Self::Keep(label) => label,
            Self::ToP3 => "Display P3",
        }
    }
}

/// Decides from the ICC profile's description.
pub fn colour_for(profile: Option<&str>) -> Colour {
    let Some(profile) = profile else {
        return Colour::Keep("sRGB");
    };
    let lower = profile.to_lowercase();
    if lower.contains("p3") {
        Colour::Keep("Display P3")
    } else if lower.contains("srgb") || lower.contains("iec61966") {
        Colour::Keep("sRGB")
    } else {
        Colour::ToP3
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Avif,
    Webp,
    Jpeg,
}

impl Format {
    fn name(self) -> &'static str {
        match self {
            Self::Avif => "avif",
            Self::Webp => "webp",
            Self::Jpeg => "jpeg",
        }
    }
}

/// What the settings ask for.
#[derive(Debug, Clone)]
pub struct Plan {
    pub sizes: Vec<u32>,
    pub formats: Vec<Format>,
    pub quality_avif: u32,
    pub quality_webp: u32,
    pub quality_jpeg: u32,
    pub preview: u32,
}

impl Plan {
    pub async fn from_settings(settings: &Settings) -> anyhow::Result<Self> {
        let mut formats: Vec<Format> = settings
            .get(&DERIVATIVE_FORMATS)
            .await?
            .iter()
            .filter_map(|f| match f.as_str() {
                "avif" => Some(Format::Avif),
                "webp" => Some(Format::Webp),
                "jpeg" => Some(Format::Jpeg),
                _ => None,
            })
            .collect();
        // JPEG is the fallback every browser shows.
        if !formats.contains(&Format::Jpeg) {
            formats.push(Format::Jpeg);
        }
        Ok(Self {
            sizes: settings.get(&DERIVATIVE_SIZES).await?,
            formats,
            quality_avif: settings.get(&QUALITY_AVIF).await?,
            quality_webp: settings.get(&QUALITY_WEBP).await?,
            quality_jpeg: settings.get(&QUALITY_JPEG).await?,
            preview: settings.get(&PREVIEW_SIZE).await?,
        })
    }

    /// The save options vips needs for a format: quality, and keep only the
    /// colour profile.
    fn save_options(&self, format: Format) -> String {
        match format {
            Format::Avif => format!("Q={},keep=icc,effort=4", self.quality_avif),
            Format::Webp => format!("Q={},keep=icc,smart_subsample,effort=4", self.quality_webp),
            Format::Jpeg => format!("Q={},keep=icc,optimize_coding,interlace", self.quality_jpeg),
        }
    }
}

/// One file made for an item.
struct Made {
    size: String,
    format: Format,
    path: PathBuf,
    width: i32,
    height: i32,
    /// A gain-map JPEG for HDR displays.
    hdr: bool,
}

async fn vips(
    limits: &Limits,
    input: &Path,
    workdir: &Path,
    args: Vec<String>,
) -> anyhow::Result<()> {
    tools::run(
        limits,
        Run {
            program: "vips",
            args,
            read: vec![input.to_owned()],
            write: workdir,
        },
    )
    .await?;
    Ok(())
}

fn s(path: &Path) -> String {
    path.display().to_string()
}

/// Resizes `input` to `size` on the long edge (never up), applies the
/// orientation, sharpens lightly and fixes the colours. Returns the
/// intermediate file: an uncompressed TIFF, because vips treats its own
/// format as untrusted and the sandbox blocks untrusted loaders.
async fn resized(
    limits: &Limits,
    input: &Path,
    workdir: &Path,
    size: u32,
    colour: Colour,
) -> anyhow::Result<PathBuf> {
    let thumb = workdir.join(format!("{size}.tif"));
    vips(
        limits,
        input,
        workdir,
        vec![
            "thumbnail".into(),
            s(input),
            s(&thumb),
            size.to_string(),
            "--height".into(),
            size.to_string(),
            "--size".into(),
            "down".into(),
            "--fail-on".into(),
            "truncated".into(),
        ],
    )
    .await?;
    // Downscaling softens; a light unsharp mask restores the detail.
    let sharp = workdir.join(format!("{size}-sharp.tif"));
    vips(
        limits,
        input,
        workdir,
        vec![
            "sharpen".into(),
            s(&thumb),
            s(&sharp),
            "--sigma".into(),
            "0.5".into(),
            "--m2".into(),
            "1".into(),
        ],
    )
    .await?;
    if colour == Colour::ToP3 {
        let p3 = workdir.join(format!("{size}-p3.tif"));
        vips(
            limits,
            input,
            workdir,
            vec![
                "icc_transform".into(),
                s(&sharp),
                s(&p3),
                "p3".into(),
                "--embedded".into(),
            ],
        )
        .await?;
        return Ok(p3);
    }
    Ok(sharp)
}

/// Makes and stores every derivative of an image, replacing those of the
/// same generation, and the placeholder. `input` is the image whose pixels
/// are the SDR rendition (for HDR photos, [`Hdr::sdr`]).
#[allow(clippy::too_many_arguments)]
pub async fn generate(
    db: &PgPool,
    storage: &Storage,
    limits: &Limits,
    plan: &Plan,
    item: Uuid,
    version: i32,
    generation: i32,
    input: &Path,
    workdir: &Path,
    long_edge: u32,
    colour: Colour,
    hdr: Option<&Hdr>,
    copyright: &Copyright,
) -> anyhow::Result<()> {
    let mut made = Vec::new();
    for size in sizes_for(long_edge, &plan.sizes) {
        let source = resized(limits, input, workdir, size, colour).await?;
        let (width, height) = tools::dimensions(limits, &source, workdir).await?;
        for &format in &plan.formats {
            let out = workdir.join(format!("{size}.{}", format.name()));
            let target = format!("{}[{}]", s(&out), plan.save_options(format));
            vips(
                limits,
                input,
                workdir,
                vec!["copy".into(), s(&source), target],
            )
            .await?;
            made.push(Made {
                size: size.to_string(),
                format,
                path: out,
                width: i32::try_from(width)?,
                height: i32::try_from(height)?,
                hdr: false,
            });
        }
        if let Some(hdr) = hdr {
            // The SDR JPEG of this size is the base of the HDR version.
            let base = workdir.join(format!("{size}.{}", Format::Jpeg.name()));
            let out = hdr::derivative(
                limits,
                hdr,
                &base,
                (width, height),
                plan.quality_jpeg,
                workdir,
                &size.to_string(),
            )
            .await?;
            made.push(Made {
                size: size.to_string(),
                format: Format::Jpeg,
                path: out,
                width: i32::try_from(width)?,
                height: i32::try_from(height)?,
                hdr: true,
            });
        }
    }

    // The preview for link previews and search engines: one JPEG.
    let preview_size = plan.preview.min(long_edge.max(1));
    let source = resized(limits, input, workdir, preview_size, colour).await?;
    let (width, height) = tools::dimensions(limits, &source, workdir).await?;
    let out = workdir.join("preview.jpeg");
    let target = format!("{}[{}]", s(&out), plan.save_options(Format::Jpeg));
    vips(
        limits,
        input,
        workdir,
        vec!["copy".into(), s(&source), target],
    )
    .await?;
    made.push(Made {
        size: "preview".into(),
        format: Format::Jpeg,
        path: out,
        width: i32::try_from(width)?,
        height: i32::try_from(height)?,
        hdr: false,
    });

    let files: Vec<PathBuf> = made.iter().map(|m| m.path.clone()).collect();
    copyright::write(limits, copyright, &files, workdir).await?;

    let placeholder = placeholder(limits, input, workdir).await?;
    store(
        db,
        storage,
        item,
        version,
        generation,
        colour,
        made,
        &placeholder,
    )
    .await
}

/// A ThumbHash: about 25 bytes that decode to a blurred version of the image.
async fn placeholder(limits: &Limits, input: &Path, workdir: &Path) -> anyhow::Result<Vec<u8>> {
    let small = workdir.join("placeholder.tif");
    let srgb = workdir.join("placeholder-srgb.tif");
    let rgb = workdir.join("placeholder-rgb.tif");
    let rgba = workdir.join("placeholder-rgba.tif");
    let raw = workdir.join("placeholder.raw");
    let steps: [Vec<String>; 5] = [
        vec![
            "thumbnail".into(),
            s(input),
            s(&small),
            "100".into(),
            "--height".into(),
            "100".into(),
            "--size".into(),
            "down".into(),
        ],
        vec!["colourspace".into(), s(&small), s(&srgb), "srgb".into()],
        vec![
            "extract_band".into(),
            s(&srgb),
            s(&rgb),
            "0".into(),
            "--n".into(),
            "3".into(),
        ],
        vec!["bandjoin_const".into(), s(&rgb), s(&rgba), "255".into()],
        vec!["rawsave".into(), s(&rgba), s(&raw)],
    ];
    for args in steps {
        vips(limits, input, workdir, args).await?;
    }
    let (width, height) = tools::dimensions(limits, &rgba, workdir).await?;
    let pixels = std::fs::read(&raw)?;
    let (width, height) = (usize::try_from(width)?, usize::try_from(height)?);
    anyhow::ensure!(
        pixels.len() == width * height * 4,
        "unexpected placeholder size"
    );
    Ok(thumbhash::rgba_to_thumb_hash(width, height, &pixels))
}

#[allow(clippy::too_many_arguments)]
async fn store(
    db: &PgPool,
    storage: &Storage,
    item: Uuid,
    version: i32,
    generation: i32,
    colour: Colour,
    made: Vec<Made>,
    placeholder: &[u8],
) -> anyhow::Result<()> {
    // Files first, then one transaction for the records; replace what a
    // previous run of this generation left behind.
    let mut stored = Vec::new();
    for file in &made {
        let relative = Storage::random_path(file.format.name());
        storage
            .put(&file.path, &relative)
            .context("cannot store a derivative")?;
        let bytes = i64::try_from(std::fs::metadata(&file.path)?.len())?;
        stored.push((relative, bytes));
    }
    let old: Vec<String> = sqlx::query_scalar!(
        "SELECT storage_path FROM media_files WHERE item_id = $1 AND role = 'derivative' AND generation = $2",
        item,
        generation
    )
    .fetch_all(db)
    .await?;

    let mut tx = db.begin().await?;
    sqlx::query!(
        "DELETE FROM media_files WHERE item_id = $1 AND role = 'derivative' AND generation = $2",
        item,
        generation
    )
    .execute(&mut *tx)
    .await?;
    for (file, (relative, bytes)) in made.iter().zip(&stored) {
        sqlx::query!(
            "INSERT INTO media_files (id, item_id, role, item_version, generation, size, width, height, format,
                                      color_space, is_hdr, byte_size, storage_target_id, storage_path)
             VALUES ($1, $2, 'derivative', $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
            crate::db::new_id(),
            item,
            version,
            generation,
            file.size,
            file.width,
            file.height,
            file.format.name(),
            colour.label(),
            file.hdr,
            bytes,
            LOCAL_TARGET,
            relative,
        )
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query!(
        "UPDATE media_items SET placeholder = $2 WHERE id = $1",
        item,
        placeholder
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    for path in old {
        storage.delete(&path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
