//! Sign-in, sessions and CSRF protection.
//!
//! - Sessions are a `__Host-ls_session` cookie (HttpOnly, Secure,
//!   SameSite=Lax) holding a random token; the database holds its hash.
//! - Every state-changing request (`POST`, `PUT`, `PATCH`, `DELETE`) needs an
//!   `X-CSRF-Token` header. Signed-in users send their session's token.
//!   Before sign-in, the header must match the `__Host-ls_csrf` cookie.
//!   `GET /api/v1/auth/session` hands out the right token either way.
//! - Integrations send an API token instead (`Authorization: Bearer lsh_…`,
//!   see [`tokens`]). Such requests need no CSRF token: browsers never add
//!   that header on their own, so another site can't make one. The token
//!   alone decides who the request is, never a cookie next to it, and each
//!   route says which scopes it accepts ([`require_token_scope`]).

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};

use leafshutter_core::permissions::{Actor, Decision, InstanceAction, check_instance};

use crate::api::AppState;
use crate::api::error::ApiError;
use crate::settings::SESSION_IDLE_MINUTES;

pub mod client_ip;
pub mod password;
pub mod rate_limit;
pub mod session;
pub mod tokens;

use client_ip::TrustedProxies;
use password::Passwords;
use rate_limit::Window;
pub use session::SessionUser;

pub const SESSION_COOKIE: &str = "__Host-ls_session";
pub const CSRF_COOKIE: &str = "__Host-ls_csrf";
pub const CSRF_HEADER: &str = "x-csrf-token";

/// Sign-in attempts per client IP address.
pub const IP_ATTEMPTS: usize = 20;
/// Failed sign-in attempts per account (username or email as typed).
pub const ACCOUNT_FAILURES: usize = 5;
pub const LIMIT_PERIOD: Duration = Duration::from_secs(15 * 60);
/// "Forgot password" requests per client IP address, per [`LIMIT_PERIOD`].
pub const RESET_IP_REQUESTS: usize = 5;
/// "Forgot password" requests per typed address, per hour.
pub const RESET_ADDRESS_REQUESTS: usize = 3;

/// Everything sign-in needs besides the database.
#[derive(Debug)]
pub struct Auth {
    pub passwords: Passwords,
    pub proxies: TrustedProxies,
    pub ip_attempts: Window<IpAddr>,
    pub account_failures: Window<String>,
    pub reset_ip_requests: Window<IpAddr>,
    pub reset_address_requests: Window<String>,
}

impl Auth {
    pub fn new(passwords: Passwords, proxies: TrustedProxies) -> Self {
        Self {
            passwords,
            proxies,
            ip_attempts: Window::new(IP_ATTEMPTS, LIMIT_PERIOD),
            reset_ip_requests: Window::new(RESET_IP_REQUESTS, LIMIT_PERIOD),
            reset_address_requests: Window::new(
                RESET_ADDRESS_REQUESTS,
                Duration::from_secs(60 * 60),
            ),
            account_failures: Window::new(ACCOUNT_FAILURES, LIMIT_PERIOD),
        }
    }
}

/// A session cookie with the required attributes.
pub fn session_cookie(token: String, lifetime_days: u32) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(true)
        .same_site(SameSite::Lax)
        .max_age(time::Duration::days(i64::from(lifetime_days)))
        .build()
}

/// The cookie that carries the CSRF token before sign-in.
pub fn csrf_cookie(token: String) -> Cookie<'static> {
    Cookie::build((CSRF_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(true)
        .same_site(SameSite::Strict)
        .build()
}

/// A cookie that tells the browser to delete the session cookie.
pub fn removal_cookie() -> Cookie<'static> {
    let mut cookie = session_cookie(String::new(), 0);
    cookie.make_removal();
    cookie
}

/// The session behind the request's cookie, if it is valid.
pub async fn session_from_jar(
    state: &AppState,
    jar: &CookieJar,
) -> Result<Option<SessionUser>, ApiError> {
    let Some(token) = jar.get(SESSION_COOKIE).map(Cookie::value) else {
        return Ok(None);
    };
    let idle = state.settings.get(&SESSION_IDLE_MINUTES).await?;
    Ok(session::lookup(&state.db, token, idle).await?)
}

/// The user behind a request's headers: its API token, or else its session
/// cookie. A token that doesn't work is an error, never a reason to try the
/// cookie, so a script learns at once that its token is wrong.
pub async fn user_from_headers(
    state: &AppState,
    headers: &axum::http::HeaderMap,
) -> Result<Option<SessionUser>, ApiError> {
    if let Some(token) = tokens::from_headers(headers) {
        return match tokens::lookup(&state.db, token).await? {
            Some(user) => Ok(Some(user)),
            None => Err(ApiError::Unauthorized),
        };
    }
    session_from_jar(state, &CookieJar::from_headers(headers)).await
}

/// The SHA-256 of the request's credential (API token or session cookie),
/// for caches that keep an access decision per session or token.
pub fn credential_hash(headers: &axum::http::HeaderMap) -> Option<Vec<u8>> {
    if let Some(token) = tokens::from_headers(headers) {
        return Some(session::hash_token(token));
    }
    let jar = CookieJar::from_headers(headers);
    jar.get(SESSION_COOKIE)
        .map(|c| session::hash_token(c.value()))
}

