//! Site-wide defaults for album settings: albums follow them unless they
//! choose for themselves, and go back to them with `null`.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use super::AppState;
use super::album_tests::{User, add_item, set_visibility};
use crate::settings::{ARCHIVE_VIDEOS_DEFAULT, DOWNLOADS_DEFAULT, SORT_ORDER_DEFAULT};

/// The SQL functions fall back to the same defaults as the settings, so an
/// instance without a stored setting behaves the same in SQL and in code.
#[sqlx::test(migrations = "../../migrations")]
async fn sql_and_code_agree_on_the_defaults(db: PgPool) {
    let (downloads, videos, order): (String, bool, String) = sqlx::query_as(
        "SELECT album_downloads(NULL), album_archive_videos(NULL), album_sort_order(NULL)",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(downloads, (DOWNLOADS_DEFAULT.default)());
    assert_eq!(videos, (ARCHIVE_VIDEOS_DEFAULT.default)());
    assert_eq!(order, (SORT_ORDER_DEFAULT.default)());
}

#[sqlx::test(migrations = "../../migrations")]
async fn albums_follow_the_site_unless_they_choose(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Race").await;
    let own = anna.album("Own").await;
    for a in [&album, &own] {
        set_visibility(&db, a, "public").await;
        add_item(&db, a, "image", None).await;
    }
    let path = |a: &str| format!("/api/v1/albums/{a}");

    // New albums follow the site.
    let reply = anna.get(&path(&album)).await;
    assert_eq!(reply.body["downloads"], "off");
    assert!(reply.body["downloads_own"].is_null());
    assert_eq!(reply.body["defaults"]["downloads"], "off");

    // One album chooses for itself.
    let reply = anna
        .call(
            Method::PATCH,
            &path(&own),
            Some(json!({ "downloads": "off", "sort_order": "capture_desc", "archive_videos": false })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["downloads_own"], "off");

    // The site's defaults change: albums that follow them change with them.
    state
        .settings
        .set(&DOWNLOADS_DEFAULT, &"full".to_owned(), None)
        .await
        .unwrap();
    state
        .settings
        .set(&SORT_ORDER_DEFAULT, &"manual".to_owned(), None)
        .await
        .unwrap();
    state
        .settings
        .set(&ARCHIVE_VIDEOS_DEFAULT, &false, None)
        .await
        .unwrap();
    let following = anna.get(&path(&album)).await.body;
    assert_eq!(following["downloads"], "full");
    assert_eq!(following["sort_order"], "manual");
    assert_eq!(following["archive_videos"], false);
    assert_eq!(following["defaults"]["sort_order"], "manual");
    let choosing = anna.get(&path(&own)).await.body;
    assert_eq!(choosing["downloads"], "off");
    assert_eq!(choosing["sort_order"], "capture_desc");

    // What visitors get follows too: the archive route answers where the
    // site default allows downloads, and not where the album says off.
    let mut visitor = super::auth_tests::Browser::new(state.clone());
    assert_eq!(
        visitor
            .get(&format!("{}/archive", path(&album)))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        visitor.get(&format!("{}/archive", path(&own))).await.status,
        StatusCode::NOT_FOUND
    );
    // Visitors don't see the album's own choices or the defaults.
    let public = visitor.get(&path(&album)).await.body;
    assert!(public["downloads_own"].is_null() && public["defaults"].is_null());

    // `null` goes back to the site's default.
    let reply = anna
        .call(
            Method::PATCH,
            &path(&own),
            Some(json!({ "downloads": null, "sort_order": null, "archive_videos": null })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["downloads"], "full");
    assert_eq!(reply.body["sort_order"], "manual");
    assert!(reply.body["sort_order_own"].is_null());
    // Leaving a field out keeps it.
    let reply = anna
        .call(
            Method::PATCH,
            &path(&own),
            Some(json!({ "downloads": "web" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = anna
        .call(
            Method::PATCH,
            &path(&own),
            Some(json!({ "title": "Renamed" })),
        )
        .await;
    assert_eq!(reply.body["downloads_own"], "web");
}
