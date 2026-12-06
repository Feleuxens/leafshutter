//! Regenerating derivatives (#44): what a run queues, at which priority,
//! and what the job leaves behind.

use std::sync::Arc;

use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use super::*;
use crate::api::album_tests::{User, add_item, set_visibility};
use crate::media::serve::tests::fetch;
use crate::storage::{LOCAL_TARGET, Storage};
use crate::testing::{small_fixture, test_image};

async fn item_id(db: &PgPool, short: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(short)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn album_id(db: &PgPool, short: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM albums WHERE short_id = $1")
        .bind(short)
        .fetch_one(db)
        .await
        .unwrap()
}

/// The items with a queued regeneration, and the jobs' priorities.
async fn queued(db: &PgPool) -> (Vec<Uuid>, Vec<i16>) {
    let rows: Vec<(String, i16)> = sqlx::query_as(
        "SELECT payload->>'item', priority FROM jobs WHERE kind = $1 ORDER BY payload->>'item'",
    )
    .bind(REGENERATE_MEDIA)
    .fetch_all(db)
    .await
    .unwrap();
    (
        rows.iter().map(|(i, _)| i.parse().unwrap()).collect(),
        rows.iter().map(|(_, p)| *p).collect(),
    )
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_run_queues_low_priority_jobs_for_what_it_covers(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let season = anna.album("Season").await;
    let race = anna.child(&season, "Race").await;
    let other = anna.album("Other").await;
    let in_season = item_id(&db, &add_item(&db, &season, "image", None).await).await;
    let in_race = item_id(&db, &add_item(&db, &race, "video", None).await).await;
    let elsewhere = item_id(&db, &add_item(&db, &other, "image", None).await).await;
    let trashed = item_id(&db, &add_item(&db, &season, "image", None).await).await;
    sqlx::query("UPDATE media_items SET trashed_at = now() WHERE id = $1")
        .bind(trashed)
        .execute(&db)
        .await
        .unwrap();

    // An album covers the albums in it, not the trash.
    let run = start(&db, Scope::Album(album_id(&db, &season).await), None)
        .await
        .unwrap();
    assert_eq!(run.total, 2);
    assert_eq!((run.done(), run.waiting, run.finished()), (0, 2, false));
    let (mut items, priorities) = queued(&db).await;
    items.sort();
    let mut expected = vec![in_season, in_race];
    expected.sort();
    assert_eq!(items, expected);
    assert!(priorities.iter().all(|&p| p == PRIORITY && p < 0));

    // What is queued already isn't queued twice.
    let again = start(&db, Scope::Item(in_season), None).await.unwrap();
    assert_eq!(again.total, 0);
    assert!(again.finished());
    let all = start(&db, Scope::Instance, None).await.unwrap();
    assert_eq!(
        all.total, 1,
        "only the photo in the other album was missing"
    );
    assert_eq!(queued(&db).await.0.len(), 3);
    assert!(queued(&db).await.0.contains(&elsewhere));

    // Progress: jobs that are gone are done.
    sqlx::query("DELETE FROM jobs WHERE payload->>'item' = $1")
        .bind(in_season.to_string())
        .execute(&db)
        .await
        .unwrap();
    let progress = super::run(&db, run.id).await.unwrap().unwrap();
    assert_eq!((progress.done(), progress.waiting), (1, 1));
    let listed = recent(&db, 10).await.unwrap();
    assert_eq!(listed.len(), 3);
    assert_eq!(listed[2].id, run.id, "newest first");
}

#[sqlx::test(migrations = "../../migrations")]
async fn new_uploads_go_before_regeneration(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    add_item(&db, &album, "image", None).await;
    start(&db, Scope::Instance, None).await.unwrap();
    // An upload arrives after the run was queued.
    crate::jobs::queue::enqueue(
        &db,
        &crate::jobs::queue::NewJob::new(
            crate::uploads::accept::PROCESS_MEDIA,
            json!({ "item": Uuid::nil() }),
        ),
    )
    .await
    .unwrap();
    let kinds = [
        crate::uploads::accept::PROCESS_MEDIA.to_owned(),
        REGENERATE_MEDIA.to_owned(),
    ];
    let first = crate::jobs::queue::claim(&db, &kinds, "test", std::time::Duration::from_secs(60))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.kind, crate::uploads::accept::PROCESS_MEDIA);
}

#[sqlx::test(migrations = "../../migrations")]
async fn regeneration_makes_a_new_generation_from_the_original(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    f.state
        .settings
        .set(&crate::settings::DERIVATIVE_SIZES, &vec![400], None)
        .await
        .unwrap();

    // A processed photo.
    let src = tempfile::tempdir().unwrap();
    let file = test_image(src.path(), "photo.jpg", 900, 600, &[]);
    let path = Storage::random_path("img");
    f.media.storage.put(&file, &path).unwrap();
    let short = add_item(&db, &album, "image", None).await;
    let item = item_id(&db, &short).await;
    sqlx::query(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, format, byte_size, storage_target_id, storage_path)
         VALUES ($1, $2, 'original', 1, 1, 'jpeg', 1, $3, $4)",
    )
    .bind(crate::db::new_id())
    .bind(item)
    .bind(LOCAL_TARGET)
    .bind(&path)
    .execute(&db)
    .await
    .unwrap();
    let ctx = JobContext::for_tests(db.clone(), json!({ "item": item }));
    crate::media::process::process(ctx, Arc::clone(&f.media))
        .await
        .unwrap();
    let old: Vec<String> = sqlx::query_scalar(
        "SELECT storage_path FROM media_files WHERE item_id = $1 AND role = 'derivative'",
    )
    .bind(item)
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(!old.is_empty());
    let (key, original): (String, i64) = sqlx::query_as(
        "SELECT m.media_key, f.byte_size FROM media_items m
         JOIN media_files f ON f.item_id = m.id AND f.role = 'original' WHERE m.id = $1",
    )
    .bind(item)
    .fetch_one(&db)
    .await
    .unwrap();
    let old_url = crate::media::serve::url(&key, 1, 1, "400", "jpeg", false);
    assert_eq!(
        fetch(&f, None, &old_url, &[]).await.status,
        axum::http::StatusCode::OK
    );
    // A web-size download made from the old files.
    sqlx::query(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, size, format, byte_size,
                                  storage_target_id, storage_path, download_key)
         VALUES ($1, $2, 'download', 1, 1, 'web', 'jpeg', 1, $3, $4, 'derivative')",
    )
    .bind(crate::db::new_id())
    .bind(item)
    .bind(LOCAL_TARGET)
    .bind(Storage::random_path("jpeg"))
    .execute(&db)
    .await
    .unwrap();

    // Sizes change, and one file got lost from storage.
    f.state
        .settings
        .set(&crate::settings::DERIVATIVE_SIZES, &vec![400, 600], None)
        .await
        .unwrap();
    std::fs::remove_file(f.media.storage.path(&old[0]).unwrap()).unwrap();
    let run = start(&db, Scope::Item(item), None).await.unwrap();
    let ctx = JobContext::for_tests(db.clone(), json!({ "item": item, "run": run.id }));
    job(ctx, Arc::clone(&f.media)).await.unwrap();

    let generation: i32 = sqlx::query_scalar("SELECT generation FROM media_items WHERE id = $1")
        .bind(item)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(generation, 2, "the generation is part of every media URL");
    let files: Vec<(i32, String, String)> = sqlx::query_as(
        "SELECT generation, size, storage_path FROM media_files
         WHERE item_id = $1 AND role IN ('derivative', 'download')",
    )
    .bind(item)
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(
        files.iter().all(|(g, _, _)| *g == 2),
        "only the new generation is left"
    );
    assert!(
        files.iter().any(|(_, size, _)| size == "600"),
        "the new size is made"
    );
    for (_, _, path) in &files {
        assert!(
            f.media.storage.path(path).unwrap().exists(),
            "every file exists"
        );
    }
    for path in &old {
        assert!(
            !f.media.storage.path(path).unwrap().exists(),
            "old files are gone"
        );
    }
    // The original stays as it was.
    let after: i64 = sqlx::query_scalar(
        "SELECT byte_size FROM media_files WHERE item_id = $1 AND role = 'original'",
    )
    .bind(item)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(after, original);
    // Old URLs are gone, new ones load.
    assert_eq!(
        fetch(&f, None, &old_url, &[]).await.status,
        axum::http::StatusCode::NOT_FOUND
    );
    let new_url = crate::media::serve::url(&key, 1, 2, "600", "jpeg", false);
    assert_eq!(
        fetch(&f, None, &new_url, &[]).await.status,
        axum::http::StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_command_line_names_albums_by_slug_or_id_and_photos_by_id(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Stadtlauf 2026").await;
    let photo = add_item(&db, &album, "image", None).await;
    let album_uuid = album_id(&db, &album).await;
    assert_eq!(
        resolve(&db, Some("stadtlauf-2026"), None).await.unwrap(),
        Some(Scope::Album(album_uuid))
    );
    assert_eq!(
        resolve(&db, Some(&album), None).await.unwrap(),
        Some(Scope::Album(album_uuid))
    );
    assert_eq!(
        resolve(&db, None, Some(&photo)).await.unwrap(),
        Some(Scope::Item(item_id(&db, &photo).await))
    );
    assert_eq!(resolve(&db, Some("nope"), None).await.unwrap(), None);
    assert_eq!(
        resolve(&db, None, None).await.unwrap(),
        Some(Scope::Instance)
    );
}
