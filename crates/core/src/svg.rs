//! Cleaning SVG logos uploaded by admins.
//!
//! An SVG is a document that can run scripts and load other files. Logos are
//! shown only through `<img>`, where browsers do neither, but the file is
//! cleaned anyway, so it stays harmless wherever it ends up: only an
//! allowlist of drawing elements and attributes is kept, links may point only
//! inside the file (`#id`), and styles may not load anything. Everything
//! else is dropped, including the contents of dropped elements.
//!
//! The server runs this in the sandbox (`leafshutter svg-clean`), never in
//! the API process.

use std::io::Cursor;

use quick_xml::Reader;
use quick_xml::Writer;
use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesStart, Event};

/// Largest SVG accepted, in bytes.
pub const MAX_BYTES: usize = 1024 * 1024;
/// Deepest nesting accepted.
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SvgError {
    TooLarge,
    NotSvg,
    /// DTDs can define entities that expand without bound; logos never need one.
    Doctype,
    TooDeep,
    Malformed(String),
}

impl std::fmt::Display for SvgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge => write!(f, "the SVG is larger than {} KB", MAX_BYTES / 1024),
            Self::NotSvg => f.write_str("the file is not an SVG image"),
            Self::Doctype => f.write_str("SVG files with a DOCTYPE are not accepted"),
            Self::TooDeep => f.write_str("the SVG is nested too deeply"),
            Self::Malformed(message) => write!(f, "the SVG can't be read: {message}"),
        }
    }
}

impl std::error::Error for SvgError {}

const ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "defs",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
    "pattern",
    "symbol",
    "use",
    "title",
    "desc",
];

const ATTRIBUTES: &[&str] = &[
    "id",
    "class",
    "xmlns",
    "xmlns:xlink",
    "version",
    "viewBox",
    "preserveAspectRatio",
    "width",
    "height",
    "x",
    "y",
    "x1",
    "x2",
    "y1",
    "y2",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "fx",
    "fy",
    "d",
    "points",
    "pathLength",
    "transform",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "opacity",
    "color",
    "clip-path",
    "clip-rule",
    "mask",
    "style",
    "offset",
    "stop-color",
    "stop-opacity",
    "gradientUnits",
    "gradientTransform",
    "spreadMethod",
    "patternUnits",
    "patternContentUnits",
    "patternTransform",
    "maskUnits",
    "maskContentUnits",
    "clipPathUnits",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "letter-spacing",
    "text-anchor",
    "dominant-baseline",
    "dx",
    "dy",
    "href",
    "xlink:href",
    "visibility",
    "display",
    "vector-effect",
];

/// Attributes whose values may reference other things: only `#id` and
/// `url(#id)` are kept.
fn reference_is_local(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(at) = rest.find("url(") {
        let after = rest[at + 4..].trim_start_matches([' ', '"', '\'']);
        if !after.starts_with('#') {
            return false;
        }
        rest = &rest[at + 4..];
    }
    !(lower.contains("@import") || lower.contains("expression(") || lower.contains("javascript:"))
}

fn clean_start(element: &BytesStart<'_>) -> Result<BytesStart<'static>, SvgError> {
    let name = element.name().as_ref().to_owned();
    let mut cleaned = BytesStart::new(name);
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|e| SvgError::Malformed(e.to_string()))?;
        let key = attribute.key.as_ref().to_owned();
        if !ATTRIBUTES.contains(&key.as_str()) {
            continue;
        }
        let value = attribute
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|e| SvgError::Malformed(e.to_string()))?
            .into_owned();
        let keep = match key.as_str() {
            "href" | "xlink:href" => value.trim_start().starts_with('#'),
            "xmlns" => value == "http://www.w3.org/2000/svg",
            "xmlns:xlink" => value == "http://www.w3.org/1999/xlink",
            _ => reference_is_local(&value),
        };
        if keep {
            cleaned.push_attribute(Attribute::from((key.as_str(), value.as_str())));
        }
    }
    Ok(cleaned)
}

