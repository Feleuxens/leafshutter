//! Counters (#101): views, downloads and share-button uses per item and day,
//! and numbers for the whole site (the bot check, other pages, crawlers,
//! devices, where visitors came from), counted on the server. See `docs/privacy-security.md#counters`.
//!
//! - A request that counts is reduced at once to a hash of a secret, the
//!   event, the item, the client's address and its user agent. The secret is
//!   random, exists only in this process's memory and changes every day, so
//!   the hashes can't be linked to an address afterwards, nor across days.
//!   The hash only answers "did this visitor do this to this item in the
//!   last 30 minutes?"; it is forgotten after that, and never written down.
//! - Counts collect in memory and are added to `album_counts`, `media_counts`,
//!   `site_counts` and `source_counts` every few seconds, and once more when the server stops.
//!   A crash loses at most those seconds.
//! - Deciding whether a request counts runs in its own task, so it never
//!   holds up the page or file being sent.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, header};
use leafshutter_core::counts::{Device, REPEAT_MINUTES, device, is_automated, local_day};
use rand::RngExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use time::{Date, Month, OffsetDateTime};
use uuid::Uuid;

use crate::api::AppState;
use crate::auth::session::SessionUser;
use crate::crawlers::Engine;
use crate::settings::{COUNTS_SOURCES, COUNTS_SOURCES_MONTHS, Settings};

/// How often counts are written to the database.
pub const FLUSH_EVERY: Duration = Duration::from_secs(5);

const REPEAT: Duration = Duration::from_secs(REPEAT_MINUTES * 60);

/// What is counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// The album itself: its page, its archive, its share button.
    Album(Uuid),
    /// A photo or video.
    Item(Uuid),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Event {
    View,
    Download,
    Share,
}

impl Event {
    fn tag(self) -> &'static [u8] {
        match self {
            Self::View => b"view",
            Self::Download => b"download",
            Self::Share => b"share",
        }
    }
}

/// What is counted for the whole site. `site_counts` accepts exactly these
/// names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SiteKind {
    /// Browsers and bots that got the bot check instead of an album or photo.
    CheckAsked,
    CheckSolved,
    /// Wrong, expired or reused solutions.
    CheckRejected,
    PageHome,
    PageCategory,
    PageTag,
    PageProfile,
    PageSearch,
    /// The site's own pages, such as a legal notice.
    PageCustom,
    /// Pages opened by verified crawlers.
    CrawlerGoogle,
    CrawlerBing,
    /// Visitors who passed the bot check.
    DevicePhone,
    DeviceTablet,
    DeviceDesktop,
}

impl SiteKind {
    pub const ALL: [Self; 14] = [
        Self::CheckAsked,
        Self::CheckSolved,
        Self::CheckRejected,
        Self::PageHome,
        Self::PageCategory,
        Self::PageTag,
        Self::PageProfile,
        Self::PageSearch,
        Self::PageCustom,
        Self::CrawlerGoogle,
        Self::CrawlerBing,
        Self::DevicePhone,
        Self::DeviceTablet,
        Self::DeviceDesktop,
    ];

    /// Its name in the database and the API.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CheckAsked => "check_asked",
            Self::CheckSolved => "check_solved",
            Self::CheckRejected => "check_rejected",
            Self::PageHome => "page_home",
            Self::PageCategory => "page_category",
            Self::PageTag => "page_tag",
            Self::PageProfile => "page_profile",
            Self::PageSearch => "page_search",
            Self::PageCustom => "page_custom",
            Self::CrawlerGoogle => "crawler_google",
            Self::CrawlerBing => "crawler_bing",
            Self::DevicePhone => "device_phone",
            Self::DeviceTablet => "device_tablet",
            Self::DeviceDesktop => "device_desktop",
        }
    }
}

impl From<Engine> for SiteKind {
    fn from(engine: Engine) -> Self {
        match engine {
            Engine::Google => Self::CrawlerGoogle,
            Engine::Bing => Self::CrawlerBing,
        }
    }
}

impl From<Device> for SiteKind {
    fn from(device: Device) -> Self {
        match device {
            Device::Phone => Self::DevicePhone,
            Device::Tablet => Self::DeviceTablet,
            Device::Desktop => Self::DeviceDesktop,
        }
    }
}

/// Different sources counted per day; further ones count as "other" (the
/// empty source), so invented addresses can't fill the table.
pub const SOURCES_PER_DAY: usize = 200;

