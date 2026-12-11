//! Profile settings and public profiles.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use super::super::AppState;
use super::super::album_tests::{User, set_visibility};
use super::super::auth_tests::{Browser, PASSWORD};

#[sqlx::test(migrations = "../../migrations")]
async fn profile_changes_and_old_usernames_redirect(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let _ben = User::new(&state, "ben", "editor").await;

    let reply = anna
        .call(
            Method::PATCH,
            "/api/v1/profile",
            Some(json!({
                "display_name": "Anna K",
                "bio": "Runner.",
                "links": [{ "url": " https://anna.example " }]
            })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["bio"], "Runner.");
    assert_eq!(
        reply.body["links"],
        json!([{ "url": "https://anna.example", "label": "", "icon": null, "icon_only": false }])
    );
    let reply = anna
        .call(
            Method::PATCH,
            "/api/v1/profile",
            Some(json!({ "bio": "x".repeat(501) })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);

    // Email needs the current password.
    let reply = anna
        .call(
            Method::PATCH,
            "/api/v1/profile",
            Some(json!({ "email": "new@example.test" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    let reply = anna
        .call(
            Method::PATCH,
            "/api/v1/profile",
            Some(json!({ "email": "ben@example.test", "current_password": PASSWORD })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "taken");
    let reply = anna
        .call(
            Method::PATCH,
            "/api/v1/profile",
            Some(json!({ "email": "new@example.test", "current_password": PASSWORD })),
        )
        .await;
    assert_eq!(reply.body["email"], "new@example.test");

    // No public album yet: no public profile.
    let mut guest = Browser::from_address(state.clone(), "10.8.1.1:1000");
    assert_eq!(
        guest.get("/api/v1/users/anna").await.status,
        StatusCode::NOT_FOUND
    );
    let public = anna.album("Races").await;
    let unlisted = anna.album("Training").await;
    let private = anna.album("Family").await;
    set_visibility(&db, &public, "public").await;
    set_visibility(&db, &unlisted, "unlisted").await;
    set_visibility(&db, &private, "private").await;

    let profile = guest.get("/api/v1/users/anna").await;
    assert_eq!(profile.status, StatusCode::OK);
    let text = profile.body.to_string();
    assert!(
        !text.contains("new@example.test") && !text.contains("email"),
        "never the email: {text}"
    );
    let titles: Vec<&str> = profile.body["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Races"], "public albums only");
    assert_eq!(profile.body["links"][0]["url"], "https://anna.example");

    // Rename: the old name redirects, the new one works.
    assert_eq!(
        anna.call(
            Method::PATCH,
            "/api/v1/profile",
            Some(json!({ "username": "ben" }))
        )
        .await
        .status,
        StatusCode::CONFLICT
    );
    let reply = anna
        .call(
            Method::PATCH,
            "/api/v1/profile",
            Some(json!({ "username": "anna-k" })),
        )
        .await;
    assert_eq!(reply.body["username"], "anna-k");
    let old = guest.get("/api/v1/users/anna").await;
    assert_eq!(
        (
            old.body["redirect"].as_bool(),
            old.body["username"].as_str()
        ),
        (Some(true), Some("anna-k"))
    );
    assert_eq!(
        guest.get("/api/v1/users/anna-k").await.body["redirect"],
        false
    );
    // Someone else may take the old name; then it's theirs.
    let mut ben = User::new(&state, "carl", "editor").await;
    ben.call(
        Method::PATCH,
        "/api/v1/profile",
        Some(json!({ "username": "anna" })),
    )
    .await;
    assert_eq!(
        guest.get("/api/v1/users/anna").await.status,
        StatusCode::NOT_FOUND,
        "carl has no public album"
    );
    // Signing in still works with the new name.
    let mut fresh = Browser::from_address(state.clone(), "10.8.1.2:1000");
    assert_eq!(
        fresh.sign_in("anna-k", PASSWORD).await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn avatars_are_queued_for_the_worker(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "viewer").await;
    let reply = anna
        .browser
        .send_bytes(
            Method::PUT,
            "/api/v1/profile/avatar",
            b"not an image".to_vec(),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let png = [
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, b'I', b'H', b'D', b'R',
    ];
    let reply = anna
        .browser
        .send_bytes(Method::PUT, "/api/v1/profile/avatar", png.to_vec())
        .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    let profile = anna.get("/api/v1/profile").await.body;
    assert_eq!(profile["avatar_processing"], true);
    let jobs: i64 =
        sqlx::query_scalar!(r#"SELECT count(*) AS "n!" FROM jobs WHERE kind = 'process_avatar'"#)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(jobs, 1);
    assert_eq!(
        anna.call(Method::DELETE, "/api/v1/profile/avatar", None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        anna.get("/api/v1/profile").await.body["avatar_processing"],
        false
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn profile_links_are_checked(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let link = |url: &str| json!({ "url": url });
    let too_many: Vec<_> = (0..11)
        .map(|i| link(&format!("https://anna.example/{i}")))
        .collect();
    let bad = [
        json!([link("javascript:alert(1)")]),
        json!([link("anna.example")]),
        json!([link("https://")]),
        json!([link("https://a b.example")]),
        json!([link("mailto:anna")]),
        json!([link("mailto:anna@example.org?subject=hi")]),
        json!([link("mailto:anna@example.org,ben@example.org")]),
        json!([{ "url": "https://anna.example", "icon": "linkedin" }]),
        json!([{ "url": "https://anna.example", "icon_only": true }]),
        json!([{ "url": "https://anna.example", "label": "x".repeat(61) }]),
        json!([{ "url": "https://anna.example", "label": "two\nlines" }]),
        json!(too_many),
    ];
    for links in bad {
        let reply = anna
            .call(
                Method::PATCH,
                "/api/v1/profile",
                Some(json!({ "links": links })),
            )
            .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{links}");
    }

    let links = json!([
        { "url": "https://www.instagram.com/anna", "label": " Instagram ", "icon": "instagram", "icon_only": true },
        { "url": "https://pixelfed.example/anna", "icon": "pixelfed" },
        { "url": "mailto:hello@anna.example", "label": "Write to me", "icon": "email" },
    ]);
    let reply = anna
        .call(
            Method::PATCH,
            "/api/v1/profile",
            Some(json!({ "links": links })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["links"][0]["label"], "Instagram", "trimmed");
    assert_eq!(reply.body["links"][1]["icon"], "pixelfed");
    assert_eq!(reply.body["links"][1]["label"], "");

    // Other changes keep the links.
    let reply = anna
        .call(
            Method::PATCH,
            "/api/v1/profile",
            Some(json!({ "bio": "Runner." })),
        )
        .await;
    assert_eq!(reply.body["links"].as_array().unwrap().len(), 3);

    // The public profile shows them in order, and still not the account's
    // email address.
    let public = anna.album("Races").await;
    set_visibility(&db, &public, "public").await;
    let mut guest = Browser::from_address(state.clone(), "10.8.1.2:1000");
    let profile = guest.get("/api/v1/users/anna").await;
    assert_eq!(profile.status, StatusCode::OK);
    assert_eq!(profile.body["links"][0]["icon_only"], true);
    assert_eq!(profile.body["links"][2]["url"], "mailto:hello@anna.example");
    assert!(profile.body.get("email").is_none());
    assert!(!profile.body.to_string().contains("anna@example.test"));

    // An empty list removes them.
    let reply = anna
        .call(
            Method::PATCH,
            "/api/v1/profile",
            Some(json!({ "links": [] })),
        )
        .await;
    assert_eq!(reply.body["links"], json!([]));
}
