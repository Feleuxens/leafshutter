//! Settings → Import: the import's states and what each action does to its
//! jobs, without a Chevereto database (the rows the worker would write are
//! made here).

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use super::AppState;
use super::album_tests::{User, add_item};

/// An import the check found ready, with two copied photos: one processed,
/// one waiting for its processing job.
async fn ready_import(db: &PgPool, album: &str) -> (Uuid, Uuid) {
    let id = crate::db::new_id();
    sqlx::query(
        "INSERT INTO imports (id, source, state, report, items_total) VALUES ($1, 'chevereto', 'ready', 'All good', 4)",
    )
    .bind(id)
    .execute(db)
    .await
    .unwrap();
    let mut waiting = Uuid::nil();
    for (n, processed) in [(0, true), (1, false)] {
        let short = add_item(db, album, "image", None).await;
        let item: Uuid = sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
            .bind(&short)
            .fetch_one(db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO import_items (item_id, import_id, kind, copy_ms, processing_ms, processed_at)
             VALUES ($1, $2, 'image', 100, $3, CASE WHEN $3 IS NULL THEN NULL ELSE now() END)",
        )
        .bind(item)
        .bind(id)
        .bind(processed.then_some(4000 + n))
        .execute(db)
        .await
        .unwrap();
        if !processed {
            waiting = item;
            crate::jobs::queue::enqueue(
                db,
                &crate::jobs::queue::NewJob::new(
                    crate::uploads::accept::PROCESS_MEDIA,
                    json!({ "item": item }),
                ),
            )
            .await
            .unwrap();
        }
    }
    (id, waiting)
}