/// Longer addresses are kept as their host only.
const SOURCE_LENGTH: usize = 300;

/// Counts per event, for one item.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub views: i32,
    pub downloads: i32,
    pub shares: i32,
}

impl Tally {
    fn add(&mut self, event: Event, n: i32) {
        let slot = match event {
            Event::View => &mut self.views,
            Event::Download => &mut self.downloads,
            Event::Share => &mut self.shares,
        };
        *slot = slot.saturating_add(n);
    }

    fn merge(&mut self, other: Self) {
        self.add(Event::View, other.views);
        self.add(Event::Download, other.downloads);
        self.add(Event::Share, other.shares);
    }
}

/// The counts not yet written, and what recognises repeats.
#[derive(Default)]
pub struct Counters {
    inner: Mutex<Inner>,
}

struct Inner {
    /// Today's secret. Only ever in memory.
    secret: [u8; 32],
    /// The day the secret belongs to; `None` until the first write.
    day: Option<Date>,
    /// Hashes of recently counted (visitor, event, item), with when.
    seen: HashMap<[u8; 32], Instant>,
    pending: HashMap<Target, Tally>,
    site: HashMap<SiteKind, i32>,
    /// By source; empty for "other".
    sources: HashMap<String, i32>,
}

/// Counts taken out of memory to be written.
#[derive(Default)]
struct Pending {
    items: HashMap<Target, Tally>,
    site: HashMap<SiteKind, i32>,
    sources: HashMap<String, i32>,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.items.is_empty() && self.site.is_empty() && self.sources.is_empty()
    }
}

impl Inner {
    /// Whether this visitor does this for the first time in 30 minutes.
    /// `what` are the parts that tell one action from another.
    fn first(&mut self, what: &[&[u8]], ip: IpAddr, user_agent: &str, now: Instant) -> bool {
        let mut hasher = Sha256::new();
        hasher.update(self.secret);
        for part in what {
            // With its length, so parts can't run into each other.
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
        hasher.update(ip.to_canonical().to_string().as_bytes());
        hasher.update([0]);
        hasher.update(user_agent.as_bytes());
        let hash: [u8; 32] = hasher.finalize().into();
        if self
            .seen
            .get(&hash)
            .is_some_and(|at| now.duration_since(*at) < REPEAT)
        {
            return false;
        }
        self.seen.insert(hash, now);
        true
    }

    fn add_site(&mut self, kind: SiteKind, n: i32) {
        let slot = self.site.entry(kind).or_default();
        *slot = slot.saturating_add(n);
    }

    fn add_source(&mut self, source: String, n: i32) {
        // Bounds the memory between two writes; the day's limit is kept
        // when writing.
        let full = self.sources.len() >= SOURCES_PER_DAY && !self.sources.contains_key(&source);
        let slot = self
            .sources
            .entry(if full { String::new() } else { source })
            .or_default();
        *slot = slot.saturating_add(n);
    }
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            secret: rand::rng().random(),
            day: None,
            seen: HashMap::new(),
            pending: HashMap::new(),
            site: HashMap::new(),
            sources: HashMap::new(),
        }
    }
}

impl Counters {
    /// Counts an event unless the same visitor caused it within the last
    /// 30 minutes. Returns whether it counted.
    pub fn record(
        &self,
        target: Target,
        event: Event,
        ip: IpAddr,
        user_agent: &str,
        now: Instant,
    ) -> bool {
        let mut inner = self.inner.lock().expect("counters lock");
        let (kind, id): (&[u8], _) = match &target {
            Target::Album(id) => (b"album", id.as_bytes()),
            Target::Item(id) => (b"item", id.as_bytes()),
        };
        if !inner.first(&[event.tag(), kind, id], ip, user_agent, now) {
            return false;
        }
        inner.pending.entry(target).or_default().add(event, 1);
        true
    }

    /// Counts something for the whole site, every time.
    pub fn add_site(&self, kind: SiteKind) {
        self.inner.lock().expect("counters lock").add_site(kind, 1);
    }

