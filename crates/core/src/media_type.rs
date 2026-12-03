//! Recognizing uploaded files by their first bytes, never by name or
//! declared type. Only the beginning of a file is read here; decoding happens
//! in the worker's sandboxed tools.

/// How many bytes [`sniff`] needs at most.
pub const SNIFF_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Video,
}

/// A supported file type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaType {
    Jpeg,
    Png,
    Webp,
    Avif,
    Heif,
    Tiff,
    Mp4,
    Mov,
    Mkv,
    Webm,
}

impl MediaType {
    pub fn kind(self) -> Kind {
        match self {
            Self::Jpeg | Self::Png | Self::Webp | Self::Avif | Self::Heif | Self::Tiff => {
                Kind::Image
            }
            Self::Mp4 | Self::Mov | Self::Mkv | Self::Webm => Kind::Video,
        }
    }

    /// The format name stored with the file and used as its extension.
    pub fn name(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Avif => "avif",
            Self::Heif => "heif",
            Self::Tiff => "tiff",
            Self::Mp4 => "mp4",
            Self::Mov => "mov",
            Self::Mkv => "mkv",
            Self::Webm => "webm",
        }
    }
}

/// Why a file isn't accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    Svg,
    /// A camera RAW format, named.
    Raw(&'static str),
    Unknown,
}

impl Rejection {
    /// A message for the uploader that says what to upload instead.
    pub fn message(&self) -> String {
        match self {
            Self::Svg => "SVG drawings aren't accepted. Export the image as JPEG, PNG or WebP.".into(),
            Self::Raw(format) => format!(
                "{format} RAW files aren't accepted. Export the photo as JPEG, HEIC or TIFF from your RAW developer."
            ),
            Self::Unknown => "This file type isn't supported. Upload photos as JPEG, PNG, WebP, AVIF, HEIC or TIFF, \
                              and videos as MP4, MOV, MKV or WebM."
                .into(),
        }
    }
}

/// Recognizes a file from its first bytes (up to [`SNIFF_BYTES`]).
pub fn sniff(head: &[u8]) -> Result<MediaType, Rejection> {
    let at = |offset: usize, magic: &[u8]| head.get(offset..offset + magic.len()) == Some(magic);

    if at(0, b"\xFF\xD8\xFF") {
        return Ok(MediaType::Jpeg);
    }
    if at(0, b"\x89PNG\r\n\x1a\n") {
        return Ok(MediaType::Png);
    }
    if at(0, b"RIFF") && at(8, b"WEBP") {
        return Ok(MediaType::Webp);
    }
    if at(0, b"\x1A\x45\xDF\xA3") {
        // Matroska and WebM share the EBML header; the DocType tells them apart.
        let window = &head[..head.len().min(64)];
        return Ok(if contains(window, b"webm") {
            MediaType::Webm
        } else {
            MediaType::Mkv
        });
    }
    if at(4, b"ftyp") {
        return iso_media(head);
    }
    if at(0, b"II*\0") || at(0, b"MM\0*") {
        return tiff(head);
    }
    // TIFF-like RAW formats with their own magic numbers.
    if at(0, b"IIRO") || at(0, b"IIRS") || at(0, b"MMOR") {
        return Err(Rejection::Raw("Olympus ORF"));
    }
    if at(0, b"IIU\0") {
        return Err(Rejection::Raw("Panasonic RW2"));
    }
    if at(0, b"FUJIFILMCCD-RAW") {
        return Err(Rejection::Raw("Fujifilm RAF"));
    }
    if at(0, b"FOVb") {
        return Err(Rejection::Raw("Sigma X3F"));
    }
    if looks_like_svg(head) {
        return Err(Rejection::Svg);
    }
    Err(Rejection::Unknown)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// ISO base media files: HEIF/HEIC, AVIF, MP4, MOV and Canon CR3, told apart
/// by their brands.
fn iso_media(head: &[u8]) -> Result<MediaType, Rejection> {
    let size = head
        .get(0..4)
        .map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    // Never past the bytes we have; short or damaged headers must not panic.
    let limit = head.len().min(256);
    let end = size.min(limit).max(16.min(limit));
    let major = head.get(8..12).unwrap_or_default();
    let brands: Vec<&[u8]> = std::iter::once(major)
        .chain(
            head.get(16..end)
                .unwrap_or_default()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| &c[..]),
        )
        .collect();
    let has = |brand: &[u8]| brands.contains(&brand);

    if has(b"crx ") {
        return Err(Rejection::Raw("Canon CR3"));
    }
    if has(b"avif") || has(b"avis") {
        return Ok(MediaType::Avif);
    }
    if [
        "heic", "heix", "heim", "heis", "hevc", "hevx", "mif1", "msf1",
    ]
    .iter()
    .any(|b| has(b.as_bytes()))
    {
        return Ok(MediaType::Heif);
    }
    if major == b"qt  " {
        return Ok(MediaType::Mov);
    }
    if [
        "isom", "iso2", "iso4", "iso5", "iso6", "mp41", "mp42", "avc1", "M4V ", "dash", "MSNV",
    ]
    .iter()
    .any(|b| has(b.as_bytes()))
    {
        return Ok(MediaType::Mp4);
    }
    Err(Rejection::Unknown)
}

