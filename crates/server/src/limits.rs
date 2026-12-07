//! Request limits per client address (#94), kept in memory.
//!
//! Each server process counts on its own and forgets everything on restart;
//! nothing is written to the database. Several server processes would need
//! a shared store. The limits come from the setting `rate_limits`, read at
//! most every [`RELOAD`], so a change applies within that time.

use std::net::IpAddr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::api::AppState;
use crate::api::error::ApiError;
use crate::auth::ClientIp;
use crate::auth::rate_limit::Window;

/// How often the limits are read from the settings again.
const RELOAD: Duration = Duration::from_secs(30);

/// The period of [`RateLimits::album_password_per_15_minutes`].
const ALBUM_PASSWORD_PERIOD: Duration = Duration::from_secs(15 * 60);

/// The limits an admin can change, each per client address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RateLimits {
    /// Sign-in attempts per 15 minutes.
    pub sign_in_per_15_minutes: u32,
    /// Searches per minute.
    pub search_per_minute: u32,
    /// API requests per minute, all routes together. Pages count too: the
    /// web app asks the API for what it shows.
    pub api_per_minute: u32,
    /// Downloads of photos and videos per hour.
    pub downloads_per_hour: u32,
    /// Bot-check challenges and answers per minute.
    pub check_per_minute: u32,
    /// Wrong album passwords per 15 minutes, per album.
    pub album_password_per_15_minutes: u32,
    /// Removal requests sent per hour.
    pub removal_requests_per_hour: u32,
}

impl Default for RateLimits {
    fn default() -> Self {
        Self {
            sign_in_per_15_minutes: 20,
            search_per_minute: 30,
            api_per_minute: 600,
            downloads_per_hour: 120,
            check_per_minute: 20,
            album_password_per_15_minutes: 10,
            removal_requests_per_hour: 5,
        }
    }
}

impl RateLimits {
    pub fn check(&self) -> Result<(), String> {
        let all = [
            ("sign_in_per_15_minutes", self.sign_in_per_15_minutes),
            ("search_per_minute", self.search_per_minute),
            ("api_per_minute", self.api_per_minute),
            ("downloads_per_hour", self.downloads_per_hour),
            ("check_per_minute", self.check_per_minute),
            (
                "album_password_per_15_minutes",
                self.album_password_per_15_minutes,
            ),
            ("removal_requests_per_hour", self.removal_requests_per_hour),
        ];
        for (name, value) in all {
            if !(1..=100_000).contains(&value) {
                return Err(format!("{name}: use a number between 1 and 100000"));
            }
        }
        Ok(())
    }
}

/// What a limit counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    SignIn,
    Search,
    Api,
    Downloads,
    Check,
    Removal,
}

impl Bucket {
    fn name(self) -> &'static str {
        match self {
            Self::SignIn => "sign-in",
            Self::Search => "search",
            Self::Api => "api",
            Self::Downloads => "downloads",
            Self::Check => "check",
            Self::Removal => "removal-requests",
        }
    }

    fn period(self) -> Duration {
        match self {
            Self::SignIn => Duration::from_secs(15 * 60),
            Self::Downloads | Self::Removal => Duration::from_secs(60 * 60),
            Self::Search | Self::Api | Self::Check => Duration::from_secs(60),
        }
    }

    fn limit(self, limits: &RateLimits) -> u32 {
        match self {
            Self::SignIn => limits.sign_in_per_15_minutes,
            Self::Search => limits.search_per_minute,
            Self::Api => limits.api_per_minute,
            Self::Downloads => limits.downloads_per_hour,
            Self::Check => limits.check_per_minute,
            Self::Removal => limits.removal_requests_per_hour,
        }
    }
}

/// The counters of every bucket, and the limits as last read.
#[derive(Debug)]
pub struct RequestLimits {
    search: Window<IpAddr>,
    api: Window<IpAddr>,
    downloads: Window<IpAddr>,
    check: Window<IpAddr>,
    removal: Window<IpAddr>,
    /// Wrong album passwords, per address and album.
    album_passwords: Window<(IpAddr, uuid::Uuid)>,
    loaded: Mutex<Option<(Instant, RateLimits)>>,
    warned_forwarded: AtomicBool,
}

impl Default for RequestLimits {
    fn default() -> Self {
        let window = |bucket: Bucket| Window::new(usize::MAX, bucket.period());
        Self {
            search: window(Bucket::Search),
            api: window(Bucket::Api),
            downloads: window(Bucket::Downloads),
            check: window(Bucket::Check),
            removal: window(Bucket::Removal),
            album_passwords: Window::new(usize::MAX, ALBUM_PASSWORD_PERIOD),
            loaded: Mutex::new(None),
            warned_forwarded: AtomicBool::new(false),
        }
    }
}

impl RequestLimits {
    /// The limits, from the settings at most every [`RELOAD`].
    pub async fn current(&self, settings: &crate::settings::Settings) -> RateLimits {
        if let Some((at, limits)) = *self.loaded.lock().expect("limits lock")
            && at.elapsed() < RELOAD
        {
            return limits;
        }
        let limits = match settings.get(&crate::settings::RATE_LIMITS).await {
            Ok(limits) => limits,
            Err(error) => {
                tracing::warn!("cannot read the rate limits, using the defaults: {error}");
                RateLimits::default()
            }
        };
        *self.loaded.lock().expect("limits lock") = Some((Instant::now(), limits));
        limits
    }