    /// Counts something for the whole site, unless the same visitor caused it
    /// within the last 30 minutes. `key` tells apart what counts separately,
    /// such as two categories; it is only hashed, never kept.
    pub fn record_site(
        &self,
        kind: SiteKind,
        key: &str,
        ip: IpAddr,
        user_agent: &str,
        now: Instant,
    ) -> bool {
        let mut inner = self.inner.lock().expect("counters lock");
        let what: [&[u8]; 3] = [b"site", kind.as_str().as_bytes(), key.as_bytes()];
        let first = inner.first(&what, ip, user_agent, now);
        if first {
            inner.add_site(kind, 1);
        }
        first
    }

    /// Counts that an album or photo page answered with the bot check: once
    /// per visitor, however many pages and requests that took.
    pub fn record_check_asked(&self, ip: IpAddr, user_agent: &str) {
        self.record_site(SiteKind::CheckAsked, "", ip, user_agent, Instant::now());
    }

    /// Counts where a visitor came from, as [`source`] returns it.
    pub fn record_source(&self, source: String, ip: IpAddr, user_agent: &str, now: Instant) {
        let mut inner = self.inner.lock().expect("counters lock");
        if inner.first(&[b"source", source.as_bytes()], ip, user_agent, now) {
            inner.add_source(source, 1);
        }
    }

    /// Takes the pending counts. On a new day, the secret changes and every
    /// remembered hash is forgotten; hashes older than 30 minutes go anyway.
    fn take(&self, day: Date, now: Instant) -> Pending {
        let mut inner = self.inner.lock().expect("counters lock");
        if inner.day != Some(day) {
            if inner.day.is_some() {
                inner.secret = rand::rng().random();
                inner.seen.clear();
            }
            inner.day = Some(day);
        }
        inner.seen.retain(|_, at| now.duration_since(*at) < REPEAT);
        Pending {
            items: std::mem::take(&mut inner.pending),
            site: std::mem::take(&mut inner.site),
            sources: std::mem::take(&mut inner.sources),
        }
    }

    /// Puts counts back that couldn't be written, for the next attempt.
    fn put_back(&self, counts: Pending) {
        let mut inner = self.inner.lock().expect("counters lock");
        for (target, tally) in counts.items {
            inner.pending.entry(target).or_default().merge(tally);
        }
        for (kind, n) in counts.site {
            inner.add_site(kind, n);
        }
        for (source, n) in counts.sources {
            inner.add_source(source, n);
        }
    }

    #[cfg(test)]
    pub fn pending(&self) -> HashMap<Target, Tally> {
        self.inner.lock().expect("counters lock").pending.clone()
    }

    #[cfg(test)]
    pub fn pending_site(&self) -> HashMap<SiteKind, i32> {
        self.inner.lock().expect("counters lock").site.clone()
    }

    #[cfg(test)]
    pub fn pending_sources(&self) -> HashMap<String, i32> {
        self.inner.lock().expect("counters lock").sources.clone()
    }
}

/// Counts an event for a request that was just answered, if the request
/// counts: in its own task, so the answer never waits for it. `owner` is
/// the album's owner, whose own visits don't count.
pub fn count(
    state: &AppState,
    headers: &HeaderMap,
    ip: IpAddr,
    owner: Uuid,
    target: Target,
    event: Event,
) {
    count_with_referrer(state, headers, ip, owner, target, event, None);
}

/// [`count`], with the address of the page that led the visitor here.
pub fn count_with_referrer(
    state: &AppState,
    headers: &HeaderMap,
    ip: IpAddr,
    owner: Uuid,
    target: Target,
    event: Event,
    referrer: Option<String>,
) {
    in_background(state, headers, move |state, headers| async move {
        match requester(&state, &headers, ip).await? {
            Requester::Crawler(engine) if event == Event::View => {
                let (Target::Album(id) | Target::Item(id)) = target;
                state.counters.record_site(
                    engine.into(),
                    &id.to_string(),
                    ip,
                    user_agent(&headers),
                    Instant::now(),
                );
            }
            Requester::Person(person) if person.counts_in_album_of(owner) => {
                state
                    .counters
                    .record(target, event, ip, &person.agent, Instant::now());
                if event == Event::View {
                    visit(&state, &person, ip, referrer.as_deref()).await?;
                }
            }
            _ => {}
        }
        Ok(())
    });
}

