//! Sharing private albums with users (#28): who opens, lists, finds, loads
//! and changes what, and that removing a share takes effect at once.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::album_tests::{User, add_item, set_visibility};
use crate::media::serve::tests::fetch;
use crate::media::serve::url;
use crate::testing::{fixture, stored_photo};

fn album(id: &str) -> String {
    format!("/api/v1/albums/{id}")
}

async fn share(owner: &mut User, album_id: &str, username: &str, role: &str) -> StatusCode {
    let reply = owner
        .call(
            Method::PUT,
            &format!("/api/v1/albums/{album_id}/shares/{username}"),
            Some(json!({ "role": role })),
        )
        .await;
    reply.status
}

async fn unshare(owner: &mut User, album_id: &str, username: &str) -> StatusCode {
    owner
        .call(
            Method::DELETE,
            &format!("/api/v1/albums/{album_id}/shares/{username}"),
            None,
        )
        .await
        .status
}

fn ids(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap().to_owned())
        .collect()
}

async fn order(user: &mut User, album_id: &str, item: &str) -> StatusCode {
    user.call(
        Method::POST,
        &format!("/api/v1/albums/{album_id}/media/order"),
        Some(json!({ "items": [item] })),
    )
    .await
    .status
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_shared_viewer_opens_lists_and_loses_a_private_album(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut vera = User::new(&f.state, "vera", "viewer").await;
    let mut otto = User::new(&f.state, "otto", "editor").await;
    let private = anna.album("Family").await;
    let (photo, _) = stored_photo(&f.state, &private, None).await;
    let key: String = sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
        .bind(&photo)
        .fetch_one(&db)
        .await
        .unwrap();
    let file = url(&key, 1, 1, "400", "jpeg", false);

    // Before sharing, Vera knows nothing about it.
    assert_eq!(
        vera.get(&album(&private)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fetch(&f, Some(&vera), &file, &[]).await.status,
        StatusCode::NOT_FOUND
    );

    assert_eq!(
        share(&mut anna, &private, "vera", "viewer").await,
        StatusCode::OK
    );
    let opened = vera.get(&album(&private)).await;
    assert_eq!(opened.status, StatusCode::OK, "{}", opened.body);
    assert_eq!(opened.body["shared_as"], "viewer");
    assert_eq!(opened.body["can_edit"], false);
    assert_eq!(opened.body["can_manage_media"], false);
    assert_eq!(
        fetch(&f, Some(&vera), &file, &[]).await.status,
        StatusCode::OK
    );
    assert_eq!(
        ids(&vera.get("/api/v1/shared-albums").await.body),
        [private.as_str()]
    );
    let photos = vera.get(&format!("{}/media", album(&private))).await;
    assert_eq!(photos.status, StatusCode::OK);
    // Others still know nothing.
    assert_eq!(
        otto.get(&album(&private)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fetch(&f, Some(&otto), &file, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    assert!(ids(&otto.get("/api/v1/shared-albums").await.body).is_empty());

    // The owner sees who it is shared with.
    let list = anna.get(&format!("{}/shares", album(&private))).await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.body["active"], true);
    assert_eq!(list.body["shares"][0]["username"], "vera");
    assert_eq!(list.body["shares"][0]["role"], "viewer");

    // Removing the share takes effect with the next request.
    assert_eq!(
        unshare(&mut anna, &private, "vera").await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        vera.get(&album(&private)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fetch(&f, Some(&vera), &file, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    assert!(ids(&vera.get("/api/v1/shared-albums").await.body).is_empty());
    assert_eq!(
        unshare(&mut anna, &private, "vera").await,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn shares_cover_child_albums_unless_shared_differently(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut eric = User::new(&f.state, "eric", "editor").await;
    let season = anna.album("Season").await;
    let race = anna.child(&season, "Race").await;
    let party = anna.child(&season, "Party").await;
    // Public itself, but private through its parent.
    set_visibility(&db, &party, "public").await;
    let in_race = add_item(&db, &race, "image", None).await;
    let in_party = add_item(&db, &party, "image", None).await;

    assert_eq!(
        share(&mut anna, &season, "eric", "viewer").await,
        StatusCode::OK
    );
    assert_eq!(
        share(&mut anna, &race, "eric", "editor").await,
        StatusCode::OK
    );

    // The parent's share lists its private child and covers both children.
    let opened = eric.get(&album(&season)).await;
    assert_eq!(opened.status, StatusCode::OK, "{}", opened.body);
    let mut children = ids(&opened.body["children"]);
    children.sort();
    let mut expected = vec![race.clone(), party.clone()];
    expected.sort();
    assert_eq!(children, expected);
    let race_page = eric.get(&album(&race)).await;
    assert_eq!(race_page.body["shared_as"], "editor");
    assert_eq!(race_page.body["can_manage_media"], true);
    let party_page = eric.get(&album(&party)).await;
    assert_eq!(party_page.status, StatusCode::OK);
    assert_eq!(party_page.body["shared_as"], "viewer");
    // Only albums shared directly are listed, not those inside them.
    assert_eq!(
        ids(&eric.get("/api/v1/shared-albums").await.body),
        [season.as_str()]
    );

    // The child's own share decides there; the parent's elsewhere.
    assert_eq!(
        order(&mut eric, &race, &in_race).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        order(&mut eric, &party, &in_party).await,
        StatusCode::FORBIDDEN
    );

    // Without the parent's share, the child's own share stays.
    assert_eq!(
        unshare(&mut anna, &season, "eric").await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        eric.get(&album(&season)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(eric.get(&album(&party)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(eric.get(&album(&race)).await.status, StatusCode::OK);
    assert_eq!(
        ids(&eric.get("/api/v1/shared-albums").await.body),
        [race.as_str()]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn shared_editors_manage_photos_but_not_the_album(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut eric = User::new(&f.state, "eric", "editor").await;
    let mut vera = User::new(&f.state, "vera", "viewer").await;
    let private = anna.album("Club").await;
    let item = add_item(&db, &private, "image", None).await;
    assert_eq!(
        share(&mut anna, &private, "eric", "editor").await,
        StatusCode::OK
    );
    assert_eq!(
        share(&mut anna, &private, "vera", "viewer").await,
        StatusCode::OK
    );

    // Editors upload and edit photos and videos.
    assert_eq!(
        order(&mut eric, &private, &item).await,
        StatusCode::NO_CONTENT
    );
    let batch = eric
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [item], "changes": { "title": "Start" } })),
        )
        .await;
    assert_eq!(batch.status, StatusCode::OK, "{}", batch.body);
    // Their photo list carries what editing needs.
    let photos = eric.get(&format!("{}/media", album(&private))).await;
    assert!(photos.body[0]["filename"].is_string(), "{}", photos.body);

    // Neither settings, visibility, sharing nor deleting.
    for (method, path, body) in [
        (
            Method::PATCH,
            album(&private),
            Some(json!({ "title": "Mine" })),
        ),
        (
            Method::PUT,
            format!("{}/visibility", album(&private)),
            Some(json!({ "visibility": "public" })),
        ),
        (
            Method::PUT,
            format!("{}/shares/vera", album(&private)),
            Some(json!({ "role": "editor" })),
        ),
        (
            Method::DELETE,
            format!("{}/shares/vera", album(&private)),
            None,
        ),
        (Method::GET, format!("{}/shares", album(&private)), None),
        (Method::DELETE, album(&private), None),
    ] {
        let reply = eric.call(method.clone(), &path, body).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{method} {path}: {}",
            reply.body
        );
    }

    // Viewers change nothing.
    assert_eq!(
        order(&mut vera, &private, &item).await,
        StatusCode::FORBIDDEN
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn sharing_is_refused_where_it_would_not_work(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut otto = User::new(&f.state, "otto", "editor").await;
    let _vera = User::new(&f.state, "vera", "viewer").await;
    let private = anna.album("Private").await;
    let public = anna.album("Public").await;
    set_visibility(&db, &public, "public").await;

    let refused = |reply: &super::auth_tests::Reply, code: &str| {
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            reply.body
        );
        assert_eq!(reply.body["error"], code);
    };
    let path = |album: &str, user: &str| format!("/api/v1/albums/{album}/shares/{user}");
    let viewer = Some(json!({ "role": "viewer" }));
    let editor = Some(json!({ "role": "editor" }));
    refused(
        &anna
            .call(Method::PUT, &path(&public, "otto"), viewer.clone())
            .await,
        "share_not_private",
    );
    refused(
        &anna
            .call(Method::PUT, &path(&private, "nobody"), viewer.clone())
            .await,
        "share_unknown_user",
    );
    refused(
        &anna
            .call(Method::PUT, &path(&private, "anna"), viewer.clone())
            .await,
        "share_own_album",
    );
    refused(
        &anna
            .call(Method::PUT, &path(&private, "vera"), editor)
            .await,
        "share_viewer_role",
    );
    // Only those who may change the album share it.
    assert_eq!(
        otto.call(Method::PUT, &path(&private, "vera"), viewer)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn shares_count_only_while_the_album_is_private(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut eric = User::new(&f.state, "eric", "editor").await;
    let club = anna.album("Club").await;
    let item = add_item(&db, &club, "image", None).await;
    assert_eq!(
        share(&mut anna, &club, "eric", "editor").await,
        StatusCode::OK
    );
    assert_eq!(order(&mut eric, &club, &item).await, StatusCode::NO_CONTENT);

    // Unlisted: the share is kept but gives nothing, and the album is not
    // listed (privacy rule: other users' unlisted albums appear nowhere).
    set_visibility(&db, &club, "unlisted").await;
    assert_eq!(eric.get(&album(&club)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(order(&mut eric, &club, &item).await, StatusCode::NOT_FOUND);
    assert!(ids(&eric.get("/api/v1/shared-albums").await.body).is_empty());
    let shares = anna.get(&format!("{}/shares", album(&club))).await;
    assert_eq!(shares.body["active"], false);
    assert_eq!(shares.body["shares"].as_array().unwrap().len(), 1);

    // Private again: the share counts again.
    set_visibility(&db, &club, "private").await;
    assert_eq!(eric.get(&album(&club)).await.status, StatusCode::OK);
}

#[sqlx::test(migrations = "../../migrations")]
async fn shared_with_me_lists_no_other_private_or_unlisted_albums(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut vera = User::new(&f.state, "vera", "viewer").await;
    let shared = anna.album("Shared").await;
    let _private = anna.album("Private").await;
    let unlisted = anna.album("Unlisted").await;
    set_visibility(&db, &unlisted, "unlisted").await;
    let trashed = anna.album("Trashed").await;
    assert_eq!(
        share(&mut anna, &shared, "vera", "viewer").await,
        StatusCode::OK
    );
    assert_eq!(
        share(&mut anna, &trashed, "vera", "viewer").await,
        StatusCode::OK
    );
    assert_eq!(
        anna.call(Method::DELETE, &album(&trashed), None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        ids(&vera.get("/api/v1/shared-albums").await.body),
        [shared.as_str()]
    );
    // Not for visitors who aren't signed in.
    let mut anonymous = super::auth_tests::Browser::new(f.state.clone());
    assert_eq!(
        anonymous.get("/api/v1/shared-albums").await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn shared_private_albums_are_found_by_their_users_only(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut vera = User::new(&f.state, "vera", "viewer").await;
    let mut otto = User::new(&f.state, "otto", "viewer").await;
    let season = anna.album("Marathon season").await;
    let race = anna.child(&season, "Marathon race").await;
    let _ = race;
    assert_eq!(
        share(&mut anna, &season, "vera", "viewer").await,
        StatusCode::OK
    );

    let titles = |body: &Value| -> Vec<String> {
        let mut t: Vec<String> = body["albums"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["title"].as_str().unwrap().to_owned())
            .collect();
        t.sort();
        t
    };
    assert_eq!(
        titles(&vera.get("/api/v1/search?q=marathon").await.body),
        ["Marathon race", "Marathon season"]
    );
    assert!(titles(&otto.get("/api/v1/search?q=marathon").await.body).is_empty());
}
