//! The HTTP API. Every route is registered through [`OpenApiRouter`], so the
//! OpenAPI schema (`just gen`) always matches the routes that exist.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sqlx::PgPool;
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::auth::Auth;
use crate::settings::Settings;

mod admin;
pub(crate) mod albums;
mod auth;
mod categories;
mod check;
mod email;
pub mod error;
mod health;
mod imports;
mod media;
pub(crate) mod metadata;
mod overview;
mod photos;
mod profile;
mod request_id;
mod server;
mod search;
mod site;
mod uploads;
mod users;
pub(crate) mod tags;

#[cfg(test)]
pub(crate) mod album_media_tests;
#[cfg(test)]
pub(crate) mod album_tests;
#[cfg(test)]
pub(crate) mod auth_tests;
#[cfg(test)]
mod category_tests;
#[cfg(test)]
mod import_tests;
#[cfg(test)]
mod metadata_tests;
#[cfg(test)]
mod old_link_tests;
#[cfg(test)]
mod permission_tests;
#[cfg(test)]
mod redirect_tests;
#[cfg(test)]
mod trash_tests;
#[cfg(test)]
mod visibility_tests;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub settings: Settings,
    pub auth: Arc<Auth>,
    pub uploads: Arc<crate::uploads::UploadConfig>,
    pub storage: Arc<crate::storage::Storage>,
    /// `LEAFSHUTTER_PUBLIC_URL`, without a trailing slash: where links in
    /// emails lead. Email needs it.
    pub public_url: Option<Arc<str>>,
    /// Set once an owner exists; it never goes back.
    pub owner_known: Arc<AtomicBool>,
    /// Recently looked-up HLS sets and access decisions.
    pub hls: Arc<crate::media::hls::Cache>,
    /// Request counters per client address.
    pub limits: Arc<crate::limits::RequestLimits>,
    /// Bot-check challenges already used.
    pub checks: Arc<crate::check::Checks>,
    /// Search engine crawler addresses.
    pub crawlers: Arc<crate::crawlers::Crawlers>,
}

impl AppState {
    pub fn new(
        db: PgPool,
        settings: Settings,
        auth: Auth,
        uploads: crate::uploads::UploadConfig,
        storage: crate::storage::Storage,
        public_url: Option<String>,
    ) -> Self {
        Self {
            db,
            settings,
            auth: Arc::new(auth),
            uploads: Arc::new(uploads),
            storage: Arc::new(storage),
            public_url: public_url.map(Arc::from),
            owner_known: Arc::new(AtomicBool::new(false)),
            hls: Arc::default(),
            limits: Arc::default(),
            checks: Arc::default(),
            crawlers: Arc::default(),
        }
    }

    /// The instance's HDR delivery setting (photos can turn HDR off too).
    pub async fn hdr_delivery(&self) -> Result<bool, crate::settings::SettingsError> {
        self.settings.get(&crate::settings::HDR_DELIVERY).await
    }

    /// The metadata visitors see in albums without their own choice.
    pub async fn metadata_default(
        &self,
    ) -> Result<leafshutter_core::metadata::MetadataPolicy, crate::settings::SettingsError> {
        self.settings.get(&crate::settings::METADATA_SHOWN).await
    }

    /// Whether the instance still needs its owner account.
    pub async fn setup_required(&self) -> sqlx::Result<bool> {
        if self.owner_known.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let exists = crate::owner::owner_exists(&self.db).await?;
        if exists {
            self.owner_known.store(true, Ordering::Relaxed);
        }
        Ok(!exists)
    }
}