/// Counts a view of a page that isn't an album or photo. These pages open
/// without the bot check, so visitors count without it, too; `key` tells
/// pages of one kind apart. Admins don't count.
pub fn count_page(
    state: &AppState,
    headers: &HeaderMap,
    ip: IpAddr,
    page: SiteKind,
    key: String,
    referrer: Option<String>,
) {
    in_background(state, headers, move |state, headers| async move {
        let agent = user_agent(&headers);
        let now = Instant::now();
        match requester(&state, &headers, ip).await? {
            Requester::Crawler(engine) => {
                let key = format!("{} {key}", page.as_str());
                state
                    .counters
                    .record_site(engine.into(), &key, ip, agent, now);
            }
            Requester::Person(person) if !person.is_admin() => {
                state.counters.record_site(page, &key, ip, agent, now);
                if person.passed {
                    visit(&state, &person, ip, referrer.as_deref()).await?;
                }
            }
            _ => {}
        }
        Ok(())
    });
}

/// Counts where a visitor who just solved the bot check came from.
pub fn count_source(state: &AppState, headers: &HeaderMap, ip: IpAddr, referrer: Option<String>) {
    in_background(state, headers, move |state, headers| async move {
        if let Requester::Person(person) = requester(&state, &headers, ip).await? {
            sources(&state, &person.agent, ip, referrer.as_deref()).await?;
        }
        Ok(())
    });
}

fn in_background<F, R>(state: &AppState, headers: &HeaderMap, work: F)
where
    F: FnOnce(AppState, HeaderMap) -> R + Send + 'static,
    R: Future<Output = anyhow::Result<()>> + Send,
{
    let state = state.clone();
    let headers = headers.clone();
    tokio::spawn(async move {
        if let Err(error) = work(state, headers).await {
            tracing::warn!("cannot decide whether a request counts: {error:#}");
        }
    });
}

/// What a visitor's view says about the visit: the device, and where they
/// came from. Only for visitors who passed the bot check or are signed in.
async fn visit(
    state: &AppState,
    person: &Person,
    ip: IpAddr,
    referrer: Option<&str>,
) -> anyhow::Result<()> {
    state.counters.record_site(
        device(&person.agent).into(),
        "",
        ip,
        &person.agent,
        Instant::now(),
    );
    sources(state, &person.agent, ip, referrer).await
}

async fn sources(
    state: &AppState,
    agent: &str,
    ip: IpAddr,
    referrer: Option<&str>,
) -> anyhow::Result<()> {
    let Some(source) = referrer.and_then(|r| source(r, state.public_url.as_deref())) else {
        return Ok(());
    };
    if state.settings.get(&COUNTS_SOURCES).await? {
        state
            .counters
            .record_source(source, ip, agent, Instant::now());
    }
    Ok(())
}

/// Where a visitor came from, from the address of the page that led here:
/// host and path, never the query, fragment, credentials or scheme, which can
/// hold search terms and identifiers. Empty for "other": apps, IP addresses
/// and names of local networks. `None` for this site itself and for anything
/// that isn't an address.
fn source(referrer: &str, public_url: Option<&str>) -> Option<String> {
    let url = reqwest::Url::parse(referrer.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return Some(String::new());
    }
    let host = url.host_str()?.trim_end_matches('.').to_owned();
    let own = public_url.and_then(|u| reqwest::Url::parse(u).ok());
    if own.is_some_and(|u| u.host_str() == Some(host.as_str())) {
        return None;
    }
    let local = [".local", ".localhost", ".lan", ".internal", ".home.arpa"]
        .iter()
        .any(|end| host.ends_with(end));
    // IPv6 addresses have no dot, except those that end in an IPv4 address.
    if local
        || !host.contains('.')
        || host.starts_with('[')
        || host.parse::<std::net::Ipv4Addr>().is_ok()
    {
        return Some(String::new());
    }
    let path = url.path().trim_end_matches('/');
    let full = format!("{host}{path}");
    // The secret of an unlisted album (`/a/{slug}~{secret}`), here under
    // another name or on another Leafshutter site, is never kept.
    if path.contains('~') || path.to_ascii_lowercase().contains("%7e") || full.len() > SOURCE_LENGTH
    {
        return Some(if host.len() > SOURCE_LENGTH {
            String::new()
        } else {
            host
        });
    }
    Some(full)
}

/// The request's user agent, empty without one.
pub fn user_agent(headers: &HeaderMap) -> &str {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
}

