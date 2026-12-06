//! Album API tests: create, read, edit, order and list.

use axum::http::{Method, StatusCode};
use leafshutter_core::ids::{Secret, ShortId};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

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
    // Keep the stored effective visibility in step, as the API does.
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM albums WHERE short_id = $1")
        .bind(short_id)
        .fetch_one(db)
        .await
        .unwrap();
    crate::albums::refresh_effective(&mut db.acquire().await.unwrap(), id)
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
                  m.captured_at ASC NULLS LAST, m.original_filename, m.created_at, m.id",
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
async fn albums_can_be_created_public_or_unlisted(db: PgPool) {
    let state = AppState::for_tests(db);
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut visitor = Browser::new(state.clone());

    let public = anna
        .call(
            Method::POST,
            "/api/v1/albums",
            Some(json!({ "title": "Finals", "visibility": "public" })),
        )
        .await;
    assert_eq!(public.status, StatusCode::CREATED);
    let public = public.body["id"].as_str().unwrap().to_owned();
    assert_eq!(visitor.get(&path(&public)).await.status, StatusCode::OK);

    let unlisted = anna
        .call(
            Method::POST,
            "/api/v1/albums",
            Some(json!({ "title": "Team only", "visibility": "unlisted" })),
        )
        .await;
    assert_eq!(unlisted.status, StatusCode::CREATED);
    let unlisted = unlisted.body["id"].as_str().unwrap().to_owned();
    let (secret, effective): (Option<String>, String) =
        sqlx::query_as("SELECT secret, effective_visibility FROM albums WHERE short_id = $1")
            .bind(&unlisted)
            .fetch_one(&state.db)
            .await
            .unwrap();
    let secret = secret.expect("an unlisted album has its link at once");
    assert!(Secret::parse(&secret).is_ok());
    assert_eq!(effective, "unlisted");
    assert_eq!(
        visitor.get(&path(&unlisted)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        visitor
            .get(&format!("{}?secret={secret}", path(&unlisted)))
            .await
            .status,
        StatusCode::OK
    );

    // A level the API doesn't know is refused, not stored as private.
    let unknown = anna
        .call(
            Method::POST,
            "/api/v1/albums",
            Some(json!({ "title": "Odd", "visibility": "secret" })),
        )
        .await;
    assert!(unknown.status.is_client_error());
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

// ---------------------------------------------------------------------------
// Nesting (#23)

impl User {
    /// Creates an album inside `parent` and returns its short ID.
    pub async fn child(&mut self, parent: &str, title: &str) -> String {
        let reply = self
            .call(
                Method::POST,
                "/api/v1/albums",
                Some(json!({ "title": title, "parent": parent })),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        reply.body["id"].as_str().unwrap().to_owned()
    }

    pub async fn move_to(&mut self, album: &str, parent: Option<&str>) -> Reply {
        self.call(
            Method::POST,
            &format!("{}/move", path(album)),
            Some(json!({ "parent": parent })),
        )
        .await
    }
}

pub async fn secret_of(db: &PgPool, short_id: &str) -> String {
    sqlx::query_scalar("SELECT secret FROM albums WHERE short_id = $1")
        .bind(short_id)
        .fetch_one(db)
        .await
        .unwrap()
}

fn titles(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|a| a["title"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn albums_are_created_inside_albums_their_user_may_change(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "editor").await;
    let season = anna.album("Season").await;
    let event = anna.child(&season, "Event").await;
    let parent: Option<Uuid> = sqlx::query_scalar(
        "SELECT p.id FROM albums c JOIN albums p ON p.id = c.parent_id WHERE c.short_id = $1",
    )
    .bind(&event)
    .fetch_optional(&db)
    .await
    .unwrap();
    assert!(parent.is_some());

    let attempt = json!({ "title": "Intruder", "parent": season });
    let reply = ben
        .call(Method::POST, "/api/v1/albums", Some(attempt.clone()))
        .await;
    assert_eq!(
        reply.status,
        StatusCode::NOT_FOUND,
        "private parent: it doesn't exist for Ben"
    );
    set_visibility(&db, &season, "public").await;
    let reply = ben
        .call(Method::POST, "/api/v1/albums", Some(attempt))
        .await;
    assert_eq!(
        reply.status,
        StatusCode::FORBIDDEN,
        "public parent: Ben may not change it"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_album_cannot_be_moved_into_itself_or_its_descendants(db: PgPool) {
    let state = AppState::for_tests(db);
    let mut anna = User::new(&state, "anna", "editor").await;
    let a = anna.album("A").await;
    let b = anna.child(&a, "B").await;
    let c = anna.child(&b, "C").await;

    for target in [&a, &b, &c] {
        let reply = anna.move_to(&a, Some(target)).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "into {target}"
        );
    }
    let reply = anna.move_to(&c, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = anna.move_to(&a, Some(&c)).await;
    assert_eq!(reply.status, StatusCode::OK, "C is no longer below A");
    assert_eq!(reply.body["album"]["slug"], "a", "moving keeps the URL");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_move_that_hides_an_album_says_so(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let public_parent = anna.album("Public parent").await;
    let private_parent = anna.album("Private parent").await;
    let album = anna.album("Album").await;
    let inner = anna.child(&album, "Inner").await;
    for a in [&public_parent, &album, &inner] {
        set_visibility(&db, a, "public").await;
    }

    let reply = anna.move_to(&album, Some(&public_parent)).await;
    assert_eq!(reply.body["less_visible"], false);
    let reply = anna.move_to(&album, Some(&private_parent)).await;
    assert_eq!(reply.body["less_visible"], true);
    let reply = anna.move_to(&album, None).await;
    assert_eq!(
        reply.body["less_visible"], false,
        "becoming more visible isn't less visible"
    );

    // Only a descendant changes: still reported.
    set_visibility(&db, &album, "private").await;
    set_visibility(&db, &public_parent, "unlisted").await;
    set_visibility(&db, &album, "public").await;
    let reply = anna.move_to(&album, Some(&public_parent)).await;
    assert_eq!(
        reply.body["less_visible"], true,
        "public to unlisted is less visible"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn breadcrumbs_show_only_ancestors_the_visitor_may_see(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let top = anna.album("Top").await;
    let middle = anna.child(&top, "Middle").await;
    let bottom = anna.child(&middle, "Bottom").await;
    set_visibility(&db, &top, "unlisted").await;
    set_visibility(&db, &middle, "unlisted").await;
    set_visibility(&db, &bottom, "public").await;
    let middle_secret = secret_of(&db, &middle).await;

    // Bottom opens with Middle's link; Top needs its own link.
    let mut visitor = Browser::new(state.clone());
    let reply = visitor
        .get(&format!("{}?secret={middle_secret}", path(&bottom)))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(titles(&reply.body["breadcrumbs"]), ["Middle"]);
    assert_eq!(
        visitor.get(&path(&bottom)).await.status,
        StatusCode::NOT_FOUND
    );

    // The owner sees the whole trail.
    let reply = anna.get(&path(&bottom)).await;
    assert_eq!(titles(&reply.body["breadcrumbs"]), ["Top", "Middle"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn child_albums_are_listed_by_their_own_level(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "editor").await;
    let parent = anna.album("Parent").await;
    for (title, level) in [
        ("Public child", "public"),
        ("Unlisted child", "unlisted"),
        ("Private child", "private"),
    ] {
        let child = anna.child(&parent, title).await;
        set_visibility(&db, &child, level).await;
    }

    set_visibility(&db, &parent, "public").await;
    let mut visitor = Browser::new(state.clone());
    assert_eq!(
        titles(&visitor.get(&path(&parent)).await.body["children"]),
        ["Public child"]
    );
    assert_eq!(
        titles(&ben.get(&path(&parent)).await.body["children"]),
        ["Public child"]
    );
    let mut own = titles(&anna.get(&path(&parent)).await.body["children"]);
    own.sort();
    assert_eq!(
        own,
        ["Private child", "Public child"],
        "unlisted children never appear, not even to the owner"
    );

    // Inside an unlisted parent opened with its link, public children appear.
    set_visibility(&db, &parent, "unlisted").await;
    let secret = secret_of(&db, &parent).await;
    let reply = visitor
        .get(&format!("{}?secret={secret}", path(&parent)))
        .await;
    assert_eq!(titles(&reply.body["children"]), ["Public child"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn trashing_an_album_trashes_its_descendants_and_restoring_restores_them(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "editor").await;
    let season = anna.album("Season").await;
    let event = anna.child(&season, "Event").await;
    let earlier = anna.child(&season, "Trashed earlier").await;

    assert_eq!(
        anna.call(Method::DELETE, &path(&earlier), None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    // Make the earlier trash time clearly different from the next one.
    sqlx::query(
        "UPDATE albums SET trashed_at = trashed_at - interval '1 hour' WHERE short_id = $1",
    )
    .bind(&earlier)
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(
        ben.call(Method::DELETE, &path(&season), None).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        anna.call(Method::DELETE, &path(&season), None).await.status,
        StatusCode::NO_CONTENT
    );
    for album in [&season, &event] {
        assert_eq!(anna.get(&path(album)).await.status, StatusCode::NOT_FOUND);
    }
    assert!(
        anna.get("/api/v1/admin/albums")
            .await
            .body
            .as_array()
            .unwrap()
            .is_empty()
    );

    // A child can't come back while its parent is in the trash.
    let restore = |album: &str| format!("{}/restore", path(album));
    assert_eq!(
        anna.call(Method::POST, &restore(&event), None).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        ben.call(Method::POST, &restore(&season), None).await.status,
        StatusCode::NOT_FOUND
    );

    let reply = anna.call(Method::POST, &restore(&season), None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(anna.get(&path(&event)).await.status, StatusCode::OK);
    assert_eq!(
        anna.get(&path(&earlier)).await.status,
        StatusCode::NOT_FOUND,
        "trashed on its own, stays trashed"
    );
    assert_eq!(
        anna.call(Method::POST, &restore(&earlier), None)
            .await
            .status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn albums_name_their_photographer_and_link_a_public_profile(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    sqlx::query("UPDATE users SET display_name = 'Anna Schmidt' WHERE username = 'anna'")
        .execute(&db)
        .await
        .unwrap();
    let unlisted = anna.album("Training").await;
    set_visibility(&db, &unlisted, "unlisted").await;
    let reply = anna.get(&path(&unlisted)).await;
    assert_eq!(reply.body["owner_name"], "Anna Schmidt");
    assert_eq!(
        reply.body["owner_profile"], false,
        "no public album yet: no profile to link"
    );

    let public = anna.album("Races").await;
    set_visibility(&db, &public, "public").await;
    assert_eq!(anna.get(&path(&unlisted)).await.body["owner_profile"], true);

    sqlx::query("UPDATE users SET deactivated = true WHERE username = 'anna'")
        .execute(&db)
        .await
        .unwrap();
    let mut visitor = crate::api::auth_tests::Browser::new(state.clone());
    assert_eq!(
        visitor.get(&path(&public)).await.body["owner_profile"],
        false,
        "deactivated: no profile"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn albums_have_a_button_and_texts_for_search_results(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;

    // A label alone shows no button.
    let reply = anna
        .call(
            Method::PATCH,
            &path(&album),
            Some(json!({ "button_label": "Results" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["button"], Value::Null);
    assert_eq!(reply.body["button_label"], "Results");

    let reply = anna
        .call(
            Method::PATCH,
            &path(&album),
            Some(json!({
                "button_url": " https://results.example/2026 ",
                "seo_title": "Stadtlauf 2026: all photos",
                "seo_description": "Photos of every runner.",
            })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.body["button"],
        json!({ "label": "Results", "url": "https://results.example/2026" })
    );

    // Visitors see the button and the texts, not the raw fields.
    let mut visitor = super::auth_tests::Browser::new(state.clone());
    let seen = visitor.get(&path(&album)).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
    assert_eq!(seen.body["button"]["url"], "https://results.example/2026");
    assert_eq!(seen.body["button_url"], Value::Null);
    assert_eq!(seen.body["seo_title"], "Stadtlauf 2026: all photos");
    assert_eq!(seen.body["seo_description"], "Photos of every runner.");

    // The check page's link preview uses them too.
    let mut unchecked = super::auth_tests::Browser::without_check(state.clone(), "198.51.100.7:1");
    let check = unchecked.get(&path(&album)).await;
    assert_eq!(check.body["error"], "check_required");
    assert_eq!(check.body["preview"]["title"], "Stadtlauf 2026: all photos");
    assert_eq!(
        check.body["preview"]["description"],
        "Photos of every runner."
    );

    for invalid in [
        json!({ "button_url": "javascript:alert(1)" }),
        json!({ "button_url": "ftp://files.example/x" }),
        json!({ "button_url": "results.example" }),
        json!({ "button_label": "x".repeat(61) }),
        json!({ "seo_title": "line\nbreak" }),
    ] {
        let reply = anna
            .call(Method::PATCH, &path(&album), Some(invalid.clone()))
            .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{invalid}");
    }

    // Empty removes them.
    let reply = anna
        .call(
            Method::PATCH,
            &path(&album),
            Some(json!({ "button_url": "", "seo_title": "", "seo_description": "" })),
        )
        .await;
    assert_eq!(reply.body["button"], Value::Null);
    assert_eq!(reply.body["seo_title"], Value::Null);
    assert_eq!(reply.body["seo_description"], Value::Null);
}
