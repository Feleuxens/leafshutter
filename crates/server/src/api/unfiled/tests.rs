//! Photos without an album: only their owner and admins see them, in no
//! list, search or public page, and their files load for nobody else.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::api::album_tests::{User, set_visibility};
use crate::api::auth_tests::Browser;
use crate::media::serve::tests::fetch;
use crate::media::serve::url;
use crate::testing::{fixture, stored_photo};

async fn key_of(db: &PgPool, item: &str) -> String {
    sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
        .bind(item)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn album_of(db: &PgPool, item: &str) -> Option<String> {
    sqlx::query_scalar(
        "SELECT a.short_id FROM media_items m LEFT JOIN albums a ON a.id = m.album_id
         WHERE m.short_id = $1",
    )
    .bind(item)
    .fetch_one(db)
    .await
    .unwrap()
}

fn listed(reply: &crate::api::auth_tests::Reply) -> Vec<String> {
    reply
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn photos_taken_out_of_an_album_are_private_to_their_owner(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut olga = User::new(&f.state, "olga", "editor").await;
    let mut ada = User::new(&f.state, "ada", "admin").await;
    let album = anna.album("Harbour").await;
    set_visibility(&db, &album, "public").await;
    let (item, _) = stored_photo(&f.state, &album, Some("2026-05-01T10:00:00Z")).await;
    sqlx::query(
        "UPDATE media_items SET title = 'Lighthouse', processed_at = now() WHERE short_id = $1",
    )
    .bind(&item)
    .execute(&db)
    .await
    .unwrap();
    let public_key = key_of(&db, &item).await;

    // Another editor can't take it out; the owner can.
    let reply = olga
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [item], "changes": { "unfile": true } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["done"], json!([]), "{}", reply.body);
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [item], "changes": { "unfile": true } })),
        )
        .await;
    assert_eq!(reply.body["done"], json!([item]), "{}", reply.body);
    assert_eq!(album_of(&db, &item).await, None);

    // A new media key: the public URL is gone.
    let key = key_of(&db, &item).await;
    assert_ne!(key, public_key);
    let old = url(&public_key, 1, 1, "400", "jpeg", false);
    assert_eq!(
        fetch(&f, None, &old, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    let file = url(&key, 1, 1, "400", "jpeg", false);
    assert_eq!(
        fetch(&f, None, &file, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fetch(&f, Some(&olga), &file, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    let own = fetch(&f, Some(&anna), &file, &[]).await;
    assert_eq!(own.status, StatusCode::OK);
    assert!(
        own.headers["cache-control"]
            .to_str()
            .unwrap()
            .starts_with("private")
    );
    assert_eq!(
        fetch(&f, Some(&ada), &file, &[]).await.status,
        StatusCode::OK
    );

    // Listed for the owner and admins only, with the owner's name for admins.
    let mine = anna.get("/api/v1/unfiled-media").await;
    assert_eq!(listed(&mine), vec![item.clone()]);
    assert!(mine.body[0].get("owner").is_none());
    assert!(listed(&olga.get("/api/v1/unfiled-media").await).is_empty());
    let all = ada.get("/api/v1/unfiled-media").await;
    assert_eq!(listed(&all), vec![item.clone()]);
    assert_eq!(all.body[0]["owner"], "anna");

    // Gone from the album and from search, for visitors and other users.
    let mut visitor = Browser::from_address(f.state.clone(), "10.40.0.1:1000");
    let reply = visitor.get(&format!("/api/v1/albums/{album}/media")).await;
    assert!(listed(&reply).is_empty());
    for reply in [
        visitor.get("/api/v1/search?q=lighthouse").await,
        olga.get("/api/v1/search?q=lighthouse").await,
    ] {
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert_eq!(reply.body["photo_total"], 0, "{}", reply.body);
    }
    // Its photo page doesn't exist.
    let reply = visitor
        .get(&format!("/api/v1/albums/{album}/media/{item}"))
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);

    // Other users can't change it; the owner moves it into an album again.
    let reply = olga
        .call(Method::DELETE, &format!("/api/v1/media/{item}"), None)
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let other = anna.album("Coast").await;
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [item], "changes": { "album": other } })),
        )
        .await;
    assert_eq!(reply.body["done"], json!([item]), "{}", reply.body);
    assert_eq!(album_of(&db, &item).await, Some(other));
}

#[sqlx::test(migrations = "../../migrations")]
async fn album_editors_who_dont_own_the_photos_cant_take_them_out(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut vera = User::new(&f.state, "vera", "editor").await;
    let album = anna.album("Shared").await;
    let reply = anna
        .call(
            Method::PUT,
            &format!("/api/v1/albums/{album}/shares/vera"),
            Some(json!({ "role": "editor" })),
        )
        .await;
    assert!(reply.status.is_success(), "{}", reply.body);
    let (item, _) = stored_photo(&f.state, &album, None).await;
    let reply = vera
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [item], "changes": { "unfile": true } })),
        )
        .await;
    assert_eq!(reply.body["done"], json!([]), "{}", reply.body);
    assert_eq!(album_of(&db, &item).await, Some(album));
}

#[sqlx::test(migrations = "../../migrations")]
async fn deleting_an_album_can_keep_its_photos(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let kept_album = anna.album("Keep").await;
    let (kept, _) = stored_photo(&f.state, &kept_album, None).await;
    let (trashed, _) = stored_photo(&f.state, &kept_album, None).await;
    sqlx::query("UPDATE media_items SET trashed_at = now() WHERE short_id = $1")
        .bind(&trashed)
        .execute(&db)
        .await
        .unwrap();
    let reply = anna
        .call(
            Method::DELETE,
            &format!("/api/v1/albums/{kept_album}?keep_media=true"),
            None,
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    assert_eq!(album_of(&db, &kept).await, None);
    // Photos already in the trash stay with the album.
    assert_eq!(album_of(&db, &trashed).await, Some(kept_album));

    let gone_album = anna.album("Gone").await;
    let (gone, _) = stored_photo(&f.state, &gone_album, None).await;
    let reply = anna
        .call(
            Method::DELETE,
            &format!("/api/v1/albums/{gone_album}"),
            None,
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(album_of(&db, &gone).await, Some(gone_album));
    assert_eq!(listed(&anna.get("/api/v1/unfiled-media").await), vec![kept]);
}
