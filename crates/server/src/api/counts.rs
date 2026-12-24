//! Counters (#101, #102): visitors' views and shares, the numbers in the
//! settings area, and the counts visitors may see. Counting itself is in
//! [`crate::counters`]; downloads are counted where they are sent.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use leafshutter_core::counts::shown_to_visitors;
use leafshutter_core::ids::ShortId;
use leafshutter_core::permissions::{AlbumAction, InstanceAction};
use serde::{Deserialize, Serialize};
use time::{Date, Duration, Month};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::AppState;
use super::albums::{AlbumQuery, album_for, open_album};
use super::error::{ApiError, ErrorBody};
use crate::albums::AlbumRow;
use crate::auth::{ClientIp, CurrentUser, MaybeUser};
use crate::counters::{Event, SiteKind, Target};

/// How many days "the last 30 days" are, today included.
pub const RECENT_DAYS: i64 = 30;

/// Views, downloads and uses of the share button.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct Counts {
    pub views: i64,
    pub downloads: i64,
    pub shares: i64,
}

/// Counts over the last 30 days and over all time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct Window {
    pub last_30_days: Counts,
    pub all_time: Counts,
}

impl Counts {
    fn add(&mut self, other: &Self) {
        self.views += other.views;
        self.downloads += other.downloads;
        self.shares += other.shares;
    }
}

impl Window {
    fn add(&mut self, other: &Self) {
        self.last_30_days.add(&other.last_30_days);
        self.all_time.add(&other.all_time);
    }
}

/// The counts visitors may see, all time. A counter the album doesn't show
/// is null.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct PublicCounts {
    pub views: Option<i64>,
    pub downloads: Option<i64>,
    pub shares: Option<i64>,
}

/// Which counters visitors see in an album.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Shown {
    pub views: bool,
    pub downloads: bool,
    pub shares: bool,
}

impl Shown {
    fn any(self) -> bool {
        self.views || self.downloads || self.shares
    }
}

/// The site's choices: whether visitors see each counter in albums that
/// don't choose for themselves.
pub(crate) async fn site_shown(state: &AppState) -> Result<Shown, ApiError> {
    use crate::settings::{COUNTS_PUBLIC_DOWNLOADS, COUNTS_PUBLIC_SHARES, COUNTS_PUBLIC_VIEWS};
    Ok(Shown {
        views: state.settings.get(&COUNTS_PUBLIC_VIEWS).await?,
        downloads: state.settings.get(&COUNTS_PUBLIC_DOWNLOADS).await?,
        shares: state.settings.get(&COUNTS_PUBLIC_SHARES).await?,
    })
}

/// Which counters visitors see in this album.
pub(crate) async fn shown(state: &AppState, row: &AlbumRow) -> Result<Shown, ApiError> {
    let site = site_shown(state).await?;
    Ok(Shown {
        views: shown_to_visitors(site.views, row.show_views),
        downloads: shown_to_visitors(site.downloads, row.show_downloads),
        shares: shown_to_visitors(site.shares, row.show_shares),
    })
}

/// What visitors see of an album's or photo's counts, or nothing when the
/// album shows none.
pub(crate) async fn public_counts(
    state: &AppState,
    row: &AlbumRow,
    target: Target,
) -> Result<Option<PublicCounts>, ApiError> {
    let shown = shown(state, row).await?;
    if !shown.any() {
        return Ok(None);
    }
    let since = since(state).await?;
    let window = match target {
        Target::Album(id) => album_windows(&state.db, &[id], since).await?.remove(&id),
        Target::Item(id) => item_windows(&state.db, &[id], since).await?.remove(&id),
    }
    .unwrap_or_default()
    .all_time;
    Ok(Some(PublicCounts {
        views: shown.views.then_some(window.views),
        downloads: shown.downloads.then_some(window.downloads),
        shares: shown.shares.then_some(window.shares),
    }))
}

/// The first day of the last 30 days, in the site's time zone.
pub(crate) async fn since(state: &AppState) -> Result<Date, ApiError> {
    let today = crate::counters::today(state).await?;
    Ok(today - time::Duration::days(RECENT_DAYS - 1))
}

