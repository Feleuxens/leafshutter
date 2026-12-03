//! Album API tests: create, read, edit, order and list.

use axum::http::{Method, StatusCode};
use leafshutter_core::ids::{Secret, ShortId};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::AppState;
use super::auth_tests::{Browser, PASSWORD, Reply, create_user};

/// A signed-in browser that sends the CSRF token by itself.
pub struct User {
    pub browser: Browser,
}

impl User {
    pub async fn new(state: &AppState, username: &str, role: &str) -> Self {
        let id = create_user(state, username, role).await;
        let mut browser = Browser::from_address(
            state.clone(),
            &format!("10.9.{}.{}:1000", id.as_bytes()[14], id.as_bytes()[15]),
        );
        let reply = browser.sign_in(username, PASSWORD).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        Self { browser }
    }

    pub async fn call(&mut self, method: Method, path: &str, body: Option<Value>) -> Reply {
        let csrf = self.browser.csrf().await;
        self.browser.send(method, path, body, Some(&csrf)).await
    }

    pub async fn get(&mut self, path: &str) -> Reply {
        self.browser.get(path).await
    }

    /// Creates an album and returns its short ID.
    pub async fn album(&mut self, title: &str) -> String {
        let reply = self
            .call(
                Method::POST,
                "/api/v1/albums",
                Some(json!({ "title": title })),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        reply.body["id"].as_str().unwrap().to_owned()
    }
}

pub async fn set_visibility(db: &PgPool, short_id: &str, visibility: &str) {
    let secret =
        (visibility == "unlisted").then(|| Secret::generate(&mut rand::rng()).expose().to_owned());
    sqlx::query("UPDATE albums SET visibility = $2, secret = $3 WHERE short_id = $1")
        .bind(short_id)
        .bind(visibility)
        .bind(secret)
        .execute(db)
        .await
        .unwrap();
}

/// Adds a photo (or video) to an album. Returns its short ID.
pub async fn add_item(db: &PgPool, album: &str, kind: &str, captured: Option<&str>) -> String {
    let short_id = ShortId::generate(&mut rand::rng());
    let media_key = Secret::generate(&mut rand::rng());
    sqlx::query(
        "INSERT INTO media_items (id, album_id, owner_id, kind, short_id, media_key, original_sha256,
                                  captured_at, capture_time_source)
         SELECT $1, a.id, a.owner_id, $3, $4, $5, $6, $7::timestamptz,
                CASE WHEN $7 IS NULL THEN NULL ELSE 'exif' END
         FROM albums a WHERE a.short_id = $2",
    )
    .bind(crate::db::new_id())
    .bind(album)
    .bind(kind)
    .bind(short_id.as_str())
    .bind(media_key.expose())
    .bind(&[0u8; 32][..])
    .bind(captured)
    .execute(db)
    .await
    .unwrap();
    short_id.as_str().to_owned()
}

/// The album's items in the order the album shows them.
async fn shown_order(db: &PgPool, album: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT m.short_id FROM media_items m JOIN albums a ON a.id = m.album_id
         WHERE a.short_id = $1 AND m.trashed_at IS NULL
         ORDER BY CASE WHEN a.sort_order = 'manual' THEN m.manual_sort_key END ASC NULLS LAST,
                  CASE WHEN a.sort_order = 'capture_desc' THEN m.captured_at END DESC NULLS LAST,
                  m.captured_at ASC NULLS LAST, m.created_at, m.id",
    )
    .bind(album)
    .fetch_all(db)
    .await
    .unwrap()
}

fn path(album: &str) -> String {
    format!("/api/v1/albums/{album}")
}

