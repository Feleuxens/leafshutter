//! Counters in the API (#101, #102): what counts, what visitors see, the
//! numbers in the settings area, and "most viewed" lists that hold public
//! albums only.

use std::time::Duration;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{Date, Month};
use uuid::Uuid;

use super::{Period, Range};
use crate::api::AppState;
use crate::api::album_tests::{User, add_item, secret_of, set_visibility};
use crate::api::auth_tests::Browser;
use crate::counters::{SiteKind, Tally, Target};

async fn album_id(db: &PgPool, short_id: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM albums WHERE short_id = $1")
        .bind(short_id)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn item_id(db: &PgPool, short_id: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(short_id)
        .fetch_one(db)
        .await
        .unwrap()
}

/// A processed photo in the album.
async fn photo(db: &PgPool, album: &str) -> String {
    let item = add_item(db, album, "image", Some("2026-05-01T10:00:00Z")).await;
    sqlx::query("UPDATE media_items SET processed_at = now() WHERE short_id = $1")
        .bind(&item)
        .execute(db)
        .await
        .unwrap();
    item
}

/// Counting runs in its own task: waits until it has had its chance.
async fn pending(state: &AppState, target: Target, expected: Tally) -> Tally {
    for _ in 0..100 {
        let now = state
            .counters
            .pending()
            .get(&target)
            .copied()
            .unwrap_or_default();
        if now == expected {
            return now;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    state
        .counters
        .pending()
        .get(&target)
        .copied()
        .unwrap_or_default()
}

fn views(n: i32) -> Tally {
    Tally {
        views: n,
        ..Tally::default()
    }
}

async fn report(browser: &mut Browser, album: &str, body: Value) -> StatusCode {
    browser
        .send(
            Method::POST,
            &format!("/api/v1/albums/{album}/events"),
            Some(body),
            None,
        )
        .await
        .status
}

async fn add_counts(db: &PgPool, album: Uuid, day_offset: i32, views: i32) {
    sqlx::query(
        "INSERT INTO album_counts (album_id, day, views) VALUES ($1, current_date - $2, $3)",
    )
    .bind(album)
    .bind(day_offset)
    .bind(views)
    .execute(db)
    .await
    .unwrap();
}

async fn add_item_counts(db: &PgPool, item: Uuid, day_offset: i32, views: i32, downloads: i32) {
    sqlx::query(
        "INSERT INTO media_counts (item_id, day, views, downloads)
         VALUES ($1, current_date - $2, $3, $4)",
    )
    .bind(item)
    .bind(day_offset)
    .bind(views)
    .bind(downloads)
    .execute(db)
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn views_and_shares_count_once_per_visitor(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let album = owner.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;
    let item = photo(&db, &album).await;
    let album_target = Target::Album(album_id(&db, &album).await);
    let item_target = Target::Item(item_id(&db, &item).await);

    // No CSRF token needed.
    let mut visitor = Browser::from_address(state.clone(), "198.51.100.10:1000");
    for _ in 0..3 {
        let status = report(&mut visitor, &album, json!({ "event": "view" })).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }
    assert_eq!(pending(&state, album_target, views(1)).await, views(1));
    report(
        &mut visitor,
        &album,
        json!({ "event": "view", "item": item }),
    )
    .await;
    report(
        &mut visitor,
        &album,
        json!({ "event": "share", "item": item }),
    )
    .await;
    let both = Tally {
        views: 1,
        downloads: 0,
        shares: 1,
    };
    assert_eq!(pending(&state, item_target, both).await, both);

    // Another visitor counts again.
    let mut other = Browser::from_address(state.clone(), "198.51.100.11:1000");
    report(&mut other, &album, json!({ "event": "view" })).await;
    assert_eq!(pending(&state, album_target, views(2)).await, views(2));

    // A photo that isn't in the album is not found.
    let elsewhere = owner.album("Elsewhere").await;
    set_visibility(&db, &elsewhere, "public").await;
    let foreign = photo(&db, &elsewhere).await;
    let status = report(
        &mut other,
        &album,
        json!({ "event": "view", "item": foreign }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn programs_owners_and_unchecked_browsers_do_not_count(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let album = owner.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;
    let target = Target::Album(album_id(&db, &album).await);

    // Without the bot check.
    let mut unchecked = Browser::without_check(state.clone(), "198.51.100.20:1000");
    assert_eq!(
        report(&mut unchecked, &album, json!({ "event": "view" })).await,
        StatusCode::NO_CONTENT
    );
    // A link-preview bot, even with the cookie.
    let mut bot = Browser::from_address(state.clone(), "198.51.100.21:1000");
    bot.user_agent = "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)";
    report(&mut bot, &album, json!({ "event": "view" })).await;
    // The owner in their own album.
    let status = owner
        .browser
        .send(
            Method::POST,
            &format!("/api/v1/albums/{album}/events"),
            Some(json!({ "event": "view" })),
            None,
        )
        .await
        .status;
    assert_eq!(status, StatusCode::NO_CONTENT);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(state.counters.pending().get(&target), None);

    // Another signed-in user counts, without the bot check.
    let mut viewer = User::new(&state, "vera", "viewer").await;
    viewer.browser.cookies.remove(crate::check::CHECK_COOKIE);
    let status = viewer
        .browser
        .send(
            Method::POST,
            &format!("/api/v1/albums/{album}/events"),
            Some(json!({ "event": "view" })),
            None,
        )
        .await
        .status;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(pending(&state, target, views(1)).await, views(1));
}

#[sqlx::test(migrations = "../../migrations")]
async fn albums_visitors_may_not_open_are_not_counted(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let unlisted = owner.album("Unlisted").await;
    set_visibility(&db, &unlisted, "unlisted").await;
    let private = owner.album("Private").await;
    let mut visitor = Browser::from_address(state.clone(), "198.51.100.30:1000");
    for album in [&unlisted, &private] {
        let status = report(&mut visitor, album, json!({ "event": "view" })).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{album}");
    }
    // With the secret link, the unlisted album counts.
    let secret = secret_of(&db, &unlisted).await;
    let status = visitor
        .send(
            Method::POST,
            &format!("/api/v1/albums/{unlisted}/events?secret={secret}"),
            Some(json!({ "event": "view" })),
            None,
        )
        .await
        .status;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let target = Target::Album(album_id(&db, &unlisted).await);
    assert_eq!(pending(&state, target, views(1)).await, views(1));
}

#[sqlx::test(migrations = "../../migrations")]
async fn visitors_see_counts_only_where_shown(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut admin = User::new(&state, "olga", "owner").await;
    let album = admin.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;
    let item = photo(&db, &album).await;
    add_counts(&db, album_id(&db, &album).await, 0, 7).await;
    add_counts(&db, album_id(&db, &album).await, 40, 3).await;
    add_item_counts(&db, item_id(&db, &item).await, 1, 5, 2).await;
    let mut visitor = Browser::from_address(state.clone(), "198.51.100.40:1000");
    let album_path = format!("/api/v1/albums/{album}");
    let photo_path = format!("/api/v1/albums/{album}/media/{item}");

    // Off by default.
    assert_eq!(visitor.get(&album_path).await.body["counts"], Value::Null);
    assert_eq!(visitor.get(&photo_path).await.body["counts"], Value::Null);

    let reply = admin
        .call(
            Method::PUT,
            "/api/v1/admin/settings/counts.public_views",
            Some(json!({ "value": true })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    let counts = visitor.get(&album_path).await.body["counts"].clone();
    assert_eq!(
        counts,
        json!({ "views": 10, "downloads": null, "shares": null })
    );
    let counts = visitor.get(&photo_path).await.body["counts"].clone();
    assert_eq!(
        counts,
        json!({ "views": 5, "downloads": null, "shares": null })
    );

    // The album overrides the site.
    let reply = admin
        .call(
            Method::PATCH,
            &album_path,
            Some(json!({ "show_views": false, "show_downloads": true })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.body["show_counts"],
        json!({ "views": false, "downloads": true, "shares": null })
    );
    let counts = visitor.get(&photo_path).await.body["counts"].clone();
    assert_eq!(
        counts,
        json!({ "views": null, "downloads": 2, "shares": null })
    );
    // Back to the site's choice.
    admin
        .call(
            Method::PATCH,
            &album_path,
            Some(json!({ "show_views": null, "show_downloads": null })),
        )
        .await;
    let counts = visitor.get(&photo_path).await.body["counts"].clone();
    assert_eq!(
        counts,
        json!({ "views": 5, "downloads": null, "shares": null })
    );
    let defaults = admin.get(&album_path).await.body["defaults"]["counts"].clone();
    assert_eq!(
        defaults,
        json!({ "views": true, "downloads": false, "shares": false })
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn most_viewed_lists_hold_public_albums_only(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut admin = User::new(&state, "olga", "owner").await;
    for (title, level, recent, old) in [
        ("Quiet", "public", 1, 0),
        ("Popular", "public", 10, 0),
        ("Classic", "public", 0, 50),
        ("Unlisted", "unlisted", 100, 100),
        ("Private", "private", 100, 100),
    ] {
        let album = admin.album(title).await;
        set_visibility(&db, &album, level).await;
        let id = album_id(&db, &album).await;
        if recent > 0 {
            add_counts(&db, id, 2, recent).await;
        }
        if old > 0 {
            add_counts(&db, id, 60, old).await;
        }
    }
    let mut visitor = Browser::from_address(state.clone(), "198.51.100.50:1000");
    let titles = |body: &Value| -> Vec<String> {
        body.as_array()
            .unwrap()
            .iter()
            .map(|a| a["title"].as_str().unwrap().to_owned())
            .collect()
    };

    // Only while visitors see view counts.
    let reply = visitor.get("/api/v1/albums?sort=views_30d").await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    admin
        .call(
            Method::PUT,
            "/api/v1/admin/settings/counts.public_views",
            Some(json!({ "value": true })),
        )
        .await;

    let recent = visitor.get("/api/v1/albums?sort=views_30d").await;
    assert_eq!(recent.status, StatusCode::OK, "{}", recent.body);
    assert_eq!(titles(&recent.body)[..2], ["Popular", "Quiet"]);
    let all = visitor.get("/api/v1/albums?sort=views_all").await;
    assert_eq!(titles(&all.body), ["Classic", "Popular", "Quiet"]);
    for list in [&recent.body, &all.body] {
        let shown = titles(list);
        assert!(
            !shown.iter().any(|t| t == "Unlisted" || t == "Private"),
            "{shown:?}"
        );
    }
    // Signed in as the owner, the public list is still public albums only.
    let mine = admin.get("/api/v1/albums?sort=views_all").await;
    assert_eq!(titles(&mine.body), ["Classic", "Popular", "Quiet"]);

    // The settings area sorts every album the user manages.
    let managed = admin.get("/api/v1/admin/albums?sort=views_all").await;
    let shown = titles(&managed.body);
    let mut top = shown[..2].to_vec();
    top.sort();
    assert_eq!(top, ["Private", "Unlisted"]);
    assert_eq!(shown[2..], ["Classic", "Popular", "Quiet"]);
    let managed = admin.get("/api/v1/admin/albums?sort=views_30d").await;
    assert_eq!(titles(&managed.body)[2..4], ["Popular", "Quiet"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn managers_sort_photos_by_views_and_visitors_keep_the_album_order(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let album = owner.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;
    let first = photo(&db, &album).await;
    let second = add_item(&db, &album, "image", Some("2026-05-02T10:00:00Z")).await;
    sqlx::query("UPDATE media_items SET processed_at = now() WHERE short_id = $1")
        .bind(&second)
        .execute(&db)
        .await
        .unwrap();
    add_item_counts(&db, item_id(&db, &second).await, 0, 9, 0).await;
    add_item_counts(&db, item_id(&db, &first).await, 45, 20, 0).await;
    let ids = |body: &Value| -> Vec<String> {
        body.as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let path = format!("/api/v1/albums/{album}/media");
    let recent = owner.get(&format!("{path}?sort=views_30d")).await;
    assert_eq!(ids(&recent.body), [second.clone(), first.clone()]);
    let all = owner.get(&format!("{path}?sort=views_all")).await;
    assert_eq!(ids(&all.body), [first.clone(), second.clone()]);
    let mut visitor = Browser::from_address(state.clone(), "198.51.100.60:1000");
    let order = visitor.get(&format!("{path}?sort=views_30d")).await;
    assert_eq!(ids(&order.body), [first, second]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_settings_area_shows_the_numbers(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut admin = User::new(&state, "olga", "owner").await;
    let mut editor = User::new(&state, "ed", "editor").await;
    let album = admin.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;
    let item = photo(&db, &album).await;
    add_counts(&db, album_id(&db, &album).await, 0, 4).await;
    add_counts(&db, album_id(&db, &album).await, 100, 6).await;
    add_item_counts(&db, item_id(&db, &item).await, 3, 8, 1).await;

    let stats = admin.get("/api/v1/admin/counts").await;
    assert_eq!(stats.status, StatusCode::OK, "{}", stats.body);
    let points = stats.body["points"].as_array().unwrap();
    assert_eq!(points.len(), 30);
    assert_eq!(stats.body["starts"].as_array().unwrap().len(), 30);
    assert_eq!(points[29]["views"], 4);
    assert_eq!(points[26]["views"], 8);
    assert_eq!(stats.body["totals"]["period"]["views"], 12);
    assert_eq!(stats.body["totals"]["all_time"]["views"], 18);
    assert_eq!(stats.body["totals"]["period"]["downloads"], 1);
    // The 30 days before: counted, and nothing happened.
    assert_eq!(stats.body["totals"]["previous"]["views"], 0);
    assert_eq!(stats.body["top_albums"][0]["id"], album.as_str());
    assert_eq!(stats.body["top_albums"][0]["views"], 4);
    assert_eq!(stats.body["top_photos"][0]["id"], item.as_str());
    assert_eq!(stats.body["top_photos"][0]["album"], album.as_str());

    let counts = admin.get(&format!("/api/v1/albums/{album}/counts")).await;
    assert_eq!(counts.status, StatusCode::OK, "{}", counts.body);
    assert_eq!(counts.body["album"]["last_30_days"]["views"], 4);
    assert_eq!(counts.body["album"]["all_time"]["views"], 10);
    assert_eq!(counts.body["photos"]["all_time"]["views"], 8);
    assert_eq!(counts.body["items"][0]["id"], item.as_str());
    assert_eq!(counts.body["items"][0]["last_30_days"]["downloads"], 1);
    // Other editors don't see another user's numbers.
    let status = editor
        .get(&format!("/api/v1/albums/{album}/counts"))
        .await
        .status;
    assert!(
        status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND,
        "{status}"
    );
}

fn day(text: &str) -> Date {
    let part = |r: std::ops::Range<usize>| text[r].parse::<u16>().unwrap();
    Date::from_calendar_date(
        i32::from(part(0..4)),
        Month::try_from(u8::try_from(part(5..7)).unwrap()).unwrap(),
        u8::try_from(part(8..10)).unwrap(),
    )
    .unwrap()
}

#[test]
fn periods_compare_with_the_same_time_before() {
    let today = day("2026-12-24");
    let range = Range::new(Period::Days30, today, None);
    assert_eq!(range.start, day("2026-11-25"));
    assert_eq!(range.point(today), Some(29));
    assert_eq!(range.point(day("2026-11-24")), None);
    assert_eq!(range.point(day("2026-12-25")), None);
    assert_eq!(range.previous, Some((day("2026-10-26"), day("2026-11-24"))));

    let range = Range::new(Period::Months12, today, None);
    let starts = range.starts();
    assert_eq!((starts.len(), starts[0].as_str()), (12, "2026-01-01"));
    assert_eq!(range.point(day("2026-03-31")), Some(2));
    assert_eq!(range.previous, Some((day("2025-01-01"), day("2025-12-24"))));
    // A leap day has no counterpart; January crosses the year.
    let leap = Range::new(Period::Months12, day("2028-02-29"), None);
    assert_eq!(leap.start, day("2027-03-01"));
    assert_eq!(leap.previous, Some((day("2026-03-01"), day("2027-02-28"))));

    let range = Range::new(Period::All, today, Some(day("2025-11-30")));
    assert_eq!(range.starts().len(), 14);
    assert_eq!(range.point(day("2025-11-30")), Some(0));
    assert_eq!(range.previous, None);
    assert_eq!(Range::new(Period::All, today, None).starts().len(), 1);

    // Compared only when counting ran all that time.
    let range = Range::new(Period::Days30, today, None);
    assert!(range.comparable(Some(day("2026-10-26"))));
    assert!(!range.comparable(Some(day("2026-10-27"))));
    assert!(!range.comparable(None));
}

#[sqlx::test(migrations = "../../migrations")]
async fn album_lists_show_counts_of_managed_albums_only(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut admin = User::new(&state, "olga", "owner").await;
    let mut editor = User::new(&state, "ed", "editor").await;
    let theirs = admin.album("Theirs").await;
    let mine = editor.album("Mine").await;
    let quiet = editor.album("Quiet").await;
    for album in [&theirs, &mine, &quiet] {
        set_visibility(&db, album, "public").await;
    }
    add_counts(&db, album_id(&db, &theirs).await, 0, 9).await;
    add_counts(&db, album_id(&db, &mine).await, 2, 4).await;
    add_counts(&db, album_id(&db, &mine).await, 60, 6).await;
    // Photo views don't count towards the album's page.
    let item = photo(&db, &mine).await;
    add_item_counts(&db, item_id(&db, &item).await, 0, 100, 0).await;

    let path = "/api/v1/admin/albums/counts";
    let own = editor.get(path).await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
    let list = own.body.as_array().unwrap();
    assert_eq!(list.len(), 1, "{}", own.body);
    assert_eq!(list[0]["id"], mine.as_str());
    assert_eq!(list[0]["last_30_days"]["views"], 4);
    assert_eq!(list[0]["all_time"]["views"], 10);
    assert_eq!(admin.get(path).await.body.as_array().unwrap().len(), 2);

    // Visitors get no numbers, neither here nor in the public list.
    let mut visitor = Browser::from_address(state.clone(), "198.51.100.70:1000");
    assert_eq!(visitor.get(path).await.status, StatusCode::UNAUTHORIZED);
    let public = visitor.get("/api/v1/albums").await.body.to_string();
    assert!(
        !public.contains("last_30_days") && !public.contains("all_time"),
        "{public}"
    );
}

/// Waits until a site-wide number reaches `expected`; returns what it is.
async fn site(state: &AppState, kind: SiteKind, expected: i32) -> i32 {
    let now = || {
        state
            .counters
            .pending_site()
            .get(&kind)
            .copied()
            .unwrap_or_default()
    };
    for _ in 0..100 {
        if now() == expected {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    now()
}

async fn page_view(browser: &mut Browser, body: Value) {
    let reply = browser
        .send(Method::POST, "/api/v1/events", Some(body), None)
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
}

async fn count_sources(admin: &mut User) {
    let reply = admin
        .call(
            Method::PUT,
            "/api/v1/admin/settings/counts.sources",
            Some(json!({ "value": true })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
}

#[sqlx::test(migrations = "../../migrations")]
async fn other_pages_count_without_the_bot_check(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut admin = User::new(&state, "olga", "owner").await;
    count_sources(&mut admin).await;
    let from = "https://example.org/post?id=1";
    let mut visitor = Browser::without_check(state.clone(), "198.51.100.80:1000");
    for _ in 0..2 {
        page_view(&mut visitor, json!({ "page": "home", "referrer": from })).await;
        page_view(&mut visitor, json!({ "page": "category", "key": "sport" })).await;
        page_view(&mut visitor, json!({ "page": "category", "key": "city" })).await;
    }
    assert_eq!(site(&state, SiteKind::PageHome, 1).await, 1);
    assert_eq!(site(&state, SiteKind::PageCategory, 2).await, 2);

    // Programs and admins don't count.
    let mut bot = Browser::from_address(state.clone(), "198.51.100.81:1000");
    bot.user_agent = "curl/8.7.1";
    page_view(&mut bot, json!({ "page": "search" })).await;
    page_view(&mut admin.browser, json!({ "page": "search" })).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let pending = state.counters.pending_site();
    assert_eq!(pending.get(&SiteKind::PageSearch), None);
    // Nor do devices and sources before the bot check.
    assert_eq!(pending.get(&SiteKind::DeviceDesktop), None);
    assert!(state.counters.pending_sources().is_empty());

    // Past the check, they do.
    let mut checked = Browser::from_address(state.clone(), "198.51.100.82:1000");
    page_view(&mut checked, json!({ "page": "home", "referrer": from })).await;
    assert_eq!(site(&state, SiteKind::DeviceDesktop, 1).await, 1);
    for _ in 0..100 {
        if !state.counters.pending_sources().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let sources = state.counters.pending_sources();
    assert_eq!(sources.get("example.org/post"), Some(&1), "{sources:?}");

    // The admin sees them.
    crate::counters::flush(&state).await.unwrap();
    let stats = admin.get("/api/v1/admin/counts?period=12m").await;
    assert_eq!(stats.status, StatusCode::OK, "{}", stats.body);
    let home = stats.body["site"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["kind"] == "page_home")
        .unwrap();
    assert_eq!(home["total"], 2);
    assert_eq!(home["points"][11], 2);
    assert_eq!(home["previous"], Value::Null);
    assert_eq!(
        stats.body["sources"],
        json!([{ "source": "example.org/post", "count": 1 }])
    );
    let bad = admin.get("/api/v1/admin/counts?period=week").await;
    assert!(bad.status.is_client_error(), "{}", bad.status);
}

#[sqlx::test(migrations = "../../migrations")]
async fn sources_are_not_counted_unless_turned_on(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let album = owner.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;
    let view = json!({ "event": "view", "referrer": "https://example.org/" });
    let mut visitor = Browser::from_address(state.clone(), "198.51.100.90:1000");
    report(&mut visitor, &album, view.clone()).await;
    // The device is counted after the view, so sources had their chance.
    assert_eq!(site(&state, SiteKind::DeviceDesktop, 1).await, 1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(state.counters.pending_sources().is_empty());

    count_sources(&mut owner).await;
    let mut other = Browser::from_address(state.clone(), "198.51.100.91:1000");
    report(&mut other, &album, view).await;
    for _ in 0..100 {
        if !state.counters.pending_sources().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(state.counters.pending_sources()["example.org"], 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn verified_crawlers_count_as_search_engines_only(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let album = owner.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;
    let target = Target::Album(album_id(&db, &album).await);
    crate::crawlers::store(
        &db,
        crate::crawlers::Engine::Google,
        &["66.249.64.0/27".parse().unwrap()],
    )
    .await
    .unwrap();
    let mut crawler = Browser::without_check(state.clone(), "66.249.64.5:1000");
    crawler.user_agent = "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)";
    for _ in 0..2 {
        report(&mut crawler, &album, json!({ "event": "view" })).await;
        page_view(&mut crawler, json!({ "page": "home" })).await;
    }
    assert_eq!(site(&state, SiteKind::CrawlerGoogle, 2).await, 2);
    // The same name from another address proves nothing.
    let mut fake = Browser::from_address(state.clone(), "198.51.100.95:1000");
    fake.user_agent = crawler.user_agent;
    page_view(&mut fake, json!({ "page": "home" })).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let pending = state.counters.pending_site();
    assert_eq!(pending.get(&SiteKind::CrawlerGoogle), Some(&2));
    assert_eq!(pending.get(&SiteKind::PageHome), None);
    assert_eq!(state.counters.pending().get(&target), None);
}
