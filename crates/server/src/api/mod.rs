//! The HTTP API. Every route is registered through [`OpenApiRouter`], so the
//! OpenAPI schema (`just gen`) always matches the routes that exist.

use std::sync::Arc;

use sqlx::PgPool;
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::Auth;
use crate::settings::Settings;

mod admin;
mod auth;
pub mod error;
mod health;

#[cfg(test)]
mod auth_tests;
#[cfg(test)]
mod permission_tests;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub settings: Settings,
    pub auth: Arc<Auth>,
}

#[cfg(test)]
impl AppState {
    pub fn for_tests(db: PgPool) -> Self {
        Self {
            settings: Settings::new(db.clone(), crate::settings::cipher::test_cipher()),
            auth: Arc::new(Auth::new(
                crate::auth::password::for_tests(),
                crate::auth::client_ip::TrustedProxies::default(),
            )),
            db,
        }
    }
}

#[derive(OpenApi)]
#[openapi(info(
    title = "Leafshutter API",
    description = "API of a Leafshutter instance. Versioned routes live under /api/v1.\n\n\
        State-changing requests need an `X-CSRF-Token` header with the token from \
        `GET /api/v1/auth/session`.",
    license(name = "AGPL-3.0-only", identifier = "AGPL-3.0-only")
))]
struct ApiDoc;

fn api_router() -> OpenApiRouter<AppState> {
    // Health routes stay unversioned for Compose health checks and monitoring.
    // Everything else lives under /api/v1.
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(health::health))
        .routes(routes!(health::ready))
        .routes(routes!(auth::current_session))
        .routes(routes!(auth::sign_in))
        .routes(routes!(auth::sign_out))
        .routes(routes!(auth::list_sessions))
        .routes(routes!(auth::end_session))
        .routes(routes!(auth::end_other_sessions))
        .routes(routes!(auth::change_password))
        .routes(routes!(admin::failed_jobs))
        .routes(routes!(admin::retry_job))
        .routes(routes!(admin::discard_job))
        .routes(routes!(admin::list_settings))
        .routes(routes!(admin::set_setting, admin::reset_setting))
}

pub fn router(state: AppState) -> axum::Router {
    let (router, _) = api_router().split_for_parts();
    router
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::require_csrf,
        ))
        .with_state(state)
}

/// The OpenAPI document describing every route.
pub fn openapi() -> utoipa::openapi::OpenApi {
    let (_, mut doc) = api_router().split_for_parts();
    doc.info.version = leafshutter_core::VERSION.to_owned();
    doc
}
