use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

use super::AppState;

/// Upper bound for the readiness check, so a hanging database doesn't hang
/// health monitoring as well.
const READY_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Serialize, ToSchema)]
pub struct Health {
    pub status: HealthStatus,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HealthStatus {
    Ok,
}

#[derive(Serialize, ToSchema)]
pub struct Readiness {
    pub status: ReadinessStatus,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReadinessStatus {
    Ready,
    Unavailable,
}

/// The process is alive. Never touches the database.
#[utoipa::path(
    get,
    path = "/api/health",
    tag = "health",
    responses((status = OK, description = "The server process is running", body = Health))
)]
pub async fn health() -> Json<Health> {
    Json(Health {
        status: HealthStatus::Ok,
    })
}

/// The server can handle requests: the database answers.
#[utoipa::path(
    get,
    path = "/api/ready",
    tag = "health",
    responses(
        (status = OK, description = "The database answers", body = Readiness),
        (status = SERVICE_UNAVAILABLE, description = "The database is unreachable", body = Readiness),
    )
)]
pub async fn ready(State(state): State<AppState>) -> (StatusCode, Json<Readiness>) {
    let check = tokio::time::timeout(READY_TIMEOUT, sqlx::query("SELECT 1").execute(&state.db));
    let status = match check.await {
        Ok(Ok(_)) => {
            return (
                StatusCode::OK,
                Json(Readiness {
                    status: ReadinessStatus::Ready,
                }),
            );
        }
        Ok(Err(error)) => {
            tracing::warn!(%error, "database not reachable");
            ReadinessStatus::Unavailable
        }
        Err(_) => {
            tracing::warn!("database did not answer within {READY_TIMEOUT:?}");
            ReadinessStatus::Unavailable
        }
    };
    (StatusCode::SERVICE_UNAVAILABLE, Json(Readiness { status }))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use sqlx::PgPool;
    use tower::ServiceExt;

    use super::super::{AppState, router};
    use super::*;

    /// A pool pointing at a port where nothing listens.
    fn unreachable_db() -> PgPool {
        crate::db::lazy_pool("postgres://leafshutter@127.0.0.1:1/leafshutter").unwrap()
    }

    async fn get(path: &str) -> (StatusCode, String) {
        get_with(unreachable_db(), path).await
    }

    async fn get_with(db: PgPool, path: &str) -> (StatusCode, String) {
        let app = router(AppState::for_tests(db));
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

    #[sqlx::test(migrations = "../../migrations")]
    async fn ready_succeeds_with_database(db: PgPool) {
        assert_eq!(
            get_with(db, "/api/ready").await,
            (StatusCode::OK, r#"{"status":"ready"}"#.into())
        );
    }
}
