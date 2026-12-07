//! Photo and video metadata: what is kept, what is normalized, what visitors
//! see. Videos' QuickTime tags (Apple's keys, ©xyz locations) go through the
//! same fields and the same allowlist.
//! See `docs/privacy-security.md#metadata`.
//!
//! Leafshutter keeps everything exiftool extracts on upload, privately.
//! [`normalize`] turns it into named fields; what leaves the server is
//! decided by an allowlist, [`MetadataPolicy`]. The only way to turn stored
//! metadata into something that can be shown is [`visible_metadata`], so a
//! field the policy hides can't reach a response by accident.
//!
//! Stored metadata is the JSON object written by `exiftool -json -n -G -u`:
//! keys are `Group:Tag`, numbers are plain numbers.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

pub mod removal;
use serde_json::{Map, Value};

/// A piece of metadata the site can show or hide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataField {
    Camera,
    Lens,
    Aperture,
    Shutter,
    Iso,
    FocalLength,
    CaptureDate,
    CaptureTime,
    GpsPosition,
    SerialNumbers,
    Software,
}

impl MetadataField {
    pub const ALL: [Self; 11] = [
        Self::Camera,
        Self::Lens,
        Self::Aperture,
        Self::Shutter,
        Self::Iso,
        Self::FocalLength,
        Self::CaptureDate,
        Self::CaptureTime,
        Self::GpsPosition,
        Self::SerialNumbers,
        Self::Software,
    ];

    /// The name used in settings, the API and the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Lens => "lens",
            Self::Aperture => "aperture",
            Self::Shutter => "shutter",
            Self::Iso => "iso",
            Self::FocalLength => "focal_length",
            Self::CaptureDate => "capture_date",
            Self::CaptureTime => "capture_time",
            Self::GpsPosition => "gps_position",
            Self::SerialNumbers => "serial_numbers",
            Self::Software => "software",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.as_str() == name)
    }

    /// Fields that locate a person or identify their equipment. The settings
    /// mark them, so nobody shows them by accident.
    pub fn is_sensitive(self) -> bool {
        matches!(self, Self::GpsPosition | Self::SerialNumbers)
    }
}

/// The allowlist: the fields visitors see.
///
/// Stored and sent as a list of field names. Unknown names are ignored when
/// reading, so a name from a newer or older version never shows anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataPolicy {
    shown: BTreeSet<MetadataField>,
}

impl MetadataPolicy {
    pub fn showing(fields: impl IntoIterator<Item = MetadataField>) -> Self {
        Self {
            shown: fields.into_iter().collect(),
        }
    }

    pub fn nothing() -> Self {
        Self::showing([])
    }

    /// A policy from stored field names; unknown names are left out.
    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self::showing(names.into_iter().filter_map(MetadataField::parse))
    }

    pub fn shows(&self, field: MetadataField) -> bool {
        self.shown.contains(&field)
    }

    /// The shown fields, in the order of [`MetadataField::ALL`].
    pub fn fields(&self) -> impl Iterator<Item = MetadataField> + '_ {
        self.shown.iter().copied()
    }
}

impl Serialize for MetadataPolicy {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.shown.iter())
    }
}

impl<'de> Deserialize<'de> for MetadataPolicy {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let names = Vec::<String>::deserialize(deserializer)?;
        Ok(Self::from_names(names.iter().map(String::as_str)))
    }
}

/// The policy that applies to an album.
///
/// `own_policies` lists the policies set on the album and its ancestors,
/// the album first: `None` where an album sets none. The nearest one set
/// applies; without any, the site's default. Unlike visibility, a child may
/// show more than its parent: the photographer decides per album.
pub fn policy_on_path<'a>(
    own_policies: impl IntoIterator<Item = Option<&'a MetadataPolicy>>,
    site_default: &'a MetadataPolicy,
) -> &'a MetadataPolicy {
    nearest_policy(own_policies).unwrap_or(site_default)
}