/// The client's address, for handlers that must answer even without one
/// (media files): `None` when the connection's address is unknown, and the
/// request then isn't counted.
pub fn client_ip(
    state: &AppState,
    extensions: &axum::http::Extensions,
    headers: &HeaderMap,
) -> Option<IpAddr> {
    use axum::extract::ConnectInfo;
    use axum::extract::connect_info::MockConnectInfo;
    let peer = extensions
        .get::<ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0)
        .or_else(|| {
            extensions
                .get::<MockConnectInfo<std::net::SocketAddr>>()
                .map(|c| c.0)
        })?;
    Some(state.auth.proxies.client_ip(peer, headers))
}

/// Who sent a request, as far as counting needs to know.
enum Requester {
    /// A verified search engine crawler.
    Crawler(Engine),
    Person(Box<Person>),
    /// API tokens, link-preview bots and other automated clients.
    Program,
}

struct Person {
    agent: String,
    user: Option<SessionUser>,
    /// Signed in, or past the bot check (or it is off).
    passed: bool,
}

impl Person {
    /// Signed-in users count unless it's their album; everyone else once
    /// they passed the bot check.
    fn counts_in_album_of(&self, owner: Uuid) -> bool {
        self.passed && self.user.as_ref().is_none_or(|u| u.user_id != owner)
    }

    fn is_admin(&self) -> bool {
        self.user
            .as_ref()
            .and_then(|u| u.actor().ok())
            .is_some_and(|a| a.role.is_admin())
    }
}

async fn requester(state: &AppState, headers: &HeaderMap, ip: IpAddr) -> anyhow::Result<Requester> {
    if crate::auth::tokens::from_headers(headers).is_some() {
        return Ok(Requester::Program);
    }
    // Before the user agent: crawlers name themselves there, too, but only
    // their address proves it.
    if let Some(engine) = state
        .crawlers
        .verified(&state.db, &state.settings, ip)
        .await?
    {
        return Ok(Requester::Crawler(engine));
    }
    let agent = user_agent(headers);
    if is_automated(Some(agent)) {
        return Ok(Requester::Program);
    }
    let user = crate::auth::user_from_headers(state, headers)
        .await
        .ok()
        .flatten();
    let passed = user.is_some() || crate::check::cookie_or_off(state, headers).await?;
    Ok(Requester::Person(Box::new(Person {
        agent: agent.to_owned(),
        user,
        passed,
    })))
}

/// Today in the site's time zone.
pub(crate) async fn today(state: &AppState) -> anyhow::Result<Date> {
    let zone = state.settings.get(&crate::settings::SITE_TIME_ZONE).await?;
    let (year, month, day) = local_day(OffsetDateTime::now_utc().unix_timestamp(), &zone);
    Ok(Date::from_calendar_date(
        i32::from(year),
        Month::try_from(u8::try_from(month)?)?,
        u8::try_from(day)?,
    )?)
}

/// Writes the pending counts. Counts that can't be written stay pending.
pub async fn flush(state: &AppState) -> anyhow::Result<()> {
    let day = today(state).await?;
    let counts = state.counters.take(day, Instant::now());
    if counts.is_empty() {
        return Ok(());
    }
    if let Err(error) = write(&state.db, day, &counts).await {
        state.counters.put_back(counts);
        return Err(error.into());
    }
    Ok(())
}

