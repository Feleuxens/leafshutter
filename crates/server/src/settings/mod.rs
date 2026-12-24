//! Settings an admin edits, stored in the database.
//!
//! Every setting is defined in code with a type, a default and a check. A
//! setting that was never saved returns its default. Secret settings (SMTP
//! password, storage keys) are encrypted with `LEAFSHUTTER_SECRET_KEY`, and
//! their values never leave the server: listings report only whether one is
//! set.
//!
//! Infrastructure settings (database, paths, keys, trusted proxies, listen
//! addresses) are environment variables, not defined here, so they can't be
//! changed through the API.

use std::fmt;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::PgPool;
use sqlx::types::Json;
use uuid::Uuid;

pub mod cipher;

use cipher::{Cipher, CipherError, Sealed};

/// A setting with a plain value.
pub struct Setting<T: 'static> {
    pub key: &'static str,
    pub description: &'static str,
    pub default: fn() -> T,
    pub check: fn(&T) -> Result<(), String>,
}

/// A setting whose value is encrypted at rest and never returned by the API.
pub struct SecretSetting {
    pub key: &'static str,
    pub description: &'static str,
    pub check: fn(&str) -> Result<(), String>,
}

/// What the store and the admin API need to know about any setting.
pub trait Definition: Sync {
    fn key(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn is_secret(&self) -> bool;
    /// The default as JSON; `None` for secrets, which have no default.
    fn default_json(&self) -> Option<Value>;
    /// Checks a value coming from the API.
    fn check_json(&self, value: &Value) -> Result<(), String>;
}

impl<T> Definition for Setting<T>
where
    T: Serialize + DeserializeOwned + Sync,
{
    fn key(&self) -> &'static str {
        self.key
    }
    fn description(&self) -> &'static str {
        self.description
    }
    fn is_secret(&self) -> bool {
        false
    }
    fn default_json(&self) -> Option<Value> {
        Some(serde_json::to_value((self.default)()).expect("defaults serialize"))
    }
    fn check_json(&self, value: &Value) -> Result<(), String> {
        let typed: T = serde_json::from_value(value.clone())
            .map_err(|_| "this value has the wrong type".to_owned())?;
        (self.check)(&typed)
    }
}

impl Definition for SecretSetting {
    fn key(&self) -> &'static str {
        self.key
    }
    fn description(&self) -> &'static str {
        self.description
    }
    fn is_secret(&self) -> bool {
        true
    }
    fn default_json(&self) -> Option<Value> {
        None
    }
    fn check_json(&self, value: &Value) -> Result<(), String> {
        let text = value.as_str().ok_or("this value must be text")?;
        (self.check)(text)
    }
}

fn whole_number_between(min: u32, max: u32, value: u32) -> Result<(), String> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(format!("must be between {min} and {max}"))
    }
}

/// A signed-in session ends after this long without a request.
pub const SESSION_IDLE_MINUTES: Setting<u32> = Setting {
    key: "sessions.idle_timeout_minutes",
    description: "Minutes without activity after which a user is signed out",
    default: || 7 * 24 * 60,
    check: |&v| whole_number_between(5, 365 * 24 * 60, v),
};

/// A signed-in session ends this long after sign-in, active or not.
pub const SESSION_LIFETIME_DAYS: Setting<u32> = Setting {
    key: "sessions.lifetime_days",
    description: "Days after sign-in after which a user must sign in again",
    default: || 30,
    check: |&v| whole_number_between(1, 365, v),
};

/// The largest image file accepted for upload.
pub const MAX_IMAGE_MEGABYTES: Setting<u32> = Setting {
    key: "uploads.max_image_megabytes",
    description: "Largest image file accepted for upload, in megabytes",
    default: || 200,
    check: |&v| whole_number_between(1, 10_000, v),
};

/// The largest video file accepted for upload.
pub const MAX_VIDEO_MEGABYTES: Setting<u32> = Setting {
    key: "uploads.max_video_megabytes",
    description: "Largest video file accepted for upload, in megabytes",
    default: || 10_240,
    check: |&v| whole_number_between(1, 1_000_000, v),
};

/// The longest video accepted, checked before encoding.
pub const MAX_VIDEO_MINUTES: Setting<u32> = Setting {
    key: "uploads.max_video_minutes",
    description: "Longest video accepted, in minutes, checked before encoding",
    default: || 15,
    check: |&v| whole_number_between(1, 600, v),
};

/// The renditions videos are encoded to, by name.
pub const RENDITIONS: [&str; 3] = ["720", "1080", "2160"];

/// The highest video bitrate of each rendition, in kbit/s. Encoding aims for
/// a constant quality and stays below this; HLS players see the peak each
/// rendition actually reached.
pub const VIDEO_BITRATES: Setting<std::collections::BTreeMap<String, u32>> = Setting {
    key: "media.video_bitrates_kbps",
    description: "Highest video bitrate per rendition in kbit/s, for example {\"720\": 3500, \"1080\": 7000, \"2160\": 16000}",
    default: || {
        [("720", 3500), ("1080", 7000), ("2160", 16000)]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect()
    },
    check: |rates| {
        for (name, &kbps) in rates {
            if !RENDITIONS.contains(&name.as_str()) {
                return Err(format!(
                    "{name:?} is not a rendition; use 720, 1080 or 2160"
                ));
            }
            whole_number_between(300, 100_000, kbps).map_err(|m| format!("{name}: {m}"))?;
        }
        Ok(())
    },
};

/// The largest video accepted: its long edge in pixels (3840 is 4K UHD).
pub const MAX_VIDEO_LONG_EDGE: Setting<u32> = Setting {
    key: "uploads.max_video_long_edge",
    description: "Largest video accepted: pixels on its long edge (3840 is 4K, 7680 is 8K)",
    default: || 4096,
    check: |&v| whole_number_between(320, 16_384, v),
};

/// The time zone for capture times when neither the file, the upload nor the
/// album names one.
pub const SITE_TIME_ZONE: Setting<String> = Setting {
    key: "site.time_zone",
    description: "Time zone for capture times without one (IANA name, such as Europe/Berlin)",
    default: || "UTC".to_owned(),
    check: |zone| {
        if leafshutter_core::capture::is_time_zone(zone) {
            Ok(())
        } else {
            Err(format!(
                "{zone:?} is not a time zone name like Europe/Berlin"
            ))
        }
    },
};

/// How long deleted albums and photos stay in the trash.
pub const TRASH_RETENTION_DAYS: Setting<u32> = Setting {
    key: "trash.retention_days",
    description: "Days deleted albums and photos stay in the trash before they are deleted for good",
    default: || 30,
    check: |&v| whole_number_between(1, 365, v),
};

