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
mod archives;
mod auth;
mod categories;
mod check;
mod counts;
mod email;
pub mod error;
mod exports;
mod feeds;
mod health;
mod imports;
pub(crate) mod media;
pub(crate) mod metadata;
mod overview;
mod pages;
mod photos;
mod profile;
mod regenerate;
mod removals;
mod request_id;
mod search;
mod second_factor;
mod server;
mod shares;
mod site;
pub(crate) mod tags;
mod tokens;
mod unfiled;
mod uploads;
mod users;

#[cfg(test)]
mod album_defaults_tests;
#[cfg(test)]
pub(crate) mod album_media_tests;
#[cfg(test)]
pub(crate) mod album_tests;
#[cfg(test)]
pub(crate) mod auth_tests;
#[cfg(test)]
mod capture_shift_tests;
#[cfg(test)]
mod category_tests;
#[cfg(test)]
mod import_tests;
#[cfg(test)]
mod media_edit_tests;
#[cfg(test)]
mod metadata_tests;
#[cfg(test)]
mod old_link_tests;
#[cfg(test)]
mod original_tests;
#[cfg(test)]
mod page_tests;
#[cfg(test)]
mod password_tests;
#[cfg(test)]
mod permission_tests;
#[cfg(test)]
mod redirect_tests;
#[cfg(test)]
mod regenerate_tests;
#[cfg(test)]
mod removal_tests;
#[cfg(test)]
mod second_factor_tests;
#[cfg(test)]
mod share_tests;
#[cfg(test)]
pub(crate) mod token_tests;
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
    /// Views, downloads and shares not yet written.
    pub counters: Arc<crate::counters::Counters>,
    /// Whether maintenance mode is on, as last read.
    pub maintenance: Arc<crate::maintenance::Cache>,
    /// How long a download request waits for its file before answering
    /// "not ready yet"; zero in tests, which run no worker.
    pub download_wait: std::time::Duration,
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
            counters: Arc::default(),
            maintenance: Arc::default(),
            download_wait: photos::DOWNLOAD_WAIT,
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
        .without_download_wait()
    }

    fn without_download_wait(mut self) -> Self {
        self.download_wait = std::time::Duration::ZERO;
        self
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Leafshutter API",
        description = "API of a Leafshutter instance. Versioned routes live under /api/v1.\n\n\
            Browsers sign in and send the session cookie; their state-changing requests \
            need an `X-CSRF-Token` header with the token from `GET /api/v1/auth/session`.\n\n\
            Integrations send an API token instead: `Authorization: Bearer lsh_…`, made \
            under Settings → Profile. Requests with a token need no CSRF token. Each route \
            lists the scopes it accepts under the `token` security scheme; routes that list \
            none don't accept tokens. A token never has more rights than its user.",
        license(name = "AGPL-3.0-only", identifier = "AGPL-3.0-only")
    ),
    modifiers(&SecuritySchemes)
)]
struct ApiDoc;

/// The two ways to call the API: a browser's session, or an API token.
struct SecuritySchemes;

impl utoipa::Modify for SecuritySchemes {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{
            ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme,
        };
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "session",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::with_description(
                crate::auth::SESSION_COOKIE,
                "The session cookie set by signing in.",
            ))),
        );
        components.add_security_scheme(
            "token",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .description(Some(
                        "An API token (`lsh_…`). The scopes listed per route are those it accepts.",
                    ))
                    .build(),
            ),
        );
    }
}

/// The scopes with which a route accepts API tokens, from its OpenAPI
/// description: `security(("token" = ["albums:read"]))`. Empty: no tokens.
/// `path` is the route as registered, such as `/api/v1/albums/{id}`.
pub fn token_scopes(
    method: &axum::http::Method,
    path: &str,
) -> Vec<leafshutter_core::tokens::Scope> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    type Scopes = HashMap<(String, String), Vec<leafshutter_core::tokens::Scope>>;
    static SCOPES: OnceLock<Scopes> = OnceLock::new();
    let scopes = SCOPES.get_or_init(|| {
        // The security requirements' fields are private; their JSON isn't.
        let doc = serde_json::to_value(openapi()).unwrap_or_default();
        let mut map = Scopes::new();
        for (path, item) in doc["paths"].as_object().into_iter().flatten() {
            for (method, operation) in item.as_object().into_iter().flatten() {
                let accepted = operation["security"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|requirement| requirement["token"].as_array())
                    .flatten()
                    .filter_map(|scope| scope.as_str()?.parse().ok())
                    .collect();
                map.insert((method.to_uppercase(), path.clone()), accepted);
            }
        }
        map
    });
    scopes
        .get(&(method.as_str().to_owned(), path.to_owned()))
        .cloned()
        .unwrap_or_default()
}