/// Albums' own counts: their pages, archives and share buttons.
pub(crate) async fn album_windows(
    db: &sqlx::PgPool,
    albums: &[Uuid],
    since: Date,
) -> sqlx::Result<HashMap<Uuid, Window>> {
    let rows = sqlx::query!(
        r#"SELECT album_id AS id,
                  coalesce(sum(views) FILTER (WHERE day >= $2), 0)::bigint AS "recent_views!",
                  coalesce(sum(downloads) FILTER (WHERE day >= $2), 0)::bigint AS "recent_downloads!",
                  coalesce(sum(shares) FILTER (WHERE day >= $2), 0)::bigint AS "recent_shares!",
                  sum(views)::bigint AS "views!", sum(downloads)::bigint AS "downloads!",
                  sum(shares)::bigint AS "shares!"
           FROM album_counts WHERE album_id = ANY($1) GROUP BY album_id"#,
        albums,
        since,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r.id,
                Window {
                    last_30_days: Counts {
                        views: r.recent_views,
                        downloads: r.recent_downloads,
                        shares: r.recent_shares,
                    },
                    all_time: Counts {
                        views: r.views,
                        downloads: r.downloads,
                        shares: r.shares,
                    },
                },
            )
        })
        .collect())
}

/// Photos' and videos' counts.
pub(crate) async fn item_windows(
    db: &sqlx::PgPool,
    items: &[Uuid],
    since: Date,
) -> sqlx::Result<HashMap<Uuid, Window>> {
    let rows = sqlx::query!(
        r#"SELECT item_id AS id,
                  coalesce(sum(views) FILTER (WHERE day >= $2), 0)::bigint AS "recent_views!",
                  coalesce(sum(downloads) FILTER (WHERE day >= $2), 0)::bigint AS "recent_downloads!",
                  coalesce(sum(shares) FILTER (WHERE day >= $2), 0)::bigint AS "recent_shares!",
                  sum(views)::bigint AS "views!", sum(downloads)::bigint AS "downloads!",
                  sum(shares)::bigint AS "shares!"
           FROM media_counts WHERE item_id = ANY($1) GROUP BY item_id"#,
        items,
        since,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r.id,
                Window {
                    last_30_days: Counts {
                        views: r.recent_views,
                        downloads: r.recent_downloads,
                        shares: r.recent_shares,
                    },
                    all_time: Counts {
                        views: r.views,
                        downloads: r.downloads,
                        shares: r.shares,
                    },
                },
            )
        })
        .collect())
}

/// How a list is sorted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, ToSchema)]
pub enum ListSort {
    /// The list's usual order.
    #[default]
    #[serde(rename = "default")]
    Default,
    /// Most viewed in the last 30 days first.
    #[serde(rename = "views_30d")]
    ViewsRecent,
    /// Most viewed of all time first.
    #[serde(rename = "views_all")]
    ViewsAll,
}

impl ListSort {
    /// From which day views count for the order; `None`: the usual order.
    pub(crate) async fn views_since(self, state: &AppState) -> Result<Option<Date>, ApiError> {
        Ok(match self {
            Self::Default => None,
            Self::ViewsRecent => Some(since(state).await?),
            Self::ViewsAll => Some(time::macros::date!(0001 - 01 - 01)),
        })
    }
}

/// What a visitor did that the page reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum VisitorEvent {
    /// Opened the album's page, or a photo (its page or the overlay).
    View,
    /// Used the share or copy-link button.
    Share,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct EventBody {
    pub event: VisitorEvent,
    /// Short ID of the photo or video; without it, the album itself.
    pub item: Option<String>,
    /// The address of the page that led the visitor here, for views. Kept
    /// only while the site counts it, without anything after `?` or `#`.
    pub referrer: Option<String>,
}

