//! Correcting capture times (#34): shifts by hand, per selection or per
//! camera, that change only the stored time and can be undone.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::AppState;
use super::album_tests::{User, add_item};

async fn order(user: &mut User, album: &str) -> Vec<String> {
    let reply = user.get(&format!("/api/v1/albums/{album}/media")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect()
}

async fn captured(db: &PgPool, item: &str) -> (String, i32) {
    sqlx::query_as(
        "SELECT to_char(captured_at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI:SS'), capture_shift_seconds
         FROM media_items WHERE short_id = $1",
    )
    .bind(item)
    .fetch_one(db)
    .await
    .unwrap()
}

async fn batch(user: &mut User, items: &[&str], changes: Value) -> Value {
    let reply = user
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": items, "changes": changes })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.body
}

async fn with_camera(db: &PgPool, item: &str, model: &str, serial: &str) {
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(item)
        .fetch_one(db)
        .await
        .unwrap();
    let raw = json!({ "EXIF:Make": "Canon", "EXIF:Model": model, "EXIF:SerialNumber": serial });
    let normalized = leafshutter_core::metadata::normalize(&raw);
    crate::db::metadata::store(db, id, &raw, &normalized)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn shifting_capture_times_reorders_and_can_be_undone(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Two cameras").await;
    let a = add_item(&db, &album, "image", Some("2026-05-01T10:00:00Z")).await;
    let b = add_item(&db, &album, "image", Some("2026-05-01T10:05:00Z")).await;
    let no_time = add_item(&db, &album, "image", None).await;
    sqlx::query("UPDATE media_items SET processed_at = now()")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(order(&mut anna, &album).await[..2], [a.clone(), b.clone()]);

    // a's camera was ten minutes behind.
    let result = batch(
        &mut anna,
        &[&a, &no_time],
        json!({ "shift_capture_seconds": 600 }),
    )
    .await;
    assert_eq!(result["done"], json!([a]));
    assert_eq!(result["failed"][0]["id"], json!(no_time));
    assert_eq!(captured(&db, &a).await, ("2026-05-01 10:10:00".into(), 600));
    assert_eq!(order(&mut anna, &album).await[..2], [b.clone(), a.clone()]);

    // Shifts add up; undo goes back to the time from the file.
    batch(&mut anna, &[&a], json!({ "shift_capture_seconds": -3600 })).await;
    assert_eq!(
        captured(&db, &a).await,
        ("2026-05-01 09:10:00".into(), -3000)
    );
    batch(&mut anna, &[&a], json!({ "undo_capture_shift": true })).await;
    assert_eq!(captured(&db, &a).await, ("2026-05-01 10:00:00".into(), 0));

    // Too large, or zero: refused before anything changes.
    for by in [0, 367 * 86_400] {
        let reply = anna
            .call(
                Method::POST,
                "/api/v1/media/batch",
                Some(json!({ "items": [a], "changes": { "shift_capture_seconds": by } })),
            )
            .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            reply.body
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn cameras_are_grouped_without_their_serial_numbers(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut olga = User::new(&state, "olga", "editor").await;
    let album = anna.album("Race").await;
    let first = add_item(&db, &album, "image", Some("2026-05-01T10:00:00Z")).await;
    let second = add_item(&db, &album, "image", Some("2026-05-01T10:01:00Z")).await;
    let other = add_item(&db, &album, "image", Some("2026-05-01T10:02:00Z")).await;
    with_camera(&db, &first, "Canon EOS R7", "SERIAL-111").await;
    with_camera(&db, &second, "Canon EOS R7", "SERIAL-222").await;
    with_camera(&db, &other, "Canon EOS R7", "SERIAL-111").await;

    let reply = anna.get(&format!("/api/v1/albums/{album}/cameras")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.body,
        json!([
            { "name": "Canon EOS R7 (1)", "items": [first, other] },
            { "name": "Canon EOS R7 (2)", "items": [second] },
        ])
    );
    assert!(!reply.body.to_string().contains("SERIAL"));
    let reply = olga.get(&format!("/api/v1/albums/{album}/cameras")).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}
