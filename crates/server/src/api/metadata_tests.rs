//! Metadata policies (#88): every field against every place that shows
//! metadata, for an album that shows it and one that hides it, and how
//! albums inherit their parent's choice.
//!
//! Places today: the photo view's API (metadata, capture date and time),
//! the album's photo list (capture time) and the album's date range. Link
//! previews are built from the photo view's API. Automatic tags and search
//! will take their policy from the same `AlbumRow::metadata_policy`.

use axum::http::{Method, StatusCode};
use leafshutter_core::metadata::{MetadataField, MetadataPolicy};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::AppState;
use super::album_media_tests::process;
use super::album_tests::{User, add_item, set_visibility};
use super::auth_tests::Browser;

/// Values that appear in responses only when their field is shown.
const SECRETS: &[(MetadataField, &str)] = &[
    (MetadataField::Camera, "EOS R7"),
    (MetadataField::Lens, "70-200mm"),
    (MetadataField::GpsPosition, "50.9375"),
    (MetadataField::SerialNumbers, "SERIAL-CAMERA-123"),
    (MetadataField::SerialNumbers, "SERIAL-LENS-456"),
    (MetadataField::Software, "Photomator"),
];

/// A processed photo with every kind of metadata, taken 2026-10-18 at
/// 09:01:58 local time (+02:00).
async fn photo(db: &PgPool, album: &str) -> String {
    let item = add_item(db, album, "image", Some("2026-10-18T07:01:58Z")).await;
    process(db, &item).await;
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
        "XMP:LensSerialNumber": "SERIAL-LENS-456",
        "EXIF:Software": "Photomator 3.4.11",
        "MakerNotes:OwnerName": "Private Person"
    });
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(&item)
        .fetch_one(db)
        .await
        .unwrap();
    crate::db::metadata::store(db, id, &raw, &leafshutter_core::metadata::normalize(&raw))
        .await
        .unwrap();
    sqlx::query("UPDATE media_items SET capture_offset_minutes = 120 WHERE id = $1")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    item
}

/// Whether the photo view's answer contains the field.
fn photo_shows(body: &Value, field: MetadataField) -> bool {
    let m = &body["metadata"];
    let present = |v: &Value| !v.is_null();
    match field {
        MetadataField::Camera => present(&m["camera"]),
        MetadataField::Lens => present(&m["lens"]),
        MetadataField::Aperture => present(&m["aperture"]),
        MetadataField::Shutter => present(&m["exposure_seconds"]),
        MetadataField::Iso => present(&m["iso"]),
        MetadataField::FocalLength => present(&m["focal_length_mm"]),
        MetadataField::CaptureDate => present(&body["captured_date"]),
        MetadataField::CaptureTime => present(&body["captured_time"]),
        MetadataField::GpsPosition => present(&m["latitude"]) && present(&m["longitude"]),
        MetadataField::SerialNumbers => present(&m["camera_serial"]) && present(&m["lens_serial"]),
        MetadataField::Software => present(&m["software"]),
    }
}

fn names(policy: &MetadataPolicy) -> Value {
    serde_json::to_value(policy).unwrap()
}