/// Whether admin and owner accounts need a second factor (#19). Those
/// without one add it at their next sign-in, before they get a session.
pub const REQUIRE_SECOND_FACTOR: Setting<bool> = Setting {
    key: "auth.require_second_factor",
    description: "Admin and owner accounts need a passkey or an authenticator app; those without one add it at their next sign-in (true or false)",
    default: || false,
    check: |_| Ok(()),
};

/// Days a closed removal request is kept before it is deleted (#90).
pub const REMOVAL_RETENTION_DAYS: Setting<u32> = Setting {
    key: "removal_requests.retention_days",
    description: "Days a closed removal request is kept before it is deleted; open requests stay",
    default: || 90,
    check: |&v| whole_number_between(1, 3650, v),
};

/// Whether album owners see and handle removal requests for photos in their
/// own albums, besides admins, and get the email about them.
pub const REMOVAL_ALBUM_OWNERS: Setting<bool> = Setting {
    key: "removal_requests.album_owners",
    description: "Album owners also see and handle removal requests for photos in their own albums, and get the email (true or false)",
    default: || false,
    check: |_| Ok(()),
};

/// Sizes of the derivatives, as pixels on the long edge.
pub const DERIVATIVE_SIZES: Setting<Vec<u32>> = Setting {
    key: "media.derivative_sizes",
    description: "Sizes of the web versions of each photo, in pixels on the long edge",
    default: || vec![400, 800, 1600, 2400, 3200],
    check: |sizes| {
        if sizes.is_empty() || sizes.len() > 10 {
            return Err("list 1 to 10 sizes".into());
        }
        if sizes.iter().any(|&s| !(64..=8192).contains(&s)) {
            return Err("each size must be between 64 and 8192 pixels".into());
        }
        Ok(())
    },
};

/// Photos with a longer edge than this get a full-resolution derivative,
/// loaded in the photo view only on request (#112). 0: larger than the
/// largest derivative size.
pub const FULL_RESOLUTION_FROM: Setting<u32> = Setting {
    key: "media.full_resolution_from",
    description: "Photos larger than this many pixels on the long edge can be loaded in full resolution in albums that allow full-resolution downloads; 0 for larger than the largest web size",
    default: || 0,
    check: |&v| {
        if v == 0 {
            Ok(())
        } else {
            whole_number_between(64, 100_000, v)
        }
    },
};

/// Formats of the derivatives, each in every size.
pub const DERIVATIVE_FORMATS: Setting<Vec<String>> = Setting {
    key: "media.derivative_formats",
    description: "Formats of the web versions: avif, webp and jpeg (jpeg is always made as fallback)",
    default: || vec!["avif".into(), "webp".into(), "jpeg".into()],
    check: |formats| {
        if formats
            .iter()
            .all(|f| matches!(f.as_str(), "avif" | "webp" | "jpeg"))
            && !formats.is_empty()
        {
            Ok(())
        } else {
            Err("use avif, webp and jpeg only".into())
        }
    },
};

/// Encoder quality per format, 1–100.
pub const QUALITY_AVIF: Setting<u32> = Setting {
    key: "media.quality_avif",
    description: "AVIF quality, 1 to 100",
    default: || 55,
    check: |&v| whole_number_between(1, 100, v),
};

pub const QUALITY_WEBP: Setting<u32> = Setting {
    key: "media.quality_webp",
    description: "WebP quality, 1 to 100",
    default: || 80,
    check: |&v| whole_number_between(1, 100, v),
};

pub const QUALITY_JPEG: Setting<u32> = Setting {
    key: "media.quality_jpeg",
    description: "JPEG quality, 1 to 100",
    default: || 82,
    check: |&v| whole_number_between(1, 100, v),
};

/// Maintenance mode (#106): visitors get a maintenance page with status 503
/// instead of the site, while signed-in users go on working. `leafshutter
/// maintenance on|off` switches it from the command line too.
pub const MAINTENANCE: Setting<bool> = Setting {
    key: "site.maintenance",
    description: "Show visitors a maintenance page instead of the site (true or false)",
    default: || false,
    check: |_| Ok(()),
};

/// The maintenance page's message per language; empty for the standard text.
pub const MAINTENANCE_MESSAGE: Setting<std::collections::BTreeMap<String, String>> = Setting {
    key: "site.maintenance_message",
    description: "The maintenance page's message per language, for example {\"en\": \"Back tonight\"}",
    default: std::collections::BTreeMap::new,
    check: |messages| {
        for (language, text) in messages {
            if !LANGUAGES.contains(&language.as_str()) {
                return Err(format!("{language} is not a language the site has"));
            }
            text_up_to(1000, text)?;
        }
        Ok(())
    },
};

/// The daily check for new releases (#105). Off until an admin turns it on:
/// it is the one request the instance sends on its own to a third party.
pub const UPDATE_CHECK: Setting<bool> = Setting {
    key: "updates.check",
    description: "Ask api.github.com once a day whether a newer Leafshutter release exists (true or false)",
    default: || false,
    check: |_| Ok(()),
};

/// Whether HDR photos are delivered with their gain maps, and HDR videos
/// with their HDR renditions. Off: every visitor gets the SDR versions. The
/// HDR files are kept either way, so switching it back on needs no
/// processing.
pub const HDR_DELIVERY: Setting<bool> = Setting {
    key: "media.hdr_delivery",
    description: "Show HDR photos and videos in HDR on displays that support it (true or false)",
    default: || true,
    check: |_| Ok(()),
};

/// Parallel jobs per kind, for kinds that differ from the built-in number.
/// `LEAFSHUTTER_WORKER_CONCURRENCY`, when set, fixes the kinds it names.
pub const WORKER_CONCURRENCY: Setting<std::collections::BTreeMap<String, u32>> = Setting {
    key: "worker.concurrency",
    description: "Jobs of each kind the worker runs at the same time, for example {\"process_media\": 2}",
    default: std::collections::BTreeMap::new,
    check: |limits| {
        if limits.len() > 20 {
            return Err("name at most 20 kinds".into());
        }
        for (kind, &limit) in limits {
            if kind.is_empty()
                || kind.len() > 40
                || !kind.chars().all(|c| c.is_ascii_lowercase() || c == '_')
            {
                return Err(format!("{kind:?} is not a job kind"));
            }
            whole_number_between(1, 32, limit).map_err(|m| format!("{kind}: {m}"))?;
        }
        Ok(())
    },
};

/// Seconds one tool run (vips, ffmpeg, …) may take. `LEAFSHUTTER_TOOL_TIMEOUT`
/// fixes it when set.
pub const TOOL_TIMEOUT_SECONDS: Setting<u32> = Setting {
    key: "worker.tool_timeout_seconds",
    description: "Seconds one tool run may take before it is stopped",
    default: || 120,
    check: |&v| whole_number_between(10, 7200, v),
};

/// Memory one tool run may use, in MiB. `LEAFSHUTTER_TOOL_MEMORY_MIB` fixes
/// it when set.
pub const TOOL_MEMORY_MIB: Setting<u32> = Setting {
    key: "worker.tool_memory_mib",
    description: "Memory one tool run may use, in MiB (enforced on Linux)",
    default: || 2048,
    check: |&v| whole_number_between(256, 65536, v),
};

