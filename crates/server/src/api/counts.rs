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
use time::Date;
use utoipa::ToSchema;
use uuid::Uuid;

use super::AppState;
use super::albums::{AlbumQuery, album_for, open_album};
use super::error::{ApiError, ErrorBody};
use crate::albums::AlbumRow;
use crate::auth::{ClientIp, CurrentUser, MaybeUser};
use crate::counters::{Event, Target};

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

impl Window {
    fn add(&mut self, other: &Self) {
        for (a, b) in [
            (&mut self.last_30_days, &other.last_30_days),
            (&mut self.all_time, &other.all_time),
        ] {
            a.views += b.views;
            a.downloads += b.downloads;
            a.shares += b.shares;
        }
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
    crate::counters::count(&state, &headers, ip, album.row.owner_id, target, event);
    Ok(StatusCode::NO_CONTENT)
}

/// One day's counts.
#[derive(Debug, Serialize, ToSchema)]
pub struct DayCounts {
    /// `YYYY-MM-DD`, in the site's time zone.
    pub day: String,
    #[serde(flatten)]
    pub counts: Counts,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TopAlbum {
    /// Short ID.
    pub id: String,
    pub title: String,
    /// Its own counts (page, archive, share button), last 30 days.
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
    /// Last 30 days.
    #[serde(flatten)]
    pub counts: Counts,
}

/// The numbers for the Status section.
#[derive(Debug, Serialize, ToSchema)]
pub struct CountStatistics {
    /// Albums and photos together, per day, for the last 30 days, oldest
    /// first. Days without counts are zero.
    pub days: Vec<DayCounts>,
    /// Albums and photos together.
    pub totals: Window,
    /// The most viewed albums and photos of the last 30 days, most first.
    pub top_albums: Vec<TopAlbum>,
    pub top_photos: Vec<TopPhoto>,
}

const TOP: i64 = 10;

/// Views, downloads and shares of the whole site: per day for the last 30
/// days, totals, and the most viewed albums and photos. For admins.
#[utoipa::path(
    get,
    path = "/api/v1/admin/counts",
    tag = "admin",
    responses(
        (status = OK, body = CountStatistics),
        (status = UNAUTHORIZED, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    )
)]
pub async fn statistics(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<CountStatistics>, ApiError> {
    user.permit(InstanceAction::ManageJobs)?;
    let since = since(&state).await?;
    let rows = sqlx::query!(
        r#"SELECT day AS "day!", sum(views)::bigint AS "views!",
                  sum(downloads)::bigint AS "downloads!", sum(shares)::bigint AS "shares!"
           FROM (SELECT day, views, downloads, shares FROM album_counts WHERE day >= $1
                 UNION ALL
                 SELECT day, views, downloads, shares FROM media_counts WHERE day >= $1) c
           GROUP BY day"#,
        since,
    )
    .fetch_all(&state.db)
    .await?;
    let by_day: HashMap<Date, Counts> = rows
        .into_iter()
        .map(|r| {
            (
                r.day,
                Counts {
                    views: r.views,
                    downloads: r.downloads,
                    shares: r.shares,
                },
            )
        })
        .collect();
    let mut totals = Window::default();
    let days = (0..RECENT_DAYS)
        .map(|n| {
            let day = since + time::Duration::days(n);
            let counts = by_day.get(&day).copied().unwrap_or_default();
            totals.add(&Window {
                last_30_days: counts,
                all_time: Counts::default(),
            });
            DayCounts {
                day: format!(
                    "{:04}-{:02}-{:02}",
                    day.year(),
                    u8::from(day.month()),
                    day.day()
                ),
                counts,
            }
        })
        .collect();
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
    Ok(Json(CountStatistics {
        days,
        totals,
        top_albums,
        top_photos,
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