/// Reports a view or a use of the share button, for the counters. Album and
/// photo pages report their views from the server; the overlay and the
/// share button from the browser. Answers 204 whether or not the request
/// counted: programs, browsers without the bot check, repeats within 30
/// minutes and signed-in users in their own albums don't. Needs no CSRF
/// token: a request from another site carries neither the session nor the
/// bot-check cookie (both `SameSite=Lax`), so it never counts.
#[utoipa::path(
    post,
    path = "/api/v1/albums/{id}/events",
    tag = "albums",
    request_body = EventBody,
    params(("id" = String, Path), AlbumQuery),
    responses(
        (status = NO_CONTENT),
        (status = NOT_FOUND, body = ErrorBody),
        (status = UNAUTHORIZED, body = ErrorBody, description = "The album needs a password"),
    ),
    security((), ("session" = []))
)]
pub async fn report_event(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Path(id): Path<String>,
    Query(query): Query<AlbumQuery>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(body): Json<EventBody>,
) -> Result<StatusCode, ApiError> {
    let visit = crate::unlocks::Visit::from_headers(&headers);
    let album = open_album(&state, user.as_ref(), &visit, &id, query.secret.as_deref()).await?;
    let target = match &body.item {
        None => Target::Album(album.row.id),
        Some(item) => {
            ShortId::parse(item).map_err(|_| ApiError::NotFound)?;
            let found = sqlx::query_scalar!(
                "SELECT id FROM media_items
                 WHERE short_id = $1 AND album_id = $2 AND trashed_at IS NULL
                   AND processed_at IS NOT NULL AND hidden_at IS NULL",
                item,
                album.row.id,
            )
            .fetch_optional(&state.db)
            .await?
            .ok_or(ApiError::NotFound)?;
            Target::Item(found)
        }
    };
    let event = match body.event {
        VisitorEvent::View => Event::View,
        VisitorEvent::Share => Event::Share,
    };
    crate::counters::count_with_referrer(
        &state,
        &headers,
        ip,
        album.row.owner_id,
        target,
        event,
        body.referrer,
    );
    Ok(StatusCode::NO_CONTENT)
}

/// A page that isn't an album or photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SitePage {
    Home,
    Category,
    Tag,
    Profile,
    Search,
    /// One of the site's own pages, such as a legal notice.
    Custom,
}

impl From<SitePage> for SiteKind {
    fn from(page: SitePage) -> Self {
        match page {
            SitePage::Home => Self::PageHome,
            SitePage::Category => Self::PageCategory,
            SitePage::Tag => Self::PageTag,
            SitePage::Profile => Self::PageProfile,
            SitePage::Search => Self::PageSearch,
            SitePage::Custom => Self::PageCustom,
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PageViewBody {
    pub page: SitePage,
    /// The page's slug or username. It only tells repeats of one page from
    /// views of another, and is never kept. Never send search terms.
    pub key: Option<String>,
    /// The address of the page that led the visitor here. Kept only while
    /// the site counts it, without anything after `?` or `#`.
    pub referrer: Option<String>,
}

/// Reports a view of a page that isn't an album or photo, for the counters.
/// The web app sends it when it shows such a page. Answers 204 whether or
/// not the request counted: programs, repeats within 30 minutes and
/// signed-in admins don't.
#[utoipa::path(
    post,
    path = "/api/v1/events",
    tag = "site",
    request_body = PageViewBody,
    responses((status = NO_CONTENT)),
    security((), ("session" = []))
)]
pub async fn report_page_view(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(body): Json<PageViewBody>,
) -> StatusCode {
    crate::counters::count_page(
        &state,
        &headers,
        ip,
        body.page.into(),
        body.key.unwrap_or_default(),
        body.referrer,
    );
    StatusCode::NO_CONTENT
}

/// Which time the statistics cover.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum Period {
    /// The last 30 days, today included, day by day.
    #[default]
    #[serde(rename = "30d")]
    Days30,
    /// This month and the 11 before it, month by month.
    #[serde(rename = "12m")]
    Months12,
    /// Since the first count, month by month.
    #[serde(rename = "all")]
    All,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct StatisticsQuery {
    #[param(inline)]
    pub period: Option<Period>,
}

/// How long one point of a chart is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Day,
    Month,
}

