use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use sqlx::PgPool;

/// Upper bound for the readiness check, so a hanging database doesn't hang
/// health monitoring as well.
const READY_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
}

pub fn router(state: AppState) -> Router {
    // Health routes stay unversioned for Compose health checks and monitoring.
    // Versioned routes go under /api/v1.
    Router::new()
        .route("/api/health", get(health))
        .route("/api/ready", get(ready))
        .with_state(state)
}

#[derive(Serialize)]
struct Status {
    status: &'static str,
}

/// The process is alive. Never touches the database.
async fn health() -> Json<Status> {
    Json(Status { status: "ok" })
}

/// The server can handle requests: the database answers.
async fn ready(State(state): State<AppState>) -> (StatusCode, Json<Status>) {
    let check = tokio::time::timeout(READY_TIMEOUT, sqlx::query("SELECT 1").execute(&state.db));
    match check.await {
        Ok(Ok(_)) => (StatusCode::OK, Json(Status { status: "ready" })),
        Ok(Err(error)) => {
            tracing::warn!(%error, "database not reachable");
            not_ready()
        }
        Err(_) => {
            tracing::warn!("database did not answer within {READY_TIMEOUT:?}");
            not_ready()
        }
    }
}

fn not_ready() -> (StatusCode, Json<Status>) {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(Status {
            status: "unavailable",
        }),
    )
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;

    /// A pool pointing at a port where nothing listens.
    fn unreachable_db() -> PgPool {
        crate::db::lazy_pool("postgres://leafshutter@127.0.0.1:1/leafshutter").unwrap()
    }

    async fn get(path: &str) -> (StatusCode, String) {
        let app = router(AppState {
            db: unreachable_db(),
        });
        let response = app
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn health_answers_without_database() {
        assert_eq!(
            get("/api/health").await,
            (StatusCode::OK, r#"{"status":"ok"}"#.into())
        );
    }

    #[tokio::test]
    async fn ready_fails_without_database() {
        assert_eq!(
            get("/api/ready").await,
            (
                StatusCode::SERVICE_UNAVAILABLE,
                r#"{"status":"unavailable"}"#.into()
            )
        );
    }
}
