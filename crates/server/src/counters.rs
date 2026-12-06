//! Counters (#101): views, downloads and share-button uses per item and day,
//! counted on the server. See `docs/privacy-security.md#counters`.
//!
//! - A request that counts is reduced at once to a hash of a secret, the
//!   event, the item, the client's address and its user agent. The secret is
//!   random, exists only in this process's memory and changes every day, so
//!   the hashes can't be linked to an address afterwards, nor across days.
//!   The hash only answers "did this visitor do this to this item in the
//!   last 30 minutes?"; it is forgotten after that, and never written down.
//! - Counts collect in memory and are added to `album_counts` and
//!   `media_counts` every few seconds, and once more when the server stops.
//!   A crash loses at most those seconds.
//! - Deciding whether a request counts runs in its own task, so it never
//!   holds up the page or file being sent.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, header};
use leafshutter_core::counts::{REPEAT_MINUTES, is_automated, local_day};
use rand::RngExt;
use sha2::{Digest, Sha256};
use time::{Date, Month, OffsetDateTime};
use uuid::Uuid;

use crate::api::AppState;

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
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            secret: rand::rng().random(),
            day: None,
            seen: HashMap::new(),
            pending: HashMap::new(),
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
        let mut hasher = Sha256::new();
        hasher.update(inner.secret);
        hasher.update(event.tag());
        match target {
            Target::Album(id) => {
                hasher.update(b"album");
                hasher.update(id.as_bytes());
            }
            Target::Item(id) => {
                hasher.update(b"item");
                hasher.update(id.as_bytes());
            }
        }
        hasher.update(ip.to_canonical().to_string().as_bytes());
        hasher.update([0]);
        hasher.update(user_agent.as_bytes());
        let hash: [u8; 32] = hasher.finalize().into();
        if inner
            .seen
            .get(&hash)
            .is_some_and(|at| now.duration_since(*at) < REPEAT)
        {
            return false;
        }
        inner.seen.insert(hash, now);
        inner.pending.entry(target).or_default().add(event, 1);
        true
    }

    /// Takes the pending counts. On a new day, the secret changes and every
    /// remembered hash is forgotten; hashes older than 30 minutes go anyway.
    fn take(&self, day: Date, now: Instant) -> HashMap<Target, Tally> {
        let mut inner = self.inner.lock().expect("counters lock");
        if inner.day != Some(day) {
            if inner.day.is_some() {
                inner.secret = rand::rng().random();
                inner.seen.clear();
            }
            inner.day = Some(day);
        }
        inner.seen.retain(|_, at| now.duration_since(*at) < REPEAT);
        std::mem::take(&mut inner.pending)
    }

    /// Puts counts back that couldn't be written, for the next attempt.
    fn put_back(&self, counts: HashMap<Target, Tally>) {
        let mut inner = self.inner.lock().expect("counters lock");
        for (target, tally) in counts {
            inner.pending.entry(target).or_default().merge(tally);
        }
    }

    #[cfg(test)]
    pub fn pending(&self) -> HashMap<Target, Tally> {
        self.inner.lock().expect("counters lock").pending.clone()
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
    let state = state.clone();
    let headers = headers.clone();
    tokio::spawn(async move {
        match counts(&state, &headers, ip, owner).await {
            Ok(Some(agent)) => {
                state
                    .counters
                    .record(target, event, ip, &agent, Instant::now());
            }
            Ok(None) => {}
            Err(error) => tracing::warn!("cannot decide whether a request counts: {error:#}"),
        }
    });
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

/// Whether a request counts; if so, its user agent. Not counted: programs
/// (API tokens, link-preview bots and other automated clients, verified
/// search engine crawlers), browsers that haven't passed the bot check, and
/// signed-in users in their own albums.
pub async fn counts(
    state: &AppState,
    headers: &HeaderMap,
    ip: IpAddr,
    owner: Uuid,
) -> anyhow::Result<Option<String>> {
    if crate::auth::tokens::from_headers(headers).is_some() {
        return Ok(None);
    }
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if is_automated(agent.as_deref()) {
        return Ok(None);
    }
    let agent = agent.unwrap_or_default();
    // Signed-in users skip the bot check; they count unless it's their album.
    if let Some(user) = crate::auth::user_from_headers(state, headers)
        .await
        .ok()
        .flatten()
    {
        return Ok((user.user_id != owner).then_some(agent));
    }
    if !crate::check::cookie_or_off(state, headers).await? {
        return Ok(None);
    }
    if state
        .crawlers
        .verified(&state.db, &state.settings, ip)
        .await?
        .is_some()
    {
        return Ok(None);
    }
    Ok(Some(agent))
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

async fn write(db: &sqlx::PgPool, day: Date, counts: &HashMap<Target, Tally>) -> sqlx::Result<()> {
    let mut albums = Columns::default();
    let mut items = Columns::default();
    for (target, tally) in counts {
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
    tx.commit().await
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
