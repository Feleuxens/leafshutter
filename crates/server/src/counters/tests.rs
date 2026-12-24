//! Counting (#101): repeats count once, days change the secret, and nothing
//! that identifies a visitor reaches the database.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use sqlx::PgPool;
use uuid::Uuid;

use super::*;
use crate::db::testing::Fixture;

const SAFARI: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Safari/605.1.15";

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn a_repeat_within_30_minutes_counts_once() {
    let counters = Counters::default();
    let item = Target::Item(Uuid::from_u128(1));
    let start = Instant::now();
    let me = ip("198.51.100.4");
    assert!(counters.record(item, Event::View, me, SAFARI, start));
    assert!(!counters.record(
        item,
        Event::View,
        me,
        SAFARI,
        start + Duration::from_secs(60)
    ));
    assert!(!counters.record(
        item,
        Event::View,
        me,
        SAFARI,
        start + Duration::from_secs(29 * 60)
    ));
    // Another event, item, address or browser is another count.
    assert!(counters.record(item, Event::Download, me, SAFARI, start));
    assert!(counters.record(
        Target::Item(Uuid::from_u128(2)),
        Event::View,
        me,
        SAFARI,
        start
    ));
    assert!(counters.record(item, Event::View, ip("198.51.100.5"), SAFARI, start));
    assert!(counters.record(item, Event::View, me, "Firefox", start));
    // After 30 minutes, it counts again.
    assert!(counters.record(
        item,
        Event::View,
        me,
        SAFARI,
        start + Duration::from_secs(30 * 60)
    ));
    let pending = counters.pending();
    assert_eq!(pending[&item].views, 4);
    assert_eq!(pending[&item].downloads, 1);
}

#[test]
fn a_new_day_forgets_every_visitor() {
    let counters = Counters::default();
    let album = Target::Album(Uuid::from_u128(1));
    let now = Instant::now();
    let me = ip("2001:db8::1");
    let first = time::macros::date!(2026 - 03 - 01);
    counters.take(first, now);
    assert!(counters.record(album, Event::View, me, SAFARI, now));
    assert!(!counters.record(album, Event::View, me, SAFARI, now));
    let secret = counters.inner.lock().unwrap().secret;
    // The same day: remembered. The next day: a new secret, nobody known.
    counters.take(first, now);
    assert!(!counters.record(album, Event::View, me, SAFARI, now));
    counters.take(first.next_day().unwrap(), now);
    assert_ne!(counters.inner.lock().unwrap().secret, secret);
    assert!(counters.inner.lock().unwrap().seen.is_empty());
    assert!(counters.record(album, Event::View, me, SAFARI, now));
}

#[test]
fn old_hashes_are_forgotten() {
    let counters = Counters::default();
    let now = Instant::now();
    let day = time::macros::date!(2026 - 03 - 01);
    counters.record(
        Target::Album(Uuid::from_u128(1)),
        Event::View,
        ip("10.0.0.1"),
        SAFARI,
        now,
    );
    counters.take(day, now + Duration::from_secs(10 * 60));
    assert_eq!(counters.inner.lock().unwrap().seen.len(), 1);
    counters.take(day, now + Duration::from_secs(31 * 60));
    assert!(counters.inner.lock().unwrap().seen.is_empty());
}

