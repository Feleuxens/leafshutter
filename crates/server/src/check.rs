//! The bot check (#93): a short proof of work before album pages, photo
//! pages and media larger than the preview size. See
//! `docs/privacy-security.md#bot-protection`.
//!
//! The challenge follows Altcha's format: the server picks a random salt
//! (with an expiry) and a secret number, and sends the SHA-256 of salt and
//! number, signed with HMAC. The browser tries numbers until it finds the
//! hash, and sends the solution back. The server checks the signature, the
//! hash, the expiry, and that the challenge wasn't used before, then sets a
//! cookie that carries only its expiry and an HMAC over it. It identifies
//! nobody.
//!
//! Signed-in users never need it. Checked requests: the API routes of an
//! album, its photos and downloads, and media files above the preview size.

use std::collections::HashMap;
use std::sync::Mutex;

use axum::http::HeaderMap;
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use hmac::{Hmac, KeyInit, Mac};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use utoipa::ToSchema;

use crate::api::AppState;

pub const CHECK_COOKIE: &str = "__Host-ls_check";

/// The largest secret number; a browser tries about half of them on average.
pub const MAX_NUMBER: u64 = 50_000;

/// How long a challenge may take to solve.
const CHALLENGE_SECONDS: i64 = 10 * 60;

type HmacSha256 = Hmac<Sha256>;

fn sign(key: &[u8; 32], message: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(key).expect("any key length works");
    mac.update(message.as_bytes());
    hex(&mac.finalize().into_bytes())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_hex(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

fn equal(a: &str, b: &str) -> bool {
    crate::auth::session::constant_time_eq(a, b)
}

/// A challenge, as the browser receives it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Challenge {
    /// Always `SHA-256`.
    pub algorithm: String,
    /// SHA-256 of `salt` followed by the secret number, in hex.
    pub challenge: String,
    /// The largest number to try.
    pub maxnumber: u64,
    /// Random, with `?expires=` and a Unix time.
    pub salt: String,
    /// HMAC of `challenge`, in hex.
    pub signature: String,
}

/// A solved challenge, as the browser sends it back.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Solution {
    pub algorithm: String,
    pub challenge: String,
    pub number: u64,
    pub salt: String,
    pub signature: String,
}

/// Challenges and the challenges already used, until they expire.
#[derive(Debug, Default)]
pub struct Checks {
    used: Mutex<HashMap<String, i64>>,
}

fn challenge_key(state: &AppState) -> [u8; 32] {
    state.settings.derived_key("bot check challenge")
}

fn cookie_key(state: &AppState) -> [u8; 32] {
    state.settings.derived_key("bot check cookie")
}

/// Why a solution isn't accepted.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Rejected {
    #[error("the check isn't solved correctly; reload the page to try again")]
    Wrong,
    #[error("the check expired; reload the page to try again")]
    Expired,
    #[error("the check was already used; reload the page to try again")]
    Used,
}

impl Checks {
    pub fn challenge(&self, state: &AppState, now: OffsetDateTime) -> Challenge {
        let mut rng = rand::rng();
        let random: [u8; 16] = rng.random();
        let number = rng.random_range(0..=MAX_NUMBER);
        let salt = format!(
            "{}?expires={}",
            hex(&random),
            now.unix_timestamp() + CHALLENGE_SECONDS
        );
        let challenge = sha256_hex(&format!("{salt}{number}"));
        Challenge {
            algorithm: "SHA-256".into(),
            signature: sign(&challenge_key(state), &challenge),
            challenge,
            maxnumber: MAX_NUMBER,
            salt,
        }
    }

    pub fn verify(
        &self,
        state: &AppState,
        solution: &Solution,
        now: OffsetDateTime,
    ) -> Result<(), Rejected> {
        if solution.algorithm != "SHA-256"
            || solution.number > MAX_NUMBER
            || !equal(
                &sign(&challenge_key(state), &solution.challenge),
                &solution.signature,
            )
            || !equal(
                &sha256_hex(&format!("{}{}", solution.salt, solution.number)),
                &solution.challenge,
            )
        {
            return Err(Rejected::Wrong);
        }
        let expires: i64 = solution
            .salt
            .split_once("?expires=")
            .and_then(|(_, e)| e.parse().ok())
            .ok_or(Rejected::Wrong)?;
        let now = now.unix_timestamp();
        if expires < now {
            return Err(Rejected::Expired);
        }
        let mut used = self.used.lock().expect("checks lock");
        used.retain(|_, until| *until >= now);
        if used.insert(solution.challenge.clone(), expires).is_some() {
            return Err(Rejected::Used);
        }
        Ok(())
    }
}

/// The cookie for a solved check, valid for `hours`.
pub fn cookie(state: &AppState, now: OffsetDateTime, hours: u32) -> Cookie<'static> {
    let expires = now.unix_timestamp() + i64::from(hours) * 3600;
    let value = format!(
        "{expires}.{}",
        sign(&cookie_key(state), &format!("check|{expires}"))
    );
    Cookie::build((CHECK_COOKIE, value))
        .path("/")
        .http_only(true)
        .secure(true)
        .same_site(SameSite::Lax)
        .max_age(time::Duration::hours(i64::from(hours)))
        .build()
}

/// Whether a cookie value is ours and still valid.
pub fn valid_cookie(state: &AppState, value: &str, now: OffsetDateTime) -> bool {
    let Some((expires, signature)) = value.split_once('.') else {
        return false;
    };
    let Ok(at) = expires.parse::<i64>() else {
        return false;
    };
    at >= now.unix_timestamp()
        && equal(
            &sign(&cookie_key(state), &format!("check|{expires}")),
            signature,
        )
}

/// Whether a request may skip the check: the check is off, the browser
/// solved it, or a user is signed in.
pub async fn passed(state: &AppState, headers: &HeaderMap) -> anyhow::Result<bool> {
    if cookie_or_off(state, headers).await? {
        return Ok(true);
    }
    // Signed-in users and API tokens skip the check.
    Ok(crate::auth::user_from_headers(state, headers)
        .await
        .ok()
        .flatten()
        .is_some())
}

/// [`passed`] for handlers that already know whether a user is signed in.
pub async fn passed_as(
    state: &AppState,
    headers: &HeaderMap,
    signed_in: bool,
) -> anyhow::Result<bool> {
    Ok(signed_in || cookie_or_off(state, headers).await?)
}

pub(crate) async fn cookie_or_off(state: &AppState, headers: &HeaderMap) -> anyhow::Result<bool> {
    if !state.settings.get(&crate::settings::BOT_CHECK).await? {
        return Ok(true);
    }
    let jar = CookieJar::from_headers(headers);
    Ok(jar
        .get(CHECK_COOKIE)
        .is_some_and(|c| valid_cookie(state, c.value(), OffsetDateTime::now_utc())))
}

/// Whether a media file of this size needs the check: everything above the
/// preview size does. Thumbnails in lists across albums and link previews
/// stay open, so the overview works before any check.
pub fn size_needs_check(size: &str, preview_size: u32) -> bool {
    match size {
        "preview" => false,
        other => other.parse::<u32>().map_or(true, |s| s > preview_size),
    }
}

#[cfg(test)]
mod tests;