/// The days a period covers, split into the points of a chart, and the
/// period it is compared with.
#[derive(Debug, PartialEq, Eq)]
struct Range {
    step: Step,
    start: Date,
    points: usize,
    /// First and last day of the period before, equally far into it.
    previous: Option<(Date, Date)>,
}

fn month_index(day: Date) -> i32 {
    day.year() * 12 + i32::from(u8::from(day.month())) - 1
}

/// The first day of the month `index` counts from year 0.
fn month_start(index: i32) -> Date {
    let month = u8::try_from(index.rem_euclid(12) + 1).expect("1 to 12");
    Date::from_calendar_date(
        index.div_euclid(12),
        Month::try_from(month).expect("1 to 12"),
        1,
    )
    .expect("the first exists in every month")
}

impl Range {
    /// `first`: the first day with any count.
    fn new(period: Period, today: Date, first: Option<Date>) -> Self {
        let month = month_index(today);
        match period {
            Period::Days30 => {
                let start = today - Duration::days(RECENT_DAYS - 1);
                Self {
                    step: Step::Day,
                    start,
                    points: usize::try_from(RECENT_DAYS).expect("a small number"),
                    previous: Some((
                        start - Duration::days(RECENT_DAYS),
                        start - Duration::days(1),
                    )),
                }
            }
            Period::Months12 => Self {
                step: Step::Month,
                start: month_start(month - 11),
                points: 12,
                // Up to the same day last year: this month isn't over yet.
                previous: Some((
                    month_start(month - 23),
                    today
                        .replace_year(today.year() - 1)
                        .unwrap_or_else(|_| today - Duration::days(366)),
                )),
            },
            Period::All => {
                let from = first.map_or(month, |f| month_index(f).min(month));
                Self {
                    step: Step::Month,
                    start: month_start(from),
                    points: usize::try_from(month - from + 1).unwrap_or(1),
                    previous: None,
                }
            }
        }
    }

    /// The first day of each point.
    fn starts(&self) -> Vec<String> {
        (0..self.points)
            .map(|n| {
                let n = i32::try_from(n).unwrap_or(i32::MAX);
                let day = match self.step {
                    Step::Day => self.start + Duration::days(n.into()),
                    Step::Month => month_start(month_index(self.start) + n),
                };
                format!(
                    "{:04}-{:02}-{:02}",
                    day.year(),
                    u8::from(day.month()),
                    day.day()
                )
            })
            .collect()
    }

    /// The point a day belongs to.
    fn point(&self, day: Date) -> Option<usize> {
        if day < self.start {
            return None;
        }
        let n = match self.step {
            Step::Day => (day - self.start).whole_days(),
            Step::Month => i64::from(month_index(day) - month_index(self.start)),
        };
        usize::try_from(n).ok().filter(|n| *n < self.points)
    }

    fn in_previous(&self, day: Date) -> bool {
        self.previous
            .is_some_and(|(from, to)| (from..=to).contains(&day))
    }

    /// The first day whose counts are needed.
    fn since(&self) -> Date {
        self.previous.map_or(self.start, |(from, _)| from)
    }

    /// Whether counting already ran through the whole period before, so
    /// that comparing with it says something.
    fn comparable(&self, first: Option<Date>) -> bool {
        self.previous
            .is_some_and(|(from, _)| first.is_some_and(|f| f <= from))
    }
}

/// Totals of albums and photos together.
#[derive(Debug, Default, Serialize, ToSchema)]
pub struct Totals {
    pub period: Counts,
    /// The period before; null for all time, and while there are no counts
    /// from that long ago.
    pub previous: Option<Counts>,
    pub all_time: Counts,
}

/// One number of the whole site over the period.
#[derive(Debug, Serialize, ToSchema)]
pub struct SiteSeries {
    pub kind: SiteKind,
    pub total: i64,
    /// The period before; null as in `totals`.
    pub previous: Option<i64>,
    /// One number per entry of `starts`.
    pub points: Vec<i64>,
}

