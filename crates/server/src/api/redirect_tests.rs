//! Slugs and redirects (#25).

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::AppState;
use super::album_tests::{User, add_item, secret_of, set_visibility};
use super::auth_tests::Browser;

fn path(album: &str) -> String {
    format!("/api/v1/albums/{album}")
}

async fn rename_slug(user: &mut User, album: &str, slug: &str) -> StatusCode {
    user.call(Method::PATCH, &path(album), Some(json!({ "slug": slug })))
        .await
        .status
}

async fn resolve(browser: &mut Browser, query: &str) -> (StatusCode, Value) {
    let reply = browser.get(&format!("/api/v1/resolve?{query}")).await;
    (reply.status, reply.body)
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_changed_slug_redirects_from_the_old_url(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;
    let mut visitor = Browser::new(state.clone());

    assert_eq!(
        rename_slug(&mut anna, &album, "stadtlauf-2026").await,
        StatusCode::OK
    );
    let (status, body) = resolve(&mut visitor, "slug=stadtlauf").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({ "album": album, "slug": "stadtlauf-2026", "photo": null, "redirect": true })
    );
    let (_, body) = resolve(&mut visitor, "slug=stadtlauf-2026").await;
    assert_eq!(body["redirect"], false);

    let used: Option<time::OffsetDateTime> =
        sqlx::query_scalar("SELECT last_used_at FROM redirects WHERE old_path = '/a/stadtlauf'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(used.is_some(), "following a redirect records its use");
}

#[sqlx::test(migrations = "../../migrations")]
async fn renaming_twice_never_creates_a_chain(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("First").await;
    set_visibility(&db, &album, "public").await;
    rename_slug(&mut anna, &album, "second").await;
    rename_slug(&mut anna, &album, "third").await;

    let mut visitor = Browser::new(state.clone());
    for old in ["first", "second"] {
        let (_, body) = resolve(&mut visitor, &format!("slug={old}")).await;
        assert_eq!(
            body["slug"], "third",
            "{old} goes straight to the current slug"
        );
        assert_eq!(body["redirect"], true);
    }

    // Taking back a former slug removes its redirect.
    assert_eq!(
        rename_slug(&mut anna, &album, "first").await,
        StatusCode::OK
    );
    let (_, body) = resolve(&mut visitor, "slug=first").await;
    assert_eq!(body["redirect"], false);
    let (_, body) = resolve(&mut visitor, "slug=third").await;
    assert_eq!(body["slug"], "first");
}

#[sqlx::test(migrations = "../../migrations")]
async fn slugs_stay_unique_across_albums_and_redirects(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let first = anna.album("Club").await;
    let second = anna.album("Other").await;

    assert_eq!(
        rename_slug(&mut anna, &second, "club").await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        rename_slug(&mut anna, &second, "Not A Slug").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // "club" now redirects to the first album; nobody else may take it.
    rename_slug(&mut anna, &first, "club-2026").await;
    assert_eq!(
        rename_slug(&mut anna, &second, "club").await,
        StatusCode::CONFLICT
    );
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/albums",
            Some(json!({ "title": "Club" })),
        )
        .await;
    assert_eq!(
        reply.body["slug"], "club-2",
        "a new album doesn't hide the old link"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_redirect_never_reveals_a_hidden_album(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let private = anna.album("Private").await;
    rename_slug(&mut anna, &private, "private-renamed").await;
    let unlisted = anna.album("Unlisted").await;
    set_visibility(&db, &unlisted, "unlisted").await;
    rename_slug(&mut anna, &unlisted, "unlisted-renamed").await;
    let secret = secret_of(&db, &unlisted).await;

    let mut visitor = Browser::new(state.clone());
    let (status, private_body) = resolve(&mut visitor, "slug=private").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, unknown_body) = resolve(&mut visitor, "slug=never-existed").await;
    assert_eq!(
        private_body, unknown_body,
        "same answer as a slug that never existed"
    );
    let used: Option<time::OffsetDateTime> =
        sqlx::query_scalar("SELECT last_used_at FROM redirects WHERE old_path = '/a/private'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(used.is_none(), "a refused visit doesn't count as use");

    assert_eq!(
        resolve(&mut visitor, "slug=unlisted").await.0,
        StatusCode::NOT_FOUND
    );
    let (status, body) = resolve(&mut visitor, &format!("slug=unlisted&secret={secret}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["slug"], "unlisted-renamed");
    assert_eq!(
        anna.get("/api/v1/resolve?slug=private").await.body["slug"],
        "private-renamed"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_outdated_photo_url_redirects_to_where_the_photo_is_now(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let old_album = anna.album("Old").await;
    let new_album = anna.album("New").await;
    let hidden = anna.album("Hidden").await;
    set_visibility(&db, &old_album, "public").await;
    set_visibility(&db, &new_album, "public").await;
    let photo = add_item(&db, &old_album, "image", None).await;
    let mut visitor = Browser::new(state.clone());

    let (_, body) = resolve(&mut visitor, &format!("slug=old&photo={photo}")).await;
    assert_eq!(body["redirect"], false);

    let move_to = |album: &'static str| {
        let (db, photo) = (db.clone(), photo.clone());
        async move {
            sqlx::query("UPDATE media_items SET album_id = (SELECT id FROM albums WHERE slug = $1) WHERE short_id = $2")
                .bind(album)
                .bind(&photo)
                .execute(&db)
                .await
                .unwrap();
        }
    };
    move_to("new").await;
    let (status, body) = resolve(&mut visitor, &format!("slug=old&photo={photo}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (body["slug"].as_str(), body["redirect"].as_bool()),
        (Some("new"), Some(true))
    );

    // Moved into an album the visitor may not see: nothing to follow.
    move_to("hidden").await;
    assert_eq!(
        resolve(&mut visitor, &format!("slug=old&photo={photo}"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let _ = hidden;
}

#[sqlx::test(migrations = "../../migrations")]
async fn admins_see_and_delete_redirects(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut admin = User::new(&state, "chief", "admin").await;
    let album = anna.album("Old name").await;
    set_visibility(&db, &album, "public").await;
    rename_slug(&mut anna, &album, "new-name").await;

    let list = admin.get("/api/v1/admin/redirects").await.body;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["path"], "/a/old-name");
    assert_eq!(list[0]["album_slug"], "new-name");
    assert_eq!(list[0]["last_used_at"], Value::Null);

    let reply = admin
        .call(
            Method::DELETE,
            "/api/v1/admin/redirects?path=/a/old-name",
            None,
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let mut visitor = Browser::new(state.clone());
    assert_eq!(
        resolve(&mut visitor, "slug=old-name").await.0,
        StatusCode::NOT_FOUND
    );
}