/// The video encoder (#50): `software`, or a hardware encoder the worker's
/// container has a device for. `LEAFSHUTTER_VIDEO_ENCODER` fixes it when set.
pub const VIDEO_ENCODER: Setting<String> = Setting {
    key: "worker.video_encoder",
    description: "Video encoder: software, vaapi (Intel and AMD), qsv (Intel Quick Sync) or nvenc (NVIDIA)",
    default: || "software".to_owned(),
    check: |value| {
        crate::media::hardware::Encoder::parse(value)
            .map(|_| ())
            .ok_or_else(|| "use software, vaapi, qsv or nvenc".to_owned())
    },
};

/// The largest image accepted, in megapixels. `LEAFSHUTTER_MAX_PIXELS` (in
/// pixels) fixes it when set.
pub const MAX_MEGAPIXELS: Setting<u32> = Setting {
    key: "worker.max_megapixels",
    description: "Largest image accepted, in megapixels, checked before decoding",
    default: || 200,
    check: |&v| whole_number_between(1, 2000, v),
};

/// The mail server for invites and password resets. Email stays optional:
/// without a host and sender, every feature shows its link instead.
pub const SMTP_HOST: Setting<String> = Setting {
    key: "smtp.host",
    description: "Mail server name, for example smtp.example.com; empty: no email",
    default: String::new,
    check: |host| {
        let host = host.trim();
        if host.len() > 253
            || host
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '/')
        {
            Err("enter a server name like smtp.example.com".into())
        } else {
            Ok(())
        }
    },
};

pub const SMTP_PORT: Setting<u32> = Setting {
    key: "smtp.port",
    description: "Mail server port: usually 587 for STARTTLS, 465 for TLS",
    default: || 587,
    check: |&port| whole_number_between(1, 65535, port),
};

/// `starttls`, `tls` or `none`.
pub const SMTP_ENCRYPTION: Setting<String> = Setting {
    key: "smtp.encryption",
    description: "Connection encryption: starttls, tls or none",
    default: || "starttls".into(),
    check: |value| one_of("encryption", value, &["starttls", "tls", "none"]),
};

pub const SMTP_USERNAME: Setting<String> = Setting {
    key: "smtp.username",
    description: "User name for the mail server; empty: no sign-in",
    default: String::new,
    check: |value| text_up_to(254, value),
};

pub const SMTP_PASSWORD: SecretSetting = SecretSetting {
    key: "smtp.password",
    description: "Password for the mail server; stored encrypted and never shown again",
    check: |value| text_up_to(1000, value),
};

/// The sender, for example `Photos <photos@example.com>`.
pub const SMTP_FROM: Setting<String> = Setting {
    key: "smtp.from",
    description: "Sender address, for example Photos <photos@example.com>",
    default: String::new,
    check: |value| {
        let value = value.trim();
        if value.is_empty() {
            return Ok(());
        }
        let address = value
            .rsplit_once('<')
            .and_then(|(_, rest)| rest.strip_suffix('>'))
            .unwrap_or(value);
        leafshutter_core::accounts::check_email(address)?;
        text_up_to(300, value)
    },
};

/// The metadata visitors see unless an album sets its own list (#88).
/// GPS position and serial numbers are hidden by default.
pub const METADATA_SHOWN: Setting<leafshutter_core::metadata::MetadataPolicy> = Setting {
    key: "privacy.metadata_shown",
    description: "Metadata visitors see unless an album chooses its own: camera, lens, aperture, shutter, iso, focal_length, capture_date, capture_time, gps_position, serial_numbers, software",
    default: leafshutter_core::metadata::MetadataPolicy::default,
    check: |_| Ok(()),
};

/// What the uploader removes from originals unless the photographer changes
/// it for a batch (#89). Nothing by default: originals stay as uploaded.
pub const REMOVE_METADATA_ON_UPLOAD: Setting<Vec<leafshutter_core::metadata::removal::Removal>> =
    Setting {
        key: "privacy.remove_metadata_on_upload",
        description: "Metadata the uploader removes from originals by default: gps_position, serial_numbers, software, everything",
        default: Vec::new,
        check: |_| Ok(()),
    };

/// Camera and lens tags, made from the metadata (#99). Off: visitors see
/// none, wherever the album's metadata policy would allow them.
pub const AUTOMATIC_TAGS: Setting<bool> = Setting {
    key: "tags.automatic",
    description: "Show camera and lens tags made from the metadata (true or false)",
    default: || true,
    check: |_| Ok(()),
};

/// The bot check in front of album pages, photo pages and media (#93).
/// What visitors may download from albums that don't choose for
/// themselves: `off`, `web` or `full`. Read in SQL by `album_downloads`
/// (migration `album_defaults`), whose fallback is this default.
pub const DOWNLOADS_DEFAULT: Setting<String> = Setting {
    key: "downloads.default",
    description: "What visitors may download from albums that don't choose for themselves: off, web or full",
    default: || "off".into(),
    check: |value| one_of("downloads", value, &["off", "web", "full"]),
};

/// Whether "Download all" includes videos, in albums that don't choose for
/// themselves. Read in SQL by `album_archive_videos`.
pub const ARCHIVE_VIDEOS_DEFAULT: Setting<bool> = Setting {
    key: "downloads.archive_videos",
    description: "Include videos when visitors download a whole album, in albums that don't choose for themselves (true or false)",
    default: || true,
    check: |_| Ok(()),
};

/// How albums that don't choose for themselves sort their photos:
/// `capture_asc`, `capture_desc` or `manual`. Read in SQL by
/// `album_sort_order`.
pub const SORT_ORDER_DEFAULT: Setting<String> = Setting {
    key: "albums.sort_order",
    description: "How albums that don't choose for themselves sort their photos: capture_asc, capture_desc or manual",
    default: || "capture_asc".into(),
    check: |value| {
        one_of(
            "sort order",
            value,
            &["capture_asc", "capture_desc", "manual"],
        )
    },
};

/// The largest album archive (#57) the worker builds, in megabytes.
/// Visitors asking for a larger one get a message saying so.
pub const ARCHIVE_MAX_MEGABYTES: Setting<u32> = Setting {
    key: "downloads.archive_max_mb",
    description: "Largest album archive visitors can download, in megabytes",
    default: || 4096,
    check: |&v| whole_number_between(10, 1_000_000, v),
};

/// When downloads that take real work are made (`downloads::ahead`): the
/// full-size JPEG of HEIC photos, the web size of HDR photos and photo
/// originals. `on_request`: when a visitor first asks; `after_upload`: right
/// after processing, and when an album starts offering them; `nightly`:
/// every night at `downloads.prepare_time`. Files not made yet are always
/// made on request.
pub const DOWNLOAD_PREPARATION: Setting<String> = Setting {
    key: "downloads.prepare",
    description: "When downloads that take work are made: on_request, after_upload or nightly",
    default: || "on_request".into(),
    check: |value| {
        one_of(
            "download preparation",
            value,
            &["on_request", "after_upload", "nightly"],
        )
    },
};