/// The nearest policy set on a path (see [`policy_on_path`]), or `None`
/// when the site's default applies. Stored per album, so a change of the
/// default needs no update of every album.
pub fn nearest_policy<'a>(
    own_policies: impl IntoIterator<Item = Option<&'a MetadataPolicy>>,
) -> Option<&'a MetadataPolicy> {
    own_policies.into_iter().flatten().next()
}

impl Default for MetadataPolicy {
    /// Shows camera, lens, exposure and capture time. Hides GPS position,
    /// serial numbers and software.
    fn default() -> Self {
        use MetadataField::*;
        Self::showing([
            Camera,
            Lens,
            Aperture,
            Shutter,
            Iso,
            FocalLength,
            CaptureDate,
            CaptureTime,
        ])
    }
}

/// Metadata that may be shown. Every field the policy hides is `None`.
///
/// Capture date and time come from the media item, which stores them for
/// sorting; check [`MetadataPolicy::shows`] before showing them.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct VisibleMetadata {
    pub camera: Option<String>,
    pub lens: Option<String>,
    /// f-number, for example 2.8.
    pub aperture: Option<f64>,
    /// Exposure time in seconds, for example 0.004.
    pub exposure_seconds: Option<f64>,
    pub iso: Option<u32>,
    pub focal_length_mm: Option<f64>,
    pub gps: Option<GpsPosition>,
    pub camera_serial: Option<String>,
    pub lens_serial: Option<String>,
    pub software: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GpsPosition {
    pub latitude: f64,
    pub longitude: f64,
}

/// The raw time fields, for working out the capture time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TimeFields {
    /// EXIF `DateTimeOriginal`, local time: "2026:05:17 14:30:05".
    pub exif_original: Option<String>,
    /// EXIF `SubSecTimeOriginal`: "12" means .12 seconds.
    pub exif_subsec: Option<String>,
    /// EXIF `OffsetTimeOriginal`: "+02:00".
    pub exif_offset: Option<String>,
    /// XMP `DateCreated`, possibly with sub-seconds and an offset.
    pub xmp_created: Option<String>,
    /// QuickTime `CreationDate` (Apple), local time with offset.
    pub video_creation_local: Option<String>,
    /// QuickTime `CreateDate`, in UTC by the specification.
    pub video_create_utc: Option<String>,
}

/// Every field Leafshutter uses from a file's metadata, under one name each,
/// wherever the camera or editor put it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Normalized {
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// EXIF orientation, 1 to 8.
    pub orientation: Option<u8>,
    pub make: Option<String>,
    pub model: Option<String>,
    /// The lens name, normalized with [`normalize_lens`].
    pub lens: Option<String>,
    pub aperture: Option<f64>,
    pub exposure_seconds: Option<f64>,
    pub iso: Option<u32>,
    pub focal_length_mm: Option<f64>,
    pub time: TimeFields,
    pub gps: Option<GpsPosition>,
    pub camera_serial: Option<String>,
    pub lens_serial: Option<String>,
    pub software: Option<String>,
    /// The ICC profile's description, such as "Display P3".
    pub color_profile: Option<String>,
    /// HDR markers found (gain maps and their parameters).
    pub hdr_markers: Vec<String>,
    pub creator: Option<String>,
    pub copyright: Option<String>,
}

fn first<'a>(raw: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|key| raw.get(key))
}

fn text(raw: &Value, keys: &[&str]) -> Option<String> {
    let value = first(raw, keys)?;
    let text = match value {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        // exiftool lists repeated XMP values, such as several creators.
        Value::Array(items) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::trim))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

fn number(raw: &Value, keys: &[&str]) -> Option<f64> {
    first(raw, keys)?.as_f64().filter(|n| n.is_finite())
}

fn whole(raw: &Value, keys: &[&str]) -> Option<u64> {
    first(raw, keys)?.as_u64()
}

