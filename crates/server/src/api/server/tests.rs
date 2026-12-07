//! The Server section: from a running worker, or from the settings.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::api::AppState;
use crate::api::album_tests::User;
use crate::worker_limits::{Fixed, effective, report};

#[sqlx::test(migrations = "../../migrations")]
async fn admins_see_what_the_running_worker_uses(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut chief = User::new(&state, "chief", "admin").await;

    // No worker yet: the settings and defaults.
    let reply = chief.get("/api/v1/admin/server").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["from_worker"], false);
    assert_eq!(
        reply.body["limits"]["concurrency"]["process_media"]["value"],
        2
    );
    assert_eq!(
        reply.body["limits"]["tool_timeout_seconds"]["env"],
        serde_json::Value::Null
    );

    // A worker whose environment fixes the tool timeout.
    let fixed = Fixed {
        timeout_seconds: Some(45),
        ..Fixed::default()
    };
    let used = effective(&state.settings, &fixed, &[("process_media", 2)])
        .await
        .unwrap();
    report(&db, "host-7", &used).await.unwrap();
    let reply = chief.get("/api/v1/admin/server").await;
    assert_eq!(reply.body["from_worker"], true);
    assert_eq!(reply.body["workers"][0]["id"], "host-7");
    assert_eq!(reply.body["workers"][0]["running"], true);
    assert_eq!(reply.body["limits"]["tool_timeout_seconds"]["value"], 45);
    assert_eq!(
        reply.body["limits"]["tool_timeout_seconds"]["env"],
        "LEAFSHUTTER_TOOL_TIMEOUT"
    );

    // A worker that stopped reporting no longer counts.
    sqlx::query("UPDATE workers SET seen_at = now() - interval '10 minutes'")
        .execute(&db)
        .await
        .unwrap();
    let reply = chief.get("/api/v1/admin/server").await;
    assert_eq!(reply.body["from_worker"], false);
    assert_eq!(reply.body["workers"][0]["running"], false);
}

// The check for new releases (#105).

async fn status(user: &mut User) -> serde_json::Value {
    let reply = user.get("/api/v1/admin/updates").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.body
}

#[sqlx::test(migrations = "../../migrations")]
async fn reports_a_newer_release_only_while_the_check_is_on(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let current = leafshutter_core::releases::Version::parse(leafshutter_core::VERSION)
        .expect("the crate version is a version");
    let newer = format!("v{}.{}.{}", current.major, current.minor + 1, 0);
    let between = format!("v{}.{}.{}", current.major, current.minor, current.patch + 1);
    sqlx::query(
        "INSERT INTO update_check (releases, checked_at, attempted_at) VALUES ($1, now(), now())",
    )
    .bind(json!([
        { "version": newer, "url": "https://example.org/newer", "security": false },
        { "version": between, "url": "https://example.org/between", "security": true },
    ]))
    .execute(&db)
    .await
    .unwrap();

    let off = status(&mut owner).await;
    assert_eq!(off["enabled"], false);
    assert_eq!(off["available"], serde_json::Value::Null);

    let reply = owner
        .call(
            Method::PUT,
            "/api/v1/admin/settings/updates.check",
            Some(json!({ "value": true })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    let on = status(&mut owner).await;
    assert_eq!(on["enabled"], true);
    assert_eq!(on["available"]["version"], newer.trim_start_matches('v'));
    assert_eq!(on["available"]["url"], "https://example.org/newer");
    assert_eq!(on["available"]["security"], true, "a skipped security fix");
    assert_eq!(
        on["source"],
        "https://api.github.com/repos/Feleuxens/leafshutter/releases"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_admins_see_it(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    assert_eq!(
        anna.get("/api/v1/admin/updates").await.status,
        StatusCode::FORBIDDEN
    );
}