/// The time of the nightly run, `HH:MM` in the site's time zone.
pub const DOWNLOAD_PREPARATION_TIME: Setting<String> = Setting {
    key: "downloads.prepare_time",
    description: "Time of day for making downloads every night (HH:MM, in the site's time zone)",
    default: || "03:00".into(),
    check: |value| {
        leafshutter_core::schedule::parse_time_of_day(value)
            .map(|_| ())
            .ok_or_else(|| format!("{value:?} is not a time like 03:00"))
    },
};

/// Hours an album archive is kept after it was last asked for.
pub const ARCHIVE_EXPIRY_HOURS: Setting<u32> = Setting {
    key: "downloads.archive_expiry_hours",
    description: "Hours an album archive is kept after its last download",
    default: || 24,
    check: |&v| whole_number_between(1, 720, v),
};

pub const BOT_CHECK: Setting<bool> = Setting {
    key: "bot_check.enabled",
    description: "Ask browsers for a short proof of work before album pages and larger media (true or false)",
    default: || true,
    check: |_| Ok(()),
};

/// How long a solved check lasts.
pub const BOT_CHECK_HOURS: Setting<u32> = Setting {
    key: "bot_check.hours",
    description: "Hours a solved bot check lasts in a browser",
    default: || 6,
    check: |&v| whole_number_between(1, 720, v),
};

/// Whether search engines may index albums that don't choose (#95).
pub const SEARCH_ENGINES_DEFAULT: Setting<bool> = Setting {
    key: "search_engines.default",
    description: "Let search engines index public albums that don't choose for themselves, and the overview (true or false)",
    default: || false,
    check: |_| Ok(()),
};

pub const SEARCH_ENGINE_GOOGLE: Setting<bool> = Setting {
    key: "search_engines.google",
    description: "Let Google's crawler index the albums that allow search engines (true or false)",
    default: || true,
    check: |_| Ok(()),
};

pub const SEARCH_ENGINE_BING: Setting<bool> = Setting {
    key: "search_engines.bing",
    description: "Let Bing's crawler index the albums that allow search engines (true or false)",
    default: || true,
    check: |_| Ok(()),
};

/// Whether robots.txt keeps AI crawlers out.
pub const BLOCK_AI_CRAWLERS: Setting<bool> = Setting {
    key: "search_engines.block_ai",
    description: "Ask AI crawlers, such as Google-Extended and GPTBot, to stay away in robots.txt (true or false)",
    default: || true,
    check: |_| Ok(()),
};

/// Whether visitors see how often albums and photos were viewed, in albums
/// that don't choose for themselves (#102). Admins always see the counts.
pub const COUNTS_PUBLIC_VIEWS: Setting<bool> = Setting {
    key: "counts.public_views",
    description: "Show visitors how often albums and photos were viewed, in albums that don't choose for themselves (true or false)",
    default: || false,
    check: |_| Ok(()),
};

/// Whether visitors see download counts, in albums that don't choose.
pub const COUNTS_PUBLIC_DOWNLOADS: Setting<bool> = Setting {
    key: "counts.public_downloads",
    description: "Show visitors how often albums and photos were downloaded, in albums that don't choose for themselves (true or false)",
    default: || false,
    check: |_| Ok(()),
};

/// Whether visitors see how often the share button was used, in albums
/// that don't choose.
pub const COUNTS_PUBLIC_SHARES: Setting<bool> = Setting {
    key: "counts.public_shares",
    description: "Show visitors how often albums and photos were shared, in albums that don't choose for themselves (true or false)",
    default: || false,
    check: |_| Ok(()),
};

/// Whether the pages that lead visitors here are counted.
pub const COUNTS_SOURCES: Setting<bool> = Setting {
    key: "counts.sources",
    description: "Count which pages lead visitors here: their address without anything after ? or # (true or false)",
    default: || false,
    check: |_| Ok(()),
};

/// How long the counts of those pages are kept.
pub const COUNTS_SOURCES_MONTHS: Setting<u32> = Setting {
    key: "counts.sources_months",
    description: "Months the counts of pages that lead visitors here are kept; 0 keeps them forever",
    default: || 0,
    check: |&v| whole_number_between(0, 1200, v),
};

/// Request limits per client address (#94).
pub const RATE_LIMITS: Setting<crate::limits::RateLimits> = Setting {
    key: "rate_limits",
    description: "Requests per client address: sign_in_per_15_minutes, search_per_minute, api_per_minute, downloads_per_hour, check_per_minute, album_password_per_15_minutes, removal_requests_per_hour",
    default: crate::limits::RateLimits::default,
    check: crate::limits::RateLimits::check,
};

/// The size of the preview for link previews and search engines.
pub const PREVIEW_SIZE: Setting<u32> = Setting {
    key: "media.preview_size",
    description: "Size of the preview image for link previews and search engines, in pixels on the long edge",
    default: || 800,
    check: |&v| whole_number_between(200, 2400, v),
};

/// The language for visitors whose browser asks for none Leafshutter has.
pub const SITE_LANGUAGE: Setting<String> = Setting {
    key: "site.language",
    description: "Language for visitors whose browser prefers one the site doesn't have: en or de",
    default: || "en".to_owned(),
    check: |language| {
        if matches!(language.as_str(), "en" | "de") {
            Ok(())
        } else {
            Err("use en or de".into())
        }
    },
};

/// Languages the interface has. Per-language settings (intro, link
/// labels) accept these keys; a new language gets its fields automatically.
pub const LANGUAGES: &[&str] = &["en", "de"];

fn text_up_to(max: usize, value: &str) -> Result<(), String> {
    if value.chars().count() > max {
        return Err(format!("use at most {max} characters"));
    }
    if value
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err("remove control characters".into());
    }
    Ok(())
}

/// A link target: an `http(s)` address, or a path on this site.
pub fn check_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    if url.is_empty() {
        return Ok(());
    }
    if url.len() > 2000 {
        return Err("the address is too long".into());
    }
    let lower = url.to_ascii_lowercase();
    let web = lower.starts_with("https://") || lower.starts_with("http://");
    let local = url.starts_with('/') && !url.starts_with("//");
    if !(web || local) || url.chars().any(char::is_whitespace) {
        return Err("use an address starting with https://, or a path starting with /".into());
    }
    Ok(())
}