/// The first value of a tag in any group, for tags that cameras and editors
/// put in different places (serial numbers above all).
fn in_any_group(raw: &Value, tag_matches: impl Fn(&str) -> bool) -> Option<String> {
    let mut found: Vec<(&String, &Value)> = raw
        .as_object()?
        .iter()
        .filter(|(key, _)| key.rsplit(':').next().is_some_and(&tag_matches))
        .collect();
    // EXIF first, then the rest in a stable order.
    found.sort_by_key(|(key, _)| (!key.starts_with("EXIF:"), *key));
    found.into_iter().find_map(|(_, value)| match value {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

/// Collects named fields from exiftool's output.
pub fn normalize(raw: &Value) -> Normalized {
    let gps = match (
        number(raw, &["Composite:GPSLatitude"]),
        number(raw, &["Composite:GPSLongitude"]),
    ) {
        (Some(latitude), Some(longitude)) => Some(GpsPosition {
            latitude,
            longitude,
        }),
        _ => None,
    };
    let mut hdr_markers: Vec<String> = [
        "MakerNotes:HDRHeadroom",
        "MakerNotes:HDRGain",
        "XMP:HDRGainMapVersion",
        "XMP:HDRGainMapHeadroom",
        "XMP:HDRCapacityMax",
        "XMP:GainMapMax",
        "ICC_Profile:HDGainMapInfo",
        "APP10:HDRGainCurve",
    ]
    .into_iter()
    .filter(|key| raw.get(key).is_some())
    .map(str::to_owned)
    .collect();
    // ISO 21496-1 gain maps announce themselves in the primary image with an
    // APP2 segment naming the standard. Without it, Chrome ignores the gain
    // map. exiftool deletes it with any `-all=`, so a removal that loses it
    // is refused.
    if text(raw, &["JPEG:UniformResourceName"])
        .is_some_and(|urn| urn.starts_with("urn:iso:std:iso:ts:21496"))
    {
        hdr_markers.push("JPEG:UniformResourceName".into());
    }
    if text(raw, &["MPF:MPImageType"]).is_some()
        && raw
            .get("MPF:NumberOfImages")
            .and_then(Value::as_u64)
            .unwrap_or(2)
            > 1
    {
        hdr_markers.push("MPF:MPImage".into());
    }

    Normalized {
        width: whole(
            raw,
            &[
                "File:ImageWidth",
                "EXIF:ExifImageWidth",
                "QuickTime:ImageWidth",
            ],
        )
        .and_then(|n| u32::try_from(n).ok()),
        height: whole(
            raw,
            &[
                "File:ImageHeight",
                "EXIF:ExifImageHeight",
                "QuickTime:ImageHeight",
            ],
        )
        .and_then(|n| u32::try_from(n).ok()),
        orientation: whole(raw, &["EXIF:Orientation"])
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| (1..=8).contains(n)),
        make: text(raw, &["EXIF:Make", "QuickTime:Make"]),
        model: text(raw, &["EXIF:Model", "QuickTime:Model"]),
        lens: text(
            raw,
            &[
                "EXIF:LensModel",
                "XMP:LensModel",
                "XMP:Lens",
                "Composite:LensID",
            ],
        )
        .map(|l| normalize_lens(&l)),
        aperture: number(raw, &["EXIF:FNumber", "Composite:Aperture"]),
        exposure_seconds: number(raw, &["EXIF:ExposureTime", "Composite:ShutterSpeed"]),
        iso: whole(
            raw,
            &["EXIF:ISO", "EXIF:ISOSpeed", "EXIF:RecommendedExposureIndex"],
        )
        .and_then(|n| u32::try_from(n).ok()),
        focal_length_mm: number(raw, &["EXIF:FocalLength"]),
        time: TimeFields {
            exif_original: text(raw, &["EXIF:DateTimeOriginal"]),
            exif_subsec: text(raw, &["EXIF:SubSecTimeOriginal"]),
            exif_offset: text(raw, &["EXIF:OffsetTimeOriginal"]),
            xmp_created: text(raw, &["XMP:DateCreated", "XMP:DateTimeOriginal"]),
            video_creation_local: text(raw, &["QuickTime:CreationDate"]),
            video_create_utc: text(raw, &["QuickTime:CreateDate", "QuickTime:MediaCreateDate"]),
        },
        gps,
        camera_serial: in_any_group(raw, |tag| {
            matches!(
                tag,
                "SerialNumber" | "BodySerialNumber" | "InternalSerialNumber" | "CameraSerialNumber"
            )
        }),
        lens_serial: in_any_group(raw, |tag| tag == "LensSerialNumber"),
        software: text(
            raw,
            &["EXIF:Software", "XMP:CreatorTool", "QuickTime:Software"],
        ),
        color_profile: text(raw, &["ICC_Profile:ProfileDescription"]),
        hdr_markers,
        creator: text(raw, &["XMP:Creator", "EXIF:Artist", "IPTC:By-line"]),
        copyright: text(
            raw,
            &["XMP:Rights", "EXIF:Copyright", "IPTC:CopyrightNotice"],
        ),
    }
}

/// One spelling per lens: "RF70-200mm F2.8 L IS USM Z" and
/// "RF 70-200mm F2.8L IS USM Z" both become "RF 70-200mm F2.8L IS USM Z".
pub fn normalize_lens(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    for (i, word) in words.iter().enumerate() {
        // "F2.8 L" → "F2.8L": a lone "L" after the aperture belongs to it.
        if *word == "L"
            && i > 0
            && is_aperture(words[i - 1])
            && let Some(last) = out.last_mut()
        {
            last.push('L');
            continue;
        }
        // "RF70-200mm" → "RF 70-200mm": a mount prefix before the focal length.
        if i == 0 {
            let letters = word.chars().take_while(char::is_ascii_uppercase).count();
            let rest = &word[letters..];
            if (1..=4).contains(&letters)
                && rest.starts_with(|c: char| c.is_ascii_digit())
                && rest.contains("mm")
            {
                out.push(word[..letters].to_owned());
                out.push(rest.to_owned());
                continue;
            }
        }
        out.push((*word).to_owned());
    }
    out.join(" ")
}

fn is_aperture(word: &str) -> bool {
    let digits = word
        .strip_prefix('F')
        .or_else(|| word.strip_prefix("f/"))
        .unwrap_or("");
    !digits.is_empty()
        && digits
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
}

/// Removes what exiftool reports about the stored file rather than the
/// photo: its path, name, permissions and file system times. The storage
/// path must never be kept or shown.
pub fn strip_storage_details(raw: &mut Map<String, Value>) {
    const KEEP: &[&str] = &[
        "File:FileType",
        "File:MIMEType",
        "File:ImageWidth",
        "File:ImageHeight",
    ];
    raw.retain(|key, _| {
        key != "SourceFile"
            && !key.starts_with("ExifTool:")
            && (!key.starts_with("File:") || KEEP.contains(&key.as_str()))
    });
}

fn camera(n: &Normalized) -> Option<String> {
    match (&n.make, &n.model) {
        // Many models already start with the make: "Canon EOS R7".
        (Some(make), Some(model)) if model.to_lowercase().starts_with(&make.to_lowercase()) => {
            Some(model.clone())
        }
        (Some(make), Some(model)) => Some(format!("{make} {model}")),
        (make, model) => make.clone().or_else(|| model.clone()),
    }
}

/// Photos of one camera, for shifting their capture times together (#34).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraGroup<K> {
    /// Make and model, as the photo view shows them. When several bodies of
    /// one model took photos, each gets a number in the order its first
    /// photo comes: "Canon EOS R7 (1)", "Canon EOS R7 (2)".
    pub name: String,
    pub items: Vec<K>,
}

/// Groups items by camera: make and model, and the body's serial number
/// where the file has one. The serial number only tells bodies apart; it is
/// never part of the result. Items without make and model are in no group.
pub fn camera_groups<K: Clone>(items: &[(K, Normalized)]) -> Vec<CameraGroup<K>> {
    // (name, serial) in the order of their first item.
    let mut keys: Vec<(String, Option<String>)> = Vec::new();
    let mut members: Vec<Vec<K>> = Vec::new();
    for (id, n) in items {
        let Some(name) = camera(n) else {
            continue;
        };
        let key = (name, n.camera_serial.clone());
        match keys.iter().position(|k| *k == key) {
            Some(i) => members[i].push(id.clone()),
            None => {
                keys.push(key);
                members.push(vec![id.clone()]);
            }
        }
    }
    let mut seen = std::collections::HashMap::<&str, usize>::new();
    let bodies = |name: &str| keys.iter().filter(|(n, _)| n == name).count();
    keys.iter()
        .zip(members.iter())
        .map(|((name, _), items)| {
            let number = seen.entry(name.as_str()).or_insert(0);
            *number += 1;
            CameraGroup {
                name: if bodies(name) > 1 {
                    format!("{name} ({number})")
                } else {
                    name.clone()
                },
                items: items.clone(),
            }
        })
        .collect()
}

/// Builds the metadata visitors may see from the stored metadata.
///
/// This is the only function that reads stored metadata for display, API
/// responses, tags, search and link previews.
pub fn visible_metadata(raw: &Value, policy: &MetadataPolicy) -> VisibleMetadata {
    use MetadataField::*;
    let n = normalize(raw);
    let shows = |field| policy.shows(field);
    VisibleMetadata {
        camera: shows(Camera).then(|| camera(&n)).flatten(),
        lens: shows(Lens).then_some(n.lens).flatten(),
        aperture: shows(Aperture).then_some(n.aperture).flatten(),
        exposure_seconds: shows(Shutter).then_some(n.exposure_seconds).flatten(),
        iso: shows(Iso).then_some(n.iso).flatten(),
        focal_length_mm: shows(FocalLength).then_some(n.focal_length_mm).flatten(),
        gps: shows(GpsPosition).then_some(n.gps).flatten(),
        camera_serial: shows(SerialNumbers).then_some(n.camera_serial).flatten(),
        lens_serial: shows(SerialNumbers).then_some(n.lens_serial).flatten(),
        software: shows(Software).then_some(n.software).flatten(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn groups_cameras_by_model_and_body_without_showing_serials() {
        use super::{CameraGroup, camera_groups, normalize};
        let photo = |make: &str, model: &str, serial: Option<&str>| {
            let mut raw = serde_json::json!({ "EXIF:Make": make, "EXIF:Model": model });
            if let Some(serial) = serial {
                raw["EXIF:SerialNumber"] = serial.into();
            }
            normalize(&raw)
        };
        let items = vec![
            (1, photo("Canon", "Canon EOS R7", Some("111"))),
            (2, photo("Apple", "iPhone 17 Pro", None)),
            (3, photo("Canon", "Canon EOS R7", Some("222"))),
            (4, photo("Canon", "Canon EOS R7", Some("111"))),
            (5, normalize(&serde_json::json!({}))),
            (6, photo("Apple", "iPhone 17 Pro", None)),
        ];
        let groups = camera_groups(&items);
        assert_eq!(
            groups,
            vec![
                CameraGroup {
                    name: "Canon EOS R7 (1)".into(),
                    items: vec![1, 4]
                },
                CameraGroup {
                    name: "Apple iPhone 17 Pro".into(),
                    items: vec![2, 6]
                },
                CameraGroup {
                    name: "Canon EOS R7 (2)".into(),
                    items: vec![3]
                },
            ]
        );
        assert!(!format!("{groups:?}").contains("111"));
    }

    use serde_json::json;

    use super::*;

    fn sample() -> Value {
        json!({
            "EXIF:Make": "Canon",
            "EXIF:Model": "Canon EOS R7",
            "EXIF:LensModel": "RF70-200mm F2.8 L IS USM Z",
            "EXIF:FNumber": 2.8,
            "EXIF:ExposureTime": 0.004,
            "EXIF:ISOSpeed": 400,
            "EXIF:FocalLength": 135.0,
            "Composite:GPSLatitude": 50.9375,
            "Composite:GPSLongitude": 6.9603,
            "EXIF:SerialNumber": "SERIAL-CAMERA-123",
            "XMP:LensSerialNumber": "SERIAL-LENS-456",
            "EXIF:Software": "Photomator 3.4.11",
            "MakerNotes:OwnerName": "Private Person",
            "XMP:HistoryAction": "saved"
        })
    }

    #[test]
    fn the_default_policy_shows_camera_and_exposure() {
        let visible = visible_metadata(&sample(), &MetadataPolicy::default());
        assert_eq!(visible.camera.as_deref(), Some("Canon EOS R7"));
        assert_eq!(visible.lens.as_deref(), Some("RF 70-200mm F2.8L IS USM Z"));
        assert_eq!(visible.aperture, Some(2.8));
        assert_eq!(visible.exposure_seconds, Some(0.004));
        assert_eq!(visible.iso, Some(400));
        assert_eq!(visible.focal_length_mm, Some(135.0));
        let policy = MetadataPolicy::default();
        assert!(policy.shows(MetadataField::CaptureDate));
        assert!(policy.shows(MetadataField::CaptureTime));
    }

    #[test]
    fn the_default_policy_hides_gps_serials_and_software() {
        let visible = visible_metadata(&sample(), &MetadataPolicy::default());
        assert_eq!(visible.gps, None);
        assert_eq!(visible.camera_serial, None);
        assert_eq!(visible.lens_serial, None);
        assert_eq!(visible.software, None);

        let output = serde_json::to_string(&visible).unwrap();
        for hidden in [
            "50.9375",
            "6.9603",
            "SERIAL",
            "Photomator",
            "Private Person",
            "saved",
        ] {
            assert!(!output.contains(hidden), "{hidden} leaked into {output}");
        }
    }

    #[test]
    fn each_field_appears_only_when_the_policy_shows_it() {
        let raw = sample();
        let all = visible_metadata(&raw, &MetadataPolicy::showing(MetadataField::ALL));
        assert!(all.gps.is_some() && all.camera_serial.is_some() && all.software.is_some());

        for field in MetadataField::ALL {
            let only = visible_metadata(&raw, &MetadataPolicy::showing([field]));
            let present = [
                (MetadataField::Camera, only.camera.is_some()),
                (MetadataField::Lens, only.lens.is_some()),
                (MetadataField::Aperture, only.aperture.is_some()),
                (MetadataField::Shutter, only.exposure_seconds.is_some()),
                (MetadataField::Iso, only.iso.is_some()),
                (MetadataField::FocalLength, only.focal_length_mm.is_some()),
                (MetadataField::GpsPosition, only.gps.is_some()),
                (MetadataField::SerialNumbers, only.camera_serial.is_some()),
                (MetadataField::SerialNumbers, only.lens_serial.is_some()),
                (MetadataField::Software, only.software.is_some()),
            ];
            for (f, is_present) in present {
                assert_eq!(is_present, f == field, "policy {field:?}, field {f:?}");
            }
        }
        assert_eq!(
            visible_metadata(&raw, &MetadataPolicy::nothing()),
            VisibleMetadata::default()
        );
    }

    #[test]
    fn policies_are_stored_as_field_names() {
        let policy = MetadataPolicy::showing([MetadataField::GpsPosition, MetadataField::Camera]);
        let json = serde_json::to_value(&policy).unwrap();
        assert_eq!(json, json!(["camera", "gps_position"]));
        let back: MetadataPolicy = serde_json::from_value(json).unwrap();
        assert_eq!(back, policy);
        for field in MetadataField::ALL {
            assert_eq!(MetadataField::parse(field.as_str()), Some(field));
            assert_eq!(serde_json::to_value(field).unwrap(), field.as_str());
        }
    }

    #[test]
    fn unknown_field_names_show_nothing() {
        let policy: MetadataPolicy =
            serde_json::from_value(json!(["camera", "owner_name", "GPS"])).unwrap();
        assert_eq!(policy, MetadataPolicy::showing([MetadataField::Camera]));
    }

    #[test]
    fn only_gps_and_serial_numbers_are_sensitive() {
        let sensitive: Vec<MetadataField> = MetadataField::ALL
            .into_iter()
            .filter(|f| f.is_sensitive())
            .collect();
        assert_eq!(
            sensitive,
            [MetadataField::GpsPosition, MetadataField::SerialNumbers]
        );
        let default = MetadataPolicy::default();
        assert!(sensitive.iter().all(|f| !default.shows(*f)));
    }

    #[test]
    fn the_nearest_policy_on_the_path_applies() {
        let site = MetadataPolicy::default();
        let parent = MetadataPolicy::showing([MetadataField::GpsPosition]);
        let child = MetadataPolicy::nothing();
        // Child, parent, grandparent.
        assert_eq!(policy_on_path([None, None, None], &site), &site);
        assert_eq!(policy_on_path([None, Some(&parent), None], &site), &parent);
        assert_eq!(policy_on_path([Some(&child), Some(&parent)], &site), &child);
        // A child may show more than its parent.
        assert_eq!(
            policy_on_path([Some(&parent), Some(&child)], &site),
            &parent
        );
    }

    #[test]
    fn make_and_model_are_combined_without_repeating_the_make() {
        let raw = json!({ "EXIF:Make": "Apple", "EXIF:Model": "iPhone 17 Pro" });
        let visible = visible_metadata(&raw, &MetadataPolicy::default());
        assert_eq!(visible.camera.as_deref(), Some("Apple iPhone 17 Pro"));
    }

    #[test]
    fn a_partial_gps_position_is_not_shown() {
        let raw = json!({ "Composite:GPSLatitude": 50.9 });
        let visible =
            visible_metadata(&raw, &MetadataPolicy::showing([MetadataField::GpsPosition]));
        assert_eq!(visible.gps, None);
    }

    #[test]
    fn unexpected_values_are_ignored() {
        let raw = json!({ "EXIF:FNumber": "f/2.8", "EXIF:ISO": -5, "EXIF:Make": {"x": 1} });
        let visible = visible_metadata(&raw, &MetadataPolicy::default());
        assert_eq!(visible.aperture, None);
        assert_eq!(visible.iso, None);
        assert_eq!(visible.camera, None);
    }

    #[test]
    fn lens_names_are_normalized() {
        let a = normalize_lens("RF70-200mm F2.8 L IS USM Z");
        let b = normalize_lens("RF 70-200mm F2.8L IS USM Z");
        assert_eq!(a, b);
        assert_eq!(a, "RF 70-200mm F2.8L IS USM Z");
        assert_eq!(
            normalize_lens("EF24-70mm f/2.8L II USM"),
            "EF 24-70mm f/2.8L II USM"
        );
        assert_eq!(
            normalize_lens("FE 24-70mm F2.8 GM II"),
            "FE 24-70mm F2.8 GM II"
        );
        assert_eq!(
            normalize_lens("iPhone 17 Pro back triple camera 6.765mm f/1.78"),
            "iPhone 17 Pro back triple camera 6.765mm f/1.78"
        );
        assert_eq!(
            normalize_lens("  XF16-55mmF2.8 R  LM WR "),
            "XF 16-55mmF2.8 R LM WR"
        );
    }

    #[test]
    fn serial_numbers_are_found_in_every_group() {
        let raw =
            json!({ "XMP:LensSerialNumber": "L-1", "MakerNotes:InternalSerialNumber": "C-2" });
        let n = normalize(&raw);
        assert_eq!(n.lens_serial.as_deref(), Some("L-1"));
        assert_eq!(n.camera_serial.as_deref(), Some("C-2"));
        let exif_first = json!({ "MakerNotes:SerialNumber": "M", "EXIF:SerialNumber": "E" });
        assert_eq!(normalize(&exif_first).camera_serial.as_deref(), Some("E"));
    }

    #[test]
    fn normalized_fields_from_a_phone_and_an_editor() {
        let raw = json!({
            "File:ImageWidth": 5712, "File:ImageHeight": 4284, "EXIF:Orientation": 6,
            "EXIF:ISO": 50, "ICC_Profile:ProfileDescription": "Display P3",
            "MakerNotes:HDRHeadroom": 0.99, "XMP:HDRGainMapVersion": "0.2.0.0",
            "MPF:MPImageType": 0, "MPF:NumberOfImages": 2,
            "XMP:Creator": ["Anna Schmidt"], "XMP:Rights": "© 2026 Anna Schmidt",
            "EXIF:DateTimeOriginal": "2026:05:17 14:30:05", "EXIF:SubSecTimeOriginal": "12",
            "EXIF:OffsetTimeOriginal": "+02:00", "XMP:DateCreated": "2026:05:17 14:30:05"
        });
        let n = normalize(&raw);
        assert_eq!(
            (n.width, n.height, n.orientation, n.iso),
            (Some(5712), Some(4284), Some(6), Some(50))
        );
        assert_eq!(n.color_profile.as_deref(), Some("Display P3"));
        assert!(n.hdr_markers.contains(&"MakerNotes:HDRHeadroom".to_owned()));
        assert!(n.hdr_markers.contains(&"MPF:MPImage".to_owned()));
        assert_eq!(n.creator.as_deref(), Some("Anna Schmidt"));
        assert_eq!(n.copyright.as_deref(), Some("© 2026 Anna Schmidt"));
        assert_eq!(n.time.exif_offset.as_deref(), Some("+02:00"));
        assert_eq!(n.time.xmp_created.as_deref(), Some("2026:05:17 14:30:05"));
    }

    #[test]
    fn the_iso_gain_map_announcement_counts_as_hdr_data() {
        let iso = json!({ "JPEG:UniformResourceName": "urn:iso:std:iso:ts:21496:-1" });
        assert_eq!(normalize(&iso).hdr_markers, ["JPEG:UniformResourceName"]);
        let other = json!({ "JPEG:UniformResourceName": "urn:example:other" });
        assert!(normalize(&other).hdr_markers.is_empty());
    }

    #[test]
    fn storage_details_are_removed() {
        let mut raw = json!({
            "SourceFile": "/data/media/3f/9a1c.jpeg", "File:Directory": "/data/media/3f",
            "File:FileName": "9a1c.jpeg", "File:FileModifyDate": "2026:12:03", "File:FilePermissions": 644,
            "File:FileType": "JPEG", "File:ImageWidth": 100, "ExifTool:ExifToolVersion": 13.55,
            "EXIF:Make": "Canon"
        });
        strip_storage_details(raw.as_object_mut().unwrap());
        let keys: Vec<&String> = raw.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["EXIF:Make", "File:FileType", "File:ImageWidth"]);
    }

    #[test]
    fn video_metadata_uses_the_same_fields_and_allowlist() {
        // exiftool's answer for an iPhone video: Apple's QuickTime keys, with
        // the location as GPS composites.
        let raw = json!({
            "QuickTime:Make": "Apple",
            "QuickTime:Model": "iPhone 15 Pro",
            "QuickTime:Software": 18.1,
            "QuickTime:CreationDate": "2026:05:17 14:30:05+02:00",
            "QuickTime:CreateDate": "2026:05:17 12:30:05",
            "QuickTime:GPSCoordinates": "48.137 11.575 520",
            "Composite:GPSLatitude": 48.137,
            "Composite:GPSLongitude": 11.575,
            "QuickTime:ImageWidth": 3840,
            "QuickTime:ImageHeight": 2160,
        });
        let n = normalize(&raw);
        assert_eq!(n.model.as_deref(), Some("iPhone 15 Pro"));
        assert_eq!(n.software.as_deref(), Some("18.1"));
        assert_eq!(n.gps.map(|g| g.latitude), Some(48.137));
        assert_eq!(n.width, Some(3840));
        assert_eq!(
            n.time.video_creation_local.as_deref(),
            Some("2026:05:17 14:30:05+02:00")
        );

        let shown = visible_metadata(&raw, &MetadataPolicy::default());
        assert_eq!(shown.camera.as_deref(), Some("Apple iPhone 15 Pro"));
        assert_eq!(shown.gps, None, "location hidden by default");
        assert_eq!(shown.software, None);
    }
}
