//! Removing metadata from originals for good (see
//! `docs/privacy-security.md#downloads-and-original-files`).
//!
//! Photographers choose groups of fields; this module turns them into
//! exiftool arguments and decides what the database keeps afterwards. The
//! worker runs exiftool on a copy, checks that image data, colour profile and
//! HDR data are unchanged, and only then replaces the original.
//!
//! What must survive every removal, or HDR and colours break:
//! - the ICC profile;
//! - in JPEG, the MPF index and the trailer that holds the gain map image,
//!   and Apple's APP10 segment with the HDR gain curve;
//! - the XMP namespaces that describe gain maps (`hdrgm`, `GContainer`,
//!   Apple's `HDRGainMap`);
//! - Apple's maker notes on photos whose HDR headroom is stored there.
//!
//! HEIC auxiliary images (the gain map, depth and mattes) are image items,
//! not metadata; exiftool doesn't touch them.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A group of fields a photographer can remove.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Removal {
    /// Every GPS tag: position, altitude, direction, GPS time; in videos the
    /// QuickTime location.
    GpsPosition,
    /// Camera, body and lens serial numbers, wherever they are stored.
    SerialNumbers,
    /// Software, host device, and editing history (XMP history, Camera Raw
    /// settings, document ancestors and IDs).
    Software,
    /// Everything except camera, lens, exposure, capture time, orientation,
    /// colour and HDR data, and copyright. Includes the three groups above.
    Everything,
}

impl Removal {
    pub const ALL: [Self; 4] = [
        Self::GpsPosition,
        Self::SerialNumbers,
        Self::Software,
        Self::Everything,
    ];
}

/// Tags deleted for each group except [`Removal::Everything`]. A tag name
/// without a group deletes it from every group; `*` matches any characters.
fn tags(removal: Removal) -> &'static [&'static str] {
    match removal {
        Removal::GpsPosition => &["gps*"],
        Removal::SerialNumbers => &["*serialnumber"],
        Removal::Software => &[
            "software",
            "creatortool",
            "hostcomputer",
            "processingsoftware",
            "xmp-xmpmm:all",
            "xmp-crs:all",
            "xmp-crss:all",
            "xmp-photoshop:history",
            "xmp-photoshop:documentancestors",
            "exif:modifydate",
            "xmp:modifydate",
            "xmp:metadatadate",
        ],
        Removal::Everything => &[],
    }
}

/// Tags "remove everything" keeps, copied back from the file itself.
const KEPT_BY_EVERYTHING: &[&str] = &[
    // Camera and lens.
    "exif:make",
    "exif:model",
    "exif:lensmake",
    "exif:lensmodel",
    "exif:lensinfo",
    "xmp-aux:lens",
    "xmp-exifex:lensmodel",
    "xmp-exifex:lensmake",
    "keys:make",
    "keys:model",
    "keys:lensmodel",
    // Exposure.
    "exif:fnumber",
    "exif:aperturevalue",
    "exif:exposuretime",
    "exif:shutterspeedvalue",
    "exif:iso",
    "exif:isospeed",
    "exif:recommendedexposureindex",
    "exif:sensitivitytype",
    "exif:focallength",
    "exif:focallengthin35mmformat",
    "exif:exposurecompensation",
    "exif:exposureprogram",
    // Capture time.
    "exif:datetimeoriginal",
    "exif:subsectimeoriginal",
    "exif:offsettimeoriginal",
    "exif:createdate",
    "exif:subsectimedigitized",
    "exif:offsettimedigitized",
    "xmp-photoshop:datecreated",
    "keys:creationdate",
    // Copyright.
    "exif:artist",
    "exif:copyright",
    "xmp-dc:creator",
    "xmp-dc:rights",
    "xmp-xmprights:all",
    "iptc:by-line",
    "iptc:copyrightnotice",
    // How to show the image.
    "exif:orientation",
    "exif:colorspace",
    "exif:interopindex",
    // Gain maps.
    "xmp-hdrgm:all",
    "xmp-gcontainer:all",
    "xmp-hdrgainmap:all",
];

/// Groups `-all=` must leave alone: colour profile and the JPEG gain map.
const NEVER_DELETED: &[&str] = &["icc_profile:all", "mpf:all", "trailer:all", "arot:all"];

/// Whether a file's HDR headroom is in Apple's maker notes, from the stored
/// metadata (exiftool's `-G` names). Such files keep their maker notes.
pub fn needs_apple_maker_notes(raw: &Value) -> bool {
    ["MakerNotes:HDRHeadroom", "MakerNotes:HDRGain"]
        .iter()
        .any(|key| raw.get(key).is_some())
}

/// The exiftool runs that remove `removals` from a file, in order. Each run
/// is a list of arguments without the file name and the output options.
///
/// "Everything" needs two runs: the first deletes all metadata and copies
/// back what stays, the second deletes the other groups from what was
/// copied back (Apple's maker notes, which can't be copied tag by tag).
pub fn exiftool_runs(removals: &[Removal], keep_apple_maker_notes: bool) -> Vec<Vec<String>> {
    let mut runs = Vec::new();
    let everything = removals.contains(&Removal::Everything);
    if everything {
        let mut run = vec!["-all=".to_owned()];
        run.extend(NEVER_DELETED.iter().map(|g| format!("--{g}")));
        run.push("-tagsFromFile".into());
        run.push("@".into());
        run.extend(KEPT_BY_EVERYTHING.iter().map(|t| format!("-{t}")));
        if keep_apple_maker_notes {
            run.push("-makernotes".into());
        }
        runs.push(run);
    }
    let groups: Vec<Removal> = if everything {
        vec![
            Removal::GpsPosition,
            Removal::SerialNumbers,
            Removal::Software,
        ]
    } else {
        let mut groups = removals.to_vec();
        groups.sort();
        groups.dedup();
        groups
    };
    let deletions: Vec<String> = groups
        .into_iter()
        .flat_map(|g| tags(g).iter().map(|t| format!("-{t}=")))
        .collect();
    if !deletions.is_empty() {
        runs.push(deletions);
    }
    runs
}