/// Whether `value` is a web origin as browsers send it in `Origin`:
/// `https://` or `http://`, a lower-case host name or address, an optional
/// port, and nothing after it.
pub fn is_origin(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
    else {
        return false;
    };
    let (host, port) = match rest.rsplit_once(':') {
        // An IPv6 address without a port ends in `]`.
        Some((host, port)) if !port.ends_with(']') => (host, Some(port)),
        _ => (rest, None),
    };
    let host_ok = if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        !inner.is_empty()
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
    } else {
        !host.is_empty()
            && host.len() <= 253
            && !host.starts_with(['.', '-'])
            && !host.ends_with(['.', '-'])
            && host
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
    };
    let port_ok =
        port.is_none_or(|p| !p.is_empty() && p.len() <= 5 && p.parse::<u16>().is_ok_and(|n| n > 0));
    host_ok && port_ok
}

/// Websites whose pages may load the JSON feed of the newest albums with
/// scripts, the embed among them (#107).
pub const FEED_ORIGINS: Setting<Vec<String>> = Setting {
    key: "feeds.allowed_origins",
    description: "Websites that may show your newest albums with the embed or load the JSON feed in the browser, as addresses like https://www.example.com",
    default: Vec::new,
    check: |origins| {
        if origins.len() > 20 {
            return Err("list at most 20 websites".into());
        }
        for origin in origins {
            if !is_origin(origin) {
                return Err(format!(
                    "{origin:?} is not a website address like https://www.example.com (no path, lower case)"
                ));
            }
        }
        Ok(())
    },
};

pub const SITE_NAME: Setting<String> = Setting {
    key: "site.name",
    description: "The site's name, in the header, the browser tab and the footer",
    default: || "Leafshutter".to_owned(),
    check: |name| {
        if name.trim().is_empty() {
            return Err("enter a name".into());
        }
        text_up_to(100, name)
    },
};

pub const SITE_SUBTITLE: Setting<String> = Setting {
    key: "site.subtitle",
    description: "An optional line under the site's name",
    default: String::new,
    check: |text| text_up_to(200, text),
};

pub const COPYRIGHT_NOTICE: Setting<String> = Setting {
    key: "site.copyright_notice",
    description: "Copyright notice for the footer and for photos without their own, for example \"© 2026 Example Studio\"",
    default: String::new,
    check: |text| text_up_to(300, text),
};

pub const COPYRIGHT_URL: Setting<String> = Setting {
    key: "site.copyright_url",
    description: "Where downloaded files point for licensing; empty for the site's address",
    default: String::new,
    check: |url| check_url(url),
};

/// The overview's intro in one language.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
pub struct Intro {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub heading: String,
    /// Plain text with line breaks; addresses become links.
    #[serde(default)]
    pub text: String,
}

pub const SITE_INTRO: Setting<std::collections::BTreeMap<String, Intro>> = Setting {
    key: "site.intro",
    description: "Text above the albums on the start page, per language: label, heading and paragraph",
    default: std::collections::BTreeMap::new,
    check: |intros| {
        for (language, intro) in intros {
            if !LANGUAGES.contains(&language.as_str()) {
                return Err(format!("{language} is not a language the site has"));
            }
            text_up_to(60, &intro.label)?;
            text_up_to(160, &intro.heading)?;
            text_up_to(2000, &intro.text)?;
        }
        Ok(())
    },
};

/// A link in the header or footer, labelled per language.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
pub struct SiteLink {
    /// An `https://` or `http://` address, a path on the site, or a
    /// `mailto:` address.
    pub url: String,
    /// The label per language, for example `{"en": "Blog", "de": "Blog"}`.
    /// Icon-only links use it as their accessible name and tooltip.
    pub labels: std::collections::BTreeMap<String, String>,
    /// The icon shown before the label; none when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<crate::links::LinkIcon>,
    /// Show only the icon, not the label. Needs an icon.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub icon_only: bool,
}

fn check_links(links: &[SiteLink]) -> Result<(), String> {
    if links.len() > 12 {
        return Err("use at most 12 links".into());
    }
    for link in links {
        if link.url.trim().is_empty() {
            return Err("every link needs an address".into());
        }
        if leafshutter_core::links::mail_address(&link.url, 2000).is_none() {
            check_url(&link.url).map_err(|_| {
                String::from(
                    "use an address starting with https://, a path starting with /, or mailto: and an email address",
                )
            })?;
        }
        if link.labels.values().all(|l| l.trim().is_empty()) {
            return Err(format!("the link to {} needs a label", link.url));
        }
        if link.icon_only && link.icon.is_none() {
            return Err(format!(
                "the link to {} shows only its icon, so it needs one",
                link.url
            ));
        }
        for (language, label) in &link.labels {
            if !LANGUAGES.contains(&language.as_str()) {
                return Err(format!("{language} is not a language the site has"));
            }
            text_up_to(60, label)?;
        }
    }
    Ok(())
}

pub const HEADER_LINKS: Setting<Vec<SiteLink>> = Setting {
    key: "site.header_links",
    description: "Links in the header, in order",
    default: Vec::new,
    check: |links| check_links(links),
};

pub const FOOTER_LINKS: Setting<Vec<SiteLink>> = Setting {
    key: "site.footer_links",
    description: "Links in the footer, in order",
    default: Vec::new,
    check: |links| check_links(links),
};

pub const LEGAL_NOTICE_URL: Setting<String> = Setting {
    key: "site.legal_notice_url",
    description: "Address of your legal notice (Impressum); shown in the footer of every page when set",
    default: String::new,
    check: |url| check_url(url),
};

pub const PRIVACY_URL: Setting<String> = Setting {
    key: "site.privacy_url",
    description: "Address of your privacy policy; shown in the footer of every page when set",
    default: String::new,
    check: |url| check_url(url),
};

/// The colour tokens a palette sets, from docs/design.md.
pub const COLOUR_TOKENS: &[&str] = &[
    "bg",
    "surface",
    "surface-2",
    "border",
    "text",
    "text-muted",
    "accent-select",
    "badge-hdr",
    "danger",
];

/// Built-in palettes; `custom` uses [`THEME_CUSTOM_PALETTE`].
pub const PALETTES: &[&str] = &["darkroom", "paper", "slate", "forest", "custom"];

pub const THEME_PALETTE: Setting<String> = Setting {
    key: "theme.palette",
    description: "The colour palette: darkroom, paper, slate, forest or custom",
    default: || "darkroom".to_owned(),
    check: |palette| {
        if PALETTES.contains(&palette.as_str()) {
            Ok(())
        } else {
            Err(format!("use one of: {}", PALETTES.join(", ")))
        }
    },
};

/// A custom palette: `#rrggbb` per colour token, for light and dark mode.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
pub struct CustomPalette {
    pub light: std::collections::BTreeMap<String, String>,
    pub dark: std::collections::BTreeMap<String, String>,
}

