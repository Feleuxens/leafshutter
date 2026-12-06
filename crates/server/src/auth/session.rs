//! Sessions in the database. The cookie holds a random token; the table holds
//! only its SHA-256 hash.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::Rng;
use sha2::{Digest, Sha256};
use sqlx::PgExecutor;
use time::OffsetDateTime;
use uuid::Uuid;

/// 256 random bits, URL-safe base64.
pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Compares two strings in time that doesn't depend on where they differ.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// A new session, as handed to the browser.
pub struct NewSession {
    pub id: Uuid,
    pub token: String,
    pub csrf_token: String,
}

pub async fn create(
    db: impl PgExecutor<'_>,
    user_id: Uuid,
    user_agent: Option<&str>,
    lifetime_days: u32,
) -> sqlx::Result<NewSession> {
    let session = NewSession {
        id: crate::db::new_id(),
        token: random_token(),
        csrf_token: random_token(),
    };
    // Long user agents carry nothing useful for telling devices apart.
    let user_agent = user_agent.map(|ua| ua.chars().take(300).collect::<String>());
    sqlx::query!(
        "INSERT INTO sessions (id, user_id, token_hash, csrf_token, user_agent, expires_at)
         VALUES ($1, $2, $3, $4, $5, now() + make_interval(days => $6))",
        session.id,
        user_id,
        hash_token(&session.token),
        session.csrf_token,
        user_agent,
        i32::try_from(lifetime_days).unwrap_or(i32::MAX),
    )
    .execute(db)
    .await?;
    Ok(session)
}

/// The user behind a valid session.
#[derive(Debug, Clone)]
pub struct SessionUser {
    pub session_id: Uuid,
    pub user_id: Uuid,
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub csrf_token: String,
    /// Storage path of the processed profile picture, if any.
    pub avatar_path: Option<String>,
    /// For requests with an API token: its scopes. `session_id` is then the
    /// token's ID.
    pub token_scopes: Option<Vec<leafshutter_core::tokens::Scope>>,
}

/// Finds the session for a cookie token. Expired sessions (idle too long or
/// past their absolute end) and sessions of deactivated users don't count.
/// Marks the session as used.
pub async fn lookup(
    db: &sqlx::PgPool,
    token: &str,
    idle_minutes: u32,
) -> sqlx::Result<Option<SessionUser>> {
    let found = sqlx::query!(
        r#"SELECT s.id AS session_id, u.id AS user_id, u.username, u.display_name, u.role,
                  s.csrf_token, u.avatar_storage_path AS avatar_path
           FROM sessions s JOIN users u ON u.id = s.user_id
           WHERE s.token_hash = $1
             AND s.expires_at > now()
             AND s.last_used_at > now() - make_interval(mins => $2)
             AND NOT u.deactivated"#,
        hash_token(token),
        i32::try_from(idle_minutes).unwrap_or(i32::MAX),
    )
    .fetch_optional(db)
    .await?
    .map(|r| SessionUser {
        session_id: r.session_id,
        user_id: r.user_id,
        username: r.username,
        display_name: r.display_name,
        role: r.role,
        csrf_token: r.csrf_token,
        avatar_path: r.avatar_path,
        token_scopes: None,
    });
    if let Some(session) = &found {
        // At most one write per minute per session.
        // The user's "last seen" moves along, at the same pace.
        let touched = sqlx::query!(
            "UPDATE sessions SET last_used_at = now()
             WHERE id = $1 AND last_used_at < now() - interval '1 minute'",
            session.session_id
        )
        .execute(db)
        .await?
        .rows_affected();
        if touched > 0 {
            sqlx::query!(
                "UPDATE users SET last_seen_at = now() WHERE id = $1",
                session.user_id
            )
            .execute(db)
            .await?;
        }
    }
    Ok(found)
}

