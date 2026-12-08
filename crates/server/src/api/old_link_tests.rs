//! Old links (album links from a replaced site) and the redirects admins add
//! for them.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use super::AppState;
use super::album_tests::{User, set_visibility};
use super::auth_tests::Browser;

#[test]
fn old_links_are_paths_or_full_urls_of_the_old_site() {
    use crate::redirects::old_link_path as tidy;
    assert_eq!(tidy("/album/43n").as_deref(), Some("/album/43n"));
    assert_eq!(
        tidy("https://photo.example.de/album/43n/?sort=date_desc&page=1").as_deref(),
        Some("/album/43n"),
        "the old site's own parameters don't count"
    );
    assert_eq!(tidy("  /album/qT#top ").as_deref(), Some("/album/qT"));
    for bad in [
        "",
        "/",
        "album/43n",
        "/a/race",
        "/u/anna",
        "/p/legal-notice",
        "/api/v1/albums",
        "/media/x/1-1/400.jpeg",
        "/settings",
        "/album/../a/race",
        "/album//x",
        "/album/ä",
        "https://example.de",
    ] {
        assert_eq!(tidy(bad), None, "{bad:?}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn admins_add_old_links_and_visitors_follow_them_only_to_albums_they_may_open(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let public = owner.album("Race").await;
    set_visibility(&db, &public, "public").await;
    let unlisted = owner.album("Wedding").await;
    set_visibility(&db, &unlisted, "unlisted").await;
    let private = owner.album("Family").await;
    set_visibility(&db, &private, "private").await;

    for (path, album) in [
        ("https://old.example/album/qT", &public),
        ("/album/43n", &unlisted),
        ("/album/czQ", &private),
    ] {
        let reply = owner
            .call(
                Method::POST,
                "/api/v1/admin/redirects",
                Some(json!({ "path": path, "album": album })),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    }
    let reply = owner
        .call(
            Method::POST,
            "/api/v1/admin/redirects",
            Some(json!({ "path": "/a/race", "album": public })),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "Leafshutter's own addresses stay its own"
    );

    let mut visitor = Browser::from_address(state.clone(), "10.20.0.1:1000");
    let reply = visitor.get("/api/v1/old-links?path=/album/qT").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["slug"], "race");
    for path in ["/album/43n", "/album/czQ", "/album/unknown"] {
        let reply = visitor.get(&format!("/api/v1/old-links?path={path}")).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
    }
    // The owner may open both: they are hers. Visitors without access
    // never get through, above, so a guessable old link reveals nothing.
    for path in ["/album/czQ", "/album/43n"] {
        let reply = owner.get(&format!("/api/v1/old-links?path={path}")).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}");
    }

    // Listed with their last use; the followed one is marked.
    let list = owner.get("/api/v1/admin/redirects").await;
    let rows = list.body.as_array().unwrap();
    let used = rows.iter().find(|r| r["path"] == "/album/qT").unwrap();
    assert!(used["last_used_at"].is_string(), "{used}");
    assert_eq!(used["album_title"], "Race");

    // Pointing an old link at another album replaces the redirect.
    let reply = owner
        .call(
            Method::POST,
            "/api/v1/admin/redirects",
            Some(json!({ "path": "/album/qT", "album": private })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    let reply = visitor.get("/api/v1/old-links?path=/album/qT").await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}