#[cfg(test)]
impl AppState {
    pub fn for_tests(db: PgPool) -> Self {
        Self::new(
            db.clone(),
            Settings::new(db, crate::settings::cipher::test_cipher()),
            Auth::new(
                crate::auth::password::for_tests(),
                crate::auth::client_ip::TrustedProxies::default(),
            ),
            crate::uploads::UploadConfig {
                dir: std::env::temp_dir().join("leafshutter-test-uploads"),
                hook_secret: Some("test-hook-secret".into()),
            },
            crate::storage::Storage {
                root: std::env::temp_dir().join("leafshutter-test-media"),
            },
            None,
        )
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
        .routes(routes!(overview::overview))
        .routes(routes!(email::email_status))
        .routes(routes!(server::server_info))
        .routes(routes!(email::send_test))
        .routes(routes!(email::reset_by_email, email::forgot_password))
        .routes(routes!(admin::failed_jobs))
        .routes(routes!(admin::retry_job))
        .routes(routes!(admin::discard_job))
        .routes(routes!(admin::list_settings))
        .routes(routes!(admin::set_setting, admin::reset_setting))
        .routes(routes!(admin::hand_over_ownership))
        .routes(routes!(albums::create_album, albums::list_public_albums))
        .routes(routes!(
            albums::get_album,
            albums::update_album,
            albums::trash_album
        ))
        .routes(routes!(albums::move_album))
        .routes(routes!(albums::restore_album))
        .routes(routes!(albums::set_visibility))
        .routes(routes!(albums::renew_link))
        .routes(routes!(albums::resolve))
        .routes(routes!(albums::resolve_old_link))
        .routes(routes!(
            admin::list_redirects,
            admin::add_redirect,
            admin::delete_redirect
        ))
        .routes(routes!(categories::list_categories))
        .routes(routes!(categories::get_category))
        .routes(routes!(categories::list_category_media))
        .routes(routes!(
            categories::list_managed_categories,
            categories::create_category
        ))
        .routes(routes!(
            categories::update_category,
            categories::delete_category
        ))
        .routes(routes!(categories::order_categories))
        .routes(routes!(imports::get_import))
        .routes(routes!(imports::check_import))
        .routes(routes!(imports::start_import))
        .routes(routes!(imports::pause_import))
        .routes(routes!(imports::resume_import))
        .routes(routes!(imports::stop_import))
        .routes(routes!(uploads::upload_result))
        .routes(routes!(uploads::upload_defaults))
        .routes(routes!(media::delete_item))
        .routes(routes!(search::search))
        .routes(routes!(check::challenge, check::solve))
        .routes(routes!(tags::get_tag))
        .routes(routes!(tags::list_tag_media))
        .routes(routes!(tags::list_managed_tags))
        .routes(routes!(tags::update_tag, tags::delete_tag))
        .routes(routes!(tags::merge_tag))
        .routes(routes!(media::edit_batch))
        .routes(routes!(media::set_poster))
        .routes(routes!(media::restore_item))
        .routes(routes!(media::list_trash))
        .routes(routes!(profile::own_profile, profile::change_profile))
        .routes(routes!(profile::upload_avatar, profile::remove_avatar))
        .routes(routes!(profile::public_profile))
        .routes(routes!(users::list_users))
        .routes(routes!(users::change_user))
        .routes(routes!(users::reset_link))
        .routes(routes!(users::list_invites, users::create_invite))
        .routes(routes!(users::revoke_invite))
        .routes(routes!(users::invite_state, users::accept_invite))
        .routes(routes!(users::reset_state, users::use_reset))
        .routes(routes!(media::restore_batch))
        .routes(routes!(media::delete_batch))
        .routes(routes!(media::empty_trash))
        .routes(routes!(albums::list_managed_albums))
        .routes(routes!(albums::move_media))
        .routes(routes!(albums::list_album_media))
        .routes(routes!(photos::get_photo))
        .routes(routes!(photos::request_download))
        .routes(routes!(site::site_info))
        .routes(routes!(site::branding_status))
        .routes(routes!(site::sitemap))
        .routes(routes!(site::upload_branding, site::remove_branding))
        .routes(routes!(site::upload_font))
        .routes(routes!(site::delete_font))
}

pub fn router(state: AppState) -> axum::Router {
    let (router, _) = api_router().split_for_parts();
    router
        // tusd's hook: authenticated by a shared secret, not part of the API.
        .route(
            "/api/internal/tusd",
            axum::routing::post(crate::uploads::hook),
        )
        // Uploaded fonts, public.
        .route(
            "/media/site/fonts/{file}",
            axum::routing::get(site::serve_font),
        )
        // The site's logo and icons, public.
        .route(
            "/media/site/{file}",
            axum::routing::get(crate::branding::serve),
        )
        // Avatars, public by their random path.
        .route(
            "/media/avatars/{dir}/{file}",
            axum::routing::get(crate::avatars::serve),
        )
        // A video's HLS playlists and segments, access-checked like images.
        .route(
            "/media/{key}/{version}/hls/{*name}",
            axum::routing::get(crate::media::hls::serve),
        )
        // Downloads: access-checked like derivatives, sent as attachments.
        .route(
            "/media/{key}/{version}/download/{kind}",
            axum::routing::get(crate::media::serve::serve_download),
        )
        // Media files: access-checked derivatives, not part of the JSON API.
        .route(
            "/media/{key}/{version}/{file}",
            axum::routing::get(crate::media::serve::serve),
        )
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::require_csrf,
        ))
        .layer(axum::middleware::from_fn(request_id::request_id))
        .with_state(state)
}

/// The OpenAPI document describing every route.
pub fn openapi() -> utoipa::openapi::OpenApi {
    let (_, mut doc) = api_router().split_for_parts();
    doc.info.version = leafshutter_core::VERSION.to_owned();
    doc
}
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::limits::limit_api,
        ))
