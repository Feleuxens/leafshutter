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
    assert_eq!(
        job_status(&db, crate::chevereto::job::COPY).await,
        ["queued"]
    );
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
        job_status(&db, crate::chevereto::job::COPY).await,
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
    assert_eq!(
        job_status(&db, crate::chevereto::job::CHECK).await,
        ["queued"]
    );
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
    assert!(
        job_status(&db, crate::chevereto::job::COPY)
            .await
            .is_empty()
    );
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
