//! The trash screen's API: listing, restoring and deleting in batches.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use super::AppState;
use super::album_tests::{User, add_item};

#[sqlx::test(migrations = "../../migrations")]
async fn batches_restore_and_delete_only_what_the_user_may(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "editor").await;
    let events = anna.album("Events").await;
    let city = anna.child(&events, "City Run").await;
    let photo = add_item(&db, &events, "image", None).await;
    let bens_album = ben.album("Ben's").await;
    let bens_photo = add_item(&db, &bens_album, "image", None).await;
    anna.call(Method::DELETE, &format!("/api/v1/albums/{city}"), None)
        .await;
    anna.call(Method::DELETE, &format!("/api/v1/media/{photo}"), None)
        .await;
    ben.call(Method::DELETE, &format!("/api/v1/media/{bens_photo}"), None)
        .await;

    let list = anna.get("/api/v1/admin/trash").await.body;
    let entries = list.as_array().unwrap();
    assert_eq!(entries.len(), 2, "editors see only their own: {list}");
    let city_entry = entries.iter().find(|e| e["id"] == city.as_str()).unwrap();
    assert_eq!(
        city_entry["album"], "Events",
        "an album's former album is its parent"
    );
    assert!(city_entry["purge_at"].is_string());

    let reply = anna
        .call(
            Method::POST,
            "/api/v1/admin/trash/restore",
            Some(json!({ "items": [
                { "kind": "image", "id": photo },
                { "kind": "album", "id": city },
                { "kind": "image", "id": bens_photo },
            ] })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let done: Vec<&str> = reply.body["done"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(done.len(), 2);
    assert!(done.contains(&photo.as_str()) && done.contains(&city.as_str()));
    assert_eq!(
        reply.body["failed"][0]["id"],
        bens_photo.as_str(),
        "someone else's photo fails"
    );
    assert!(
        anna.get("/api/v1/admin/trash")
            .await
            .body
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Delete permanently: gone, not in the trash, not restorable.
    anna.call(Method::DELETE, &format!("/api/v1/media/{photo}"), None)
        .await;
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/admin/trash/delete",
            Some(json!({ "items": [{ "kind": "image", "id": photo }] })),
        )
        .await;
    assert_eq!(reply.body["done"][0], photo.as_str());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media_items WHERE short_id = $1")
        .bind(&photo)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0);

    // Empty trash: everything of Anna's, nothing of Ben's.
    anna.call(Method::DELETE, &format!("/api/v1/albums/{city}"), None)
        .await;
    let reply = anna
        .call(Method::POST, "/api/v1/admin/trash/empty", None)
        .await;
    assert_eq!(reply.body["done"].as_array().unwrap().len(), 1);
    assert!(
        anna.get("/api/v1/admin/trash")
            .await
            .body
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        ben.get("/api/v1/admin/trash")
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
