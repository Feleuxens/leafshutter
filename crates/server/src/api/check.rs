//! The bot check's routes (#93): a challenge for the browser to solve, and
//! the cookie for a solution. See `crate::check`.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum_extra::extract::CookieJar;
use time::OffsetDateTime;

use super::AppState;
use super::error::{ApiError, ErrorBody};
use crate::auth::ClientIp;
use crate::check::{Challenge, Solution};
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

/// Accepts a solved challenge and sets the check cookie, which identifies
/// nobody and lasts the hours set in the settings.
#[utoipa::path(
    post,
    path = "/api/v1/check",
    tag = "check",
    request_body = Solution,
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
    Json(solution): Json<Solution>,
) -> Result<(CookieJar, StatusCode), ApiError> {
    state.limits.hit(&state, Bucket::Check, ip).await?;
    let now = OffsetDateTime::now_utc();
    state
        .checks
        .verify(&state, &solution, now)
        .map_err(|e| ApiError::Invalid(e.to_string()))?;
    let hours = state
        .settings
        .get(&crate::settings::BOT_CHECK_HOURS)
        .await?;
    Ok((
        jar.add(crate::check::cookie(&state, now, hours)),
        StatusCode::NO_CONTENT,
    ))
}