/// Where visitors came from.
#[derive(Debug, Serialize, ToSchema)]
pub struct SourceCount {
    /// Host and path; null for all other sources together.
    pub source: Option<String>,
    pub count: i64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TopAlbum {
    /// Short ID.
    pub id: String,
    pub title: String,
    /// Its own counts (page, archive, share button) in the period.
    #[serde(flatten)]
    pub counts: Counts,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TopPhoto {
    /// Short ID.
    pub id: String,
    /// Short ID of its album.
    pub album: String,
    /// Its title, else its file name.
    pub name: String,
    pub image: Option<crate::media::images::Image>,
    /// In the period.
    #[serde(flatten)]
    pub counts: Counts,
}

/// The numbers for the Status section.
#[derive(Debug, Serialize, ToSchema)]
pub struct CountStatistics {
    pub period: Period,
    pub step: Step,
    /// The first day of each point of the charts, `YYYY-MM-DD` in the site's
    /// time zone, oldest first.
    pub starts: Vec<String>,
    /// Albums and photos together, per entry of `starts`.
    pub points: Vec<Counts>,
    pub totals: Totals,
    /// The most viewed albums and photos of the period, most first.
    pub top_albums: Vec<TopAlbum>,
    pub top_photos: Vec<TopPhoto>,
    /// The bot check, other pages, crawlers and devices: every kind, in a
    /// fixed order.
    pub site: Vec<SiteSeries>,
    /// Where most visitors came from in the period, most first.
    pub sources: Vec<SourceCount>,
    /// Whether sources are counted now (`counts.sources`).
    pub counts_sources: bool,
    /// Whether the bot check is on now (`bot_check.enabled`).
    pub bot_check: bool,
}

const TOP: i64 = 10;
const TOP_SOURCES: usize = 20;

/// The site's own numbers over a range: every kind, also those without any.
async fn site_series(db: &sqlx::PgPool, range: &Range) -> sqlx::Result<Vec<SiteSeries>> {
    let first = sqlx::query_scalar!("SELECT min(day) FROM site_counts")
        .fetch_one(db)
        .await?;
    let comparable = range.comparable(first);
    let mut series: Vec<SiteSeries> = SiteKind::ALL
        .into_iter()
        .map(|kind| SiteSeries {
            kind,
            total: 0,
            previous: comparable.then_some(0),
            points: vec![0; range.points],
        })
        .collect();
    let rows = sqlx::query!(
        "SELECT day, kind, count FROM site_counts WHERE day >= $1",
        range.since(),
    )
    .fetch_all(db)
    .await?;
    for row in rows {
        let Some(entry) = series.iter_mut().find(|s| s.kind.as_str() == row.kind) else {
            continue;
        };
        let count = i64::from(row.count);
        if let Some(point) = range.point(row.day) {
            entry.points[point] += count;
            entry.total += count;
        } else if range.in_previous(row.day)
            && let Some(previous) = &mut entry.previous
        {
            *previous += count;
        }
    }
    Ok(series)
}

/// Statistics of the whole site: views, downloads and shares over time, the
/// most viewed albums and photos, the bot check, other pages, search engine
/// crawlers, devices and where visitors came from. For admins.
#[utoipa::path(
    get,
    path = "/api/v1/admin/counts",
    tag = "admin",
    params(StatisticsQuery),
    responses(
        (status = OK, body = CountStatistics),
        (status = UNAUTHORIZED, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    )
)]
pub async fn statistics(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Query(query): Query<StatisticsQuery>,
) -> Result<Json<CountStatistics>, ApiError> {
    user.permit(InstanceAction::ManageJobs)?;
    let period = query.period.unwrap_or_default();
    let today = crate::counters::today(&state).await?;
    let first = sqlx::query_scalar!(
        "SELECT least((SELECT min(day) FROM album_counts), (SELECT min(day) FROM media_counts),
                      (SELECT min(day) FROM site_counts))"
    )
    .fetch_one(&state.db)
    .await?;
    let first_visit = sqlx::query_scalar!(
        "SELECT least((SELECT min(day) FROM album_counts), (SELECT min(day) FROM media_counts))"
    )
    .fetch_one(&state.db)
    .await?;
    let range = Range::new(period, today, first);
    let since = range.start;
    let rows = sqlx::query!(
        r#"SELECT day AS "day!", sum(views)::bigint AS "views!",
                  sum(downloads)::bigint AS "downloads!", sum(shares)::bigint AS "shares!"
           FROM (SELECT day, views, downloads, shares FROM album_counts WHERE day >= $1
                 UNION ALL
                 SELECT day, views, downloads, shares FROM media_counts WHERE day >= $1) c
           GROUP BY day"#,
        range.since(),
    )
    .fetch_all(&state.db)
    .await?;
    let mut points = vec![Counts::default(); range.points];
    let mut totals = Totals {
        previous: range.comparable(first_visit).then(Counts::default),
        ..Totals::default()
    };
    for row in rows {
        let counts = Counts {
            views: row.views,
            downloads: row.downloads,
            shares: row.shares,
        };
        if let Some(point) = range.point(row.day) {
            points[point].add(&counts);
            totals.period.add(&counts);
        } else if range.in_previous(row.day)
            && let Some(previous) = &mut totals.previous
        {
            previous.add(&counts);
        }
    }
    let all = sqlx::query!(
        r#"SELECT coalesce(sum(views), 0)::bigint AS "views!",
                  coalesce(sum(downloads), 0)::bigint AS "downloads!",
                  coalesce(sum(shares), 0)::bigint AS "shares!"
           FROM (SELECT views, downloads, shares FROM album_counts
                 UNION ALL SELECT views, downloads, shares FROM media_counts) c"#
    )
    .fetch_one(&state.db)
    .await?;
    totals.all_time = Counts {
        views: all.views,
        downloads: all.downloads,
        shares: all.shares,
    };