pub fn is_hex_colour(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

pub const THEME_CUSTOM_PALETTE: Setting<CustomPalette> = Setting {
    key: "theme.custom_palette",
    description: "Colours of the custom palette, per mode and token, as #rrggbb",
    default: CustomPalette::default,
    check: |palette| {
        for (mode, colours) in [("light", &palette.light), ("dark", &palette.dark)] {
            for (token, value) in colours {
                if !COLOUR_TOKENS.contains(&token.as_str()) {
                    return Err(format!("{token} is not a colour token"));
                }
                if !is_hex_colour(value) {
                    return Err(format!("{mode} {token}: use a colour like #1a2b3c"));
                }
            }
        }
        Ok(())
    },
};

/// The fonts for headings and text: a bundled font's name, or
/// `upload:<id>` for an uploaded one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
pub struct ThemeFonts {
    pub heading: String,
    pub text: String,
}

fn check_font(font: &str) -> Result<(), String> {
    let bundled = !font.is_empty()
        && font.len() <= 40
        && font
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    let uploaded = font
        .strip_prefix("upload:")
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok());
    if bundled || uploaded {
        Ok(())
    } else {
        Err(format!("{font} is not a font"))
    }
}

pub const THEME_FONTS: Setting<ThemeFonts> = Setting {
    key: "theme.fonts",
    description: "Fonts for headings and text",
    default: || ThemeFonts {
        heading: "inter".to_owned(),
        text: "inter".to_owned(),
    },
    check: |fonts| {
        check_font(&fonts.heading)?;
        check_font(&fonts.text)
    },
};

/// How the public pages are laid out. The defaults are the Darkroom design.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct Layout {
    /// The overview's banner: `newest`, `album` (the one in `banner_album`)
    /// or `off`.
    pub banner: String,
    /// Short ID of the album for `banner: album`.
    pub banner_album: Option<String>,
    /// Album titles on tiles: `over` the photo or `below` it.
    pub tile_titles: String,
    /// Space between photos and tiles: `tight` or `airy`.
    pub grid_gap: String,
    /// Photos on album pages: `rows` of equal height (justified) or
    /// `masonry` columns.
    pub photo_layout: String,
    /// More albums and photos: `endless` scrolling or `pages`.
    pub pagination: String,
    /// The category filter on the overview.
    pub category_filter: bool,
    /// The profile circle at the top right, for visitors who aren't logged
    /// in. Logged-in users always see theirs.
    pub profile_menu: bool,
    /// `system` (follow the visitor's setting), `dark` or `light`.
    pub color_mode: String,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            banner: "newest".into(),
            banner_album: None,
            tile_titles: "over".into(),
            grid_gap: "tight".into(),
            photo_layout: "rows".into(),
            pagination: "endless".into(),
            category_filter: true,
            profile_menu: true,
            color_mode: "system".into(),
        }
    }
}

fn one_of(field: &str, value: &str, allowed: &[&str]) -> Result<(), String> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(format!("{field}: use one of {}", allowed.join(", ")))
    }
}

pub const SITE_LAYOUT: Setting<Layout> = Setting {
    key: "site.layout",
    description: "Banner, tile titles, grid gap, photo layout, pagination, category filter, profile circle and colour mode",
    default: Layout::default,
    check: |layout| {
        one_of("banner", &layout.banner, &["newest", "album", "off"])?;
        one_of("tile_titles", &layout.tile_titles, &["over", "below"])?;
        one_of("grid_gap", &layout.grid_gap, &["tight", "airy"])?;
        one_of("photo_layout", &layout.photo_layout, &["rows", "masonry"])?;
        one_of("pagination", &layout.pagination, &["endless", "pages"])?;
        one_of(
            "color_mode",
            &layout.color_mode,
            &["system", "dark", "light"],
        )?;
        match (&*layout.banner, &layout.banner_album) {
            ("album", Some(id)) if leafshutter_core::ids::ShortId::parse(id).is_ok() => Ok(()),
            ("album", _) => Err("choose the album for the banner".into()),
            _ => Ok(()),
        }
    },
};

/// Origins public pages may load from, per kind of resource (#82). Each
/// list adds to the Content Security Policy of public pages only; the
/// admin area never loads anything from other servers.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
#[serde(default)]
pub struct CspSources {
    pub scripts: Vec<String>,
    pub styles: Vec<String>,
    pub images: Vec<String>,
    pub fonts: Vec<String>,
    /// Requests from scripts (`fetch`, analytics beacons).
    pub connections: Vec<String>,
    /// Embedded pages (`<iframe>`).
    pub frames: Vec<String>,
    /// Audio and video.
    pub media: Vec<String>,
}

