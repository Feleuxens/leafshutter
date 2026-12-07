//! The check for new releases (#105). When the admin turned it on, the
//! worker asks GitHub's API once a day for Leafshutter's release list. The
//! request is a plain, anonymous GET with a fixed user agent: it carries no
//! version, address, ID or anything else about the instance; GitHub sees
//! only the server's IP address. The admin area compares the stored list
//! with the running version (`leafshutter_core::releases`).

use std::time::Duration;

use leafshutter_core::releases::{Release, Version, is_security};
use serde::Deserialize;
use sqlx::PgPool;
use sqlx::types::Json;

use crate::settings::{Settings, UPDATE_CHECK};

/// Where the release list comes from. Also named in the setting's
/// explanation, so admins know what the check contacts.
pub const RELEASES_URL: &str =
    "https://api.github.com/repos/Feleuxens/leafshutter/releases?per_page=50";

/// How often the list is read.
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How soon a failed check is tried again.
const RETRY: Duration = Duration::from_secs(60 * 60);

/// One entry of GitHub's release list, as far as the check needs it.
#[derive(Debug, Deserialize)]
pub struct GithubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    pub html_url: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
}

/// The stable releases of a GitHub release list.
pub fn stable(list: Vec<GithubRelease>) -> Vec<Release> {
    list.into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter(|r| Version::parse(&r.tag_name).is_some_and(|v| v.is_stable()))
        .map(|r| Release {
            security: is_security(r.name.as_deref().unwrap_or_default()),
            version: r.tag_name,
            url: r.html_url,
        })
        .collect()
}

/// Reads the release list if the check is on and due. Run by the worker.
pub async fn check_if_due(db: &PgPool, settings: &Settings) -> anyhow::Result<()> {
    if !settings.get(&UPDATE_CHECK).await? {
        return Ok(());
    }
    let last = sqlx::query!("SELECT attempted_at, error FROM update_check")
        .fetch_optional(db)
        .await?;
    let due = last.is_none_or(|row| {
        let age = (time::OffsetDateTime::now_utc() - row.attempted_at).unsigned_abs();
        age >= EVERY || (row.error.is_some() && age >= RETRY)
    });
    if !due {
        return Ok(());
    }
    match fetch().await {
        Ok(releases) => {
            sqlx::query!(
                "INSERT INTO update_check (releases, checked_at, attempted_at, error)
                 VALUES ($1, now(), now(), NULL)
                 ON CONFLICT (id) DO UPDATE SET releases = excluded.releases,
                     checked_at = excluded.checked_at, attempted_at = excluded.attempted_at,
                     error = NULL",
                Json(&releases) as _,
            )
            .execute(db)
            .await?;
            tracing::info!(releases = releases.len(), "checked for new releases");
        }
        Err(error) => {
            // The last list stays; the next try comes in an hour.
            let message = format!("{error:#}");
            tracing::warn!("cannot check for new releases: {message}");
            sqlx::query!(
                "INSERT INTO update_check (attempted_at, error) VALUES (now(), $1)
                 ON CONFLICT (id) DO UPDATE SET attempted_at = excluded.attempted_at,
                     error = excluded.error",
                message,
            )
            .execute(db)
            .await?;
        }
    }
    Ok(())
}

async fn fetch() -> anyhow::Result<Vec<Release>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        // GitHub asks for a user agent. No version: nothing about the instance.
        .user_agent("Leafshutter")
        .build()?;
    let list: Vec<GithubRelease> = client
        .get(RELEASES_URL)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(stable(list))
}

/// What the last check found.
pub struct Stored {
    pub releases: Vec<Release>,
    pub checked_at: Option<time::OffsetDateTime>,
    pub error: Option<String>,
}

pub async fn stored(db: &PgPool) -> sqlx::Result<Option<Stored>> {
    let row = sqlx::query!(
        r#"SELECT releases AS "releases: Json<Vec<Release>>", checked_at, error FROM update_check"#
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| Stored {
        releases: r.releases.0,
        checked_at: r.checked_at,
        error: r.error,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_stable_releases_and_marks_security_fixes() {
        let list: Vec<GithubRelease> = serde_json::from_value(serde_json::json!([
            { "tag_name": "v1.4.0-rc.1", "name": "v1.4.0-rc.1", "html_url": "u1", "prerelease": true },
            { "tag_name": "v1.3.1", "name": "v1.3.1 Security fix", "html_url": "u2" },
            { "tag_name": "v1.3.0", "name": null, "html_url": "u3" },
            { "tag_name": "v1.5.0", "name": "draft", "html_url": "u4", "draft": true },
            { "tag_name": "nightly", "name": "nightly", "html_url": "u5" },
        ]))
        .unwrap();
        assert_eq!(
            stable(list),
            vec![
                Release {
                    version: "v1.3.1".into(),
                    url: "u2".into(),
                    security: true
                },
                Release {
                    version: "v1.3.0".into(),
                    url: "u3".into(),
                    security: false
                },
            ]
        );
    }
}