    let top_albums = sqlx::query!(
        r#"SELECT a.short_id, a.title, sum(c.views)::bigint AS "views!",
                  sum(c.downloads)::bigint AS "downloads!", sum(c.shares)::bigint AS "shares!"
           FROM album_counts c JOIN albums a ON a.id = c.album_id
           WHERE c.day >= $1 AND NOT a.effective_trashed
           GROUP BY a.id
           ORDER BY 3 DESC, 4 DESC, 5 DESC, a.title, a.id
           LIMIT $2"#,
        since,
        TOP,
    )
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|r| TopAlbum {
        id: r.short_id,
        title: r.title,
        counts: Counts {
            views: r.views,
            downloads: r.downloads,
            shares: r.shares,
        },
    })
    .collect();
    let photos = sqlx::query!(
        r#"SELECT m.id, m.short_id, a.short_id AS album,
                  coalesce(nullif(m.title, ''), m.original_filename) AS "name!",
                  sum(c.views)::bigint AS "views!", sum(c.downloads)::bigint AS "downloads!",
                  sum(c.shares)::bigint AS "shares!"
           FROM media_counts c JOIN media_items m ON m.id = c.item_id
           JOIN albums a ON a.id = m.album_id
           WHERE c.day >= $1 AND m.trashed_at IS NULL AND NOT a.effective_trashed
           GROUP BY m.id, a.short_id
           ORDER BY 5 DESC, 6 DESC, 7 DESC, m.id
           LIMIT $2"#,
        since,
        TOP,
    )
    .fetch_all(&state.db)
    .await?;
    let ids: Vec<Uuid> = photos.iter().map(|p| p.id).collect();
    let mut images =
        crate::media::images::for_items(&state.db, &ids, state.hdr_delivery().await?).await?;
    let top_photos = photos
        .into_iter()
        .map(|r| TopPhoto {
            image: images.remove(&r.id),
            id: r.short_id,
            album: r.album,
            name: r.name,
            counts: Counts {
                views: r.views,
                downloads: r.downloads,
                shares: r.shares,
            },
        })
        .collect();
    // "Other" comes last, whatever its number.
    let sources = sqlx::query!(
        r#"SELECT source, sum(count)::bigint AS "count!" FROM source_counts
           WHERE day >= $1 GROUP BY source ORDER BY source = '', 2 DESC, source"#,
        since,
    )
    .fetch_all(&state.db)
    .await?;
    let mut top_sources: Vec<SourceCount> = Vec::new();
    let mut other = 0;
    for row in sources {
        if row.source.is_empty() || top_sources.len() >= TOP_SOURCES {
            other += row.count;
        } else {
            top_sources.push(SourceCount {
                source: Some(row.source),
                count: row.count,
            });
        }
    }
    if other > 0 {
        top_sources.push(SourceCount {
            source: None,
            count: other,
        });
    }
    Ok(Json(CountStatistics {
        period,
        step: range.step,
        starts: range.starts(),
        points,
        totals,
        top_albums,
        top_photos,
        site: site_series(&state.db, &range).await?,
        sources: top_sources,
        counts_sources: state.settings.get(&crate::settings::COUNTS_SOURCES).await?,
        bot_check: state.settings.get(&crate::settings::BOT_CHECK).await?,
    }))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ItemCounts {
    /// Short ID of the photo or video.
    pub id: String,
    #[serde(flatten)]
    pub counts: Window,
}