/// Ends one session of a user. Returns false when it didn't exist.
pub async fn end(db: impl PgExecutor<'_>, user_id: Uuid, session_id: Uuid) -> sqlx::Result<bool> {
    let result = sqlx::query!(
        "DELETE FROM sessions WHERE id = $1 AND user_id = $2",
        session_id,
        user_id
    )
    .execute(db)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Ends every session of a user except `keep`. Returns how many ended.
pub async fn end_others(db: impl PgExecutor<'_>, user_id: Uuid, keep: Uuid) -> sqlx::Result<u64> {
    let result = sqlx::query!(
        "DELETE FROM sessions WHERE user_id = $1 AND id <> $2",
        user_id,
        keep
    )
    .execute(db)
    .await?;
    Ok(result.rows_affected())
}

/// Deletes a user's sessions that can no longer be used.
pub async fn delete_expired(
    db: impl PgExecutor<'_>,
    user_id: Uuid,
    idle_minutes: u32,
) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM sessions WHERE user_id = $1
           AND (expires_at <= now() OR last_used_at <= now() - make_interval(mins => $2))",
        user_id,
        i32::try_from(idle_minutes).unwrap_or(i32::MAX),
    )
    .execute(db)
    .await?;
    Ok(())
}

pub struct SessionRow {
    pub id: Uuid,
    pub user_agent: Option<String>,
    pub created_at: OffsetDateTime,
    pub last_used_at: OffsetDateTime,
}

/// A user's active sessions, most recently used first.
pub async fn list(
    db: impl PgExecutor<'_>,
    user_id: Uuid,
    idle_minutes: u32,
) -> sqlx::Result<Vec<SessionRow>> {
    sqlx::query_as!(
        SessionRow,
        "SELECT id, user_agent, created_at, last_used_at FROM sessions
         WHERE user_id = $1 AND expires_at > now()
           AND last_used_at > now() - make_interval(mins => $2)
         ORDER BY last_used_at DESC, id",
        user_id,
        i32::try_from(idle_minutes).unwrap_or(i32::MAX),
    )
    .fetch_all(db)
    .await
}

/// The browser and system a user agent names, as far as it's recognisable.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Device {
    pub browser: Option<&'static str>,
    pub system: Option<&'static str>,
}

impl Device {
    pub fn from_user_agent(user_agent: Option<&str>) -> Self {
        let Some(ua) = user_agent else {
            return Self::default();
        };
        let browser = if ua.contains("Firefox/") {
            Some("Firefox")
        } else if ua.contains("Edg/") {
            Some("Edge")
        } else if ua.contains("Chrome/") || ua.contains("CriOS/") {
            Some("Chrome")
        } else if ua.contains("Safari/") {
            Some("Safari")
        } else if ua.starts_with("curl/") {
            Some("curl")
        } else {
            None
        };
        let system = if ua.contains("iPhone") {
            Some("iPhone")
        } else if ua.contains("iPad") {
            Some("iPad")
        } else if ua.contains("Android") {
            Some("Android")
        } else if ua.contains("Mac OS X") || ua.contains("Macintosh") {
            Some("Mac")
        } else if ua.contains("Windows") {
            Some("Windows")
        } else if ua.contains("Linux") {
            Some("Linux")
        } else {
            None
        };
        Self { browser, system }
    }

    /// In English, such as "Safari on iPhone".
    pub fn describe(self) -> String {
        match (self.browser, self.system) {
            (Some(b), Some(s)) => format!("{b} on {s}"),
            (Some(b), None) => b.to_owned(),
            (None, Some(s)) => s.to_owned(),
            (None, None) => "Unknown device".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_described_briefly() {
        let safari_iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Mobile/15E148 Safari/604.1";
        let chrome_mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
        let firefox_linux =
            "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";
        let edge_windows = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Edg/140.0.0.0";
        assert_eq!(
            Device::from_user_agent(Some(safari_iphone)).describe(),
            "Safari on iPhone"
        );
        assert_eq!(
            Device::from_user_agent(Some(chrome_mac)).describe(),
            "Chrome on Mac"
        );
        assert_eq!(
            Device::from_user_agent(Some(firefox_linux)).describe(),
            "Firefox on Linux"
        );
        assert_eq!(
            Device::from_user_agent(Some(edge_windows)).describe(),
            "Edge on Windows"
        );
        assert_eq!(Device::from_user_agent(Some("curl/8.0")).describe(), "curl");
        assert_eq!(Device::from_user_agent(None).describe(), "Unknown device");
    }

    #[test]
    fn tokens_are_long_random_and_hashed() {
        let a = random_token();
        assert_eq!(a.len(), 43);
        assert_ne!(a, random_token());
        assert_eq!(hash_token(&a).len(), 32);
        assert!(constant_time_eq(&a, &a.clone()));
        assert!(!constant_time_eq(&a, &random_token()));
        assert!(!constant_time_eq("a", "ab"));
    }
}