/// The user behind a request: the one [`require_token_scope`] found for a
/// token, else the headers' (see [`user_from_headers`]).
async fn request_user(parts: &Parts, state: &AppState) -> Result<Option<SessionUser>, ApiError> {
    if let Some(TokenUser(user)) = parts.extensions.get::<TokenUser>() {
        return Ok(Some(user.clone()));
    }
    user_from_headers(state, &parts.headers).await
}

/// The user of a token request whose scopes [`require_token_scope`] checked.
#[derive(Clone)]
struct TokenUser(SessionUser);

/// For API routes: requests with a token need a scope the route accepts,
/// as its OpenAPI description lists them (`security(("token" = [...]))`).
/// Routes that list none take no tokens. The token's user then goes on to
/// the usual permission checks, with their current role.
pub async fn require_token_scope(
    State(state): State<AppState>,
    matched: Option<axum::extract::MatchedPath>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(token) = tokens::from_headers(request.headers()) else {
        return next.run(request).await;
    };
    let user = match tokens::lookup(&state.db, token).await {
        Ok(Some(user)) => user,
        Ok(None) => return ApiError::Unauthorized.into_response(),
        Err(error) => return ApiError::from(error).into_response(),
    };
    let accepted = matched
        .map(|m| crate::api::token_scopes(request.method(), m.as_str()))
        .unwrap_or_default();
    let granted = user.token_scopes.as_deref().unwrap_or_default();
    if !leafshutter_core::tokens::allows(granted, &accepted) {
        return ApiError::TokenScope(accepted).into_response();
    }
    request.extensions_mut().insert(TokenUser(user));
    next.run(request).await
}

impl SessionUser {
    /// The user as the permission rules see them.
    pub fn actor(&self) -> Result<Actor<uuid::Uuid>, ApiError> {
        let role = self
            .role
            .parse()
            .map_err(|e: String| ApiError::Internal(anyhow::anyhow!(e)))?;
        Ok(Actor {
            id: self.user_id,
            role,
        })
    }

    /// Checks an instance action. Every route that needs a signed-in user
    /// calls this (or an album check) before touching a resource.
    pub fn permit(&self, action: InstanceAction) -> Result<(), ApiError> {
        match check_instance(Some(&self.actor()?), action) {
            Decision::Allow => Ok(()),
            denied => Err(denied.into()),
        }
    }
}

/// A signed-in user. Rejects the request with 401 otherwise.
pub struct CurrentUser(pub SessionUser);

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        request_user(parts, state)
            .await?
            .map(Self)
            .ok_or(ApiError::Unauthorized)
    }
}

/// The user, if one is signed in.
pub struct MaybeUser(pub Option<SessionUser>);

impl FromRequestParts<AppState> for MaybeUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(request_user(parts, state).await?))
    }
}

/// The client's IP address, honouring `X-Forwarded-For` from trusted proxies.
pub struct ClientIp(pub IpAddr);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        // The extractor also understands `MockConnectInfo` in tests.
        let ConnectInfo(peer) = ConnectInfo::<SocketAddr>::from_request_parts(parts, state)
            .await
            .map_err(|e| ApiError::Internal(anyhow::anyhow!("no connection info: {e}")))?;
        Ok(Self(state.auth.proxies.client_ip(peer, &parts.headers)))
    }
}

/// `POST /api/v1/albums/{id}/events` and `POST /api/v1/events`, which need no
/// CSRF token.
fn is_count_event(path: &str) -> bool {
    if path == "/api/v1/events" {
        return true;
    }
    path.strip_prefix("/api/v1/albums/")
        .and_then(|rest| rest.strip_suffix("/events"))
        .is_some_and(|id| !id.is_empty() && !id.contains('/'))
}

/// Rejects state-changing requests without a valid CSRF token.
pub async fn require_csrf(State(state): State<AppState>, request: Request, next: Next) -> Response {
    // tusd's hook calls carry a shared secret instead; they don't come from
    // a browser.
    if request.method().is_safe() || request.uri().path().starts_with("/api/internal/") {
        return next.run(request).await;
    }
    // Visitors' views and shares for the counters: a request from another
    // site carries neither the session nor the bot-check cookie (both
    // `SameSite=Lax`), so it is never counted and changes nothing. Views of
    // other pages count without these cookies; they only add to a number that
    // anyone can add to by opening the page.
    if is_count_event(request.uri().path()) {
        return next.run(request).await;
    }
    // API tokens: see the module comment.
    if tokens::from_headers(request.headers()).is_some() {
        return next.run(request).await;
    }
    let jar = CookieJar::from_headers(request.headers());
    let presented = request
        .headers()
        .get(CSRF_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();

    let expected = match session_from_jar(&state, &jar).await {
        Ok(Some(session)) => Some(session.csrf_token),
        Ok(None) => jar.get(CSRF_COOKIE).map(|c| c.value().to_owned()),
        Err(error) => return error.into_response(),
    };
    match expected {
        Some(expected)
            if !presented.is_empty() && session::constant_time_eq(&presented, &expected) =>
        {
            next.run(request).await
        }
        _ => ApiError::Csrf.into_response(),
    }
}