/// TIFF files, unless they are TIFF-based RAW: Canon CR2 (marker at byte 8),
/// DNG (DNGVersion tag), and Nikon NEF, Sony ARW and similar, whose first
/// image is a reduced preview next to sub-images.
fn tiff(head: &[u8]) -> Result<MediaType, Rejection> {
    if head.get(8..10) == Some(b"CR") {
        return Err(Rejection::Raw("Canon CR2"));
    }
    let little = head[0] == b'I';
    let u16_at = |o: usize| {
        head.get(o..o + 2).map(|b| {
            if little {
                u16::from_le_bytes([b[0], b[1]])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            }
        })
    };
    let u32_at = |o: usize| {
        head.get(o..o + 4).map(|b| {
            let b = [b[0], b[1], b[2], b[3]];
            if little {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            }
        })
    };
    let Some(ifd) = u32_at(4).map(|o| o as usize) else {
        return Ok(MediaType::Tiff);
    };
    let Some(count) = u16_at(ifd) else {
        // The first directory lies beyond the bytes read; treat as TIFF and
        // let the worker's tools decide.
        return Ok(MediaType::Tiff);
    };
    let (mut reduced_preview, mut sub_images) = (false, false);
    for i in 0..usize::from(count) {
        let entry = ifd + 2 + i * 12;
        let (Some(tag), Some(value)) = (u16_at(entry), u32_at(entry + 8)) else {
            break;
        };
        match tag {
            0xC612 => return Err(Rejection::Raw("DNG")),
            // NewSubfileType: bit 0 marks a reduced-resolution image.
            0x00FE => reduced_preview = value & 1 == 1,
            // SubIFDs
            0x014A => sub_images = true,
            _ => {}
        }
    }
    if reduced_preview && sub_images {
        return Err(Rejection::Raw("camera"));
    }
    Ok(MediaType::Tiff)
}