    /// Counts a request in `bucket`, or answers 429 when the address is over
    /// the limit.
    pub async fn hit(&self, state: &AppState, bucket: Bucket, ip: IpAddr) -> Result<(), ApiError> {
        let limit = usize::try_from(bucket.limit(&self.current(&state.settings).await))
            .unwrap_or(usize::MAX);
        let window = match bucket {
            // Sign-in keeps its own counters, next to those per account.
            Bucket::SignIn => &state.auth.ip_attempts,
            Bucket::Search => &self.search,
            Bucket::Api => &self.api,
            Bucket::Downloads => &self.downloads,
            Bucket::Check => &self.check,
            Bucket::Removal => &self.removal,
        };
        let now = Instant::now();
        if let Err(retry_after) = window.check_with(&ip, now, limit) {
            tracing::warn!(%ip, limit = bucket.name(), "rate limit reached");
            return Err(ApiError::TooManyRequests { retry_after });
        }
        window.record(ip, now);
        Ok(())
    }

    /// Answers 429 while the address typed too many wrong passwords for
    /// `album`. Only wrong passwords count ([`Self::album_password_wrong`]).
    pub async fn album_password(
        &self,
        state: &AppState,
        ip: IpAddr,
        album: uuid::Uuid,
    ) -> Result<(), ApiError> {
        let limit = self
            .current(&state.settings)
            .await
            .album_password_per_15_minutes;
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        if let Err(retry_after) =
            self.album_passwords
                .check_with(&(ip, album), Instant::now(), limit)
        {
            tracing::warn!(%ip, %album, limit = "album-password", "rate limit reached");
            return Err(ApiError::TooManyRequests { retry_after });
        }
        Ok(())
    }

    /// Counts a wrong password for `album` from the address.
    pub fn album_password_wrong(&self, ip: IpAddr, album: uuid::Uuid) {
        self.album_passwords.record((ip, album), Instant::now());
    }

    /// Logs once when requests carry forwarded headers but no trusted proxy
    /// is configured: then every visitor counts as the proxy's address.
    pub fn notice_forwarded(&self, state: &AppState, headers: &axum::http::HeaderMap) {
        if state.auth.proxies.is_empty()
            && headers.contains_key("x-forwarded-for")
            && !self.warned_forwarded.swap(true, Ordering::Relaxed)
        {
            tracing::warn!(
                "requests carry X-Forwarded-For, but LEAFSHUTTER_TRUSTED_PROXIES is empty: \
                 limits count the proxy's address instead of each visitor's. \
                 List your reverse proxy and the web app there."
            );
        }
    }
}

/// Limits every API request per client address. Requests without one
/// (only possible in-process, not over the network) aren't counted.
pub async fn limit_api(State(state): State<AppState>, request: Request, next: Next) -> Response {
    use axum::extract::FromRequestParts;
    state.limits.notice_forwarded(&state, request.headers());
    if !request.uri().path().starts_with("/api/v1/") {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let ip = ClientIp::from_request_parts(&mut parts, &state).await.ok();
    let request = Request::from_parts(parts, body);
    if let Some(ClientIp(ip)) = ip
        && let Err(error) = state.limits.hit(&state, Bucket::Api, ip).await
    {
        return error.into_response();
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use sqlx::PgPool;

    use super::*;
    use crate::api::auth_tests::Browser;

    #[sqlx::test(migrations = "../../migrations")]
    async fn each_address_gets_its_own_limits(db: PgPool) {
        let state = AppState::for_tests(db);
        state
            .settings
            .set(
                &crate::settings::RATE_LIMITS,
                &RateLimits {
                    search_per_minute: 2,
                    api_per_minute: 5,
                    ..RateLimits::default()
                },
                None,
            )
            .await
            .unwrap();
        let mut a = Browser::from_address(state.clone(), "10.60.0.1:1000");
        let mut b = Browser::from_address(state.clone(), "10.60.0.2:1000");
        for _ in 0..2 {
            assert_eq!(a.get("/api/v1/search?q=x").await.status, StatusCode::OK);
        }
        let over = a.get("/api/v1/search?q=x").await;
        assert_eq!(over.status, StatusCode::TOO_MANY_REQUESTS, "{}", over.body);
        let wait: u64 = over.headers["retry-after"]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!((1..=60).contains(&wait), "{wait}");
        assert_eq!(b.get("/api/v1/search?q=x").await.status, StatusCode::OK);

        // Every API route counts towards the general limit; health checks don't.
        let mut statuses = Vec::new();
        // One search so far, so the fifth of these is the sixth request.
        for _ in 0..5 {
            statuses.push(b.get("/api/v1/site").await.status);
        }
        assert_eq!(
            statuses.last(),
            Some(&StatusCode::TOO_MANY_REQUESTS),
            "{statuses:?}"
        );
        assert_eq!(b.get("/api/health").await.status, StatusCode::OK);
    }

    #[test]
    fn the_defaults_are_valid_and_nonsense_is_refused() {
        assert_eq!(RateLimits::default().check(), Ok(()));
        let zero = RateLimits {
            search_per_minute: 0,
            ..RateLimits::default()
        };
        assert!(zero.check().is_err());
        let partial: RateLimits = serde_json::from_str(r#"{"search_per_minute": 5}"#).unwrap();
        assert_eq!(partial.search_per_minute, 5);
        assert_eq!(
            partial.api_per_minute, 600,
            "missing values keep their default"
        );
    }
}