/// Keys of the stored metadata that stay after a removal even when the file
/// lost them: what sorting and the photo view need (camera, lens, exposure,
/// capture time). None of them is a GPS, serial number or software field.
const KEPT_IN_DATABASE: &[&str] = &[
    "EXIF:Make",
    "QuickTime:Make",
    "EXIF:Model",
    "QuickTime:Model",
    "EXIF:LensModel",
    "XMP:LensModel",
    "XMP:Lens",
    "Composite:LensID",
    "EXIF:FNumber",
    "Composite:Aperture",
    "EXIF:ExposureTime",
    "Composite:ShutterSpeed",
    "EXIF:ISO",
    "EXIF:ISOSpeed",
    "EXIF:RecommendedExposureIndex",
    "EXIF:FocalLength",
    "EXIF:DateTimeOriginal",
    "EXIF:SubSecTimeOriginal",
    "EXIF:OffsetTimeOriginal",
    "XMP:DateCreated",
    "XMP:DateTimeOriginal",
    "QuickTime:CreationDate",
    "QuickTime:CreateDate",
    "QuickTime:MediaCreateDate",
];

/// The metadata to store after a removal: what exiftool reads from the
/// cleaned file, plus the kept fields from before that the file no longer
/// has. Everything else from before is gone, as from the file.
pub fn stored_after_removal(before: &Value, after: Value) -> Value {
    let mut after = match after {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    if let Some(before) = before.as_object() {
        for key in KEPT_IN_DATABASE {
            if let Some(value) = before.get(*key)
                && !after.contains_key(*key)
            {
                after.insert((*key).to_owned(), value.clone());
            }
        }
    }
    Value::Object(after)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn single_groups_delete_their_tags_in_one_run() {
        let runs = exiftool_runs(&[Removal::GpsPosition, Removal::SerialNumbers], false);
        assert_eq!(runs, [vec!["-gps*=", "-*serialnumber="]]);
    }

    #[test]
    fn everything_keeps_colour_and_gain_maps_and_then_cleans_what_it_kept() {
        let runs = exiftool_runs(&[Removal::Everything], true);
        assert_eq!(runs.len(), 2);
        let first = &runs[0];
        assert_eq!(first[0], "-all=");
        for kept in [
            "--icc_profile:all",
            "--mpf:all",
            "--trailer:all",
            "--arot:all",
        ] {
            assert!(first.iter().any(|a| a == kept), "{kept}");
        }
        for copied in [
            "-exif:orientation",
            "-exif:datetimeoriginal",
            "-xmp-hdrgm:all",
            "-makernotes",
        ] {
            assert!(first.iter().any(|a| a == copied), "{copied}");
        }
        assert!(runs[1].iter().any(|a| a == "-gps*="));
        assert!(runs[1].iter().any(|a| a == "-software="));
        assert!(
            !exiftool_runs(&[Removal::Everything], false)[0]
                .iter()
                .any(|a| a == "-makernotes")
        );
    }

    #[test]
    fn nothing_selected_means_no_run() {
        assert!(exiftool_runs(&[], false).is_empty());
    }

    #[test]
    fn kept_copies_never_include_removable_fields() {
        for tag in KEPT_BY_EVERYTHING.iter().chain(KEPT_IN_DATABASE) {
            let tag = tag.to_lowercase();
            for word in ["gps", "serial", "software", "creatortool", "history"] {
                assert!(!tag.contains(word), "{tag}");
            }
        }
    }

    #[test]
    fn the_database_keeps_capture_time_camera_and_lens() {
        let before = json!({
            "EXIF:Make": "Canon", "EXIF:Model": "Canon EOS R7",
            "EXIF:DateTimeOriginal": "2026:05:17 14:30:05",
            "Composite:GPSLatitude": 50.9, "EXIF:SerialNumber": "123",
            "MakerNotes:OwnerName": "Someone"
        });
        let after = json!({ "EXIF:Model": "Canon EOS R7 (rewritten)" });
        let stored = stored_after_removal(&before, after);
        assert_eq!(stored["EXIF:Make"], "Canon");
        assert_eq!(
            stored["EXIF:Model"], "Canon EOS R7 (rewritten)",
            "the file wins"
        );
        assert_eq!(stored["EXIF:DateTimeOriginal"], "2026:05:17 14:30:05");
        for gone in [
            "Composite:GPSLatitude",
            "EXIF:SerialNumber",
            "MakerNotes:OwnerName",
        ] {
            assert!(stored.get(gone).is_none(), "{gone}");
        }
    }

    #[test]
    fn apple_maker_notes_are_recognized_by_their_hdr_fields() {
        assert!(needs_apple_maker_notes(
            &json!({ "MakerNotes:HDRHeadroom": 1.5 })
        ));
        assert!(!needs_apple_maker_notes(
            &json!({ "MakerNotes:OwnerName": "x" })
        ));
    }
}