impl CspSources {
    pub fn lists(&self) -> [(&'static str, &Vec<String>); 7] {
        [
            ("scripts", &self.scripts),
            ("styles", &self.styles),
            ("images", &self.images),
            ("fonts", &self.fonts),
            ("connections", &self.connections),
            ("frames", &self.frames),
            ("media", &self.media),
        ]
    }
}

/// HTML snippets and custom JavaScript for public pages (#82).
#[derive(
    Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
#[serde(default)]
pub struct CustomCode {
    /// HTML at the end of `<head>`, for example a verification tag.
    pub head: String,
    /// HTML at the start of the page, right after `<body>`.
    pub body_start: String,
    /// HTML at the end of the footer.
    pub footer: String,
    /// Custom JavaScript runs, and snippets may contain scripts. Off by
    /// default: a script runs with each visitor's access to the site.
    pub script_enabled: bool,
    /// JavaScript loaded on public pages while `script_enabled` is on.
    pub script: String,
    /// CSS loaded on public pages after the theme's own styles (#81).
    pub css: String,
    /// Other servers snippets and scripts may load from.
    pub sources: CspSources,
}

const MAX_SNIPPET_CHARS: usize = 20_000;
const MAX_SCRIPT_CHARS: usize = 200_000;
const MAX_CSS_CHARS: usize = 200_000;
const MAX_SOURCES: usize = 50;

fn check_custom_code(code: &CustomCode) -> Result<(), String> {
    use leafshutter_core::snippets::{contains_script, csp_source};
    for (name, html) in [
        ("head", &code.head),
        ("body_start", &code.body_start),
        ("footer", &code.footer),
    ] {
        if html.chars().count() > MAX_SNIPPET_CHARS {
            return Err(format!(
                "{name}: use at most {MAX_SNIPPET_CHARS} characters"
            ));
        }
        if !code.script_enabled && contains_script(html) {
            return Err(format!(
                "{name}: this snippet contains a script; turn on custom JavaScript to allow scripts, or remove it"
            ));
        }
    }
    if code.script.chars().count() > MAX_SCRIPT_CHARS {
        return Err(format!("script: use at most {MAX_SCRIPT_CHARS} characters"));
    }
    if code.css.chars().count() > MAX_CSS_CHARS {
        return Err(format!("css: use at most {MAX_CSS_CHARS} characters"));
    }
    for (name, list) in code.sources.lists() {
        if list.len() > MAX_SOURCES {
            return Err(format!("sources.{name}: use at most {MAX_SOURCES} entries"));
        }
        for entry in list {
            let clean = csp_source(entry).map_err(|e| format!("sources.{name}: {e}"))?;
            if clean != *entry {
                return Err(format!(
                    "sources.{name}: write {clean} instead of {entry:?}"
                ));
            }
        }
    }
    Ok(())
}

pub const CUSTOM_CODE: Setting<CustomCode> = Setting {
    key: "site.custom_code",
    description: "HTML snippets for the end of <head>, the start of the page and the footer, custom CSS, custom JavaScript (off by default) and the other servers they may load from; public pages only",
    default: CustomCode::default,
    check: check_custom_code,
};

/// Every setting an admin can edit.
pub static ALL: &[&dyn Definition] = &[
    &SITE_LAYOUT,
    &CUSTOM_CODE,
    &MAINTENANCE,
    &MAINTENANCE_MESSAGE,
    &UPDATE_CHECK,
    &METADATA_SHOWN,
    &REMOVE_METADATA_ON_UPLOAD,
    &AUTOMATIC_TAGS,
    &RATE_LIMITS,
    &BOT_CHECK,
    &BOT_CHECK_HOURS,
    &SEARCH_ENGINES_DEFAULT,
    &SEARCH_ENGINE_GOOGLE,
    &SEARCH_ENGINE_BING,
    &BLOCK_AI_CRAWLERS,
    &COUNTS_PUBLIC_VIEWS,
    &REQUIRE_SECOND_FACTOR,
    &REMOVAL_RETENTION_DAYS,
    &REMOVAL_ALBUM_OWNERS,
    &COUNTS_PUBLIC_DOWNLOADS,
    &COUNTS_PUBLIC_SHARES,
    &COUNTS_SOURCES,
    &COUNTS_SOURCES_MONTHS,
    &FEED_ORIGINS,
    &THEME_PALETTE,
    &THEME_CUSTOM_PALETTE,
    &THEME_FONTS,
    &SITE_NAME,
    &SITE_SUBTITLE,
    &SITE_LANGUAGE,
    &COPYRIGHT_NOTICE,
    &COPYRIGHT_URL,
    &SITE_INTRO,
    &HEADER_LINKS,
    &FOOTER_LINKS,
    &LEGAL_NOTICE_URL,
    &PRIVACY_URL,
    &DERIVATIVE_SIZES,
    &FULL_RESOLUTION_FROM,
    &DERIVATIVE_FORMATS,
    &QUALITY_AVIF,
    &QUALITY_WEBP,
    &QUALITY_JPEG,
    &PREVIEW_SIZE,
    &HDR_DELIVERY,
    &SMTP_HOST,
    &SMTP_PORT,
    &SMTP_ENCRYPTION,
    &SMTP_USERNAME,
    &SMTP_PASSWORD,
    &SMTP_FROM,
    &WORKER_CONCURRENCY,
    &TOOL_TIMEOUT_SECONDS,
    &TOOL_MEMORY_MIB,
    &MAX_MEGAPIXELS,
    &VIDEO_ENCODER,
    &SITE_TIME_ZONE,
    &TRASH_RETENTION_DAYS,
    &DOWNLOADS_DEFAULT,
    &ARCHIVE_VIDEOS_DEFAULT,
    &SORT_ORDER_DEFAULT,
    &ARCHIVE_MAX_MEGABYTES,
    &ARCHIVE_EXPIRY_HOURS,
    &DOWNLOAD_PREPARATION,
    &DOWNLOAD_PREPARATION_TIME,
    &SESSION_IDLE_MINUTES,
    &SESSION_LIFETIME_DAYS,
    &MAX_IMAGE_MEGABYTES,
    &MAX_VIDEO_MEGABYTES,
    &MAX_VIDEO_MINUTES,
    &MAX_VIDEO_LONG_EDGE,
    &VIDEO_BITRATES,
];

/// Stored values read at one moment; see [`Settings::snapshot`].
pub struct Snapshot(std::collections::HashMap<String, Value>);

impl Snapshot {
    pub fn get<T: DeserializeOwned>(&self, setting: &Setting<T>) -> T {
        decode(setting, self.0.get(setting.key).cloned())
    }
}

/// A stored value, or the default when there is none or it isn't valid.
fn decode<T: DeserializeOwned>(setting: &Setting<T>, stored: Option<Value>) -> T {
    let Some(stored) = stored else {
        return (setting.default)();
    };
    match serde_json::from_value::<T>(stored) {
        Ok(value) if (setting.check)(&value).is_ok() => value,
        _ => {
            tracing::warn!(
                setting = setting.key,
                "stored value is invalid; using the default"
            );
            (setting.default)()
        }
    }
}

/// A secret value read from the store. `Debug` hides it.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretText(String);

impl SecretText {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretText(…)")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("there is no setting called {0:?}")]
    Unknown(String),
    #[error("{key}: {message}")]
    Invalid { key: &'static str, message: String },
    #[error("{key}: {source}")]
    Unreadable {
        key: &'static str,
        source: CipherError,
    },
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// A setting as the admin area sees it. Secret values are never included.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SettingView {
    pub key: &'static str,
    pub description: &'static str,
    pub secret: bool,
    /// The stored value, or the default when nothing is stored. Always
    /// `None` for secrets.
    pub value: Option<Value>,
    pub default: Option<Value>,
    /// Whether a value is stored (for secrets: whether one is set at all).
    pub is_set: bool,
}

#[derive(Clone)]
pub struct Settings {
    db: PgPool,
    cipher: Cipher,
    definitions: &'static [&'static dyn Definition],
}

impl Settings {
    /// A key for one purpose, derived from `LEAFSHUTTER_SECRET_KEY`.
    pub fn derived_key(&self, purpose: &str) -> [u8; 32] {
        self.cipher.derived_key(purpose)
    }

    pub fn new(db: PgPool, cipher: Cipher) -> Self {
        Self {
            db,
            cipher,
            definitions: ALL,
        }
    }

    #[cfg(test)]
    pub fn with_definitions(
        db: PgPool,
        cipher: Cipher,
        definitions: &'static [&'static dyn Definition],
    ) -> Self {
        Self {
            db,
            cipher,
            definitions,
        }
    }

