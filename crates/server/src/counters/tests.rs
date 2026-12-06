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
    flush(&state).await.unwrap();
    assert!(state.counters.pending().is_empty());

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
         WHERE table_name IN ('album_counts', 'media_counts') ORDER BY 1, ordinal_position",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    for (table, column, kind) in &columns {
        assert!(
            matches!(kind.as_str(), "uuid" | "date" | "integer"),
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
