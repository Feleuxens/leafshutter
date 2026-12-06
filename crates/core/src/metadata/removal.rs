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

use super::{MetadataField, MetadataPolicy};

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

/// Tags a full-resolution download keeps whatever the album shows: how to
/// show the image, copyright, and gain-map descriptions.
const ALWAYS_IN_DOWNLOADS: &[&str] = &[
    "exif:orientation",
    "exif:colorspace",
    "exif:interopindex",
    "exif:artist",
    "exif:copyright",
    "xmp-dc:creator",
    "xmp-dc:rights",
    "xmp-xmprights:all",
    "iptc:by-line",
    "iptc:copyrightnotice",
    "xmp-hdrgm:all",
    "xmp-gcontainer:all",
    "xmp-hdrgainmap:all",
];

/// The tags that carry a field, as `-tagsFromFile` copies them back.
fn field_tags(field: MetadataField) -> &'static [&'static str] {
    match field {
        MetadataField::Camera => &["exif:make", "exif:model", "keys:make", "keys:model"],
        MetadataField::Lens => &[
            "exif:lensmake",
            "exif:lensmodel",
            "exif:lensinfo",
            "xmp-aux:lens",
            "xmp-exifex:lensmodel",
            "xmp-exifex:lensmake",
            "keys:lensmodel",
        ],
        MetadataField::Aperture => &["exif:fnumber", "exif:aperturevalue"],
        MetadataField::Shutter => &["exif:exposuretime", "exif:shutterspeedvalue"],
        MetadataField::Iso => &[
            "exif:iso",
            "exif:isospeed",
            "exif:recommendedexposureindex",
            "exif:sensitivitytype",
        ],
        MetadataField::FocalLength => &["exif:focallength", "exif:focallengthin35mmformat"],
        // A timestamp holds date and time together; see `download_runs`.
        MetadataField::CaptureDate | MetadataField::CaptureTime => &[
            "exif:datetimeoriginal",
            "exif:subsectimeoriginal",
            "exif:offsettimeoriginal",
            "exif:createdate",
            "exif:subsectimedigitized",
            "exif:offsettimedigitized",
            "xmp-photoshop:datecreated",
            "keys:creationdate",
        ],
        MetadataField::GpsPosition => &["gps:all", "xmp-exif:gps*", "keys:gpscoordinates"],
        MetadataField::SerialNumbers => &[
            "exif:serialnumber",
            "exif:bodyserialnumber",
            "exif:lensserialnumber",
            "xmp-aux:serialnumber",
            "xmp-aux:lensserialnumber",
        ],
        MetadataField::Software => &["exif:software", "xmp-xmp:creatortool", "keys:software"],
    }
}

/// Video header times, which `-all=` can't delete; set to zero instead.
const VIDEO_HEADER_TIMES: &[&str] = &[
    "quicktime:createdate",
    "quicktime:modifydate",
    "quicktime:trackcreatedate",
    "quicktime:trackmodifydate",
    "quicktime:mediacreatedate",
    "quicktime:mediamodifydate",
];

/// The exiftool runs that make a full-resolution download from a copy of the
/// original: every field the policy hides removed, everything else of the
/// image unchanged. The policy is an allowlist, so metadata it doesn't name
/// (maker notes, captions, editing history) goes too, except what the image
/// needs to look right (see the module documentation).
///
/// Capture date and time are stored together: they stay only when the policy
/// shows both. In videos, header times are set to zero when they don't.
pub fn download_runs(
    policy: &MetadataPolicy,
    keep_apple_maker_notes: bool,
    video: bool,
) -> Vec<Vec<String>> {
    let mut first = vec!["-all=".to_owned()];
    first.extend(NEVER_DELETED.iter().map(|g| format!("--{g}")));
    first.push("-tagsFromFile".into());
    first.push("@".into());
    first.extend(ALWAYS_IN_DOWNLOADS.iter().map(|t| format!("-{t}")));
    let times =
        policy.shows(MetadataField::CaptureDate) && policy.shows(MetadataField::CaptureTime);
    for field in policy.fields() {
        if matches!(
            field,
            MetadataField::CaptureDate | MetadataField::CaptureTime
        ) && !times
        {
            continue;
        }
        for tag in field_tags(field) {
            let arg = format!("-{tag}");
            if !first.contains(&arg) {
                first.push(arg);
            }
        }
    }
    if keep_apple_maker_notes {
        first.push("-makernotes".into());
    }
    let mut runs = vec![first];
    // Apple's maker notes come back whole; clean them of what is hidden.
    let mut second: Vec<String> = Vec::new();
    for (field, removal) in [
        (MetadataField::GpsPosition, Removal::GpsPosition),
        (MetadataField::SerialNumbers, Removal::SerialNumbers),
        (MetadataField::Software, Removal::Software),
    ] {
        if !policy.shows(field) {
            second.extend(tags(removal).iter().map(|t| format!("-{t}=")));
        }
    }
    if video && !times {
        second.extend(VIDEO_HEADER_TIMES.iter().map(|t| format!("-{t}=0")));
    }
    if !second.is_empty() {
        runs.push(second);
    }
    runs
}

/// What a download was made for, stored with it: a changed policy makes a
/// new file.
pub fn download_key(policy: &MetadataPolicy) -> String {
    let names: Vec<&str> = policy.fields().map(MetadataField::as_str).collect();
    format!("shown:{}", names.join(","))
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
    fn downloads_keep_only_what_the_album_shows() {
        let policy = MetadataPolicy::showing([MetadataField::Camera, MetadataField::CaptureDate]);
        let runs = download_runs(&policy, false, false);
        let first = &runs[0];
        assert_eq!(first[0], "-all=");
        assert!(first.iter().any(|a| a == "-exif:model"));
        assert!(first.iter().any(|a| a == "-exif:orientation"));
        assert!(first.iter().any(|a| a == "-xmp-dc:rights"));
        assert!(!first.iter().any(|a| a == "-exif:lensmodel"), "lens hidden");
        assert!(
            !first.iter().any(|a| a == "-exif:datetimeoriginal"),
            "a date without its time can't be kept"
        );
        assert!(!first.iter().any(|a| a.starts_with("-gps")));
        assert!(runs[1].iter().any(|a| a == "-gps*="));

        let all = MetadataPolicy::showing(MetadataField::ALL);
        let runs = download_runs(&all, true, true);
        assert!(runs[0].iter().any(|a| a == "-gps:all"));
        assert!(runs[0].iter().any(|a| a == "-exif:datetimeoriginal"));
        assert!(runs[0].iter().any(|a| a == "-makernotes"));
        assert_eq!(runs.len(), 1, "nothing to clean when everything shows");

        let video = download_runs(&MetadataPolicy::nothing(), false, true);
        assert!(video[1].iter().any(|a| a == "-quicktime:createdate=0"));
    }

    #[test]
    fn the_download_key_names_the_shown_fields() {
        assert_eq!(
            download_key(&MetadataPolicy::showing([
                MetadataField::Lens,
                MetadataField::Camera
            ])),
            "shown:camera,lens"
        );
        assert_eq!(download_key(&MetadataPolicy::nothing()), "shown:");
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
