//! Who sees what on the overview.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::api::AppState;
use crate::api::album_tests::{User, add_item};

async fn job(db: &PgPool, status: &str, item: Option<&str>, error: Option<&str>) {
    let item_id: Option<uuid::Uuid> = match item {
        Some(short) => Some(
            sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
                .bind(short)
                .fetch_one(db)
                .await
                .unwrap(),
        ),
        None => None,
    };
    let payload = item_id.map_or(json!({}), |id| json!({ "item": id }));
    let running = status == "running";
    sqlx::query(
        "INSERT INTO jobs (id, kind, payload, status, progress, attempts, last_error, lease_expires_at, locked_by)
         VALUES ($1, 'process_media', $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(crate::db::new_id())
    .bind(payload)
    .bind(status)
    .bind(running.then_some(0.4_f32))
    .bind(if status == "failed" { 3 } else { 0 })
    .bind(error)
    .bind(running.then(time::OffsetDateTime::now_utc))
    .bind(running.then_some("test-worker"))
    .execute(db)
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn admins_see_counts_jobs_and_recent_albums(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "editor").await;
    let mut chief = User::new(&state, "chief", "admin").await;
    let mut viewer = User::new(&state, "vera", "viewer").await;
    let annas = anna.album("Race").await;
    let bens = ben.album("Trip").await;
    let photo = add_item(&db, &annas, "image", None).await;
    add_item(&db, &annas, "video", None).await;
    add_item(&db, &bens, "image", None).await;
    job(&db, "running", Some(&photo), None).await;
    job(&db, "queued", None, None).await;
    job(
        &db,
        "failed",
        Some(&photo),
        Some("vips failed: not a known file format"),
    )
    .await;

    let admin = chief.get("/api/v1/admin/overview").await;
    assert_eq!(admin.status, StatusCode::OK, "{}", admin.body);
    assert_eq!(
        (
            admin.body["albums"].as_i64(),
            admin.body["photos"].as_i64(),
            admin.body["videos"].as_i64()
        ),
        (Some(2), Some(2), Some(1))
    );
    assert_eq!(admin.body["waiting"], 1);
    let running = &admin.body["running"][0];
    assert_eq!(
        running["progress"].as_f64().map(|p| (p * 10.0).round()),
        Some(4.0)
    );
    assert_eq!(running["item"]["id"], photo.as_str());
    assert_eq!(running["item"]["album"], annas.as_str());
    assert_eq!(
        admin.body["failed"][0]["error"],
        "vips failed: not a known file format"
    );
    assert_eq!(admin.body["failed"][0]["item"]["id"], photo.as_str());
    assert_eq!(admin.body["recent_albums"].as_array().unwrap().len(), 2);

    // Status is for admins.
    for user in [&mut ben, &mut viewer] {
        assert_eq!(
            user.call(Method::GET, "/api/v1/admin/overview", None)
                .await
                .status,
            StatusCode::FORBIDDEN
        );
    }
}