fn api_router() -> OpenApiRouter<AppState> {
    // Health routes stay unversioned for Compose health checks and monitoring.
    // Everything else lives under /api/v1.
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(health::health))
        .routes(routes!(health::ready))
        .routes(routes!(auth::current_session))
        .routes(routes!(auth::sign_in))
        .routes(routes!(second_factor::sign_in_with_code))
        .routes(routes!(second_factor::start_passkey_sign_in))
        .routes(routes!(second_factor::sign_in_with_passkey))
        .routes(routes!(second_factor::second_factors))
        .routes(routes!(second_factor::start_totp))
        .routes(routes!(
            second_factor::confirm_totp,
            second_factor::remove_totp
        ))
        .routes(routes!(second_factor::start_passkey))
        .routes(routes!(second_factor::finish_passkey))
        .routes(routes!(second_factor::remove_passkey))
        .routes(routes!(second_factor::renew_recovery_codes))
        .routes(routes!(second_factor::reauthenticate))
        .routes(routes!(second_factor::start_passkey_reauthentication))
        .routes(routes!(second_factor::reauthenticate_with_passkey))
        .routes(routes!(auth::sign_out))
        .routes(routes!(auth::list_sessions))
        .routes(routes!(auth::end_session))
        .routes(routes!(auth::end_other_sessions))
        .routes(routes!(auth::change_password))
        .routes(routes!(tokens::list_tokens, tokens::create_token))
        .routes(routes!(tokens::revoke_token))
        .routes(routes!(overview::overview))
        .routes(routes!(counts::statistics))
        .routes(routes!(email::email_status))
        .routes(routes!(server::server_info))
        .routes(routes!(server::update_status))
        .routes(routes!(server::start_encoder_test))
        .routes(routes!(server::encoder_test))
        .routes(routes!(email::send_test))
        .routes(routes!(email::reset_by_email, email::forgot_password))
        .routes(routes!(removals::create_request))
        .routes(routes!(removals::list_requests))
        .routes(routes!(removals::act_on_request))
        .routes(routes!(admin::failed_jobs))
        .routes(routes!(admin::retry_job))
        .routes(routes!(admin::discard_job))
        .routes(routes!(
            regenerate::list_regenerations,
            regenerate::start_regeneration
        ))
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
        .routes(routes!(albums::set_password))
        .routes(routes!(albums::unlock_album))
        .routes(routes!(albums::renew_link))
        .routes(routes!(archives::archive_status, archives::request_archive))
        .routes(routes!(archives::download_archive))
        .routes(routes!(shares::list_shares))
        .routes(routes!(shares::set_share, shares::remove_share))
        .routes(routes!(shares::shared_with_me))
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
        .routes(routes!(pages::get_page))
        .routes(routes!(pages::list_pages, pages::create_page))
        .routes(routes!(pages::update_page, pages::delete_page))
        .routes(routes!(search::search))
        .routes(routes!(check::challenge, check::solve))
        .routes(routes!(tags::get_tag))
        .routes(routes!(tags::list_tag_media))
        .routes(routes!(tags::list_managed_tags))
        .routes(routes!(tags::update_tag, tags::delete_tag))
        .routes(routes!(tags::merge_tag))
        .routes(routes!(imports::get_import))
        .routes(routes!(imports::check_import))
        .routes(routes!(imports::start_import))
        .routes(routes!(imports::pause_import))
        .routes(routes!(imports::resume_import))
        .routes(routes!(imports::stop_import))
        .routes(routes!(uploads::upload_result))
        .routes(routes!(uploads::upload_defaults))
        .routes(routes!(uploads::check_duplicates))
        .routes(routes!(media::delete_item, media::edit_item))
        .routes(routes!(media::edit_batch))
        .routes(routes!(media::set_poster))
        .routes(routes!(media::download_original))
        .routes(routes!(media::restore_item))
        .routes(routes!(media::list_trash))
        .routes(routes!(unfiled::list_unfiled))
        .routes(routes!(albums::list_cameras))
        .routes(routes!(profile::own_profile, profile::change_profile))
        .routes(routes!(profile::upload_avatar, profile::remove_avatar))
        .routes(routes!(profile::public_profile))
        .routes(routes!(exports::own_exports, exports::request_own_export))
        .routes(routes!(exports::user_exports, exports::request_user_export))
        .routes(routes!(exports::download_export))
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
        .routes(routes!(counts::report_event))
        .routes(routes!(counts::album_counts))
        .routes(routes!(counts::managed_album_counts))
        .routes(routes!(counts::report_page_view))
        .routes(routes!(photos::get_photo))
        .routes(routes!(photos::request_download))
        .routes(routes!(site::site_info))
        .routes(routes!(site::sitemap))
        .routes(routes!(feeds::album_feed))
        .routes(routes!(site::branding_status))
        .routes(routes!(site::upload_branding, site::remove_branding))
        .routes(routes!(site::upload_font))
        .routes(routes!(site::delete_font))
}

pub fn router(state: AppState) -> axum::Router {
    let (router, _) = api_router().split_for_parts();
    router
        // API tokens need a scope the route accepts. Only for the API
        // routes: media files check tokens like sessions, as reading.
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::require_token_scope,
        ))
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
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::maintenance::gate,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::limits::limit_api,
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
