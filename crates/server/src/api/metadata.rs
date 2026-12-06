//! Metadata names as the API spells them (#88, #89). The rules live in
//! `leafshutter_core::metadata`; these types only give them a schema.

use leafshutter_core::metadata::removal::Removal;
use leafshutter_core::metadata::{MetadataField, MetadataPolicy};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;

/// A piece of metadata an album can show or hide. `gps_position` and
/// `serial_numbers` are sensitive: they locate people or identify equipment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MetadataFieldName {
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

impl From<MetadataField> for MetadataFieldName {
    fn from(field: MetadataField) -> Self {
        match field {
            MetadataField::Camera => Self::Camera,
            MetadataField::Lens => Self::Lens,
            MetadataField::Aperture => Self::Aperture,
            MetadataField::Shutter => Self::Shutter,
            MetadataField::Iso => Self::Iso,
            MetadataField::FocalLength => Self::FocalLength,
            MetadataField::CaptureDate => Self::CaptureDate,
            MetadataField::CaptureTime => Self::CaptureTime,
            MetadataField::GpsPosition => Self::GpsPosition,
            MetadataField::SerialNumbers => Self::SerialNumbers,
            MetadataField::Software => Self::Software,
        }
    }
}

impl From<MetadataFieldName> for MetadataField {
    fn from(name: MetadataFieldName) -> Self {
        match name {
            MetadataFieldName::Camera => Self::Camera,
            MetadataFieldName::Lens => Self::Lens,
            MetadataFieldName::Aperture => Self::Aperture,
            MetadataFieldName::Shutter => Self::Shutter,
            MetadataFieldName::Iso => Self::Iso,
            MetadataFieldName::FocalLength => Self::FocalLength,
            MetadataFieldName::CaptureDate => Self::CaptureDate,
            MetadataFieldName::CaptureTime => Self::CaptureTime,
            MetadataFieldName::GpsPosition => Self::GpsPosition,
            MetadataFieldName::SerialNumbers => Self::SerialNumbers,
            MetadataFieldName::Software => Self::Software,
        }
    }
}

pub fn names(policy: &MetadataPolicy) -> Vec<MetadataFieldName> {
    policy.fields().map(Into::into).collect()
}

pub fn policy(names: &[MetadataFieldName]) -> MetadataPolicy {
    MetadataPolicy::showing(names.iter().copied().map(Into::into))
}

/// A group of fields that can be removed from originals for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemovalGroup {
    /// Every GPS tag; in videos, the location.
    GpsPosition,
    /// Camera, body and lens serial numbers.
    SerialNumbers,
    /// Software, host device and editing history.
    Software,
    /// Everything except camera, lens, exposure, capture time and copyright.
    Everything,
}

impl From<RemovalGroup> for Removal {
    fn from(group: RemovalGroup) -> Self {
        match group {
            RemovalGroup::GpsPosition => Self::GpsPosition,
            RemovalGroup::SerialNumbers => Self::SerialNumbers,
            RemovalGroup::Software => Self::Software,
            RemovalGroup::Everything => Self::Everything,
        }
    }
}

impl From<Removal> for RemovalGroup {
    fn from(removal: Removal) -> Self {
        match removal {
            Removal::GpsPosition => Self::GpsPosition,
            Removal::SerialNumbers => Self::SerialNumbers,
            Removal::Software => Self::Software,
            Removal::Everything => Self::Everything,
        }
    }
}

/// The capture times of an album's date range, as visitors may see them:
/// none without the capture date, and only the day (midnight UTC, which is
/// how pages show the range) without the capture time.
pub fn visible_capture(
    at: Option<OffsetDateTime>,
    policy: &MetadataPolicy,
) -> Option<OffsetDateTime> {
    let at = at.filter(|_| policy.shows(MetadataField::CaptureDate))?;
    if policy.shows(MetadataField::CaptureTime) {
        Some(at)
    } else {
        let utc = at.to_offset(time::UtcOffset::UTC);
        Some(utc.replace_time(time::Time::MIDNIGHT))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_field_has_the_same_name_in_core_and_api() {
        for field in MetadataField::ALL {
            let name = MetadataFieldName::from(field);
            assert_eq!(serde_json::to_value(name).unwrap(), field.as_str());
            assert_eq!(MetadataField::from(name), field);
        }
        for removal in Removal::ALL {
            let group = RemovalGroup::from(removal);
            assert_eq!(
                serde_json::to_value(group).unwrap(),
                serde_json::to_value(removal).unwrap()
            );
        }
    }

    #[test]
    fn date_ranges_follow_the_policy() {
        let at = time::macros::datetime!(2026-05-17 14:30:05 +02:00);
        let all = MetadataPolicy::showing(MetadataField::ALL);
        assert_eq!(visible_capture(Some(at), &all), Some(at));
        let date_only = MetadataPolicy::showing([MetadataField::CaptureDate]);
        assert_eq!(
            visible_capture(Some(at), &date_only),
            Some(time::macros::datetime!(2026-05-17 00:00 UTC))
        );
        assert_eq!(visible_capture(Some(at), &MetadataPolicy::nothing()), None);
    }
}