#[sqlx::test(migrations = "../../migrations")]
async fn editors_create_private_albums_with_unique_slugs(db: PgPool) {
    let state = AppState::for_tests(db);
    let mut anna = User::new(&state, "anna", "editor").await;

    let reply = anna
        .call(
            Method::POST,
            "/api/v1/albums",
            Some(json!({ "title": "Stadtlauf 2026" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    assert_eq!(reply.body["slug"], "stadtlauf-2026");
    assert_eq!(reply.body["owner"], "anna");
    assert_eq!(reply.body["can_edit"], true);
    assert_eq!(reply.body["id"].as_str().unwrap().len(), 10);
    let visibility: String = sqlx::query_scalar("SELECT visibility FROM albums")
        .fetch_one(&state.db)
        .await
        .unwrap();
    assert_eq!(visibility, "private");

    let second = anna
        .call(
            Method::POST,
            "/api/v1/albums",
            Some(json!({ "title": "Stadtlauf 2026!" })),
        )
        .await;
    assert_eq!(second.body["slug"], "stadtlauf-2026-2");
    let emoji = anna
        .call(
            Method::POST,
            "/api/v1/albums",
            Some(json!({ "title": "📷" })),
        )
        .await;
    assert_eq!(emoji.body["slug"], "album");
}

#[sqlx::test(migrations = "../../migrations")]
async fn new_albums_are_hidden_from_everyone_but_owner_and_admins(db: PgPool) {
    let state = AppState::for_tests(db);
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "editor").await;
    let mut admin = User::new(&state, "chief", "admin").await;
    let album = anna.album("Private things").await;

    let mut visitor = Browser::new(state.clone());
    assert_eq!(
        visitor.get(&path(&album)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(ben.get(&path(&album)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(anna.get(&path(&album)).await.status, StatusCode::OK);
    let as_admin = admin.get(&path(&album)).await;
    assert_eq!(as_admin.status, StatusCode::OK);
    assert_eq!(as_admin.body["can_edit"], true);
    // Same answer for an album that doesn't exist.
    assert_eq!(
        visitor.get("/api/v1/albums/NoSuchAlbm").await.body,
        visitor.get(&path(&album)).await.body
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn albums_can_be_edited(db: PgPool) {
    let state = AppState::for_tests(db);
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Stadtlauf").await;

    let changes = json!({
        "title": "Stadtlauf 2026",
        "description": "Zieleinlauf und Siegerehrung",
        "time_zone": "Europe/Berlin",
        "sort_order": "capture_desc",
        "event_date": "2026-05-17",
    });
    let reply = anna.call(Method::PATCH, &path(&album), Some(changes)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["title"], "Stadtlauf 2026");
    assert_eq!(reply.body["description"], "Zieleinlauf und Siegerehrung");
    assert_eq!(reply.body["time_zone"], "Europe/Berlin");
    assert_eq!(reply.body["sort_order"], "capture_desc");
    assert_eq!(reply.body["event_date"], "2026-05-17");
    assert_eq!(reply.body["slug"], "stadtlauf", "renaming keeps the URL");

    // Missing fields stay; null clears.
    let reply = anna
        .call(
            Method::PATCH,
            &path(&album),
            Some(json!({ "event_date": null, "time_zone": null })),
        )
        .await;
    assert_eq!(reply.body["event_date"], Value::Null);
    assert_eq!(reply.body["time_zone"], Value::Null);
    assert_eq!(reply.body["title"], "Stadtlauf 2026");

    for invalid in [
        json!({ "title": "  " }),
        json!({ "time_zone": "Mars/Olympus" }),
        json!({ "event_date": "17.05.2026" }),
        json!({ "sort_order": "random" }),
    ] {
        let reply = anna
            .call(Method::PATCH, &path(&album), Some(invalid.clone()))
            .await;
        assert!(reply.status.is_client_error(), "{invalid} was accepted");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn editors_change_only_their_own_albums(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "editor").await;
    let mut viewer = User::new(&state, "vera", "viewer").await;
    let mut admin = User::new(&state, "chief", "admin").await;
    let private = anna.album("Private").await;
    let public = anna.album("Public").await;
    set_visibility(&db, &public, "public").await;
    let rename = Some(json!({ "title": "Changed" }));

    // Ben can't see the private album, so it doesn't exist for him.
    assert_eq!(
        ben.call(Method::PATCH, &path(&private), rename.clone())
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    // He can see the public one, so he learns he may not change it.
    assert_eq!(
        ben.call(Method::PATCH, &path(&public), rename.clone())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        viewer
            .call(Method::PATCH, &path(&public), rename.clone())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        admin
            .call(Method::PATCH, &path(&private), rename.clone())
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        anna.call(Method::PATCH, &path(&public), rename)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(ben.get(&path(&public)).await.body["can_edit"], false);
}

#[sqlx::test(migrations = "../../migrations")]
async fn albums_report_counts_and_the_capture_date_range(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Counts").await;
    add_item(&db, &album, "image", Some("2026-05-17T10:00:00Z")).await;
    add_item(&db, &album, "image", Some("2026-05-17T14:30:00Z")).await;
    add_item(&db, &album, "video", Some("2026-05-16T09:00:00Z")).await;
    add_item(&db, &album, "image", None).await;
    let trashed = add_item(&db, &album, "image", Some("2020-01-01T00:00:00Z")).await;
    sqlx::query("UPDATE media_items SET trashed_at = now() WHERE short_id = $1")
        .bind(&trashed)
        .execute(&db)
        .await
        .unwrap();

    let body = anna.get(&path(&album)).await.body;
    assert_eq!(body["photo_count"], 3);
    assert_eq!(body["video_count"], 1);
    assert_eq!(body["first_capture"], "2026-05-16T09:00:00Z");
    assert_eq!(body["last_capture"], "2026-05-17T14:30:00Z");
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_cover_is_the_chosen_photo_or_the_first_in_sort_order(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Cover").await;
    let late = add_item(&db, &album, "image", Some("2026-05-17T18:00:00Z")).await;
    let early = add_item(&db, &album, "image", Some("2026-05-17T08:00:00Z")).await;

    assert_eq!(anna.get(&path(&album)).await.body["cover"], early.as_str());
    anna.call(
        Method::PATCH,
        &path(&album),
        Some(json!({ "sort_order": "capture_desc" })),
    )
    .await;
    assert_eq!(anna.get(&path(&album)).await.body["cover"], late.as_str());

    let reply = anna
        .call(
            Method::PATCH,
            &path(&album),
            Some(json!({ "cover": early })),
        )
        .await;
    assert_eq!(reply.body["cover"], early.as_str());
    // A chosen cover in the trash falls back to the first photo.
    sqlx::query("UPDATE media_items SET trashed_at = now() WHERE short_id = $1")
        .bind(&early)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(anna.get(&path(&album)).await.body["cover"], late.as_str());

    let other = anna.album("Other").await;
    let foreign = add_item(&db, &other, "image", None).await;
    let reply = anna
        .call(
            Method::PATCH,
            &path(&album),
            Some(json!({ "cover": foreign })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let reply = anna
        .call(Method::PATCH, &path(&album), Some(json!({ "cover": null })))
        .await;
    assert_eq!(reply.body["cover"], late.as_str());
}

#[sqlx::test(migrations = "../../migrations")]
async fn photos_can_be_moved_to_a_position(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Order").await;
    let mut items = Vec::new();
    for hour in 10..15 {
        items.push(
            add_item(
                &db,
                &album,
                "image",
                Some(&format!("2026-05-17T{hour}:00:00Z")),
            )
            .await,
        );
    }
    let [a, b, c, d, e] = items.clone().try_into().unwrap();
    let order = format!("{}/media/order", path(&album));

    let reply = anna
        .call(
            Method::POST,
            &order,
            Some(json!({ "items": [c, d], "before": a })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    assert_eq!(
        shown_order(&db, &album).await,
        [c.as_str(), d.as_str(), a.as_str(), b.as_str(), e.as_str()]
    );
    assert_eq!(anna.get(&path(&album)).await.body["sort_order"], "manual");

    anna.call(
        Method::POST,
        &order,
        Some(json!({ "items": [e], "after": c })),
    )
    .await;
    assert_eq!(
        shown_order(&db, &album).await,
        [c.as_str(), e.as_str(), d.as_str(), a.as_str(), b.as_str()]
    );
    anna.call(Method::POST, &order, Some(json!({ "items": [c] })))
        .await;
    assert_eq!(
        shown_order(&db, &album).await,
        [e.as_str(), d.as_str(), a.as_str(), b.as_str(), c.as_str()]
    );

    // Only one item's key changed in the last move.
    let new_item = add_item(&db, &album, "image", Some("2026-05-17T09:00:00Z")).await;
    assert_eq!(
        shown_order(&db, &album).await.last(),
        Some(&new_item),
        "new items come last"
    );
    anna.call(
        Method::POST,
        &order,
        Some(json!({ "items": [new_item], "before": e })),
    )
    .await;
    assert_eq!(
        shown_order(&db, &album).await,
        [
            new_item.as_str(),
            e.as_str(),
            d.as_str(),
            a.as_str(),
            b.as_str(),
            c.as_str()
        ]
    );

    for invalid in [
        json!({ "items": [a], "before": a }),
        json!({ "items": [a, a] }),
        json!({ "items": ["NoSuchItem"] }),
        json!({ "items": [a], "before": b, "after": c }),
        json!({ "items": [] }),
    ] {
        let reply = anna.call(Method::POST, &order, Some(invalid.clone())).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{invalid}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn album_lists_sort_by_event_date_or_creation_date(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "editor").await;
    let mut admin = User::new(&state, "chief", "admin").await;
    let old_event = anna.album("Old event").await;
    let no_date = anna.album("No date").await;
    let new_event = anna.album("New event").await;
    let bens = ben.album("Ben's").await;
    anna.call(
        Method::PATCH,
        &path(&old_event),
        Some(json!({ "event_date": "2020-06-01" })),
    )
    .await;
    anna.call(
        Method::PATCH,
        &path(&new_event),
        Some(json!({ "event_date": "2099-06-01" })),
    )
    .await;
    for album in [old_event.as_str(), no_date.as_str(), new_event.as_str()] {
        set_visibility(&db, album, "public").await;
    }

    let ids = |reply: Reply| -> Vec<String> {
        reply
            .body
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let mut visitor = Browser::new(state.clone());
    assert_eq!(
        ids(visitor.get("/api/v1/albums").await),
        [new_event.as_str(), no_date.as_str(), old_event.as_str()]
    );
    // Managed lists: own albums for editors, all for admins.
    assert_eq!(
        ids(anna.get("/api/v1/admin/albums").await),
        [new_event.as_str(), no_date.as_str(), old_event.as_str()]
    );
    assert_eq!(ids(ben.get("/api/v1/admin/albums").await), [bens.as_str()]);
    assert_eq!(ids(admin.get("/api/v1/admin/albums").await).len(), 4);
}