async fn write(db: &sqlx::PgPool, day: Date, counts: &Pending) -> sqlx::Result<()> {
    let mut albums = Columns::default();
    let mut items = Columns::default();
    for (target, tally) in &counts.items {
        match target {
            Target::Album(id) => albums.push(*id, *tally),
            Target::Item(id) => items.push(*id, *tally),
        }
    }
    let mut tx = db.begin().await?;
    // Albums and items deleted since are left out.
    if !albums.ids.is_empty() {
        sqlx::query!(
            "INSERT INTO album_counts (album_id, day, views, downloads, shares)
             SELECT c.id, $1, c.views, c.downloads, c.shares
             FROM unnest($2::uuid[], $3::int[], $4::int[], $5::int[]) AS c (id, views, downloads, shares)
             JOIN albums a ON a.id = c.id
             ON CONFLICT (album_id, day) DO UPDATE
             SET views = album_counts.views + EXCLUDED.views,
                 downloads = album_counts.downloads + EXCLUDED.downloads,
                 shares = album_counts.shares + EXCLUDED.shares",
            day,
            &albums.ids,
            &albums.views,
            &albums.downloads,
            &albums.shares,
        )
        .execute(&mut *tx)
        .await?;
    }
    if !items.ids.is_empty() {
        sqlx::query!(
            "INSERT INTO media_counts (item_id, day, views, downloads, shares)
             SELECT c.id, $1, c.views, c.downloads, c.shares
             FROM unnest($2::uuid[], $3::int[], $4::int[], $5::int[]) AS c (id, views, downloads, shares)
             JOIN media_items m ON m.id = c.id
             ON CONFLICT (item_id, day) DO UPDATE
             SET views = media_counts.views + EXCLUDED.views,
                 downloads = media_counts.downloads + EXCLUDED.downloads,
                 shares = media_counts.shares + EXCLUDED.shares",
            day,
            &items.ids,
            &items.views,
            &items.downloads,
            &items.shares,
        )
        .execute(&mut *tx)
        .await?;
    }
    if !counts.site.is_empty() {
        let (kinds, numbers): (Vec<String>, Vec<i32>) = counts
            .site
            .iter()
            .map(|(kind, n)| (kind.as_str().to_owned(), *n))
            .unzip();
        sqlx::query!(
            "INSERT INTO site_counts (day, kind, count)
             SELECT $1, c.kind, c.count FROM unnest($2::text[], $3::int[]) AS c (kind, count)
             ON CONFLICT (day, kind) DO UPDATE SET count = site_counts.count + EXCLUDED.count",
            day,
            &kinds,
            &numbers,
        )
        .execute(&mut *tx)
        .await?;
    }
    if !counts.sources.is_empty() {
        write_sources(&mut tx, day, &counts.sources).await?;
    }
    tx.commit().await
}

/// Adds to the day's sources. Once the day has [`SOURCES_PER_DAY`] different
/// ones, new ones count as "other".
async fn write_sources(
    db: &mut sqlx::PgConnection,
    day: Date,
    counts: &HashMap<String, i32>,
) -> sqlx::Result<()> {
    let mut known: HashSet<String> = sqlx::query_scalar!(
        "SELECT source FROM source_counts WHERE day = $1 AND source <> ''",
        day
    )
    .fetch_all(&mut *db)
    .await?
    .into_iter()
    .collect();
    let mut rows: HashMap<&str, i32> = HashMap::new();
    for (source, n) in counts {
        let kept = known.contains(source)
            || (!source.is_empty()
                && known.len() < SOURCES_PER_DAY
                && known.insert(source.clone()));
        let slot = rows.entry(if kept { source } else { "" }).or_default();
        *slot = slot.saturating_add(*n);
    }
    let (sources, numbers): (Vec<String>, Vec<i32>) =
        rows.into_iter().map(|(s, n)| (s.to_owned(), n)).unzip();
    sqlx::query!(
        "INSERT INTO source_counts (day, source, count)
         SELECT $1, c.source, c.count FROM unnest($2::text[], $3::int[]) AS c (source, count)
         ON CONFLICT (day, source) DO UPDATE SET count = source_counts.count + EXCLUDED.count",
        day,
        &sources,
        &numbers,
    )
    .execute(&mut *db)
    .await?;
    Ok(())
}

/// Deletes counts of where visitors came from that are older than the
/// setting allows; by default, none are. Run by the worker.
pub async fn remove_old_sources(db: &sqlx::PgPool, settings: &Settings) -> anyhow::Result<u64> {
    let months = settings.get(&COUNTS_SOURCES_MONTHS).await?;
    if months == 0 {
        return Ok(0);
    }
    Ok(sqlx::query!(
        "DELETE FROM source_counts WHERE day < current_date - make_interval(months => $1)",
        i32::try_from(months)?,
    )
    .execute(db)
    .await?
    .rows_affected())
}

#[derive(Default)]
struct Columns {
    ids: Vec<Uuid>,
    views: Vec<i32>,
    downloads: Vec<i32>,
    shares: Vec<i32>,
}

impl Columns {
    fn push(&mut self, id: Uuid, tally: Tally) {
        self.ids.push(id);
        self.views.push(tally.views);
        self.downloads.push(tally.downloads);
        self.shares.push(tally.shares);
    }
}

/// Writes the counts every few seconds, until the server stops.
pub async fn run(state: AppState) {
    let mut every = tokio::time::interval(FLUSH_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        if let Err(error) = flush(&state).await {
            tracing::warn!("cannot write counts; trying again shortly: {error:#}");
        }
    }
}

#[cfg(test)]
mod tests;