fn looks_like_svg(head: &[u8]) -> bool {
    let text = String::from_utf8_lossy(&head[..head.len().min(1024)]).to_ascii_lowercase();
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.contains("<svg") && (text.starts_with('<'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ftyp(major: &[u8; 4], compatible: &[&[u8; 4]]) -> Vec<u8> {
        let size = 16 + 4 * compatible.len();
        let mut b = (size as u32).to_be_bytes().to_vec();
        b.extend_from_slice(b"ftyp");
        b.extend_from_slice(major);
        b.extend_from_slice(&[0, 0, 0, 0]);
        for c in compatible {
            b.extend_from_slice(*c);
        }
        b
    }

    /// A little-endian TIFF header with one directory of the given tags.
    fn tiff_with(tags: &[(u16, u32)]) -> Vec<u8> {
        let mut b = b"II*\0".to_vec();
        b.extend_from_slice(&8u32.to_le_bytes());
        b.extend_from_slice(&(tags.len() as u16).to_le_bytes());
        for (tag, value) in tags {
            b.extend_from_slice(&tag.to_le_bytes());
            b.extend_from_slice(&4u16.to_le_bytes());
            b.extend_from_slice(&1u32.to_le_bytes());
            b.extend_from_slice(&value.to_le_bytes());
        }
        b.extend_from_slice(&0u32.to_le_bytes());
        b
    }

    #[test]
    fn supported_images() {
        assert_eq!(sniff(b"\xFF\xD8\xFF\xE1rest"), Ok(MediaType::Jpeg));
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n...."), Ok(MediaType::Png));
        assert_eq!(sniff(b"RIFF\x10\0\0\0WEBPVP8 "), Ok(MediaType::Webp));
        assert_eq!(
            sniff(&ftyp(b"avif", &[b"mif1", b"miaf"])),
            Ok(MediaType::Avif)
        );
        assert_eq!(
            sniff(&ftyp(b"mif1", &[b"avif"])),
            Ok(MediaType::Avif),
            "AVIF with mif1 as major brand"
        );
        assert_eq!(
            sniff(&ftyp(b"heic", &[b"mif1", b"heic"])),
            Ok(MediaType::Heif)
        );
        assert_eq!(sniff(&tiff_with(&[(0x0100, 640)])), Ok(MediaType::Tiff));
        assert_eq!(sniff(b"MM\0*\0\0\0\x08"), Ok(MediaType::Tiff));
    }

    #[test]
    fn supported_videos() {
        assert_eq!(sniff(&ftyp(b"qt  ", &[b"qt  "])), Ok(MediaType::Mov));
        assert_eq!(
            sniff(&ftyp(b"isom", &[b"iso2", b"mp41"])),
            Ok(MediaType::Mp4)
        );
        assert_eq!(sniff(&ftyp(b"mp42", &[b"isom"])), Ok(MediaType::Mp4));
        assert_eq!(
            sniff(b"\x1A\x45\xDF\xA3\x9f\x42\x86\x81\x01\x42\x82\x84webm"),
            Ok(MediaType::Webm)
        );
        assert_eq!(
            sniff(b"\x1A\x45\xDF\xA3\xa3\x42\x82\x88matroska"),
            Ok(MediaType::Mkv)
        );
    }

    #[test]
    fn raw_files_are_rejected_by_name() {
        assert_eq!(
            sniff(&ftyp(b"crx ", &[b"crx ", b"isom"])),
            Err(Rejection::Raw("Canon CR3"))
        );
        let mut cr2 = b"II*\0\x10\0\0\0CR\x02\0".to_vec();
        cr2.extend_from_slice(&[0; 16]);
        assert_eq!(sniff(&cr2), Err(Rejection::Raw("Canon CR2")));
        assert_eq!(
            sniff(&tiff_with(&[(0x0100, 256), (0xC612, 0x0104)])),
            Err(Rejection::Raw("DNG"))
        );
        assert_eq!(
            sniff(&tiff_with(&[(0x00FE, 1), (0x014A, 300)])),
            Err(Rejection::Raw("camera"))
        );
        assert_eq!(sniff(b"IIRO\x08\0\0\0"), Err(Rejection::Raw("Olympus ORF")));
        assert_eq!(
            sniff(b"FUJIFILMCCD-RAW 0201"),
            Err(Rejection::Raw("Fujifilm RAF"))
        );
        assert!(
            Rejection::Raw("DNG")
                .message()
                .contains("Export the photo as JPEG")
        );
    }

    #[test]
    fn a_full_resolution_tiff_from_an_editor_is_accepted() {
        // Editors keep the camera's EXIF, but the first image isn't a preview.
        assert_eq!(
            sniff(&tiff_with(&[(0x00FE, 0), (0x014A, 300)])),
            Ok(MediaType::Tiff)
        );
    }

    #[test]
    fn svg_and_unknown_files_are_rejected() {
        assert_eq!(
            sniff(b"<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\">"),
            Err(Rejection::Svg)
        );
        assert_eq!(
            sniff(b"\xEF\xBB\xBF  <svg viewBox=\"0 0 1 1\">"),
            Err(Rejection::Svg)
        );
        assert_eq!(sniff(b"GIF89a"), Err(Rejection::Unknown));
        assert_eq!(sniff(b"%PDF-1.7"), Err(Rejection::Unknown));
        assert_eq!(sniff(b"hello, this is text"), Err(Rejection::Unknown));
        assert_eq!(sniff(b""), Err(Rejection::Unknown));
        assert!(Rejection::Svg.message().contains("JPEG"));
    }

    #[test]
    fn short_or_damaged_headers_never_panic() {
        for head in [
            &b"II*\0"[..],
            b"II*\0\xFF\xFF\xFF\xFF",
            b"\0\0\0\x08ftyp",
            b"\x1A\x45\xDF\xA3",
            b"RIFF",
        ] {
            let _ = sniff(head);
        }
    }

    #[test]
    fn real_files_are_recognised_when_available() {
        // The fixtures from AGENTS.md, if present locally (never committed).
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-files");
        for (name, expected) in [
            ("IMG_1818.jpg", MediaType::Jpeg),
            ("IMG_7267.jpg", MediaType::Jpeg),
            ("IMG_8021.HEIC", MediaType::Heif),
        ] {
            if let Ok(bytes) = std::fs::read(dir.join(name)) {
                assert_eq!(
                    sniff(&bytes[..SNIFF_BYTES.min(bytes.len())]),
                    Ok(expected),
                    "{name}"
                );
            }
        }
    }

    proptest::proptest! {
        #[test]
        fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512)) {
            let _ = sniff(&bytes);
        }

        #[test]
        fn arbitrary_bytes_after_known_magic_never_panic(
            magic in proptest::sample::select(vec![&b"II*\0"[..], b"MM\0*", b"\0\0\0\x18ftyp", b"\x1A\x45\xDF\xA3", b"RIFF"]),
            rest in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512),
        ) {
            let mut bytes = magic.to_vec();
            bytes.extend(rest);
            let _ = sniff(&bytes);
        }
    }
}