/// Every value in every table of the database, as text.
async fn everything(db: &PgPool) -> String {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT quote_ident(table_name) FROM information_schema.tables
         WHERE table_schema = 'public' AND table_type = 'BASE TABLE'",
    )
    .fetch_all(db)
    .await
    .unwrap();
    let mut all = String::new();
    for table in tables {
        let rows: Vec<String> =
            // Table names from the catalogue, quoted by the database.
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT row_to_json(t)::text FROM {table} t"
            )))
                .fetch_all(db)
                .await
                .unwrap();
        for row in rows {
            all.push_str(&row);
            all.push('\n');
        }
    }
    all
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_database_holds_counts_and_nothing_about_visitors(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let fixture = Fixture::create(&db).await;
    let item = fixture.item_id;
    let visitor = ip("198.51.100.77");
    let agent =
        "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0 Leafshutter-Test";
    let now = Instant::now();
    state.counters.record(
        Target::Album(fixture.album_id),
        Event::View,
        visitor,
        agent,
        now,
    );
    state
        .counters
        .record(Target::Item(item), Event::View, visitor, agent, now);
    state
        .counters
        .record(Target::Item(item), Event::Download, visitor, agent, now);
    state.counters.record(
        Target::Item(item),
        Event::Share,
        ip("198.51.100.78"),
        agent,
        now,
    );
    flush(&state).await.unwrap();
    // A second flush adds to the same day's row.
    state.counters.record(
        Target::Item(item),
        Event::View,
        ip("198.51.100.79"),
        agent,
        now,
    );
    state
        .counters
        .record_site(SiteKind::PageHome, "sport", visitor, agent, now);
    state
        .counters
        .record_source("example.org/post".into(), visitor, agent, now);
    flush(&state).await.unwrap();
    assert!(state.counters.pending().is_empty());
    assert!(state.counters.pending_site().is_empty());
    assert!(state.counters.pending_sources().is_empty());

    let (views, downloads, shares): (i32, i32, i32) =
        sqlx::query_as("SELECT views, downloads, shares FROM media_counts WHERE item_id = $1")
            .bind(item)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!((views, downloads, shares), (2, 1, 1));
    let album_views: i32 = sqlx::query_scalar("SELECT views FROM album_counts WHERE album_id = $1")
        .bind(fixture.album_id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(album_views, 1);

    // The counter tables have numbers, a day and the item; nothing else.
    let columns: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT table_name::text, column_name::text, data_type::text
         FROM information_schema.columns
         WHERE table_name IN ('album_counts', 'media_counts', 'site_counts', 'source_counts')
         ORDER BY 1, ordinal_position",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    for (table, column, kind) in &columns {
        assert!(
            matches!(kind.as_str(), "uuid" | "date" | "integer")
                || matches!(
                    (table.as_str(), column.as_str()),
                    ("site_counts", "kind") | ("source_counts", "source")
                ),
            "{table}.{column} is {kind}"
        );
    }

    // No address, user agent or hash of them anywhere.
    let all = everything(&db).await;
    let secret = state.counters.inner.lock().unwrap().secret;
    let mut forbidden = vec![
        visitor.to_string(),
        "198.51.100.78".to_owned(),
        "198.51.100.79".to_owned(),
        agent.to_owned(),
        "Leafshutter-Test".to_owned(),
        hex(&secret),
    ];
    for text in [visitor.to_string(), agent.to_owned()] {
        forbidden.push(hex(&Sha256::digest(text.as_bytes())));
    }
    for hash in state.counters.inner.lock().unwrap().seen.keys() {
        forbidden.push(hex(hash));
    }
    for text in &forbidden {
        assert!(!all.contains(text.as_str()), "the database contains {text}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn counts_of_deleted_items_are_dropped(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let fixture = Fixture::create(&db).await;
    let item = fixture.item_id;
    let now = Instant::now();
    state
        .counters
        .record(Target::Item(item), Event::View, ip("10.1.1.1"), SAFARI, now);
    state.counters.record(
        Target::Album(fixture.album_id),
        Event::View,
        ip("10.1.1.1"),
        SAFARI,
        now,
    );
    sqlx::query("DELETE FROM media_items WHERE id = $1")
        .bind(item)
        .execute(&db)
        .await
        .unwrap();
    flush(&state).await.unwrap();
    assert!(state.counters.pending().is_empty());
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM media_counts")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM album_counts")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(rows, 1);
}

#[test]
fn sources_are_kept_without_anything_personal() {
    let own = Some("https://photos.example.com");
    let kept = |referrer: &str| source(referrer, own);
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        kept("https://www.instagram.com/"),
        some("www.instagram.com")
    );
    assert_eq!(
        kept("https://user:pw@Forum.example.org:8443/thread/12/?fbclid=abc&u=me#post-3"),
        some("forum.example.org/thread/12")
    );
    // This site, whatever the page.
    assert_eq!(kept("https://photos.example.com/a/run~secret/x"), None);
    // An unlisted album's secret, on another site or an unknown own name.
    let secret = "https://alias.example.net/a/run~Zk3vN8qLr2TxWc5YbH7dMa/AbCdEfGhIj";
    assert_eq!(kept(secret), some("alias.example.net"));
    assert_eq!(kept(&secret.replace('~', "%7E")), some("alias.example.net"));
    // Other: apps, addresses and local names.
    for other in [
        "android-app://com.google.android.gm/",
        "http://192.168.1.4/admin",
        "http://[2001:db8::1]/",
        "http://[::ffff:10.0.0.1]/",
        "http://localhost:3000/x",
        "http://intranet/wiki",
        "http://nas.local/photos",
        "http://router.home.arpa/",
    ] {
        assert_eq!(kept(other), some(""), "{other}");
    }
    let long = format!("https://example.org/{}", "x".repeat(400));
    assert_eq!(kept(&long), some("example.org"));
    for nothing in ["", "about:client/x y", "not an address"] {
        assert!(kept(nothing).is_none_or(|s| s.is_empty()), "{nothing}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_database_accepts_every_kind_and_adds_up(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    for _ in 0..2 {
        for kind in SiteKind::ALL {
            state.counters.add_site(kind);
        }
        flush(&state).await.unwrap();
    }
    let rows: Vec<(String, i32)> = sqlx::query_as("SELECT kind, count FROM site_counts")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(rows.len(), SiteKind::ALL.len());
    assert!(rows.iter().all(|(_, n)| *n == 2), "{rows:?}");
    for kind in SiteKind::ALL {
        assert_eq!(serde_json::to_value(kind).unwrap(), kind.as_str());
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_day_keeps_a_limited_number_of_sources(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let now = Instant::now();
    // Over several writes, so the limit isn't only the one in memory.
    for start in [0, 150, 300] {
        for n in start..start + 150 {
            let site = format!("site{n}.example.org");
            state
                .counters
                .record_source(site, ip("198.51.100.4"), SAFARI, now);
        }
        flush(&state).await.unwrap();
    }
    let known: i64 = sqlx::query_scalar("SELECT count(*) FROM source_counts WHERE source <> ''")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(known, i64::try_from(SOURCES_PER_DAY).unwrap());
    let total: i64 = sqlx::query_scalar("SELECT sum(count) FROM source_counts")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(total, 450, "the rest counts as other");
}

#[sqlx::test(migrations = "../../migrations")]
async fn old_sources_are_deleted_only_when_the_setting_says_so(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    sqlx::query(
        "INSERT INTO source_counts (day, source, count)
         VALUES (current_date - 800, 'old.example.org', 1), (current_date, 'new.example.org', 1)",
    )
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(remove_old_sources(&db, &state.settings).await.unwrap(), 0);
    sqlx::query("INSERT INTO settings (key, value) VALUES ('counts.sources_months', '12')")
        .execute(&db)
        .await
        .unwrap();
    let state = AppState::for_tests(db.clone());
    assert_eq!(remove_old_sources(&db, &state.settings).await.unwrap(), 1);
    let left: Vec<String> = sqlx::query_scalar("SELECT source FROM source_counts")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(left, ["new.example.org"]);
}
