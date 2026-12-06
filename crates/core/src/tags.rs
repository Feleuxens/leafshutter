//! Tags (#99): what's in a photo, added by editors, and the camera and lens,
//! added automatically.
//!
//! Automatic tags come from the filtered view model
//! ([`crate::metadata::visible_metadata`] with a policy that shows only
//! camera and lens), never from raw metadata, so their names are exactly
//! what the photo view would show. Visitors see an automatic tag only where
//! the album's metadata policy shows its field: a camera tag needs
//! [`MetadataField::Camera`], a lens tag [`MetadataField::Lens`]. The
//! database stores a tag's kind under the field's name, so SQL can check
//! the policy list with `policy ? kind`.

use crate::metadata::{MetadataField, MetadataPolicy, VisibleMetadata};

/// Where a tag comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TagKind {
    /// Added by an editor.
    Manual,
    /// The camera, from the metadata.
    Camera,
    /// The lens, from the metadata.
    Lens,
}

impl TagKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Camera => "camera",
            Self::Lens => "lens",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "manual" => Some(Self::Manual),
            "camera" => Some(Self::Camera),
            "lens" => Some(Self::Lens),
            _ => None,
        }
    }

    /// The metadata field an automatic tag reveals; `None` for manual tags.
    pub fn field(self) -> Option<MetadataField> {
        match self {
            Self::Manual => None,
            Self::Camera => Some(MetadataField::Camera),
            Self::Lens => Some(MetadataField::Lens),
        }
    }
}

/// Whether visitors of an album with `policy` see a tag of `kind`.
/// `automatic` is the instance setting for automatic tags.
pub fn tag_visible(kind: TagKind, policy: &MetadataPolicy, automatic: bool) -> bool {
    match kind.field() {
        None => true,
        Some(field) => automatic && policy.shows(field),
    }
}

/// The policy automatic tags are made with: camera and lens, nothing else.
pub fn automatic_tag_policy() -> MetadataPolicy {
    MetadataPolicy::showing([MetadataField::Camera, MetadataField::Lens])
}

/// The automatic tags of a photo, from its view model made with
/// [`automatic_tag_policy`].
pub fn automatic_tags(visible: &VisibleMetadata) -> Vec<(TagKind, String)> {
    let mut tags = Vec::new();
    if let Some(camera) = visible.camera.as_deref().and_then(|c| clean_name(c).ok()) {
        tags.push((TagKind::Camera, camera));
    }
    if let Some(lens) = visible.lens.as_deref().and_then(|l| clean_name(l).ok()) {
        tags.push((TagKind::Lens, lens));
    }
    tags
}

/// The longest tag name.
pub const MAX_NAME: usize = 100;

/// A tag name as typed: trimmed, with runs of spaces made one, without
/// control characters, 1 to [`MAX_NAME`] characters.
pub fn clean_name(input: &str) -> Result<String, &'static str> {
    if input.chars().any(char::is_control) {
        return Err("remove line breaks and control characters");
    }
    let name = input.split_whitespace().collect::<Vec<_>>().join(" ");
    match name.chars().count() {
        0 => Err("enter a name"),
        n if n > MAX_NAME => Err("use at most 100 characters"),
        _ => Ok(name),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::metadata::visible_metadata;

    #[test]
    fn kinds_carry_the_name_of_their_field() {
        for kind in [TagKind::Camera, TagKind::Lens] {
            assert_eq!(kind.field().unwrap().as_str(), kind.as_str());
            assert_eq!(TagKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(TagKind::parse("manual"), Some(TagKind::Manual));
        assert_eq!(TagKind::parse("gps_position"), None);
    }

    #[test]
    fn automatic_tags_follow_the_policy_and_the_setting() {
        let camera_only = MetadataPolicy::showing([MetadataField::Camera]);
        assert!(tag_visible(TagKind::Camera, &camera_only, true));
        assert!(!tag_visible(TagKind::Lens, &camera_only, true));
        assert!(!tag_visible(TagKind::Camera, &camera_only, false));
        assert!(tag_visible(
            TagKind::Manual,
            &MetadataPolicy::nothing(),
            false
        ));
    }

    #[test]
    fn automatic_tags_come_from_the_view_model() {
        let raw = json!({
            "EXIF:Make": "Canon", "EXIF:Model": "Canon EOS R7",
            "EXIF:LensModel": "RF70-200mm F2.8 L IS USM Z",
            "EXIF:SerialNumber": "123", "Composite:GPSLatitude": 1.0,
            "Composite:GPSLongitude": 2.0
        });
        let visible = visible_metadata(&raw, &automatic_tag_policy());
        assert_eq!(visible.gps, None, "nothing else is read");
        assert_eq!(
            automatic_tags(&visible),
            [
                (TagKind::Camera, "Canon EOS R7".to_owned()),
                (TagKind::Lens, "RF 70-200mm F2.8L IS USM Z".to_owned())
            ]
        );
        assert!(automatic_tags(&VisibleMetadata::default()).is_empty());
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Long   jump "), Ok("Long jump".to_owned()));
        assert!(clean_name("   ").is_err());
        assert!(clean_name("a\nb").is_err());
        assert!(clean_name(&"x".repeat(101)).is_err());
        assert_eq!(clean_name(&"ä".repeat(100)).unwrap().chars().count(), 100);
    }
}