async fn job_status(db: &PgPool, kind: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT status FROM jobs WHERE kind = $1 ORDER BY created_at")
        .bind(kind)
        .fetch_all(db)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_import_starts_pauses_resumes_and_stops(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let album = owner.album("Imported").await;
    let reply = owner.get("/api/v1/admin/import").await;
    assert!(reply.body.is_null(), "no import yet: {}", reply.body);
    ready_import(&db, &album).await;

    let reply = owner
        .call(Method::POST, "/api/v1/admin/import/start", None)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["state"], "running");
    assert_eq!(job_status(&db, crate::imports::RUN).await, ["queued"]);
    let reply = owner
        .call(Method::POST, "/api/v1/admin/import/start", None)
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "only once");
    let reply = owner
        .call(Method::POST, "/api/v1/admin/import/check", None)
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "not while one runs");

    // Pause holds the waiting processing; resume releases it and copies on.
    let reply = owner
        .call(Method::POST, "/api/v1/admin/import/pause", None)
        .await;
    assert_eq!(reply.body["state"], "paused", "{}", reply.body);
    assert_eq!(
        job_status(&db, crate::uploads::accept::PROCESS_MEDIA).await,
        ["held"]
    );
    let reply = owner
        .call(Method::POST, "/api/v1/admin/import/resume", None)
        .await;
    assert_eq!(reply.body["state"], "running", "{}", reply.body);
    assert_eq!(
        job_status(&db, crate::uploads::accept::PROCESS_MEDIA).await,
        ["queued"]
    );
    assert_eq!(
        job_status(&db, crate::imports::RUN).await,
        ["queued"],
        "the copy job isn't queued twice"
    );

    // The statistics count what was copied and processed.
    let photos = &reply.body["photos"];
    assert_eq!(photos["copied"], 2);
    assert_eq!(photos["processed"], 1);
    assert_eq!(photos["processing_seconds"], 4.0);
    assert_eq!(photos["average_seconds"], 4.0);
    assert!(reply.body["active_seconds"].as_f64().unwrap() >= 0.0);

    // Stop ends it; the processing of copied files goes on.
    let reply = owner
        .call(Method::POST, "/api/v1/admin/import/stop", None)
        .await;
    assert_eq!(reply.body["state"], "stopped", "{}", reply.body);
    assert_eq!(
        job_status(&db, crate::uploads::accept::PROCESS_MEDIA).await,
        ["queued"]
    );
    let reply = owner
        .call(Method::POST, "/api/v1/admin/import/resume", None)
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);

    // A new check is possible again.
    let reply = owner
        .call(Method::POST, "/api/v1/admin/import/check", None)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["state"], "checking");
    assert_eq!(job_status(&db, crate::imports::CHECK).await, ["queued"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_copied_import_finishes_when_its_last_file_is_done(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let album = owner.album("Imported").await;
    let (id, waiting) = ready_import(&db, &album).await;
    sqlx::query(
        "UPDATE imports SET state = 'copied', started_at = now() - interval '1 hour',
                copy_finished_at = now() - interval '50 minutes' WHERE id = $1",
    )
    .bind(id)
    .execute(&db)
    .await
    .unwrap();

    // A copied import can still be paused: its processing waits.
    let reply = owner
        .call(Method::POST, "/api/v1/admin/import/pause", None)
        .await;
    assert_eq!(reply.body["state"], "paused");
    let reply = owner
        .call(Method::POST, "/api/v1/admin/import/resume", None)
        .await;
    assert_eq!(
        reply.body["state"], "copied",
        "back to processing, no copying"
    );
    assert!(job_status(&db, crate::imports::RUN).await.is_empty());
    assert!(
        reply.body["remaining_seconds"].is_number(),
        "{}",
        reply.body
    );

    // The last file is processed: the next look finds the import finished.
    sqlx::query("DELETE FROM jobs").execute(&db).await.unwrap();
    crate::imports::record_processing(&db, waiting, 3000)
        .await
        .unwrap();
    let reply = owner.get("/api/v1/admin/import").await;
    assert_eq!(reply.body["state"], "finished", "{}", reply.body);
    assert!(reply.body["finished_at"].is_string());
    assert_eq!(reply.body["photos"]["processed"], 2);
    assert_eq!(reply.body["photos"]["average_seconds"], 3.5);
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_admins_see_or_run_imports(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut editor = User::new(&state, "ed", "editor").await;
    for (method, path) in [
        (Method::GET, "/api/v1/admin/import"),
        (Method::POST, "/api/v1/admin/import/check"),
    ] {
        let reply = editor.call(method, path, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{path}");
    }
}

#[test]
fn spans_leave_out_only_the_pauses_within() {
    use time::macros::datetime;

    use crate::imports::span_without_pauses as span;
    let (start, end) = (
        datetime!(2026-12-06 10:00 UTC),
        datetime!(2026-12-06 14:00 UTC),
    );
    assert_eq!(span(start, end, &[]), 4.0 * 3600.0);
    let pauses = [
        // Before the span: doesn't count.
        (
            datetime!(2026-12-06 09:00 UTC),
            datetime!(2026-12-06 09:30 UTC),
        ),
        // Half inside: half counts.
        (
            datetime!(2026-12-06 13:30 UTC),
            datetime!(2026-12-06 14:30 UTC),
        ),
        // Inside: counts.
        (
            datetime!(2026-12-06 11:00 UTC),
            datetime!(2026-12-06 11:15 UTC),
        ),
    ];
    assert_eq!(span(start, end, &pauses), 4.0 * 3600.0 - 1800.0 - 900.0);
    assert_eq!(span(end, start, &[]), 0.0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn times_per_kind_count_side_by_side_jobs_once(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let album = owner.album("Imported").await;
    let id = crate::db::new_id();
    // Started at 10:00; paused 10:30–10:40 (inside), 15:00–16:00 (after the
    // photos, inside the videos' time).
    sqlx::query(
        r#"INSERT INTO imports (id, source, state, items_total, started_at, copy_finished_at,
                                finished_at, paused_seconds, pauses)
           VALUES ($1, 'chevereto', 'finished', 5, '2026-12-06 10:00Z', '2026-12-06 10:05Z',
                   '2026-12-06 17:00Z', 4200,
                   '[["2026-12-06T10:30:00Z", "2026-12-06T10:40:00Z"],
                     ["2026-12-06T15:00:00Z", "2026-12-06T16:00:00Z"]]')"#,
    )
    .bind(id)
    .execute(&db)
    .await
    .unwrap();
    // Photos: two jobs side by side, each 60 minutes: two finish at 11:00,
    // two at 12:00.
    let rows = [
        (
            "image",
            "2026-12-06 11:00Z",
            3_600_000,
            None::<&str>,
            None::<i32>,
        ),
        ("image", "2026-12-06 11:00Z", 3_600_000, None, None),
        ("image", "2026-12-06 12:00Z", 3_600_000, None, None),
        ("image", "2026-12-06 12:00Z", 3_600_000, None, None),
        (
            "video",
            "2026-12-06 14:10Z",
            600_000,
            Some("2026-12-06 17:00Z"),
            Some(3_000_000),
        ),
    ];
    for (kind, processed, ms, encoded, encoding) in rows {
        let short = add_item(&db, &album, kind, None).await;
        sqlx::query(
            "INSERT INTO import_items (item_id, import_id, kind, copy_ms, processed_at, processing_ms,
                                       encoded_at, encoding_ms)
             SELECT m.id, $2, $3, 100, $4::timestamptz, $5, $6::timestamptz, $7
             FROM media_items m WHERE m.short_id = $1",
        )
        .bind(&short)
        .bind(id)
        .bind(kind)
        .bind(processed)
        .bind(ms)
        .bind(encoded)
        .bind(encoding)
        .execute(&db)
        .await
        .unwrap();
    }

    let status = owner.get("/api/v1/admin/import").await.body;
    let photos = &status["photos"];
    // 10:00–12:00, minus the 10-minute pause: 110 minutes for four photos.
    assert_eq!(photos["wall_seconds"], 6600.0, "{status}");
    assert_eq!(photos["per_file_seconds"], 1650.0);
    assert_eq!(
        photos["processing_seconds"], 14_400.0,
        "added up: four hours"
    );
    assert_eq!(photos["average_seconds"], 3600.0, "one photo's job");
    // The video: 14:00–17:00, minus the hour's pause within.
    assert_eq!(status["videos"]["wall_seconds"], 7200.0);
    assert_eq!(status["videos"]["per_file_seconds"], 7200.0);
    // The whole import: 10:00–17:00, minus 70 minutes of pauses.
    assert_eq!(status["active_seconds"], 7.0 * 3600.0 - 4200.0);
}

/// The import jobs hand over to the importer the import's source names;
/// a source without one fails the import with a message, not the worker.
#[sqlx::test(migrations = "../../migrations")]
async fn import_jobs_fail_imports_from_unknown_sources(db: PgPool) {
    let f = crate::testing::fixture(&db);
    let import = crate::db::new_id();
    sqlx::query("INSERT INTO imports (id, source, state) VALUES ($1, 'elsewhere', 'checking')")
        .bind(import)
        .execute(&db)
        .await
        .unwrap();
    let ctx =
        crate::jobs::JobContext::for_tests(db.clone(), serde_json::json!({ "import": import }));
    crate::imports::check(ctx, std::sync::Arc::clone(&f.media))
        .await
        .unwrap();
    let (state, error): (String, Option<String>) =
        sqlx::query_as("SELECT state, error FROM imports WHERE id = $1")
            .bind(import)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(state, "failed");
    assert!(error.unwrap().contains("elsewhere"));
}