async fn choose(anna: &mut User, album: &str, shown: Value) {
    let reply = anna
        .call(
            Method::PATCH,
            &format!("/api/v1/albums/{album}"),
            Some(json!({ "metadata_shown": shown })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}

/// What a visitor gets: the photo view, the album's photo list and the
/// album itself, as one text and the parsed answers.
async fn visit(visitor: &mut Browser, album: &str, item: &str) -> (Value, Value, Value) {
    let photo = visitor
        .get(&format!("/api/v1/albums/{album}/media/{item}"))
        .await;
    assert_eq!(photo.status, StatusCode::OK, "{}", photo.body);
    let list = visitor.get(&format!("/api/v1/albums/{album}/media")).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let detail = visitor.get(&format!("/api/v1/albums/{album}")).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    (photo.body, list.body, detail.body)
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_field_appears_only_where_the_album_shows_it(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Event").await;
    set_visibility(&db, &album, "public").await;
    let item = photo(&db, &album).await;
    let mut visitor = Browser::from_address(state.clone(), "10.31.0.1:1000");

    for field in MetadataField::ALL {
        let only = MetadataPolicy::showing([field]);
        let all_but =
            MetadataPolicy::showing(MetadataField::ALL.into_iter().filter(|f| *f != field));
        for (policy, shown) in [(only, true), (all_but, false)] {
            choose(&mut anna, &album, names(&policy)).await;
            let (photo, list, detail) = visit(&mut visitor, &album, &item).await;
            let what = format!("{field:?} shown={shown}");

            assert_eq!(photo_shows(&photo, field), shown, "photo view: {what}");
            for other in MetadataField::ALL {
                if other != field {
                    assert_eq!(
                        photo_shows(&photo, other),
                        !shown,
                        "photo view {other:?}: {what}"
                    );
                }
            }
            let text = format!("{photo}{list}{detail}");
            for (owner, secret) in SECRETS {
                assert_eq!(
                    text.contains(secret),
                    policy.shows(*owner),
                    "{secret} in the answers: {what}"
                );
            }
            assert!(!text.contains("Private Person"), "never shown: {what}");

            // The exact capture time needs both date and time.
            let exact = policy.shows(MetadataField::CaptureDate)
                && policy.shows(MetadataField::CaptureTime);
            assert_eq!(
                list[0]["captured_at"].is_null(),
                !exact,
                "photo list: {what}"
            );
            // The date range: none without the date, the day without the time.
            // The album's fields are at the top of its detail.
            let first = &detail["first_capture"];
            match (
                policy.shows(MetadataField::CaptureDate),
                policy.shows(MetadataField::CaptureTime),
            ) {
                (false, _) => assert!(first.is_null(), "date range: {what}"),
                (true, false) => {
                    assert_eq!(first, "2026-10-18T00:00:00Z", "date range: {what}");
                }
                (true, true) => assert_eq!(first, "2026-10-18T07:01:58Z", "date range: {what}"),
            }
            assert!(
                detail["metadata"].is_null(),
                "visitors don't see the policy"
            );
        }
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn child_albums_follow_their_parent_until_they_choose(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let parent = anna.album("Landscapes").await;
    let child = anna.child(&parent, "Alps").await;
    let grandchild = anna.child(&child, "Day 1").await;
    for album in [&parent, &child, &grandchild] {
        set_visibility(&db, album, "public").await;
    }
    let item = photo(&db, &grandchild).await;
    let mut visitor = Browser::from_address(state.clone(), "10.31.0.2:1000");
    let gps = |body: &Value| photo_shows(body, MetadataField::GpsPosition);
    let path = format!("/api/v1/albums/{grandchild}/media/{item}");

    // Nothing set: the site's default, without the position.
    assert!(!gps(&visitor.get(&path).await.body));

    // The top album shows the position; both below follow at once.
    choose(&mut anna, &parent, json!(["gps_position"])).await;
    let body = visitor.get(&path).await.body;
    assert!(gps(&body));
    assert!(
        !photo_shows(&body, MetadataField::Camera),
        "the parent's list, not the default"
    );

    // The middle album chooses nothing; the grandchild follows it.
    choose(&mut anna, &child, json!([])).await;
    let body = visitor.get(&path).await.body;
    assert!(MetadataField::ALL.iter().all(|f| !photo_shows(&body, *f)));

    // A child may show more than its parent.
    choose(&mut anna, &grandchild, json!(["camera", "gps_position"])).await;
    let body = visitor.get(&path).await.body;
    assert!(gps(&body) && photo_shows(&body, MetadataField::Camera));

    // Back to "as the parent album" twice: the top album's list again.
    choose(&mut anna, &grandchild, Value::Null).await;
    choose(&mut anna, &child, Value::Null).await;
    assert!(gps(&visitor.get(&path).await.body));

    // Moving the album out takes it to the site's default.
    let reply = anna.move_to(&grandchild, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!gps(&visitor.get(&path).await.body));
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_site_default_applies_at_once(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Event").await;
    set_visibility(&db, &album, "public").await;
    let item = photo(&db, &album).await;
    let mut visitor = Browser::from_address(state.clone(), "10.31.0.3:1000");
    let path = format!("/api/v1/albums/{album}/media/{item}");
    let before = visitor.get(&path).await.body;
    assert!(photo_shows(&before, MetadataField::CaptureTime));

    let mut admin = User::new(&state, "olga", "admin").await;
    let reply = admin
        .call(
            Method::PUT,
            "/api/v1/admin/settings/privacy.metadata_shown",
            Some(json!({ "value": ["camera", "capture_date"] })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);

    let after = visitor.get(&path).await.body;
    assert!(photo_shows(&after, MetadataField::Camera));
    assert!(photo_shows(&after, MetadataField::CaptureDate));
    assert!(!photo_shows(&after, MetadataField::CaptureTime), "{after}");
    assert!(!photo_shows(&after, MetadataField::Lens));
}

#[sqlx::test(migrations = "../../migrations")]
async fn editors_see_their_choice_and_what_it_replaces(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let parent = anna.album("Club").await;
    let child = anna.child(&parent, "Youth day").await;
    choose(&mut anna, &parent, json!(["camera", "gps_position"])).await;
    choose(&mut anna, &child, json!(["camera"])).await;

    let reply = anna.get(&format!("/api/v1/albums/{child}")).await;
    let metadata = &reply.body["metadata"];
    assert_eq!(metadata["own"], json!(["camera"]));
    assert_eq!(metadata["inherited"], json!(["camera", "gps_position"]));

    let reply = anna.get(&format!("/api/v1/albums/{parent}")).await;
    let metadata = &reply.body["metadata"];
    assert_eq!(metadata["own"], json!(["camera", "gps_position"]));
    assert_eq!(
        metadata["inherited"],
        names(&MetadataPolicy::default()),
        "a top-level album inherits the site's default"
    );

    let reply = anna
        .call(
            Method::PATCH,
            &format!("/api/v1/albums/{child}"),
            Some(json!({ "metadata_shown": ["owner_name"] })),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_uploader_starts_with_the_sites_choice(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let reply = anna.get("/api/v1/uploads/defaults").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.body["remove_metadata"],
        json!([]),
        "nothing by default"
    );

    let mut admin = User::new(&state, "olga", "admin").await;
    let reply = admin
        .call(
            Method::PUT,
            "/api/v1/admin/settings/privacy.remove_metadata_on_upload",
            Some(json!({ "value": ["gps_position", "serial_numbers"] })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    let reply = anna.get("/api/v1/uploads/defaults").await;
    assert_eq!(
        reply.body["remove_metadata"],
        json!(["gps_position", "serial_numbers"])
    );

    let mut viewer = User::new(&state, "vera", "viewer").await;
    assert_eq!(
        viewer.get("/api/v1/uploads/defaults").await.status,
        StatusCode::FORBIDDEN
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn removing_metadata_from_a_selection_queues_one_job_per_photo(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let first = photo(&db, &album).await;
    let second = photo(&db, &album).await;
    let waiting = add_item(&db, &album, "image", None).await;

    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [first, second, waiting],
                         "changes": { "remove_metadata": ["everything"] } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.body["done"].as_array().unwrap().len(),
        2,
        "{}",
        reply.body
    );
    assert_eq!(
        reply.body["failed"][0]["id"],
        json!(waiting),
        "not processed yet"
    );
    let jobs: Vec<Value> =
        sqlx::query_scalar("SELECT payload FROM jobs WHERE kind = 'remove_metadata' ORDER BY id")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(jobs.len(), 2);
    assert!(
        jobs.iter()
            .all(|j| j["remove"] == json!(["everything"]) && j["version"] == 1)
    );

    // Only those who may change the album's photos.
    let mut bert = User::new(&state, "bert", "editor").await;
    let reply = bert
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [first], "changes": { "remove_metadata": ["gps_position"] } })),
        )
        .await;
    assert_eq!(
        reply.body["done"].as_array().unwrap().len(),
        0,
        "{}",
        reply.body
    );
}
