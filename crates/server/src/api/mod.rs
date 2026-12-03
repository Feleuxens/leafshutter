//! The HTTP API. Every route is registered through [`OpenApiRouter`], so the
//! OpenAPI schema (`just gen`) always matches the routes that exist.

use sqlx::PgPool;
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

mod health;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    #[expect(dead_code, reason = "admin routes arrive with roles (#16)")]
    pub settings: crate::settings::Settings,
}

#[cfg(test)]
impl AppState {
    pub fn for_tests(db: PgPool) -> Self {
        Self {
            settings: crate::settings::Settings::new(
                db.clone(),
                crate::settings::cipher::test_cipher(),
            ),
            db,
        }
    }
}

#[derive(OpenApi)]
#[openapi(info(
    title = "Leafshutter API",
    description = "API of a Leafshutter instance. Versioned routes live under /api/v1.",
    license(name = "AGPL-3.0-only", identifier = "AGPL-3.0-only")
))]
struct ApiDoc;

fn api_router() -> OpenApiRouter<AppState> {
    // Health routes stay unversioned for Compose health checks and monitoring.
    // Versioned routes are nested under /api/v1.
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(health::health))
        .routes(routes!(health::ready))
}

pub fn router(state: AppState) -> axum::Router {
    let (router, _) = api_router().split_for_parts();
    router.with_state(state)
}

/// The OpenAPI document describing every route.
pub fn openapi() -> utoipa::openapi::OpenApi {
    let (_, mut doc) = api_router().split_for_parts();
    doc.info.version = leafshutter_core::VERSION.to_owned();
    doc
}