/// An album's counts in the settings area.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlbumCounts {
    /// The album's own: its page, its archive and its share button.
    pub album: Window,
    /// Its photos and videos together.
    pub photos: Window,
    /// Each photo and video with any counts, most viewed (all time) first.
    pub items: Vec<ItemCounts>,
}

/// One album's own counts.
#[derive(Debug, Serialize, ToSchema)]
pub struct ManagedAlbumCounts {
    /// Short ID of the album.
    pub id: String,
    /// Its page, its archive and its share button; not its photos'.
    #[serde(flatten)]
    pub counts: Window,
}

/// The counts of the albums the signed-in user manages: their own, or every
/// album for admins, as in `GET /api/v1/admin/albums`. Albums without any
/// counts are left out.
#[utoipa::path(
    get,
    path = "/api/v1/admin/albums/counts",
    tag = "albums",
    responses(
        (status = OK, body = Vec<ManagedAlbumCounts>),
        (status = UNAUTHORIZED, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:read"]))
)]
pub async fn managed_album_counts(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Vec<ManagedAlbumCounts>>, ApiError> {
    user.permit(InstanceAction::CreateAlbum)?;
    let all = user.actor()?.role.is_admin();
    let rows = crate::albums::managed_by(&state.db, user.user_id, all).await?;
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let mut windows = album_windows(&state.db, &ids, since(&state).await?).await?;
    Ok(Json(
        rows.into_iter()
            .filter_map(|row| {
                Some(ManagedAlbumCounts {
                    counts: windows.remove(&row.id)?,
                    id: row.short_id,
                })
            })
            .collect(),
    ))
}

/// An album's counts and those of its photos and videos, for those who may
/// change the album.
#[utoipa::path(
    get,
    path = "/api/v1/albums/{id}/counts",
    tag = "albums",
    params(("id" = String, Path)),
    responses(
        (status = OK, body = AlbumCounts),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:read"]))
)]
pub async fn album_counts(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<AlbumCounts>, ApiError> {
    let opened = album_for(&state, &user, &id, AlbumAction::ManageMedia).await?;
    let since = since(&state).await?;
    let album = album_windows(&state.db, &[opened.row.id], since)
        .await?
        .remove(&opened.row.id)
        .unwrap_or_default();
    let items = sqlx::query!(
        "SELECT id, short_id FROM media_items WHERE album_id = $1 AND trashed_at IS NULL",
        opened.row.id
    )
    .fetch_all(&state.db)
    .await?;
    let ids: Vec<Uuid> = items.iter().map(|i| i.id).collect();
    let windows = item_windows(&state.db, &ids, since).await?;
    let mut photos = Window::default();
    let mut list: Vec<ItemCounts> = items
        .into_iter()
        .filter_map(|i| {
            let counts = *windows.get(&i.id)?;
            photos.add(&counts);
            Some(ItemCounts {
                id: i.short_id,
                counts,
            })
        })
        .collect();
    list.sort_by(|a, b| {
        b.counts
            .all_time
            .views
            .cmp(&a.counts.all_time.views)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(Json(AlbumCounts {
        album,
        photos,
        items: list,
    }))
}

#[cfg(test)]
mod tests;
