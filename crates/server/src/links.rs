//! Links to other places: the icons a link in the header, the footer or on
//! a profile can show, and a profile's links. The icons are a fixed set of
//! general icons and the logos of platforms photographers use; the web app
//! draws them, the server only checks that a link names one.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// An icon for a link. `website`, `email`, `shop` and `feed` are general
/// icons; the others are platform logos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum LinkIcon {
    Website,
    Email,
    Shop,
    Feed,
    Instagram,
    Mastodon,
    Pixelfed,
    Bluesky,
    Threads,
    Flickr,
    #[serde(rename = "500px")]
    FiveHundredPx,
    Glass,
    Unsplash,
    Vsco,
    Behance,
    Youtube,
    Vimeo,
    Tiktok,
    Facebook,
    X,
    Pinterest,
    Tumblr,
    Github,
    Patreon,
    Kofi,
}

/// A link on a profile: a website, a social profile or an email address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ProfileLink {
    /// An `https://` or `http://` address, or `mailto:` and an email address.
    pub url: String,
    /// Up to 60 characters. Empty shows the address. Icon-only links use it
    /// as their accessible name and tooltip.
    #[serde(default)]
    pub label: String,
    /// The icon shown before the label; none when absent.
    #[serde(default)]
    pub icon: Option<LinkIcon>,
    /// Show only the icon. Needs an icon.
    #[serde(default)]
    pub icon_only: bool,
}

#[cfg(test)]
mod tests {
    use super::LinkIcon;

    #[test]
    fn icons_have_stable_names() {
        let names = serde_json::to_value([
            LinkIcon::Website,
            LinkIcon::FiveHundredPx,
            LinkIcon::Kofi,
            LinkIcon::X,
        ])
        .unwrap();
        assert_eq!(names, serde_json::json!(["website", "500px", "kofi", "x"]));
        assert!(serde_json::from_str::<LinkIcon>("\"linkedin\"").is_err());
    }
}
