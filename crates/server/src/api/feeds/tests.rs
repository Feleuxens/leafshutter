//! The album feed (#107): public albums only, covers that load without the
//! bot check, the number and category from the URL, and CORS for the
//! websites in the settings.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

use crate::api::AppState;
use crate::api::album_media_tests::process;
use crate::api::album_tests::{User, add_item, set_visibility};
use crate::api::auth_tests::Browser;
use crate::storage::LOCAL_TARGET;

fn titles(feed: &Value) -> Vec<&str> {
    feed["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["title"].as_str().unwrap())
        .collect()
}

async fn set_event_date(db: &PgPool, album: &str, date: &str) {
    sqlx::query("UPDATE albums SET event_date = $2::date WHERE short_id = $1")
        .bind(album)
        .bind(date)
        .execute(db)
        .await
        .unwrap();
}

async fn refresh(db: &PgPool, album: &str) {
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM albums WHERE short_id = $1")
        .bind(album)
        .fetch_one(db)
        .await
        .unwrap();
    crate::albums::refresh_effective(&mut db.acquire().await.unwrap(), id)
        .await
        .unwrap();
}

/// A feed request from a page on `origin`, as a browser sends it.
async fn from_origin(state: &AppState, origin: &str) -> (StatusCode, Option<String>) {
    let response = crate::api::router(state.clone())
        .layer(axum::extract::connect_info::MockConnectInfo(
            "10.30.0.1:1000".parse::<std::net::SocketAddr>().unwrap(),
        ))
        .oneshot(
            Request::builder()
                .uri("/api/v1/feeds/albums")
                .header(header::ORIGIN, origin)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let allowed = response
        .headers()
        .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        .map(|v| v.to_str().unwrap().to_owned());
    let _ = response.into_body().collect().await.unwrap();
    (status, allowed)
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_feed_lists_public_albums_only(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let mut albums = Vec::new();
    for (title, level, date) in [
        ("Public", "public", "2026-05-01"),
        ("Unlisted", "unlisted", "2026-05-02"),
        ("Private", "private", "2026-05-03"),
        ("Locked", "public", "2026-05-04"),
        ("Trashed", "public", "2026-05-05"),
        ("Older", "public", "2026-04-01"),
    ] {
        let album = owner.album(title).await;
        set_visibility(&db, &album, level).await;
        set_event_date(&db, &album, date).await;
        let item = add_item(&db, &album, "image", None).await;
        process(&db, &item).await;
        albums.push(album);
    }
    sqlx::query("UPDATE albums SET password_hash = 'x' WHERE short_id = $1")
        .bind(&albums[3])
        .execute(&db)
        .await
        .unwrap();
    refresh(&db, &albums[3]).await;
    let reply = owner
        .call(
            Method::DELETE,
            &format!("/api/v1/albums/{}", albums[4]),
            None,
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    // A public album inside a private one is private; one inside a public
    // album is public but not on the start page, so not in the feed either.
    let inside_private = owner.child(&albums[2], "Inside private").await;
    set_visibility(&db, &inside_private, "public").await;
    let inside_public = owner.child(&albums[0], "Inside public").await;
    set_visibility(&db, &inside_public, "public").await;

    // Whoever asks, the owner too: the public albums, newest first.
    let mut visitor = Browser::without_check(state.clone(), "10.30.0.2:1000");
    for reply in [
        visitor.get("/api/v1/feeds/albums").await,
        owner.get("/api/v1/feeds/albums").await,
    ] {
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert_eq!(titles(&reply.body), ["Public", "Older"]);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_album_in_the_feed_has_its_date_counts_link_and_a_small_cover(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let album = owner.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;
    set_event_date(&db, &album, "2026-05-01").await;
    let photo = add_item(&db, &album, "image", None).await;
    process(&db, &photo).await;
    add_item(&db, &album, "image", None).await;
    add_item(&db, &album, "video", None).await;
    // A size above the preview needs the bot check: never in the feed.
    sqlx::query(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, size, width, height, format, byte_size, storage_target_id, storage_path)
         SELECT $1, id, 'derivative', version, generation, '1600', 1600, 1200, 'jpeg', 1, $2, $3 FROM media_items WHERE short_id = $4",
    )
    .bind(crate::db::new_id())
    .bind(LOCAL_TARGET)
    .bind(crate::storage::Storage::random_path("jpeg"))
    .bind(&photo)
    .execute(&db)
    .await
    .unwrap();

    let mut visitor = Browser::without_check(state.clone(), "10.30.0.3:1000");
    let reply = visitor.get("/api/v1/feeds/albums").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["title"], "Leafshutter");
    let entry = &reply.body["albums"][0];
    assert_eq!(entry["id"], "stadtlauf");
    assert_eq!(entry["url"], "/a/stadtlauf");
    assert_eq!(entry["date"], "2026-05-01");
    assert_eq!(
        (entry["photo_count"].as_i64(), entry["video_count"].as_i64()),
        (Some(2), Some(1))
    );
    let cover = &entry["cover"];
    assert!(
        cover["url"].as_str().unwrap().ends_with("/preview.jpeg"),
        "{cover}"
    );
    assert_eq!(
        (cover["width"].as_i64(), cover["height"].as_i64()),
        (Some(800), Some(600))
    );
    let widths: Vec<i64> = cover["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["width"].as_i64().unwrap())
        .collect();
    assert_eq!(widths, [400, 400, 800, 800], "{cover}");
    let preview_size = 800;
    for url in std::iter::once(&cover["url"]).chain(
        cover["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| &s["url"]),
    ) {
        let file = url.as_str().unwrap().rsplit('/').next().unwrap();
        let size = file.split('.').next().unwrap();
        assert!(
            !crate::check::size_needs_check(size, preview_size),
            "{url} needs the bot check"
        );
    }
    // Nothing a visitor shouldn't see: no metadata, owner or capture times.
    let keys: Vec<&str> = entry
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "cover",
            "date",
            "description",
            "id",
            "photo_count",
            "title",
            "updated_at",
            "url",
            "video_count"
        ]
    );

    // With a public address, links are absolute.
    let mut state = state;
    state.public_url = Some("https://photos.example.com".into());
    let mut visitor = Browser::without_check(state, "10.30.0.4:1000");
    let reply = visitor.get("/api/v1/feeds/albums").await;
    assert_eq!(reply.body["url"], "https://photos.example.com");
    assert_eq!(
        reply.body["albums"][0]["url"],
        "https://photos.example.com/a/stadtlauf"
    );
    assert!(
        reply.body["albums"][0]["cover"]["url"]
            .as_str()
            .unwrap()
            .starts_with("https://photos.example.com/media/")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_url_chooses_the_number_of_albums_and_a_category(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let reply = owner
        .call(
            Method::POST,
            "/api/v1/admin/categories",
            Some(json!({ "names": { "en": "Running", "de": "Laufen" } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    for (title, date, running) in [
        ("Race", "2026-05-03", true),
        ("Trip", "2026-05-02", false),
        ("Marathon", "2026-05-01", true),
    ] {
        let album = owner.album(title).await;
        set_visibility(&db, &album, "public").await;
        set_event_date(&db, &album, date).await;
        if running {
            let reply = owner
                .call(
                    Method::PATCH,
                    &format!("/api/v1/albums/{album}"),
                    Some(json!({ "default_category": "running" })),
                )
                .await;
            assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        }
        let item = add_item(&db, &album, "image", None).await;
        process(&db, &item).await;
    }

    let mut visitor = Browser::without_check(state.clone(), "10.30.0.5:1000");
    let reply = visitor.get("/api/v1/feeds/albums?limit=2").await;
    assert_eq!(titles(&reply.body), ["Race", "Trip"]);
    let reply = visitor.get("/api/v1/feeds/albums?category=running").await;
    assert_eq!(titles(&reply.body), ["Race", "Marathon"]);
    let reply = visitor
        .get("/api/v1/feeds/albums?category=running&limit=1")
        .await;
    assert_eq!(titles(&reply.body), ["Race"]);
    let reply = visitor.get("/api/v1/feeds/albums?category=unknown").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(titles(&reply.body).is_empty());
    for limit in ["0", "51"] {
        let reply = visitor
            .get(&format!("/api/v1/feeds/albums?limit={limit}"))
            .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{limit}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_the_listed_websites_may_read_the_feed_from_scripts(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let (status, allowed) = from_origin(&state, "https://www.example.com").await;
    assert_eq!(
        (status, allowed),
        (StatusCode::OK, None),
        "nothing listed yet"
    );

    state
        .settings
        .set(
            &crate::settings::FEED_ORIGINS,
            &vec!["https://www.example.com".to_owned()],
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        from_origin(&state, "https://www.example.com")
            .await
            .1
            .as_deref(),
        Some("https://www.example.com")
    );
    for other in [
        "https://evil.example",
        "http://www.example.com",
        "https://www.example.com.evil.example",
        "null",
    ] {
        assert_eq!(from_origin(&state, other).await.1, None, "{other}");
    }
}
