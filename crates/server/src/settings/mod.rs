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
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the first secret setting arrives with SMTP (#104)"
    )
)]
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

/// Every setting an admin can edit.
pub static ALL: &[&dyn Definition] = &[
    &SITE_LANGUAGE,
    &DERIVATIVE_SIZES,
    &DERIVATIVE_FORMATS,
    &QUALITY_AVIF,
    &QUALITY_WEBP,
    &QUALITY_JPEG,
    &PREVIEW_SIZE,
    &SITE_TIME_ZONE,
    &TRASH_RETENTION_DAYS,
    &SESSION_IDLE_MINUTES,
    &SESSION_LIFETIME_DAYS,
    &MAX_IMAGE_MEGABYTES,
    &MAX_VIDEO_MEGABYTES,
];

/// A secret value read from the store. `Debug` hides it.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the first secret setting arrives with SMTP (#104)"
    )
)]
#[derive(Clone, PartialEq, Eq)]
pub struct SecretText(String);

impl SecretText {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the first secret setting arrives with SMTP (#104)"
        )
    )]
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
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the first secret setting arrives with SMTP (#104)"
        )
    )]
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
        let Some(Json(stored)) = stored else {
            return Ok((setting.default)());
        };
        match serde_json::from_value::<T>(stored) {
            Ok(value) if (setting.check)(&value).is_ok() => Ok(value),
            _ => {
                tracing::warn!(
                    setting = setting.key,
                    "stored value is invalid; using the default"
                );
                Ok((setting.default)())
            }
        }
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
        (setting.check)(value).map_err(|message| SettingsError::Invalid {
            key: setting.key,
            message,
        })?;
        let json = serde_json::to_value(value).expect("setting values serialize");
        self.store_plain(setting.key, &json, by).await
    }

    async fn store_plain(
        &self,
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
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// The decrypted value of a secret setting, or `None` when none is set.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the first secret setting arrives with SMTP (#104)"
        )
    )]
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
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the first secret setting arrives with SMTP (#104)"
        )
    )]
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

#[cfg(test)]
mod tests;
