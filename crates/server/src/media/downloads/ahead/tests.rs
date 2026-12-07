//! Downloads made ahead of time, on generated photos.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::*;
use crate::api::album_tests::{User, set_visibility};
use crate::api::auth_tests::Browser;
use crate::media::downloads::tests::{set_downloads, uploaded};
use crate::testing::{Fixture, small_fixture, test_image};

async fn set(admin: &mut User, key: &str, value: Value) {
    let reply = admin
        .call(
            Method::PUT,
            &format!("/api/v1/admin/settings/{key}"),
            Some(json!({ "value": value })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
}

/// Jobs of a kind, with their payloads and when they may run.
async fn jobs(db: &PgPool, kind: &str) -> Vec<(Value, time::OffsetDateTime)> {
    sqlx::query_as("SELECT payload, run_after FROM jobs WHERE kind = $1 AND status = 'queued'")
        .bind(kind)
        .fetch_all(db)
        .await
        .unwrap()
}

/// Runs the queued jobs of a kind once, as the worker would.
async fn run(f: &Fixture, kind: &str) {
    let payloads: Vec<Value> = sqlx::query_scalar(
        "DELETE FROM jobs WHERE kind = $1 AND status = 'queued' RETURNING payload",
    )
    .bind(kind)
    .fetch_all(&f.state.db)
    .await
    .unwrap();
    for payload in payloads {
        let ctx = JobContext::for_tests(f.state.db.clone(), payload);
        if kind == SWEEP {
            sweep_job(ctx, f.media.settings.clone()).await.unwrap();
        } else {
            super::super::job(ctx, std::sync::Arc::clone(&f.media))
                .await
                .unwrap();
        }
    }
}

fn kinds(jobs: &[(Value, time::OffsetDateTime)]) -> Vec<String> {
    let mut kinds: Vec<String> = jobs
        .iter()
        .map(|(p, _)| p["kind"].as_str().unwrap().to_owned())
        .collect();
    kinds.sort();
    kinds
}

#[sqlx::test(migrations = "../../migrations")]
async fn by_default_nothing_is_made_ahead(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Default").await;
    set_downloads(&mut anna, &album, "full").await;
    let src = tempfile::tempdir().unwrap();
    let file = test_image(src.path(), "photo.jpg", 3000, 2000, &[]);
    uploaded(&f, &album, &file).await;
    assert!(jobs(&db, PREPARE_AHEAD).await.is_empty());
    assert!(jobs(&db, SWEEP).await.is_empty());
}

/// After upload: a photo's originals are made right after processing, only
/// where the album offers them; the visitor's download is ready at once.
#[sqlx::test(migrations = "../../migrations")]
async fn after_upload_makes_what_the_album_offers(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut admin = User::new(&f.state, "chief", "admin").await;
    set(&mut admin, "downloads.prepare", json!("after_upload")).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let full = anna.album("Full").await;
    set_visibility(&db, &full, "public").await;
    set_downloads(&mut anna, &full, "full").await;
    let web = anna.album("Web").await;
    set_downloads(&mut anna, &web, "web").await;
    let src = tempfile::tempdir().unwrap();
    let file = test_image(src.path(), "photo.jpg", 3000, 2000, &[]);

    // Web size of an SDR photo is a file the site has anyway: nothing to do.
    uploaded(&f, &web, &file).await;
    assert!(jobs(&db, PREPARE_AHEAD).await.is_empty());

    let (_, short) = uploaded(&f, &full, &file).await;
    let queued = jobs(&db, PREPARE_AHEAD).await;
    assert_eq!(kinds(&queued), ["original"]);
    run(&f, PREPARE_AHEAD).await;
    let mut visitor = Browser::new(f.state.clone());
    let reply = visitor
        .get(&format!(
            "/api/v1/albums/{full}/media/{short}/downloads/original"
        ))
        .await;
    assert_eq!(reply.body["ready"], true, "{}", reply.body);
    assert!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs WHERE kind = 'prepare_download'")
            .fetch_one(&db)
            .await
            .unwrap()
            == 0,
        "the visitor's request queued nothing"
    );
}

/// After upload: an album that starts offering downloads gets them made.
#[sqlx::test(migrations = "../../migrations")]
async fn an_album_that_starts_offering_downloads_gets_them(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut admin = User::new(&f.state, "chief", "admin").await;
    set(&mut admin, "downloads.prepare", json!("after_upload")).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Later").await;
    // Switching the mode on looked at every album: nothing there yet.
    run(&f, SWEEP).await;
    let src = tempfile::tempdir().unwrap();
    let file = test_image(src.path(), "photo.jpg", 3000, 2000, &[]);
    uploaded(&f, &album, &file).await;
    assert!(
        jobs(&db, PREPARE_AHEAD).await.is_empty(),
        "downloads are off"
    );

    set_downloads(&mut anna, &album, "full").await;
    assert_eq!(jobs(&db, SWEEP).await.len(), 1);
    run(&f, SWEEP).await;
    assert_eq!(kinds(&jobs(&db, PREPARE_AHEAD).await), ["original"]);
    // Asking again queues nothing twice.
    set_downloads(&mut anna, &album, "full").await;
    run(&f, SWEEP).await;
    assert_eq!(jobs(&db, PREPARE_AHEAD).await.len(), 1);
}

/// Nightly: the run waits for the chosen time in the site's time zone, makes
/// what is missing (not for hidden photos), and plans the next night.
#[sqlx::test(migrations = "../../migrations")]
async fn the_nightly_run_waits_for_its_time(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut admin = User::new(&f.state, "chief", "admin").await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Night").await;
    set_downloads(&mut anna, &album, "full").await;
    let src = tempfile::tempdir().unwrap();
    let file = test_image(src.path(), "photo.jpg", 3000, 2000, &[]);
    uploaded(&f, &album, &file).await;
    let (hidden, _) = uploaded(&f, &album, &file).await;
    sqlx::query("UPDATE media_items SET hidden_at = now() WHERE id = $1")
        .bind(hidden)
        .execute(&db)
        .await
        .unwrap();

    set(&mut admin, "site.time_zone", json!("Europe/Berlin")).await;
    set(&mut admin, "downloads.prepare_time", json!("02:30")).await;
    assert!(jobs(&db, SWEEP).await.is_empty(), "not in nightly mode");
    set(&mut admin, "downloads.prepare", json!("nightly")).await;
    let night = jobs(&db, SWEEP).await;
    assert_eq!(night.len(), 1);
    assert_eq!(night[0].0, json!({ "night": true }));
    let expected = leafshutter_core::schedule::next_daily(
        time::OffsetDateTime::now_utc().unix_timestamp(),
        "Europe/Berlin",
        2,
        30,
    );
    assert_eq!(night[0].1.unix_timestamp(), expected);
    // A new time replaces the waiting run.
    set(&mut admin, "downloads.prepare_time", json!("04:00")).await;
    assert_eq!(jobs(&db, SWEEP).await.len(), 1);
    assert!(
        jobs(&db, PREPARE_AHEAD).await.is_empty(),
        "nothing before the night"
    );

    // The night comes.
    sqlx::query("UPDATE jobs SET run_after = now() WHERE kind = $1")
        .bind(SWEEP)
        .execute(&db)
        .await
        .unwrap();
    run(&f, SWEEP).await;
    let queued = jobs(&db, PREPARE_AHEAD).await;
    assert_eq!(
        kinds(&queued),
        ["original"],
        "one photo, the hidden one left out"
    );
    assert_ne!(queued[0].0["item"], json!(hidden));
    let next = jobs(&db, SWEEP).await;
    assert_eq!(next.len(), 1, "the next night is planned");
    assert!(next[0].1 > time::OffsetDateTime::now_utc());

    // Back to on request: no more nights.
    set(&mut admin, "downloads.prepare", json!("on_request")).await;
    assert!(jobs(&db, SWEEP).await.is_empty());
}

/// An HDR photo's web size takes work (an adapted SDR image and gain map):
/// it is made ahead too.
#[sqlx::test(migrations = "../../migrations")]
async fn hdr_photos_get_their_web_size_made_ahead(db: PgPool) {
    if !crate::testing::has_uhdrsave() {
        return;
    }
    let f = small_fixture(&db).await;
    let mut admin = User::new(&f.state, "chief", "admin").await;
    set(&mut admin, "downloads.prepare", json!("after_upload")).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("HDR").await;
    set_downloads(&mut anna, &album, "web").await;
    run(&f, SWEEP).await;
    let src = tempfile::tempdir().unwrap();
    let p = |n: &str| src.path().join(n).display().to_string();
    crate::testing::vips(&["grey", &p("ramp.v"), "1200", "800"]);
    crate::testing::vips(&["linear", &p("ramp.v"), &p("bright.v"), "4", "0"]);
    let bright = p("bright.v");
    crate::testing::vips(&[
        "bandjoin",
        &format!("{bright} {bright} {bright}"),
        &p("rgb.v"),
    ]);
    crate::testing::vips(&[
        "copy",
        &p("rgb.v"),
        &p("scrgb.v"),
        "--interpretation",
        "scrgb",
    ]);
    crate::testing::vips(&["uhdrsave", &p("scrgb.v"), &p("hdr.jpg")]);
    uploaded(&f, &album, &src.path().join("hdr.jpg")).await;
    assert_eq!(kinds(&jobs(&db, PREPARE_AHEAD).await), ["web"]);
    run(&f, PREPARE_AHEAD).await;
}
