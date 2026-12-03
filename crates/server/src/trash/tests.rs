//! The trash and purging (#26).

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use serde_json::Value;
use sqlx::PgPool;

use crate::api::AppState;
use crate::api::album_tests::{User, add_item, set_visibility};
use crate::api::auth_tests::Browser;
use crate::storage::{LOCAL_TARGET, Storage};

struct Fixture {
    state: AppState,
    _media: tempfile::TempDir,
}

fn fixture(db: &PgPool) -> Fixture {
    let media = tempfile::tempdir().unwrap();
    let mut state = AppState::for_tests(db.clone());
    state.storage = Arc::new(Storage::new(media.path()).unwrap());
    Fixture {
        state,
        _media: media,
    }
}

/// A photo with two stored files (original and a derivative). Returns its
/// short ID and the files' absolute paths.
async fn photo(f: &Fixture, album: &str) -> (String, Vec<std::path::PathBuf>) {
    let short = add_item(&f.state.db, album, "image", Some("2026-05-17T12:00:00Z")).await;
    let mut paths = Vec::new();
    for role in ["original", "derivative"] {
        let relative = Storage::random_path("jpeg");
        let source = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(source.path(), b"bytes").unwrap();
        f.state.storage.put(source.path(), &relative).unwrap();
        sqlx::query(
            "INSERT INTO media_files (id, item_id, role, item_version, generation, format, byte_size, storage_target_id, storage_path)
             SELECT $1, id, $2, 1, 1, 'jpeg', 5, $3, $4 FROM media_items WHERE short_id = $5",
        )
        .bind(crate::db::new_id())
        .bind(role)
        .bind(LOCAL_TARGET)
        .bind(&relative)
        .bind(&short)
        .execute(&f.state.db)
        .await
        .unwrap();
        paths.push(f.state.storage.path(&relative).unwrap());
    }
    (short, paths)
}

fn media(id: &str) -> String {
    format!("/api/v1/media/{id}")
}

fn album(id: &str) -> String {
    format!("/api/v1/albums/{id}")
}

