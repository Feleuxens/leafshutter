//! The photo view's API: allowlisted metadata, local capture time,
//! neighbours and access.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::api::AppState;
use crate::api::album_media_tests::process;
use crate::api::album_tests::{User, add_item, secret_of, set_visibility};
use crate::api::auth_tests::Browser;

async fn with_metadata(db: &PgPool, item: &str) {
    let raw = json!({
        "EXIF:Make": "Canon",
        "EXIF:Model": "Canon EOS R7",
        "EXIF:LensModel": "RF70-200mm F2.8 L IS USM Z",
        "EXIF:FNumber": 2.8,
        "EXIF:ExposureTime": 0.004,
        "EXIF:ISO": 400,
        "EXIF:FocalLength": 135.0,
        "Composite:GPSLatitude": 50.9375,
        "Composite:GPSLongitude": 6.9603,
        "EXIF:SerialNumber": "SERIAL-CAMERA-123",
        "EXIF:Software": "Photomator 3.4.11",
        "MakerNotes:OwnerName": "Private Person"
    });
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(item)
        .fetch_one(db)
        .await
        .unwrap();
    let normalized = leafshutter_core::metadata::normalize(&raw);
    crate::db::metadata::store(db, id, &raw, &normalized)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE media_items SET title = 'Start', capture_offset_minutes = 120,
                copyright_creator = 'Example Studio', copyright_notice = 'All rights reserved'
         WHERE id = $1",
    )
    .bind(id)
    .execute(db)
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn shows_only_allowlisted_metadata(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Event").await;
    set_visibility(&db, &album, "public").await;
    let item = add_item(&db, &album, "image", Some("2026-10-18T07:01:58Z")).await;
    process(&db, &item).await;
    with_metadata(&db, &item).await;

    let mut visitor = Browser::from_address(state.clone(), "10.30.0.1:1000");
    let reply = visitor
        .get(&format!("/api/v1/albums/{album}/media/{item}"))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    let m = &body["metadata"];
    assert_eq!(m["camera"], "Canon EOS R7");
    assert_eq!(m["aperture"], 2.8);
    assert_eq!(m["iso"], 400);
    for hidden in [
        "latitude",
        "longitude",
        "camera_serial",
        "lens_serial",
        "software",
    ] {
        assert!(m[hidden].is_null(), "{hidden} must stay hidden");
    }
    let text = body.to_string();
    for secret in [
        "50.9375",
        "SERIAL-CAMERA-123",
        "Photomator",
        "Private Person",
    ] {
        assert!(!text.contains(secret), "{secret} leaked");
    }
    // 07:01:58 UTC at +02:00 is 09:01 where it was taken.
    assert_eq!(body["captured_date"], "2026-10-18");
    assert_eq!(body["captured_time"], "09:01");
    assert_eq!(body["copyright"]["creator"], "Example Studio");
    assert_eq!(body["alt"], "Start");
    assert_eq!(body["image"]["width"], 800);
}

#[sqlx::test(migrations = "../../migrations")]
async fn knows_its_neighbours(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Event").await;
    set_visibility(&db, &album, "public").await;
    let mut items = Vec::new();
    for minute in 0..3 {
        let item = add_item(
            &db,
            &album,
            "image",
            Some(&format!("2026-10-18T09:0{minute}:00Z")),
        )
        .await;
        process(&db, &item).await;
        items.push(item);
    }
    // Not processed: invisible to visitors, also as a neighbour.
    add_item(&db, &album, "image", Some("2026-10-18T09:05:00Z")).await;
    let mut visitor = Browser::from_address(state.clone(), "10.30.0.2:1000");
    let middle = visitor
        .get(&format!("/api/v1/albums/{album}/media/{}", items[1]))
        .await
        .body;
    assert_eq!(middle["position"], 2);
    assert_eq!(middle["total"], 3);
    assert_eq!(middle["previous"], items[0].as_str());
    assert_eq!(middle["next"], items[2].as_str());
    let last = visitor
        .get(&format!("/api/v1/albums/{album}/media/{}", items[2]))
        .await
        .body;
    assert!(last["next"].is_null());

    // Trashed, or asked for through another album: 404.
    anna.call(Method::DELETE, &format!("/api/v1/media/{}", items[2]), None)
        .await;
    let gone = visitor
        .get(&format!("/api/v1/albums/{album}/media/{}", items[2]))
        .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    let other = anna.album("Other").await;
    set_visibility(&db, &other, "public").await;
    let wrong = visitor
        .get(&format!("/api/v1/albums/{other}/media/{}", items[0]))
        .await;
    assert_eq!(wrong.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn follows_the_album_rules(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let private = anna.album("Private").await;
    let unlisted = anna.album("Unlisted").await;
    set_visibility(&db, &unlisted, "unlisted").await;
    let mut visitor = Browser::from_address(state.clone(), "10.30.0.3:1000");
    for album in [&private, &unlisted] {
        let item = add_item(&db, album, "image", None).await;
        process(&db, &item).await;
        let path = format!("/api/v1/albums/{album}/media/{item}");
        assert_eq!(visitor.get(&path).await.status, StatusCode::NOT_FOUND);
        assert_eq!(anna.get(&path).await.status, StatusCode::OK);
        if album == &unlisted {
            let secret = secret_of(&db, album).await;
            assert_eq!(
                visitor.get(&format!("{path}?secret={secret}")).await.status,
                StatusCode::OK
            );
        }
    }
}
