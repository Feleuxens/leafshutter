//! Maintenance mode (#106): while it is on, visitors get status 503 with
//! `Retry-After` instead of the API and media files, and the web app shows
//! them a maintenance page. Signed-in users go on working: the API and media
//! answer every request that carries a session or an API token. Signing in,
//! invitations, password resets, the site's identity (for the maintenance
//! page itself) and health checks stay open to everyone.
//!
//! Admins switch it in **Settings → Site** or with `leafshutter maintenance
//! on|off`. The server reads the setting at most every [`TTL`], so a change
//! from the command line applies within a few seconds.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::api::AppState;
use crate::api::error::ApiError;
use crate::settings::{MAINTENANCE, Settings, SettingsError};

/// How long the server keeps the setting before reading it again.
pub const TTL: Duration = Duration::from_secs(5);

/// When visitors and crawlers should ask again, in seconds. Search engines
/// treat 503 with `Retry-After` as temporary and keep the pages indexed.
pub const RETRY_AFTER_SECONDS: u64 = 3600;

/// The setting as last read.
#[derive(Default)]
pub struct Cache(Mutex<Option<(Instant, bool)>>);

impl Cache {
    /// Whether maintenance mode is on.
    pub async fn on(&self, settings: &Settings) -> Result<bool, SettingsError> {
        if let Some((at, on)) = *self.0.lock().expect("maintenance lock")
            && at.elapsed() < TTL
        {
            return Ok(on);
        }
        let on = settings.get(&MAINTENANCE).await?;
        *self.0.lock().expect("maintenance lock") = Some((Instant::now(), on));
        Ok(on)
    }

    /// Reads the setting again on the next request: after an admin changed it.
    pub fn forget(&self) {
        *self.0.lock().expect("maintenance lock") = None;
    }
}

/// Paths that answer everyone, also during maintenance.
fn open_to_everyone(path: &str) -> bool {
    matches!(path, "/api/health" | "/api/ready" | "/api/v1/site")
        || [
            "/api/internal/",
            "/api/v1/auth/",
            "/api/v1/invites/",
            "/api/v1/password-resets/",
            "/media/site/",
        ]
        .iter()
        .any(|prefix| path.starts_with(prefix))
}

/// Answers visitors without a session or token with 503 while maintenance
/// mode is on.
pub async fn gate(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if open_to_everyone(request.uri().path()) {
        return next.run(request).await;
    }
    match state.maintenance.on(&state.settings).await {
        Ok(false) => return next.run(request).await,
        Ok(true) => {}
        Err(error) => return ApiError::from(error).into_response(),
    }
    match crate::auth::user_from_headers(&state, request.headers()).await {
        Ok(None) => ApiError::Maintenance.into_response(),
        // A token that doesn't work: the route answers 401 as always.
        Ok(Some(_)) | Err(_) => next.run(request).await,
    }
}

/// `leafshutter maintenance on|off`.
pub async fn command(args: &crate::config::Maintenance) -> anyhow::Result<()> {
    let db = crate::db::connect(&args.database.database_url).await?;
    let on = matches!(args.mode, crate::config::Switch::On);
    crate::settings::store(&db, &MAINTENANCE, &on, None).await?;
    db.close().await;
    if on {
        println!(
            "Maintenance mode is on. Visitors see the maintenance page within a few seconds; \
             signed-in admins and editors see the site as usual."
        );
    } else {
        println!("Maintenance mode is off. Visitors see the site again within a few seconds.");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
