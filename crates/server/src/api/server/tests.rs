//! The Server section: from a running worker, or from the settings.

use std::collections::BTreeMap;

use axum::http::StatusCode;
use sqlx::PgPool;

use crate::api::AppState;
use crate::api::album_tests::User;
use crate::worker_limits::{Fixed, effective, report};

#[sqlx::test(migrations = "../../migrations")]
async fn admins_see_what_the_running_worker_uses(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut chief = User::new(&state, "chief", "admin").await;
    let mut anna = User::new(&state, "anna", "editor").await;
    assert_eq!(
        anna.get("/api/v1/admin/server").await.status,
        StatusCode::FORBIDDEN
    );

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
    let defaults = BTreeMap::from([("process_media", 2)]);
    let used = effective(&state.settings, &fixed, &defaults).await.unwrap();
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
