//! Maintenance mode (#106).

use axum::http::{Method, StatusCode, header};
use serde_json::json;
use sqlx::PgPool;

use crate::api::AppState;
use crate::api::album_tests::{User, set_visibility};
use crate::api::auth_tests::{Browser, PASSWORD, create_user};
use crate::settings::MAINTENANCE;

async fn switch(state: &AppState, on: bool) {
    crate::settings::store(&state.db, &MAINTENANCE, &on, None)
        .await
        .unwrap();
    state.maintenance.forget();
}

#[sqlx::test(migrations = "../../migrations")]
async fn visitors_get_503_with_retry_after(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Stadtlauf").await;
    set_visibility(&db, &album, "public").await;
    let mut visitor = Browser::new(state.clone());
    let path = format!("/api/v1/albums/{album}");
    assert_eq!(visitor.get(&path).await.status, StatusCode::OK);

    switch(&state, true).await;
    for path in [
        path.as_str(),
        "/api/v1/albums",
        "/api/v1/search?q=lauf",
        "/api/v1/feeds/albums",
        "/media/AAAAAAAAAAAAAAAAAAAAAA/1-1/800.jpeg",
    ] {
        let reply = visitor.get(path).await;
        assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
        assert_eq!(reply.body["error"], "maintenance", "{path}");
        assert_eq!(
            reply.headers[header::RETRY_AFTER],
            crate::maintenance::RETRY_AFTER_SECONDS.to_string(),
            "{path}"
        );
    }

    switch(&state, false).await;
    assert_eq!(visitor.get(&path).await.status, StatusCode::OK);
}

#[sqlx::test(migrations = "../../migrations")]
async fn sign_in_health_and_the_site_stay_open(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    create_user(&state, "anna", "editor").await;
    switch(&state, true).await;
    let mut visitor = Browser::new(state.clone());

    assert_eq!(visitor.get("/api/health").await.status, StatusCode::OK);
    let site = visitor.get("/api/v1/site").await;
    assert_eq!(site.status, StatusCode::OK);
    assert_eq!(site.body["maintenance"], true);
    assert_eq!(
        visitor.get("/api/v1/auth/session").await.status,
        StatusCode::OK
    );
    let signed_in = visitor.sign_in("anna", PASSWORD).await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.body);
}

#[sqlx::test(migrations = "../../migrations")]
async fn signed_in_users_keep_working(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut vera = User::new(&state, "vera", "viewer").await;
    switch(&state, true).await;

    let album = anna.album("Draft").await;
    let reply = anna.get(&format!("/api/v1/albums/{album}")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        vera.get("/api/v1/shared-albums").await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_admin_switch_applies_at_once(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let mut visitor = Browser::new(state.clone());
    // The value is cached for a few seconds; the visitor reads it first.
    assert_eq!(visitor.get("/api/v1/albums").await.status, StatusCode::OK);

    let reply = owner
        .call(
            Method::PUT,
            "/api/v1/admin/settings/site.maintenance",
            Some(json!({ "value": true })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    assert_eq!(
        visitor.get("/api/v1/albums").await.status,
        StatusCode::SERVICE_UNAVAILABLE
    );
}
