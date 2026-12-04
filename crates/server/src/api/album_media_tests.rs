//! The album photo list and the album fields the admin list needs (#68).

use axum::http::{Method, StatusCode};
use sqlx::PgPool;

use super::AppState;
use super::album_tests::{User, add_item, set_visibility};
use super::auth_tests::Browser;
use crate::storage::LOCAL_TARGET;

/// Marks an item processed, with 400 and 800 px derivatives in two formats.
pub(crate) async fn process(db: &PgPool, item: &str) {
    sqlx::query(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, format, color_space, byte_size, storage_target_id, storage_path)
         SELECT $1, id, 'original', version, generation, 'jpeg', 'Display P3', 1, $2, $3 FROM media_items WHERE short_id = $4",
    )
    .bind(crate::db::new_id())
    .bind(LOCAL_TARGET)
    .bind(crate::storage::Storage::random_path("jpeg"))
    .bind(item)
    .execute(db)
    .await
    .unwrap();
    sqlx::query("UPDATE media_items SET processed_at = now(), placeholder = '\\x0102'::bytea WHERE short_id = $1")
        .bind(item)
        .execute(db)
        .await
        .unwrap();
    for (size, width, height) in [("400", 400, 300), ("800", 800, 600), ("preview", 800, 600)] {
        for format in ["jpeg", "webp"] {
            if size == "preview" && format != "jpeg" {
                continue;
            }
            sqlx::query(
                "INSERT INTO media_files (id, item_id, role, item_version, generation, size, width, height, format, byte_size, storage_target_id, storage_path)
                 SELECT $1, id, 'derivative', version, generation, $2, $3, $4, $5, 1, $6, $7 FROM media_items WHERE short_id = $8",
            )
            .bind(crate::db::new_id())
            .bind(size)
            .bind(width)
            .bind(height)
            .bind(format)
            .bind(LOCAL_TARGET)
            .bind(crate::storage::Storage::random_path(format))
            .bind(item)
            .execute(db)
            .await
            .unwrap();
        }
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn visitors_see_processed_items_without_filenames(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Event").await;
    set_visibility(&db, &album, "public").await;
    let first = add_item(&db, &album, "image", Some("2026-10-18T09:00:00Z")).await;
    let pending = add_item(&db, &album, "image", Some("2026-10-18T09:05:00Z")).await;
    let trashed = add_item(&db, &album, "image", Some("2026-10-18T09:10:00Z")).await;
    process(&db, &first).await;
    process(&db, &trashed).await;
    anna.call(Method::DELETE, &format!("/api/v1/media/{trashed}"), None)
        .await;

    let path = format!("/api/v1/albums/{album}/media");
    let mut visitor = Browser::from_address(state.clone(), "10.20.0.1:1000");
    let reply = visitor.get(&path).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let items = reply.body.as_array().unwrap();
    assert_eq!(items.len(), 1, "{}", reply.body);
    assert_eq!(items[0]["id"], first.as_str());
    assert!(items[0]["filename"].is_null());
    assert!(items[0]["color_space"].is_null());
    let image = &items[0]["image"];
    assert_eq!(image["width"], 800);
    assert_eq!(image["height"], 600);
    assert_eq!(image["placeholder"], "AQI=");
    let sources = image["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 4, "the preview isn't one of the sizes");
    assert!(
        image["preview"]["url"]
            .as_str()
            .unwrap()
            .ends_with("/preview.jpeg")
    );
    assert_eq!(image["preview"]["width"], 800);
    assert_eq!(sources[0]["width"], 400);
    assert_eq!(sources[0]["size"], "400");
    assert_eq!(sources[0]["hdr"], false);
    assert!(sources[0]["url"].as_str().unwrap().starts_with("/media/"));

    let owner = anna.get(&path).await;
    let ids: Vec<&str> = owner
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [first.as_str(), pending.as_str()]);
    assert!(owner.body[0]["filename"].is_string());
    assert_eq!(owner.body[0]["color_space"], "Display P3");
    assert_eq!(owner.body[1]["processed"], false);
    assert!(owner.body[1]["image"].is_null());
}

#[sqlx::test(migrations = "../../migrations")]
async fn private_and_unlisted_albums_stay_closed(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut vera = User::new(&state, "vera", "viewer").await;
    let private = anna.album("Private").await;
    let unlisted = anna.album("Unlisted").await;
    set_visibility(&db, &unlisted, "unlisted").await;
    for album in [&private, &unlisted] {
        let item = add_item(&db, album, "image", None).await;
        process(&db, &item).await;
    }
    let mut visitor = Browser::from_address(state.clone(), "10.20.0.2:1000");
    for album in [&private, &unlisted] {
        let path = format!("/api/v1/albums/{album}/media");
        assert_eq!(
            visitor.get(&path).await.status,
            StatusCode::NOT_FOUND,
            "{album}"
        );
        assert_eq!(
            vera.get(&path).await.status,
            StatusCode::NOT_FOUND,
            "{album}"
        );
    }
    let secret = super::album_tests::secret_of(&db, &unlisted).await;
    let opened = visitor
        .get(&format!("/api/v1/albums/{unlisted}/media?secret={secret}"))
        .await;
    assert_eq!(opened.status, StatusCode::OK);
    assert_eq!(opened.body.as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn managed_list_has_parent_effective_level_and_cover(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "editor").await;
    let mut olga = User::new(&state, "olga", "admin").await;
    let top = anna.album("Top").await;
    set_visibility(&db, &top, "unlisted").await;
    let child = anna.child(&top, "Child").await;
    set_visibility(&db, &child, "public").await;
    let item = add_item(&db, &child, "image", None).await;
    process(&db, &item).await;
    let bens = ben.album("Ben's").await;

    let list = anna.get("/api/v1/admin/albums").await;
    let albums = list.body.as_array().unwrap();
    let find = |id: &str| albums.iter().find(|a| a["id"] == id).cloned();
    let c = find(&child).unwrap();
    assert_eq!(c["parent"], top.as_str());
    assert_eq!(c["visibility"], "public");
    assert_eq!(c["effective"], "unlisted");
    assert_eq!(c["cover"], item.as_str());
    assert_eq!(c["cover_image"]["width"], 800);
    assert!(find(&top).unwrap()["parent"].is_null());
    assert!(find(&top).unwrap()["cover_image"].is_null());
    assert!(find(&bens).is_none(), "editors see only their own albums");

    let all = olga.get("/api/v1/admin/albums").await;
    assert_eq!(
        all.body.as_array().unwrap().len(),
        3,
        "admins see all albums"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn lists_come_in_pages(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut albums = Vec::new();
    for i in 0..5 {
        let album = anna.album(&format!("Album {i}")).await;
        set_visibility(&db, &album, "public").await;
        albums.push(album);
    }
    let mut items = Vec::new();
    for minute in 0..5 {
        let item = add_item(
            &db,
            &albums[0],
            "image",
            Some(&format!("2026-10-18T09:0{minute}:00Z")),
        )
        .await;
        process(&db, &item).await;
        items.push(item);
    }
    let mut visitor = Browser::from_address(state.clone(), "10.20.0.3:1000");
    let ids = |body: &serde_json::Value| -> Vec<String> {
        body.as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let all = ids(&visitor.get("/api/v1/albums").await.body);
    assert_eq!(all.len(), 5);
    let first = ids(&visitor.get("/api/v1/albums?limit=2").await.body);
    let second = ids(&visitor.get("/api/v1/albums?offset=2&limit=2").await.body);
    let rest = ids(&visitor.get("/api/v1/albums?offset=4&limit=2").await.body);
    assert_eq!([first, second, rest].concat(), all);

    let path = format!("/api/v1/albums/{}/media", albums[0]);
    let page = ids(&visitor.get(&format!("{path}?offset=1&limit=3")).await.body);
    assert_eq!(page, items[1..4]);

    // Totals for page numbers: what this visitor can see, not just the page.
    let reply = visitor.get("/api/v1/albums?limit=2").await;
    assert_eq!(reply.headers["x-total-count"], "5");
    add_item(&db, &albums[0], "image", None).await; // not processed yet
    assert_eq!(
        visitor.get(&format!("{path}?limit=2")).await.headers["x-total-count"],
        "5"
    );
    assert_eq!(
        anna.get(&format!("{path}?limit=2")).await.headers["x-total-count"],
        "6"
    );
}
