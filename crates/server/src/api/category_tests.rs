//! Categories (#98): managing them, how photos get theirs, and that category
//! pages and filters show photos from public albums only.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::AppState;
use super::album_media_tests::process;
use super::album_tests::{User, add_item, set_visibility};
use super::auth_tests::Browser;

async fn category(owner: &mut User, en: &str, de: &str) -> String {
    let reply = owner
        .call(
            Method::POST,
            "/api/v1/admin/categories",
            Some(json!({ "names": { "en": en, "de": de } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    reply.body["slug"].as_str().unwrap().to_owned()
}

async fn set_default(owner: &mut User, album: &str, category: Value) {
    let reply = owner
        .call(
            Method::PATCH,
            &format!("/api/v1/albums/{album}"),
            Some(json!({ "default_category": category })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}

async fn categories_of(owner: &mut User, album: &str) -> Vec<(Value, Value)> {
    let reply = owner.get(&format!("/api/v1/albums/{album}/media")).await;
    reply
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["category"].clone(), i["category_set"].clone()))
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn admins_manage_categories_and_editors_choose_them(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let mut editor = User::new(&state, "ed", "editor").await;

    let running = category(&mut owner, "Running", "Laufen").await;
    assert_eq!(running, "running", "the slug comes from the English name");
    let portraits = category(&mut owner, "Portraits", "Porträts").await;
    let reply = editor
        .call(
            Method::POST,
            "/api/v1/admin/categories",
            Some(json!({ "names": { "en": "Mine" } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let list = editor.get("/api/v1/admin/categories").await;
    assert_eq!(
        list.status,
        StatusCode::OK,
        "editors read the list to choose"
    );
    assert_eq!(list.body.as_array().unwrap().len(), 2);

    for (body, status) in [
        (json!({ "names": {} }), StatusCode::UNPROCESSABLE_ENTITY),
        (
            json!({ "names": { "fr": "Course" } }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({ "names": { "en": "Again" }, "slug": "running" }),
            StatusCode::CONFLICT,
        ),
        (
            json!({ "names": { "en": "Order" }, "slug": "order" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let reply = owner
            .call(Method::POST, "/api/v1/admin/categories", Some(body.clone()))
            .await;
        assert_eq!(reply.status, status, "{body}: {}", reply.body);
    }

    // Rename, describe, reorder.
    let reply = owner
        .call(
            Method::PATCH,
            "/api/v1/admin/categories/running",
            Some(json!({ "slug": "laufen", "descriptions": { "de": "Straße und Bahn" } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["descriptions"]["de"], "Straße und Bahn");
    let reply = owner
        .call(
            Method::PUT,
            "/api/v1/admin/categories/order",
            Some(json!({ "slugs": [portraits, "laufen"] })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let order: Vec<&str> = reply
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["slug"].as_str().unwrap())
        .collect();
    assert_eq!(order, ["portraits", "laufen"]);
    let reply = owner
        .call(
            Method::PUT,
            "/api/v1/admin/categories/order",
            Some(json!({ "slugs": ["laufen"] })),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "every category, once"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn photos_inherit_their_albums_default_unless_set(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let running = category(&mut owner, "Running", "Laufen").await;
    let portraits = category(&mut owner, "Portraits", "Porträts").await;
    let race = owner.album("Race").await;
    let other = owner.album("Other").await;
    let first = add_item(&db, &race, "image", Some("2026-05-01T10:00:00Z")).await;
    let second = add_item(&db, &race, "image", Some("2026-05-01T10:01:00Z")).await;
    process(&db, &first).await;
    process(&db, &second).await;

    set_default(&mut owner, &race, json!(running)).await;
    assert_eq!(
        categories_of(&mut owner, &race).await,
        [
            (json!("running"), json!(false)),
            (json!("running"), json!(false))
        ]
    );

    // One photo gets its own category.
    let reply = owner
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [second], "changes": { "category": portraits } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        categories_of(&mut owner, &race).await,
        [
            (json!("running"), json!(false)),
            (json!("portraits"), json!(true))
        ]
    );
    let photo = owner
        .get(&format!("/api/v1/albums/{race}/media/{second}"))
        .await;
    assert_eq!(photo.body["category"]["slug"], "portraits");
    assert_eq!(photo.body["category"]["names"]["de"], "Porträts");

    // Moving: the set category stays, the inherited one follows the album.
    set_default(&mut owner, &other, json!(portraits)).await;
    let reply = owner
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [first, second], "changes": { "album": other } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let moved = categories_of(&mut owner, &other).await;
    assert!(
        moved.contains(&(json!("portraits"), json!(false))),
        "{moved:?}"
    );
    assert!(
        moved.contains(&(json!("portraits"), json!(true))),
        "{moved:?}"
    );

    // Back to the album's default, then the default goes.
    let reply = owner
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [second], "changes": { "category": "" } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    set_default(&mut owner, &other, Value::Null).await;
    assert_eq!(
        categories_of(&mut owner, &other).await,
        [(Value::Null, json!(false)), (Value::Null, json!(false))]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn deleting_a_category_sends_photos_back_to_their_albums_default(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let running = category(&mut owner, "Running", "Laufen").await;
    let portraits = category(&mut owner, "Portraits", "Porträts").await;
    let race = owner.album("Race").await;
    let item = add_item(&db, &race, "image", None).await;
    set_default(&mut owner, &race, json!(running)).await;
    owner
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [item], "changes": { "category": portraits } })),
        )
        .await;

    let reply = owner
        .call(Method::DELETE, "/api/v1/admin/categories/portraits", None)
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(
        categories_of(&mut owner, &race).await,
        [(json!("running"), json!(false))]
    );
    let reply = owner
        .call(Method::DELETE, "/api/v1/admin/categories/running", None)
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(
        categories_of(&mut owner, &race).await,
        [(Value::Null, json!(false))]
    );
    let album = owner.get(&format!("/api/v1/albums/{race}")).await;
    assert!(album.body["default_category"].is_null());
}

#[sqlx::test(migrations = "../../migrations")]
async fn category_pages_and_filters_show_public_albums_only(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let running = category(&mut owner, "Running", "Laufen").await;
    let empty = category(&mut owner, "Empty", "Leer").await;

    // One album per level, each with one processed photo in the category.
    let mut photos = Vec::new();
    for (title, level) in [
        ("Public", "public"),
        ("Unlisted", "unlisted"),
        ("Private", "private"),
        ("Locked", "public"),
        ("Trashed", "public"),
    ] {
        let album = owner.album(title).await;
        set_visibility(&db, &album, level).await;
        set_default(&mut owner, &album, json!(running)).await;
        let item = add_item(&db, &album, "image", None).await;
        process(&db, &item).await;
        photos.push((title, album, item));
    }
    let locked = &photos[3].1;
    sqlx::query("UPDATE albums SET password_hash = 'x' WHERE short_id = $1")
        .bind(locked)
        .execute(&db)
        .await
        .unwrap();
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM albums WHERE short_id = $1")
        .bind(locked)
        .fetch_one(&db)
        .await
        .unwrap();
    crate::albums::refresh_effective(&mut db.acquire().await.unwrap(), id)
        .await
        .unwrap();
    let trashed = photos[4].1.clone();
    let reply = owner
        .call(Method::DELETE, &format!("/api/v1/albums/{trashed}"), None)
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);

    // Whoever looks, even the owner: only the public album's photo.
    let public_item = photos[0].2.clone();
    let mut visitor = Browser::from_address(state.clone(), "10.20.0.1:1000");
    let mut replies = Vec::new();
    for path in [
        "/api/v1/categories".to_owned(),
        format!("/api/v1/categories/{running}/media"),
        format!("/api/v1/albums?category={running}"),
    ] {
        replies.push((visitor.get(&path).await, owner.get(&path).await));
    }
    for who in 0..2 {
        let pick = |n: usize| {
            if who == 0 {
                &replies[n].0
            } else {
                &replies[n].1
            }
        };
        let (list, page, filter) = (pick(0), pick(1), pick(2));
        let slugs: Vec<&str> = list
            .body
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["slug"].as_str().unwrap())
            .collect();
        assert_eq!(
            slugs,
            [running.as_str()],
            "a category without public photos isn't listed"
        );
        assert_eq!(list.body[0]["photos"], 1);
        assert!(list.body[0]["cover_image"].is_object(), "{}", list.body);
        let items = page.body.as_array().unwrap();
        assert_eq!(items.len(), 1, "{}", page.body);
        assert_eq!(items[0]["id"], public_item.as_str());
        assert_eq!(page.headers["x-total-count"], "1");
        let albums: Vec<&str> = filter
            .body
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["title"].as_str().unwrap())
            .collect();
        assert_eq!(albums, ["Public"], "{}", filter.body);
    }
    let mut visitor = Browser::from_address(state.clone(), "10.20.0.1:1000");
    let reply = visitor.get(&format!("/api/v1/categories/{empty}")).await;
    assert_eq!(
        reply.status,
        StatusCode::NOT_FOUND,
        "no public photos, no page"
    );
    let reply = visitor
        .get("/api/v1/albums?category=nothing-like-this")
        .await;
    assert_eq!(reply.body.as_array().unwrap().len(), 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_photo_can_have_no_category_whatever_its_album(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let running = category(&mut owner, "Running", "Laufen").await;
    let race = owner.album("Race").await;
    let other = owner.album("Other").await;
    set_visibility(&db, &race, "public").await;
    let item = add_item(&db, &race, "image", None).await;
    process(&db, &item).await;
    set_default(&mut owner, &race, json!(running)).await;
    set_default(&mut owner, &other, json!(running)).await;

    let reply = owner
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [item], "changes": { "category": "none" } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        categories_of(&mut owner, &race).await,
        [(Value::Null, json!(true))]
    );
    let photo = owner
        .get(&format!("/api/v1/albums/{race}/media/{item}"))
        .await;
    assert!(photo.body["category"].is_null(), "{}", photo.body);
    let mut visitor = Browser::from_address(state.clone(), "10.20.0.1:1000");
    let reply = visitor
        .get(&format!("/api/v1/categories/{running}/media"))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.body.as_array().unwrap().len(),
        0,
        "not on the category page"
    );

    // It stays without when it moves, and comes back with the album's.
    owner
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [item], "changes": { "album": other } })),
        )
        .await;
    assert_eq!(
        categories_of(&mut owner, &other).await,
        [(Value::Null, json!(true))]
    );
    owner
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [item], "changes": { "category": "" } })),
        )
        .await;
    assert_eq!(
        categories_of(&mut owner, &other).await,
        [(json!("running"), json!(false))]
    );
    let reply = owner
        .call(
            Method::POST,
            "/api/v1/admin/categories",
            Some(json!({ "names": { "en": "None" }, "slug": "none" })),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "the word for no category"
    );
}
