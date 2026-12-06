//! Search engines: published ranges, verified crawlers, what they may see,
//! noindex and the sitemap. No test downloads anything.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use super::*;
use crate::api::AppState;
use crate::api::album_media_tests::process;
use crate::api::album_tests::{User, add_item, set_visibility};
use crate::api::auth_tests::Browser;

#[test]
fn published_ranges_are_read() {
    let json = r#"{"creationTime": "2026-12-01", "prefixes": [
        {"ipv6Prefix": "2001:4860:4801:10::/64"}, {"ipv4Prefix": "66.249.64.0/27"},
        {"ipv4Prefix": "not a network"}, {}]}"#;
    let ranges = parse_ranges(json).unwrap();
    assert_eq!(
        ranges,
        [
            "2001:4860:4801:10::/64".parse::<IpNet>().unwrap(),
            "66.249.64.0/27".parse().unwrap()
        ]
    );
    assert!(parse_ranges("{}").is_err());
}

#[test]
fn only_public_albums_without_password_and_with_permission_are_indexed() {
    assert!(indexable(true, false, Some(true), false, true));
    assert!(indexable(true, false, None, true, true));
    assert!(
        !indexable(true, false, None, false, true),
        "the default is off"
    );
    assert!(
        !indexable(true, false, Some(false), true, true),
        "the album says no"
    );
    assert!(
        !indexable(false, false, Some(true), true, true),
        "not public"
    );
    assert!(
        !indexable(true, true, Some(true), true, true),
        "behind a password"
    );
    assert!(
        !indexable(true, false, Some(true), true, false),
        "no engine allowed"
    );
}

const GOOGLEBOT: &str = "66.249.64.5:40000";

async fn allow(anna: &mut User, album: &str, allowed: Option<bool>) {
    let reply = anna
        .call(
            Method::PATCH,
            &format!("/api/v1/albums/{album}"),
            Some(json!({ "search_engines": allowed })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}

#[sqlx::test(migrations = "../../migrations")]
async fn verified_crawlers_see_allowed_album_pages_only(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    store(&db, Engine::Google, &["66.249.64.0/27".parse().unwrap()])
        .await
        .unwrap();
    let mut anna = User::new(&state, "anna", "editor").await;
    let allowed = anna.album("Allowed").await;
    let other = anna.album("Not allowed").await;
    for album in [&allowed, &other] {
        set_visibility(&db, album, "public").await;
    }
    allow(&mut anna, &allowed, Some(true)).await;
    let photo = add_item(&db, &allowed, "image", None).await;
    process(&db, &photo).await;

    let mut crawler = Browser::without_check(state.clone(), GOOGLEBOT);
    let mut pretender = Browser::without_check(state.clone(), "198.51.100.9:40000");
    pretender.user_agent =
        "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)";

    let page = crawler.get(&format!("/api/v1/albums/{allowed}")).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert_eq!(page.body["noindex"], false);
    assert_eq!(
        crawler
            .get(&format!("/api/v1/albums/{allowed}/media"))
            .await
            .status,
        StatusCode::OK
    );
    // Photo pages stay behind the check, also for crawlers.
    assert_eq!(
        crawler
            .get(&format!("/api/v1/albums/{allowed}/media/{photo}"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    // Albums that don't allow search engines, and fake crawlers.
    assert_eq!(
        crawler.get(&format!("/api/v1/albums/{other}")).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        pretender
            .get(&format!("/api/v1/albums/{allowed}"))
            .await
            .status,
        StatusCode::FORBIDDEN,
        "a user agent alone proves nothing"
    );

    // Google turned off: its crawler is a visitor like any other.
    state
        .settings
        .set(&crate::settings::SEARCH_ENGINE_GOOGLE, &false, None)
        .await
        .unwrap();
    assert_eq!(
        crawler
            .get(&format!("/api/v1/albums/{allowed}"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn noindex_and_the_sitemap_follow_the_settings(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut visitor = Browser::new(state.clone());
    let public = anna.album("Public").await;
    let unlisted = anna.album("Unlisted").await;
    let private = anna.album("Private").await;
    let locked = anna.album("Locked").await;
    let refused = anna.album("Refused").await;
    set_visibility(&db, &public, "public").await;
    set_visibility(&db, &unlisted, "unlisted").await;
    set_visibility(&db, &private, "private").await;
    set_visibility(&db, &locked, "public").await;
    set_visibility(&db, &refused, "public").await;
    sqlx::query("UPDATE albums SET password_hash = 'x' WHERE short_id = $1")
        .bind(&locked)
        .execute(&db)
        .await
        .unwrap();
    set_visibility(&db, &locked, "public").await;
    allow(&mut anna, &unlisted, Some(true)).await;
    allow(&mut anna, &private, Some(true)).await;
    allow(&mut anna, &refused, Some(false)).await;

    let slugs = |body: &serde_json::Value| -> Vec<String> {
        let mut v: Vec<String> = body["albums"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["slug"].as_str().unwrap().to_owned())
            .collect();
        v.sort();
        v
    };
    // Off by default: nothing.
    let sitemap = visitor.get("/api/v1/sitemap").await.body;
    assert_eq!(sitemap["overview"], false);
    assert_eq!(slugs(&sitemap), Vec::<String>::new());
    assert_eq!(
        visitor.get(&format!("/api/v1/albums/{public}")).await.body["noindex"],
        true
    );
    assert_eq!(visitor.get("/api/v1/site").await.body["indexable"], false);

    // The site's default on: public albums without a password that don't say no.
    state
        .settings
        .set(&crate::settings::SEARCH_ENGINES_DEFAULT, &true, None)
        .await
        .unwrap();
    let sitemap = visitor.get("/api/v1/sitemap").await.body;
    assert_eq!(sitemap["overview"], true);
    assert_eq!(slugs(&sitemap), ["public"]);
    assert_eq!(
        visitor.get(&format!("/api/v1/albums/{public}")).await.body["noindex"],
        false
    );
    assert_eq!(
        visitor.get(&format!("/api/v1/albums/{refused}")).await.body["noindex"],
        true
    );
    assert_eq!(visitor.get("/api/v1/site").await.body["indexable"], true);
    assert_eq!(
        visitor.get("/api/v1/site").await.body["block_ai_crawlers"],
        true
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn nothing_is_downloaded_while_no_album_may_be_indexed(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    refresh_if_due(&db, &state.settings).await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM crawler_ranges")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0);
}
