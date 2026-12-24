//! The bot check's routes (#93): a challenge for the browser to solve, and
//! the cookie for a solution. See `crate::check`.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum_extra::extract::CookieJar;
use serde::Deserialize;
use time::OffsetDateTime;
use utoipa::ToSchema;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::ClientIp;
use crate::check::{Challenge, Solution};
use crate::counters::SiteKind;
use crate::limits::Bucket;

/// A new challenge. Browsers solve it on the check page.
#[utoipa::path(
    get,
    path = "/api/v1/check",
    tag = "check",
    responses((status = OK, body = Challenge), (status = TOO_MANY_REQUESTS, body = ErrorBody))
)]
pub async fn challenge(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
) -> Result<Json<Challenge>, ApiError> {
    state.limits.hit(&state, Bucket::Check, ip).await?;
    Ok(Json(
        state.checks.challenge(&state, OffsetDateTime::now_utc()),
    ))
}

/// A solved challenge, and how the visitor got here.
#[derive(Debug, Deserialize, ToSchema)]
pub struct SolveBody {
    #[serde(flatten)]
    pub solution: Solution,
    /// The address of the page that led here (`document.referrer`), for the
    /// counters. Kept only while the site counts it, without anything after
    /// `?` or `#`.
    #[serde(default)]
    pub referrer: Option<String>,
}

/// Accepts a solved challenge and sets the check cookie, which identifies
/// nobody and lasts the hours set in the settings.
#[utoipa::path(
    post,
    path = "/api/v1/check",
    tag = "check",
    request_body = SolveBody,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT, description = "Solved; the cookie is set"),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody),
        (status = TOO_MANY_REQUESTS, body = ErrorBody),
    )
)]
pub async fn solve(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    headers: HeaderMap,
    Json(body): Json<SolveBody>,
) -> Result<(CookieJar, StatusCode), ApiError> {
    state.limits.hit(&state, Bucket::Check, ip).await?;
    let now = OffsetDateTime::now_utc();
    if let Err(error) = state.checks.verify(&state, &body.solution, now) {
        state.counters.add_site(SiteKind::CheckRejected);
        return Err(ApiError::Invalid(error.to_string()));
    }
    state.counters.add_site(SiteKind::CheckSolved);
    crate::counters::count_source(&state, &headers, ip, body.referrer);
    let hours = state
        .settings
        .get(&crate::settings::BOT_CHECK_HOURS)
        .await?;
    Ok((
        jar.add(crate::check::cookie(&state, now, hours)),
        StatusCode::NO_CONTENT,
    ))
}
