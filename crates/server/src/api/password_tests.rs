//! Album passwords (#27): the password page's answer, unlocking for the
//! browser session, child albums and media files, ending access, and limits.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use super::AppState;
use super::album_tests::{User, set_visibility};
use super::auth_tests::Browser;
use crate::unlocks::VISIT_COOKIE;

fn path(album: &str) -> String {
    format!("/api/v1/albums/{album}")
}

async fn set_password(owner: &mut User, album: &str, password: Option<&str>) {
    let reply = owner
        .call(
            Method::PUT,
            &format!("{}/password", path(album)),
            Some(json!({ "password": password })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["has_password"], password.is_some());
}

async fn unlock(browser: &mut Browser, album: &str, password: &str) -> super::auth_tests::Reply {
    let csrf = browser.csrf().await;
    browser
        .send(
            Method::POST,
            &format!("{}/unlock", path(album)),
            Some(json!({ "password": password })),
            Some(&csrf),
        )
        .await
}

async fn media_key(db: &PgPool, short_id: &str) -> String {
    sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
        .bind(short_id)
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_password_protected_album_opens_once_unlocked(db: PgPool) {
    let f = crate::testing::fixture(&db);
    let state = f.state.clone();
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "viewer").await;
    let album = anna.album("Client gallery").await;
    set_visibility(&db, &album, "public").await;
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/albums",
            Some(json!({ "title": "Day 2", "parent": album, "visibility": "public" })),
        )
        .await;
    let child = reply.body["id"].as_str().unwrap().to_owned();
    let (photo, _) = crate::testing::stored_photo(&state, &album, None).await;
    sqlx::query("UPDATE media_items SET processed_at = now() WHERE short_id = $1")
        .bind(&photo)
        .execute(&db)
        .await
        .unwrap();
    let key_before = media_key(&db, &photo).await;

    set_password(&mut anna, &album, Some("smith2026")).await;
    let key = media_key(&db, &photo).await;
    assert_ne!(key, key_before, "a new password renews the media keys");
    let file = crate::media::serve::url(&key, 1, 1, "400", "jpeg", false);

    // Visitors get the password page, with the album's title only.
    let mut visitor = Browser::new(state.clone());
    let reply = visitor.get(&path(&album)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);
    assert_eq!(reply.body["error"], "password_required");
    assert_eq!(reply.body["preview"]["title"], "Client gallery");
    assert_eq!(reply.body["preview"]["description"], "");
    assert_eq!(reply.body["preview"]["image"], serde_json::Value::Null);
    for denied in [
        path(&child),
        format!("{}/media", path(&album)),
        format!("{}/media/{photo}", path(&album)),
    ] {
        let reply = visitor.get(&denied).await;
        assert_eq!(reply.body["error"], "password_required", "{denied}");
    }
    assert_ne!(visitor.get(&file).await.status, StatusCode::OK);
    // The page finds the album behind its URL, to ask for the password.
    let resolved = visitor.get("/api/v1/resolve?slug=client-gallery").await;
    assert_eq!(resolved.status, StatusCode::OK, "{}", resolved.body);

    // A wrong password changes nothing.
    let wrong = unlock(&mut visitor, &album, "smith2025").await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN);
    assert_eq!(wrong.body["error"], "wrong_password");
    assert!(!visitor.cookies.contains_key(VISIT_COOKIE));

    // The right one opens the album, its child albums and its files, for
    // this browser session only.
    let right = unlock(&mut visitor, &album, "smith2026").await;
    assert_eq!(right.status, StatusCode::NO_CONTENT, "{}", right.body);
    let set_cookie = right.headers["set-cookie"].to_str().unwrap();
    assert!(
        set_cookie.starts_with(&format!("{VISIT_COOKIE}=")),
        "{set_cookie}"
    );
    assert!(set_cookie.contains("HttpOnly") && set_cookie.contains("Secure"));
    assert!(!set_cookie.contains("Max-Age") && !set_cookie.contains("Expires"));
    assert_eq!(visitor.get(&path(&album)).await.status, StatusCode::OK);
    assert_eq!(visitor.get(&path(&child)).await.status, StatusCode::OK);
    let photo_reply = visitor
        .get(&format!("{}/media/{photo}", path(&album)))
        .await;
    assert_eq!(photo_reply.status, StatusCode::OK, "{}", photo_reply.body);
    let served = visitor.get(&file).await;
    assert_eq!(served.status, StatusCode::OK);
    assert!(
        served.headers["cache-control"]
            .to_str()
            .unwrap()
            .contains("private"),
        "never in shared caches"
    );
    let mut other = Browser::new(state.clone());
    assert_eq!(
        other.get(&path(&album)).await.body["error"],
        "password_required"
    );

    // Signed-in users with access skip the password; others don't.
    assert_eq!(anna.get(&path(&album)).await.status, StatusCode::OK);
    assert_eq!(
        ben.get(&path(&album)).await.body["error"],
        "password_required"
    );

    // Changing the password ends existing access.
    set_password(&mut anna, &album, Some("jones2026")).await;
    assert_eq!(
        visitor.get(&path(&album)).await.body["error"],
        "password_required"
    );
    assert_ne!(visitor.get(&file).await.status, StatusCode::OK);
    assert_eq!(
        unlock(&mut visitor, &album, "jones2026").await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(visitor.get(&path(&album)).await.status, StatusCode::OK);

    // Removing it opens the album to everyone again.
    set_password(&mut anna, &album, None).await;
    assert_eq!(other.get(&path(&album)).await.status, StatusCode::OK);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM album_unlocks")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0, "removing the password ends every unlock");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_child_with_its_own_password_needs_both(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Wedding").await;
    set_visibility(&db, &album, "unlisted").await;
    let secret: String = sqlx::query_scalar("SELECT secret FROM albums WHERE short_id = $1")
        .bind(&album)
        .fetch_one(&db)
        .await
        .unwrap();
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/albums",
            Some(json!({ "title": "Family", "parent": album, "visibility": "public" })),
        )
        .await;
    let child = reply.body["id"].as_str().unwrap().to_owned();
    set_password(&mut anna, &album, Some("outer")).await;
    set_password(&mut anna, &child, Some("inner")).await;

    let mut visitor = Browser::new(state.clone());
    let child_url = format!("{}?secret={secret}", path(&child));
    // Without the secret, an unlisted album doesn't exist, password or not.
    assert_eq!(
        visitor.get(&path(&child)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        visitor.get(&child_url).await.body["error"],
        "password_required"
    );
    // The child asks for the outer password first, then for its own.
    let csrf = visitor.csrf().await;
    let unlock_child = |password: &str| json!({ "password": password, "secret": secret });
    let reply = visitor
        .send(
            Method::POST,
            &format!("{}/unlock", path(&child)),
            Some(unlock_child("inner")),
            Some(&csrf),
        )
        .await;
    assert_eq!(reply.body["error"], "wrong_password");
    for password in ["outer", "inner"] {
        let reply = visitor
            .send(
                Method::POST,
                &format!("{}/unlock", path(&child)),
                Some(unlock_child(password)),
                Some(&csrf),
            )
            .await;
        assert_eq!(
            reply.status,
            StatusCode::NO_CONTENT,
            "{password}: {}",
            reply.body
        );
    }
    assert_eq!(visitor.get(&child_url).await.status, StatusCode::OK);
}

