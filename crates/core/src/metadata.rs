//! Which photo metadata visitors see. See `docs/privacy-security.md#metadata`.
//!
//! Leafshutter keeps everything it extracts on upload, privately. What leaves
//! the server is decided by an allowlist, [`MetadataPolicy`]. The only way to
//! turn stored metadata into something that can be shown is
//! [`visible_metadata`], so a field the policy hides can't reach a response by
//! accident.
//!
//! Stored metadata is the JSON object written by `exiftool -json -n -G`: keys
//! are `Group:Tag`, numbers are plain numbers.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

/// A piece of metadata the site can show or hide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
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
}

/// The allowlist: the fields visitors see.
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

    pub fn shows(&self, field: MetadataField) -> bool {
        self.shown.contains(&field)
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct GpsPosition {
    pub latitude: f64,
    pub longitude: f64,
}

// exiftool keys to look for, in order of preference.
const MAKE: &[&str] = &["EXIF:Make", "QuickTime:Make"];
const MODEL: &[&str] = &["EXIF:Model", "QuickTime:Model"];
const LENS: &[&str] = &[
    "EXIF:LensModel",
    "XMP:LensModel",
    "XMP:Lens",
    "Composite:LensID",
];
const APERTURE: &[&str] = &["EXIF:FNumber", "Composite:Aperture"];
const EXPOSURE: &[&str] = &["EXIF:ExposureTime", "Composite:ShutterSpeed"];
const ISO: &[&str] = &["EXIF:ISO"];
const FOCAL_LENGTH: &[&str] = &["EXIF:FocalLength"];
const LATITUDE: &[&str] = &["Composite:GPSLatitude", "EXIF:GPSLatitude"];
const LONGITUDE: &[&str] = &["Composite:GPSLongitude", "EXIF:GPSLongitude"];
const CAMERA_SERIAL: &[&str] = &["EXIF:SerialNumber", "MakerNotes:SerialNumber"];
const LENS_SERIAL: &[&str] = &["EXIF:LensSerialNumber", "MakerNotes:LensSerialNumber"];
const SOFTWARE: &[&str] = &["EXIF:Software", "XMP:CreatorTool"];

fn first<'a>(raw: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|key| raw.get(key))
}

fn text(raw: &Value, keys: &[&str]) -> Option<String> {
    let value = first(raw, keys)?;
    let text = match value {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

fn number(raw: &Value, keys: &[&str]) -> Option<f64> {
    first(raw, keys)?.as_f64().filter(|n| n.is_finite())
}

fn camera(raw: &Value) -> Option<String> {
    let make = text(raw, MAKE);
    let model = text(raw, MODEL);
    match (make, model) {
        // Many models already start with the make: "Canon EOS R7".
        (Some(make), Some(model)) if model.to_lowercase().starts_with(&make.to_lowercase()) => {
            Some(model)
        }
        (Some(make), Some(model)) => Some(format!("{make} {model}")),
        (make, model) => make.or(model),
    }
}

/// Builds the metadata visitors may see from the stored metadata.
///
/// This is the only function that reads stored metadata for display, API
/// responses, tags, search and link previews.
pub fn visible_metadata(raw: &Value, policy: &MetadataPolicy) -> VisibleMetadata {
    use MetadataField::*;
    let shows = |field| policy.shows(field);

    VisibleMetadata {
        camera: shows(Camera).then(|| camera(raw)).flatten(),
        lens: shows(Lens).then(|| text(raw, LENS)).flatten(),
        aperture: shows(Aperture).then(|| number(raw, APERTURE)).flatten(),
        exposure_seconds: shows(Shutter).then(|| number(raw, EXPOSURE)).flatten(),
        iso: shows(Iso)
            .then(|| first(raw, ISO).and_then(Value::as_u64))
            .flatten()
            .and_then(|iso| u32::try_from(iso).ok()),
        focal_length_mm: shows(FocalLength)
            .then(|| number(raw, FOCAL_LENGTH))
            .flatten(),
        gps: shows(GpsPosition)
            .then(|| {
                Some(self::GpsPosition {
                    latitude: number(raw, LATITUDE)?,
                    longitude: number(raw, LONGITUDE)?,
                })
            })
            .flatten(),
        camera_serial: shows(SerialNumbers)
            .then(|| text(raw, CAMERA_SERIAL))
            .flatten(),
        lens_serial: shows(SerialNumbers)
            .then(|| text(raw, LENS_SERIAL))
            .flatten(),
        software: shows(Software).then(|| text(raw, SOFTWARE)).flatten(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sample() -> Value {
        json!({
            "EXIF:Make": "Canon",
            "EXIF:Model": "Canon EOS R7",
            "EXIF:LensModel": "RF70-200mm F2.8 L IS USM Z",
            "EXIF:FNumber": 2.8,
            "EXIF:ExposureTime": 0.004,
            "EXIF:ISO": 400,
            "EXIF:FocalLength": 135.0,
            "Composite:GPSLatitude": 50.9375,
            "Composite:GPSLongitude": 6.9603,
            "EXIF:SerialNumber": "SERIAL-CAMERA-123",
            "EXIF:LensSerialNumber": "SERIAL-LENS-456",
            "EXIF:Software": "Photomator 3.4.11",
            "MakerNotes:OwnerName": "Private Person",
            "XMP:HistoryAction": "saved"
        })
    }

    #[test]
    fn the_default_policy_shows_camera_and_exposure() {
        let visible = visible_metadata(&sample(), &MetadataPolicy::default());
        assert_eq!(visible.camera.as_deref(), Some("Canon EOS R7"));
        assert_eq!(visible.lens.as_deref(), Some("RF70-200mm F2.8 L IS USM Z"));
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
        let raw = json!({ "EXIF:FNumber": "f/2.8", "EXIF:ISO": -5, "EXIF:Make": ["x"] });
        let visible = visible_metadata(&raw, &MetadataPolicy::default());
        assert_eq!(visible.aperture, None);
        assert_eq!(visible.iso, None);
        assert_eq!(visible.camera, None);
    }
}
