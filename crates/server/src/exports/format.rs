//! The JSON files in a data export (#91). The format is documented in
//! `docs/data-export.md` and stable: a later version only adds fields, and a
//! change that removes or renames one raises [`VERSION`]. A future import
//! reads it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// Every JSON file names the format and its version.
pub const FORMAT: &str = "leafshutter-export";
pub const VERSION: u32 = 1;

/// `album.json`: one album and its photos and videos, in their order. The
/// folder for photos without an album has one too, with `album` null.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlbumFile {
    pub format: String,
    pub version: u32,
    pub album: Option<Album>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Album {
    /// The album's ID in its API paths.
    pub id: String,
    /// The album containing it, by ID; null at the top. Its folder is inside
    /// the parent's.
    pub parent: Option<String>,
    pub slug: String,
    pub title: String,
    pub description: String,
    /// The album's own level: `public`, `unlisted` or `private`.
    pub visibility: String,
    /// The level visitors get, after the albums it is in.
    pub effective_visibility: String,
    /// The album has a password. The password itself is never exported.
    pub password: bool,
    /// `YYYY-MM-DD`, when set.
    pub event_date: Option<String>,
    /// IANA time zone for capture times without an offset; null: the site's.
    pub time_zone: Option<String>,
    /// `capture_asc`, `capture_desc` or `manual`; null: the site's default.
    pub sort_order: Option<String>,
    /// `off`, `web` or `full`; null: the site's default.
    pub downloads: Option<String>,
    /// Metadata fields visitors see; null: as the parent album or the site.
    pub metadata_shown: Option<Vec<String>>,
    /// null: the site's default.
    pub search_engines: Option<bool>,
    /// The cover photo or video, by ID; null: the first in the album.
    pub cover: Option<String>,
    /// The category of its photos that have none of their own.
    pub default_category: Option<Category>,
    pub copyright: Copyright,
    /// The call-to-action button; empty when not set.
    pub button_label: String,
    pub button_url: String,
    pub seo_title: String,
    pub seo_description: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copyright {
    pub creator: Option<String>,
    pub notice: Option<String>,
    pub usage_terms: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub slug: String,
    /// Name per UI language.
    pub names: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// The photo's ID in its page address.
    pub id: String,
    /// The original's file name in this folder.
    pub file: String,
    /// `image` or `video`.
    pub kind: String,
    pub title: String,
    pub description: String,
    pub alt_text: String,
    /// The file name it was uploaded with.
    pub original_filename: String,
    /// SHA-256 of the original, in hex.
    pub sha256: String,
    /// Capture time in UTC; null when unknown.
    #[serde(with = "time::serde::rfc3339::option")]
    pub captured_at: Option<OffsetDateTime>,
    /// Offset from UTC at capture, in minutes.
    pub capture_offset_minutes: Option<i16>,
    /// `exif`, `xmp`, `video`, `file_modified` or `manual`.
    pub capture_time_source: Option<String>,
    /// Seconds added to the capture time by hand.
    pub capture_shift_seconds: i32,
    /// Tag names, automatic camera and lens tags included.
    pub tags: Vec<String>,
    /// The category it is in, its own or its album's.
    pub category: Option<Category>,
    /// `own`: chosen for this photo; `none`: no category, whatever the
    /// album's; `album`: the album's default.
    pub category_choice: String,
    /// Hidden from visitors after a removal request.
    pub hidden: bool,
    pub copyright: Copyright,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// `account.json`: the account and what it did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountFile {
    pub format: String,
    pub version: u32,
    #[serde(with = "time::serde::rfc3339")]
    pub exported_at: OffsetDateTime,
    pub account: Account,
    /// The profile picture's file name next to this file, if there is one.
    pub avatar: Option<String>,
    pub sessions: Vec<Session>,
    pub api_tokens: Vec<ApiToken>,
    pub second_factors: SecondFactors,
    /// Private albums of this user shared with others.
    pub shares_given: Vec<Share>,
    /// Private albums of others shared with this user.
    pub shares_received: Vec<Share>,
    /// Requests to remove one of this user's photos. The visitor's name,
    /// contact and message are left out: they are another person's data.
    pub removal_requests: Vec<RemovalRequest>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub username: String,
    pub display_name: String,
    pub email: String,
    /// `owner`, `admin`, `editor` or `viewer`.
    pub role: String,
    pub bio: String,
    /// The first web address in `links`, for readers of the first version
    /// of the format, which had only one website.
    pub website: Option<String>,
    /// The profile's links, in order.
    pub links: Vec<crate::links::ProfileLink>,
    pub deactivated: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_seen_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Browser and system, as the browser named them.
    pub user_agent: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub last_used_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiToken {
    pub name: String,
    /// The token's first characters; the token itself is never stored.
    pub hint: String,
    pub scopes: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
}

/// Which second factors the account has, without any secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecondFactors {
    /// When the authenticator app was confirmed; null without one.
    #[serde(with = "time::serde::rfc3339::option")]
    pub authenticator_app: Option<OffsetDateTime>,
    pub passkeys: Vec<Passkey>,
    pub recovery_codes_left: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Passkey {
    pub name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Share {
    /// The album, by ID, and its title.
    pub album: String,
    pub album_title: String,
    /// The other person: who it is shared with, or whose album it is.
    pub username: String,
    /// `viewer` or `editor`.
    pub role: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemovalRequest {
    /// The photo, by ID; null once it was deleted.
    pub photo: Option<String>,
    pub album: Option<String>,
    /// `open`, `deleted`, `hidden` or `dismissed`.
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub closed_at: Option<OffsetDateTime>,
}