async fn count(db: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_trashed_photo_disappears_and_comes_back(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let event = anna.album("Event").await;
    set_visibility(&db, &event, "public").await;
    let (id, paths) = photo(&f, &event).await;

    assert_eq!(
        anna.call(Method::DELETE, &media(&id), None).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(anna.get(&album(&event)).await.body["photo_count"], 0);
    let mut visitor = Browser::new(f.state.clone());
    let reply = visitor
        .get(&format!("/api/v1/resolve?slug=event&photo={id}"))
        .await;
    assert_eq!(
        reply.status,
        StatusCode::NOT_FOUND,
        "gone everywhere but the trash"
    );
    assert!(
        paths.iter().all(|p| p.exists()),
        "files stay while in the trash"
    );

    let trash = anna.get("/api/v1/admin/trash").await.body;
    assert_eq!(trash.as_array().unwrap().len(), 1);
    assert_eq!(trash[0]["id"], id.as_str());
    assert_eq!(trash[0]["album"], "Event");
    let trashed = time::OffsetDateTime::parse(
        trash[0]["trashed_at"].as_str().unwrap(),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    let purge = time::OffsetDateTime::parse(
        trash[0]["purge_at"].as_str().unwrap(),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    assert_eq!((purge - trashed).whole_days(), 30);

    let reply = anna
        .call(Method::POST, &format!("{}/restore", media(&id)), None)
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(anna.get(&album(&event)).await.body["photo_count"], 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn deleting_permanently_removes_files_and_records(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let event = anna.album("Event").await;
    let (id, paths) = photo(&f, &event).await;
    let (other, other_paths) = photo(&f, &event).await;

    let reply = anna
        .call(
            Method::DELETE,
            &format!("{}?permanently=true", media(&id)),
            None,
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert!(
        paths.iter().all(|p| !p.exists()),
        "every stored file is gone"
    );
    assert_eq!(count(&db, "SELECT count(*) FROM media_items").await, 1);
    assert_eq!(count(&db, "SELECT count(*) FROM media_files").await, 2);
    assert!(other_paths.iter().all(|p| p.exists()), "other photos stay");
    assert_eq!(
        anna.call(Method::POST, &format!("{}/restore", media(&id)), None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let _ = other;
}

#[sqlx::test(migrations = "../../migrations")]
async fn purging_an_album_purges_every_photo_in_it(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let event = anna.album("Event").await;
    let inner = anna.child(&event, "Inner").await;
    let (_, live_paths) = photo(&f, &event).await;
    let (trashed, trashed_paths) = photo(&f, &inner).await;
    anna.call(Method::DELETE, &media(&trashed), None).await;
    let elsewhere = anna.album("Elsewhere").await;
    let (_, kept) = photo(&f, &elsewhere).await;

    // First to the trash, then permanently from there.
    assert_eq!(
        anna.call(Method::DELETE, &album(&event), None).await.status,
        StatusCode::NO_CONTENT
    );
    let reply = anna
        .call(
            Method::DELETE,
            &format!("{}?permanently=true", album(&event)),
            None,
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);

    for path in live_paths.iter().chain(&trashed_paths) {
        assert!(!path.exists(), "{} survived", path.display());
    }
    assert!(kept.iter().all(|p| p.exists()));
    assert_eq!(count(&db, "SELECT count(*) FROM albums").await, 1);
    assert_eq!(count(&db, "SELECT count(*) FROM media_items").await, 1);
    assert_eq!(
        anna.call(Method::POST, &format!("{}/restore", album(&event)), None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_trash_empties_itself_after_the_retention_period(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let event = anna.album("Event").await;
    let (old, old_paths) = photo(&f, &event).await;
    let (recent, recent_paths) = photo(&f, &event).await;
    let old_album = anna.album("Old album").await;
    let (_, album_paths) = photo(&f, &old_album).await;
    for id in [&old, &recent] {
        anna.call(Method::DELETE, &media(id), None).await;
    }
    anna.call(Method::DELETE, &album(&old_album), None).await;
    sqlx::query(
        "UPDATE media_items SET trashed_at = now() - interval '31 days' WHERE short_id = $1",
    )
    .bind(&old)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("UPDATE albums SET trashed_at = now() - interval '31 days' WHERE short_id = $1")
        .bind(&old_album)
        .execute(&db)
        .await
        .unwrap();

    let purged = crate::trash::purge_expired(&db, &f.state.storage, 30)
        .await
        .unwrap();
    assert_eq!(purged, 2);
    assert!(old_paths.iter().chain(&album_paths).all(|p| !p.exists()));
    assert!(
        recent_paths.iter().all(|p| p.exists()),
        "still within 30 days"
    );
    let left: Vec<Value> = anna
        .get("/api/v1/admin/trash")
        .await
        .body
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["id"], recent.as_str());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_child_whose_parent_was_purged_comes_back_at_the_top_no_more_visible(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let parent = anna.album("Private parent").await;
    let public_child = anna.child(&parent, "Public child").await;
    set_visibility(&db, &public_child, "public").await;
    let unlisted_parent = anna.album("Unlisted parent").await;
    set_visibility(&db, &unlisted_parent, "unlisted").await;
    let reached = anna.child(&unlisted_parent, "Reached child").await;
    set_visibility(&db, &reached, "public").await;
    let (reached_photo, _) = photo(&f, &reached).await;
    let old_key: String =
        sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
            .bind(&reached_photo)
            .fetch_one(&db)
            .await
            .unwrap();

    // The children go to the trash first, on their own; then the parents are
    // deleted permanently.
    for child in [&public_child, &reached] {
        anna.call(Method::DELETE, &album(child), None).await;
        sqlx::query(
            "UPDATE albums SET trashed_at = trashed_at - interval '1 hour' WHERE short_id = $1",
        )
        .bind(child)
        .execute(&db)
        .await
        .unwrap();
    }
    for p in [&parent, &unlisted_parent] {
        let reply = anna
            .call(
                Method::DELETE,
                &format!("{}?permanently=true", album(p)),
                None,
            )
            .await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT);
    }

    let trash = anna.get("/api/v1/admin/trash").await.body;
    let mut names: Vec<&str> = trash
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["Public child", "Reached child"],
        "separately trashed children survive"
    );

    for child in [&public_child, &reached] {
        let reply = anna
            .call(Method::POST, &format!("{}/restore", album(child)), None)
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert_eq!(
            anna.get(&album(child)).await.body["breadcrumbs"],
            Value::Array(vec![]),
            "top level"
        );
    }
    // It was effectively private inside the private parent; it stays so.
    let mut visitor = Browser::new(f.state.clone());
    assert_eq!(
        visitor.get(&album(&public_child)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        anna.get(&album(&public_child)).await.body["visibility"],
        "private"
    );
    // It was reachable only through the parent's link: now it has its own,
    // and its photos new media keys.
    let detail = anna.get(&album(&reached)).await.body;
    assert_eq!(detail["visibility"], "unlisted");
    assert!(detail["link_secret"].is_string());
    let new_key: String =
        sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
            .bind(&reached_photo)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_ne!(old_key, new_key);
    assert!(
        visitor
            .get("/api/v1/albums")
            .await
            .body
            .as_array()
            .unwrap()
            .is_empty(),
        "nothing became public"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn editors_see_only_their_own_trash(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut ben = User::new(&f.state, "ben", "editor").await;
    let mut admin = User::new(&f.state, "chief", "admin").await;
    let a = anna.album("Anna's").await;
    let b = ben.album("Ben's").await;
    anna.call(Method::DELETE, &album(&a), None).await;
    ben.call(Method::DELETE, &album(&b), None).await;

    assert_eq!(
        anna.get("/api/v1/admin/trash")
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        admin
            .get("/api/v1/admin/trash")
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        ben.call(
            Method::DELETE,
            &format!("{}?permanently=true", album(&a)),
            None
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
}
