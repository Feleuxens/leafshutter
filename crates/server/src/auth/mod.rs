//! Sign-in, sessions and CSRF protection.
//!
//! - Sessions are a `__Host-ls_session` cookie (HttpOnly, Secure,
//!   SameSite=Lax) holding a random token; the database holds its hash.
//! - Every state-changing request (`POST`, `PUT`, `PATCH`, `DELETE`) needs an
//!   `X-CSRF-Token` header. Signed-in users send their session's token.
//!   Before sign-in, the header must match the `__Host-ls_csrf` cookie.
//!   `GET /api/v1/auth/session` hands out the right token either way.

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
        let jar = CookieJar::from_headers(&parts.headers);
        session_from_jar(state, &jar)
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
        let jar = CookieJar::from_headers(&parts.headers);
        Ok(Self(session_from_jar(state, &jar).await?))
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

/// Rejects state-changing requests without a valid CSRF token.
pub async fn require_csrf(State(state): State<AppState>, request: Request, next: Next) -> Response {
    // tusd's hook calls carry a shared secret instead; they don't come from
    // a browser.
    if request.method().is_safe() || request.uri().path().starts_with("/api/internal/") {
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