#[sqlx::test(migrations = "../../migrations")]
async fn wrong_passwords_are_limited_per_address_and_album(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    state
        .settings
        .set(
            &crate::settings::RATE_LIMITS,
            &crate::limits::RateLimits {
                album_password_per_15_minutes: 2,
                ..crate::limits::RateLimits::default()
            },
            None,
        )
        .await
        .unwrap();
    let mut anna = User::new(&state, "anna", "editor").await;
    let first = anna.album("First").await;
    let second = anna.album("Second").await;
    for album in [&first, &second] {
        set_visibility(&db, album, "public").await;
        set_password(&mut anna, album, Some("right")).await;
    }

    let mut visitor = Browser::from_address(state.clone(), "198.51.100.20:1");
    for _ in 0..2 {
        assert_eq!(
            unlock(&mut visitor, &first, "wrong").await.status,
            StatusCode::FORBIDDEN
        );
    }
    // Over the limit, even the right password waits.
    let limited = unlock(&mut visitor, &first, "right").await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(limited.headers.contains_key("retry-after"));
    // Another album, and another address, have their own counts.
    assert_eq!(
        unlock(&mut visitor, &second, "right").await.status,
        StatusCode::NO_CONTENT
    );
    let mut other = Browser::from_address(state.clone(), "198.51.100.21:1");
    assert_eq!(
        unlock(&mut other, &first, "right").await.status,
        StatusCode::NO_CONTENT
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_those_who_change_the_album_set_its_password(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut carl = User::new(&state, "carl", "editor").await;
    let album = anna.album("Client").await;
    set_visibility(&db, &album, "public").await;
    let reply = carl
        .call(
            Method::PUT,
            &format!("{}/password", path(&album)),
            Some(json!({ "password": "takeover" })),
        )
        .await;
    assert!(reply.status.is_client_error(), "{}", reply.body);
    for invalid in ["abc", &"x".repeat(201)] {
        let reply = anna
            .call(
                Method::PUT,
                &format!("{}/password", path(&album)),
                Some(json!({ "password": invalid })),
            )
            .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    // The album's settings say whether it has one; visitors never learn.
    set_password(&mut anna, &album, Some("client")).await;
    let own = anna.get(&path(&album)).await;
    assert_eq!(own.body["has_password"], true);
    assert_eq!(own.body["locked"], true);
}
