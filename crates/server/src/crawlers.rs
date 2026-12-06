//! Search engines (#95): which albums they may index, and how their
//! crawlers are recognized.
//!
//! A crawler is recognized only by its address, from the IP ranges Google
//! and Bing publish; a user agent proves nothing. The worker downloads the
//! ranges once a day, and only while some album may be indexed, so an
//! instance that allows no search engine makes no such request. Verified
//! crawlers skip the bot check on album pages of albums they may index.
//! They get the same pages and files as every visitor, nothing else: photo
//! pages and media above the preview size stay behind the check.

use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ipnet::IpNet;
use serde::Deserialize;
use sqlx::PgPool;

use crate::settings::{
    SEARCH_ENGINE_BING, SEARCH_ENGINE_GOOGLE, SEARCH_ENGINES_DEFAULT, Setting, Settings,
};

/// A search engine whose crawler can be allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Google,
    Bing,
}

impl Engine {
    pub const ALL: [Self; 2] = [Self::Google, Self::Bing];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Google => "google",
            Self::Bing => "bing",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.as_str() == value)
    }

    /// Where the engine publishes its crawler's addresses.
    fn ranges_url(self) -> &'static str {
        match self {
            Self::Google => {
                "https://developers.google.com/static/search/apis/ipranges/googlebot.json"
            }
            Self::Bing => "https://www.bing.com/toolbox/bingbot.json",
        }
    }

    fn setting(self) -> &'static Setting<bool> {
        match self {
            Self::Google => &SEARCH_ENGINE_GOOGLE,
            Self::Bing => &SEARCH_ENGINE_BING,
        }
    }
}

/// The engines allowed in the settings.
pub async fn enabled(settings: &Settings) -> anyhow::Result<Vec<Engine>> {
    let mut out = Vec::new();
    for engine in Engine::ALL {
        if settings.get(engine.setting()).await? {
            out.push(engine);
        }
    }
    Ok(out)
}

/// Whether search engines may index an album: effectively public, without
/// a password, and allowed by its own setting or the site's default, with
/// at least one engine allowed.
pub fn indexable(
    effective_public: bool,
    locked: bool,
    own: Option<bool>,
    site_default: bool,
    any_engine: bool,
) -> bool {
    effective_public && !locked && own.unwrap_or(site_default) && any_engine
}

/// What both engines publish: `{"prefixes": [{"ipv4Prefix": …}, {"ipv6Prefix": …}]}`.
#[derive(Debug, Deserialize)]
struct Published {
    prefixes: Vec<Prefix>,
}

#[derive(Debug, Deserialize)]
struct Prefix {
    #[serde(rename = "ipv4Prefix")]
    ipv4: Option<String>,
    #[serde(rename = "ipv6Prefix")]
    ipv6: Option<String>,
}

/// The networks in a published list; entries that aren't networks are left out.
pub fn parse_ranges(json: &str) -> anyhow::Result<Vec<IpNet>> {
    let published: Published = serde_json::from_str(json)?;
    Ok(published
        .prefixes
        .into_iter()
        .filter_map(|p| p.ipv4.or(p.ipv6))
        .filter_map(|p| p.trim().parse::<IpNet>().ok())
        .collect())
}

/// How old the stored ranges may get.
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Downloads the ranges of allowed engines that are a day old or missing,
/// while some album may be indexed. Run by the worker.
pub async fn refresh_if_due(db: &PgPool, settings: &Settings) -> anyhow::Result<()> {
    let site_default = settings.get(&SEARCH_ENGINES_DEFAULT).await?;
    let any_album = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM albums WHERE search_engines AND trashed_at IS NULL) AS "any!""#
    )
    .fetch_one(db)
    .await?;
    if !site_default && !any_album {
        return Ok(());
    }
    for engine in enabled(settings).await? {
        let fetched = sqlx::query_scalar!(
            "SELECT max(fetched_at) FROM crawler_ranges WHERE engine = $1",
            engine.as_str()
        )
        .fetch_one(db)
        .await?;
        let due = fetched
            .is_none_or(|at| (time::OffsetDateTime::now_utc() - at).unsigned_abs() > MAX_AGE);
        if !due {
            continue;
        }
        match download(engine).await {
            Ok(ranges) => {
                store(db, engine, &ranges).await?;
                tracing::info!(
                    engine = engine.as_str(),
                    ranges = ranges.len(),
                    "crawler addresses updated"
                );
            }
            Err(error) => {
                // The old ranges stay; the next round tries again.
                tracing::warn!(
                    engine = engine.as_str(),
                    "cannot download crawler addresses: {error:#}"
                );
            }
        }
    }
    Ok(())
}

async fn download(engine: Engine) -> anyhow::Result<Vec<IpNet>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("Leafshutter")
        .build()?;
    let text = client
        .get(engine.ranges_url())
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let ranges = parse_ranges(&text)?;
    anyhow::ensure!(!ranges.is_empty(), "the list has no addresses");
    Ok(ranges)
}

/// Replaces an engine's stored ranges.
pub async fn store(db: &PgPool, engine: Engine, ranges: &[IpNet]) -> anyhow::Result<()> {
    let networks: Vec<String> = ranges.iter().map(ToString::to_string).collect();
    let mut tx = db.begin().await?;
    sqlx::query!(
        "DELETE FROM crawler_ranges WHERE engine = $1",
        engine.as_str()
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO crawler_ranges (engine, network)
         SELECT $1, n::cidr FROM unnest($2::text[]) AS n ON CONFLICT DO NOTHING",
        engine.as_str(),
        &networks
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// How often the server reads the stored ranges again.
const RELOAD: Duration = Duration::from_secs(10 * 60);

/// Ranges as last read, and when.
type Loaded = Option<(Instant, Vec<(Engine, IpNet)>)>;

/// The stored ranges, in the server's memory.
#[derive(Debug, Default)]
pub struct Crawlers {
    loaded: Mutex<Loaded>,
}

impl Crawlers {
    async fn ranges(&self, db: &PgPool) -> anyhow::Result<Vec<(Engine, IpNet)>> {
        if let Some((at, ranges)) = &*self.loaded.lock().expect("crawlers lock")
            && at.elapsed() < RELOAD
        {
            return Ok(ranges.clone());
        }
        let rows =
            sqlx::query!(r#"SELECT engine, network::text AS "network!" FROM crawler_ranges"#)
                .fetch_all(db)
                .await?;
        let ranges: Vec<(Engine, IpNet)> = rows
            .into_iter()
            .filter_map(|r| Some((Engine::parse(&r.engine)?, r.network.parse().ok()?)))
            .collect();
        *self.loaded.lock().expect("crawlers lock") = Some((Instant::now(), ranges.clone()));
        Ok(ranges)
    }

    /// The allowed engine whose crawler uses `ip`, if any.
    pub async fn verified(
        &self,
        db: &PgPool,
        settings: &Settings,
        ip: IpAddr,
    ) -> anyhow::Result<Option<Engine>> {
        let allowed = enabled(settings).await?;
        if allowed.is_empty() {
            return Ok(None);
        }
        let ip = ip.to_canonical();
        Ok(self
            .ranges(db)
            .await?
            .into_iter()
            .find(|(engine, net)| allowed.contains(engine) && net.contains(&ip))
            .map(|(engine, _)| engine))
    }
}

#[cfg(test)]
mod tests;