    fn definition(&self, key: &str) -> Result<&'static dyn Definition, SettingsError> {
        self.definitions
            .iter()
            .copied()
            .find(|d| d.key() == key)
            .ok_or_else(|| SettingsError::Unknown(key.to_owned()))
    }

    /// The setting's value, or its default when nothing (valid) is stored.
    pub async fn get<T>(&self, setting: &Setting<T>) -> Result<T, SettingsError>
    where
        T: DeserializeOwned,
    {
        let stored = sqlx::query_scalar!(
            r#"SELECT value AS "value: Json<Value>" FROM settings WHERE key = $1"#,
            setting.key
        )
        .fetch_optional(&self.db)
        .await?
        .flatten();
        Ok(decode(setting, stored.map(|Json(v)| v)))
    }

    /// Every stored value at once, for code that reads many settings (the
    /// site's look, for every page).
    pub async fn snapshot(&self) -> Result<Snapshot, SettingsError> {
        let rows = sqlx::query!(
            r#"SELECT key, value AS "value!: Json<Value>" FROM settings WHERE value IS NOT NULL"#
        )
        .fetch_all(&self.db)
        .await?;
        Ok(Snapshot(
            rows.into_iter().map(|r| (r.key, r.value.0)).collect(),
        ))
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "used by the first feature with a typed setting to save"
        )
    )]
    pub async fn set<T: Serialize>(
        &self,
        setting: &Setting<T>,
        value: &T,
        by: Option<Uuid>,
    ) -> Result<(), SettingsError> {
        store(&self.db, setting, value, by).await
    }

    async fn store_plain(
        &self,
        key: &str,
        value: &Value,
        by: Option<Uuid>,
    ) -> Result<(), SettingsError> {
        store_json(&self.db, key, value, by).await
    }

    /// Encrypts data that must not lie readable in the database, such as a
    /// queued email. `context` binds it to its use.
    pub fn seal(&self, context: &str, plaintext: &[u8]) -> Sealed {
        self.cipher.seal(context, plaintext)
    }

    /// Decrypts what [`Self::seal`] encrypted for the same `context`.
    pub fn open(&self, context: &str, sealed: &Sealed) -> Result<Vec<u8>, CipherError> {
        self.cipher.open(context, sealed)
    }

    /// The decrypted value of a secret setting, or `None` when none is set.
    pub async fn get_secret(
        &self,
        setting: &SecretSetting,
    ) -> Result<Option<SecretText>, SettingsError> {
        let row = sqlx::query!(
            r#"SELECT ciphertext AS "ciphertext!", nonce AS "nonce!", key_id AS "key_id!"
               FROM settings WHERE key = $1 AND ciphertext IS NOT NULL"#,
            setting.key
        )
        .fetch_optional(&self.db)
        .await?;
        let Some(row) = row else { return Ok(None) };
        let sealed = Sealed {
            nonce: row.nonce,
            ciphertext: row.ciphertext,
            key_id: row.key_id,
        };
        let plaintext =
            self.cipher
                .open(setting.key, &sealed)
                .map_err(|source| SettingsError::Unreadable {
                    key: setting.key,
                    source,
                })?;
        let text = String::from_utf8(plaintext).map_err(|_| SettingsError::Unreadable {
            key: setting.key,
            source: CipherError::Damaged,
        })?;
        Ok(Some(SecretText(text)))
    }

    /// Stores a secret, encrypted. `None` removes it.
    #[cfg(test)]
    pub async fn set_secret(
        &self,
        setting: &SecretSetting,
        value: Option<&str>,
        by: Option<Uuid>,
    ) -> Result<(), SettingsError> {
        match value {
            None => self.reset(setting.key).await,
            Some(value) => {
                (setting.check)(value).map_err(|message| SettingsError::Invalid {
                    key: setting.key,
                    message,
                })?;
                self.store_secret(setting.key, value, by).await
            }
        }
    }

    async fn store_secret(
        &self,
        key: &str,
        value: &str,
        by: Option<Uuid>,
    ) -> Result<(), SettingsError> {
        let sealed = self.cipher.seal(key, value.as_bytes());
        sqlx::query!(
            "INSERT INTO settings (key, ciphertext, nonce, key_id, updated_by) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (key) DO UPDATE
             SET value = NULL, ciphertext = excluded.ciphertext, nonce = excluded.nonce,
                 key_id = excluded.key_id, updated_at = now(), updated_by = excluded.updated_by",
            key,
            sealed.ciphertext,
            sealed.nonce,
            sealed.key_id,
            by,
        )
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Removes a stored value, so the setting returns its default again.
    pub async fn reset(&self, key: &str) -> Result<(), SettingsError> {
        let definition = self.definition(key)?;
        sqlx::query!("DELETE FROM settings WHERE key = $1", definition.key())
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Every setting with its current value, for the admin area. Secret
    /// values are never included, only whether one is set.
    pub async fn list(&self) -> Result<Vec<SettingView>, SettingsError> {
        let stored = sqlx::query!(
            r#"SELECT key, value AS "value: Json<Value>", ciphertext IS NOT NULL AS "has_secret!"
               FROM settings"#
        )
        .fetch_all(&self.db)
        .await?;
        Ok(self
            .definitions
            .iter()
            .map(|d| {
                let row = stored.iter().find(|r| r.key == d.key());
                let value = if d.is_secret() {
                    None
                } else {
                    row.and_then(|r| r.value.as_ref())
                        .map(|Json(v)| v.clone())
                        .filter(|v| d.check_json(v).is_ok())
                        .or_else(|| d.default_json())
                };
                SettingView {
                    key: d.key(),
                    description: d.description(),
                    secret: d.is_secret(),
                    value,
                    default: d.default_json(),
                    is_set: row.is_some_and(|r| r.value.is_some() || r.has_secret),
                }
            })
            .collect())
    }

    /// Stores a value coming from the admin API, after checking it against
    /// the setting's definition. Unknown keys, including every
    /// infrastructure setting, are rejected.
    pub async fn set_json(
        &self,
        key: &str,
        value: &Value,
        by: Option<Uuid>,
    ) -> Result<(), SettingsError> {
        let definition = self.definition(key)?;
        definition
            .check_json(value)
            .map_err(|message| SettingsError::Invalid {
                key: definition.key(),
                message,
            })?;
        if definition.is_secret() {
            let text = value.as_str().expect("checked above");
            self.store_secret(definition.key(), text, by).await
        } else {
            self.store_plain(definition.key(), value, by).await
        }
    }
}

/// Saves a plain setting without [`Settings`], so without the secret key:
/// for commands such as `leafshutter maintenance`.
pub async fn store<T: Serialize>(
    db: &PgPool,
    setting: &Setting<T>,
    value: &T,
    by: Option<Uuid>,
) -> Result<(), SettingsError> {
    (setting.check)(value).map_err(|message| SettingsError::Invalid {
        key: setting.key,
        message,
    })?;
    let json = serde_json::to_value(value).expect("setting values serialize");
    store_json(db, setting.key, &json, by).await
}

async fn store_json(
    db: &PgPool,
    key: &str,
    value: &Value,
    by: Option<Uuid>,
) -> Result<(), SettingsError> {
    sqlx::query!(
        "INSERT INTO settings (key, value, updated_by) VALUES ($1, $2, $3)
             ON CONFLICT (key) DO UPDATE
             SET value = excluded.value, ciphertext = NULL, nonce = NULL, key_id = NULL,
                 updated_at = now(), updated_by = excluded.updated_by",
        key,
        Json(value) as _,
        by,
    )
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