/// Returns a cleaned copy of an SVG document.
pub fn clean(input: &[u8]) -> Result<Vec<u8>, SvgError> {
    if input.len() > MAX_BYTES {
        return Err(SvgError::TooLarge);
    }
    let mut reader = Reader::from_reader(input);
    reader.config_mut().trim_text(false);
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    // Depth inside a dropped element: everything in it is dropped too.
    let mut skipping = 0usize;
    let mut depth = 0usize;
    let mut seen_root = false;
    let mut buf = Vec::new();
    let write = |writer: &mut Writer<Cursor<Vec<u8>>>, event: Event<'_>| {
        writer
            .write_event(event)
            .map_err(|e| SvgError::Malformed(e.to_string()))
    };
    loop {
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|e| SvgError::Malformed(e.to_string()))?;
        match event {
            Event::Eof => break,
            Event::DocType(_) => return Err(SvgError::Doctype),
            Event::Start(element) => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err(SvgError::TooDeep);
                }
                let name = element.name();
                let allowed = ELEMENTS.contains(&name.as_ref());
                if !seen_root {
                    if name.as_ref() != "svg" {
                        return Err(SvgError::NotSvg);
                    }
                    seen_root = true;
                }
                if skipping > 0 || !allowed {
                    skipping += 1;
                } else {
                    write(&mut writer, Event::Start(clean_start(&element)?))?;
                }
            }
            Event::Empty(element) => {
                let name = element.name();
                let allowed = ELEMENTS.contains(&name.as_ref());
                if !seen_root {
                    if name.as_ref() != "svg" {
                        return Err(SvgError::NotSvg);
                    }
                    seen_root = true;
                }
                if skipping == 0 && allowed {
                    write(&mut writer, Event::Empty(clean_start(&element)?))?;
                }
            }
            Event::End(element) => {
                depth = depth.saturating_sub(1);
                if skipping > 0 {
                    skipping -= 1;
                } else {
                    let name = element.name().as_ref().to_owned();
                    write(
                        &mut writer,
                        Event::End(quick_xml::events::BytesEnd::new(name)),
                    )?;
                }
            }
            Event::Text(text) if skipping == 0 && seen_root => {
                write(&mut writer, Event::Text(text.into_owned()))?;
            }
            // Comments, processing instructions, CDATA and anything outside
            // the root are dropped.
            _ => {}
        }
        buf.clear();
    }
    if !seen_root {
        return Err(SvgError::NotSvg);
    }
    Ok(writer.into_inner().into_inner())
}

/// Whether a file starts like an SVG document (after an optional XML
/// declaration, comments and whitespace).
pub fn looks_like_svg(head: &[u8]) -> bool {
    let text = String::from_utf8_lossy(&head[..head.len().min(4096)]);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.starts_with("<svg") || (text.starts_with("<?xml") && text.contains("<svg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaned(input: &str) -> String {
        String::from_utf8(clean(input.as_bytes()).unwrap()).unwrap()
    }

    #[test]
    fn keeps_drawings() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><defs><linearGradient id="g"><stop offset="0" stop-color="#fff"/></linearGradient></defs><path d="M0 0h10v10z" fill="url(#g)"/><text x="1" y="9">Studio</text></svg>"##;
        let out = cleaned(svg);
        assert!(
            out.contains(r#"<path d="M0 0h10v10z" fill="url(#g)"/>"#),
            "{out}"
        );
        assert!(out.contains("Studio"));
        assert!(out.contains("viewBox"));
    }

    #[test]
    fn drops_scripts_handlers_and_external_references() {
        let svg = r##"<?xml version="1.0"?>
<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)">
  <script>alert(2)</script>
  <foreignObject><div>html</div></foreignObject>
  <style>@import url(https://evil.example/x.css);</style>
  <image href="https://evil.example/track.png"/>
  <a href="javascript:alert(3)"><rect width="1" height="1"/></a>
  <use href="https://evil.example/sprite.svg#a"/>
  <use href="#local"/>
  <rect onclick="x()" style="fill:url(https://evil.example/p)" width="2" height="2"/>
  <circle style="fill:url(#ok)" r="1"/>
  <animate attributeName="href" to="javascript:alert(4)"/>
</svg>"##;
        let out = cleaned(svg);
        for gone in [
            "onload",
            "alert",
            "script",
            "foreignObject",
            "evil.example",
            "<image",
            "<a ",
            "onclick",
            "animate",
            "@import",
            "html",
        ] {
            assert!(!out.contains(gone), "{gone} survived: {out}");
        }
        assert!(out.contains(r##"<use href="#local"/>"##), "{out}");
        assert!(out.contains(r##"style="fill:url(#ok)""##), "{out}");
        assert!(out.contains(r#"<rect width="2" height="2"/>"#), "{out}");
    }

    #[test]
    fn refuses_what_isnt_a_plain_svg() {
        assert_eq!(clean(b"<html><svg/></html>"), Err(SvgError::NotSvg));
        assert_eq!(clean(b"just text"), Err(SvgError::NotSvg));
        let bomb = r#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "aaaa"><!ENTITY b "&a;&a;">]><svg>&b;</svg>"#;
        assert_eq!(clean(bomb.as_bytes()), Err(SvgError::Doctype));
        assert_eq!(clean(&vec![b' '; MAX_BYTES + 1]), Err(SvgError::TooLarge));
        let deep = format!("<svg>{}{}</svg>", "<g>".repeat(100), "</g>".repeat(100));
        assert_eq!(clean(deep.as_bytes()), Err(SvgError::TooDeep));
    }

    #[test]
    fn recognizes_svg_files() {
        assert!(looks_like_svg(b"<svg xmlns='http://www.w3.org/2000/svg'/>"));
        assert!(looks_like_svg(b"\xef\xbb\xbf<?xml version='1.0'?>\n<svg/>"));
        assert!(!looks_like_svg(b"\x89PNG\r\n"));
    }
}
