//! Second factors (#19): passkeys, an authenticator app (TOTP) and
//! recovery codes, stored per user. The rules for codes are in
//! `leafshutter_core::second_factor`; passkeys are checked by webauthn-rs.
//!
//! - The TOTP secret is encrypted with the key from the environment
//!   (`LEAFSHUTTER_SECRET_KEY`), like secret settings.
//! - Recovery codes are stored as SHA-256; using one deletes it. Adding the
//!   first second factor makes ten; removing the last deletes them.
//! - Signing in with a second factor goes through a pending sign-in: after
//!   the password, the browser gets the cookie `__Host-ls_pending` (five
//!   minutes, five wrong codes) and the session only after the second
//!   factor. An account that must add one first gets a pending sign-in for
//!   that.

use std::time::Duration;

use axum_extra::extract::cookie::{Cookie, SameSite};
use leafshutter_core::permissions::Role;
use leafshutter_core::second_factor as sf;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;
use webauthn_rs::prelude::{Passkey, Url, Webauthn, WebauthnBuilder};

use crate::api::AppState;
use crate::api::error::ApiError;
use crate::auth::session::{hash_token, random_token};
use crate::settings::cipher::Sealed;
use crate::settings::{REQUIRE_SECOND_FACTOR, SITE_NAME, Settings};

pub const PENDING_COOKIE: &str = "__Host-ls_pending";
/// How long a pending sign-in lasts.
pub const PENDING_MINUTES: i32 = 5;
/// Wrong codes before a pending sign-in ends.
pub const PENDING_FAILURES: i32 = 5;
/// How long a passkey ceremony may take.
pub const CHALLENGE_SECONDS: i32 = 120;
/// How long a confirmed password or passkey allows removing second factors.
pub const REAUTH_MINUTES: i32 = 10;

fn seal_context(user: Uuid) -> String {
    format!("totp:{user}")
}

/// What a user has set up.
#[derive(Debug, Clone, Default)]
pub struct Factors {
    pub totp: bool,
    pub passkeys: i64,
    pub recovery_codes: i64,
}

impl Factors {
    pub fn any(&self) -> bool {
        self.totp || self.passkeys > 0
    }
}

pub async fn factors(db: impl PgExecutor<'_>, user: Uuid) -> sqlx::Result<Factors> {
    let row = sqlx::query!(
        r#"SELECT EXISTS (SELECT 1 FROM user_totp WHERE user_id = $1 AND confirmed_at IS NOT NULL) AS "totp!",
                  (SELECT count(*) FROM user_passkeys WHERE user_id = $1) AS "passkeys!",
                  (SELECT count(*) FROM recovery_codes WHERE user_id = $1) AS "recovery!""#,
        user
    )
    .fetch_one(db)
    .await?;
    Ok(Factors {
        totp: row.totp,
        passkeys: row.passkeys,
        recovery_codes: row.recovery,
    })
}

/// Whether accounts of `role` need a second factor on this site.
pub async fn required(settings: &Settings, role: &str) -> anyhow::Result<bool> {
    let admin = role.parse::<Role>().is_ok_and(Role::is_admin);
    Ok(admin && settings.get(&REQUIRE_SECOND_FACTOR).await?)
}

// --- TOTP -------------------------------------------------------------------

/// Starts adding an authenticator app: a new secret, stored unconfirmed
/// (replacing an earlier unconfirmed one). Refused while one is confirmed.
pub async fn start_totp(
    db: &PgPool,
    settings: &Settings,
    user: Uuid,
) -> Result<[u8; sf::SECRET_BYTES], ApiError> {
    let secret = sf::new_secret(&mut rand::rng());
    let sealed = settings.seal(&seal_context(user), &secret);
    let stored = sqlx::query!(
        "INSERT INTO user_totp (user_id, secret_nonce, secret_cipher, secret_key_id)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id) DO UPDATE
             SET secret_nonce = excluded.secret_nonce, secret_cipher = excluded.secret_cipher,
                 secret_key_id = excluded.secret_key_id, created_at = now(), last_used_step = NULL
             WHERE user_totp.confirmed_at IS NULL",
        user,
        sealed.nonce,
        sealed.ciphertext,
        sealed.key_id,
    )
    .execute(db)
    .await?;
    if stored.rows_affected() == 0 {
        return Err(ApiError::Conflict(
            "an authenticator app is already set up; remove it first".into(),
        ));
    }
    Ok(secret)
}

struct TotpRow {
    secret_nonce: Vec<u8>,
    secret_cipher: Vec<u8>,
    secret_key_id: String,
    confirmed: bool,
    last_used_step: Option<i64>,
}

/// Checks a code against the user's app (`confirmed`: the confirmed one,
/// or the one being added) and remembers its step, so it works once.
pub async fn check_totp(
    db: &mut PgConnection,
    settings: &Settings,
    user: Uuid,
    typed: &str,
    confirmed: bool,
) -> anyhow::Result<bool> {
    let Some(row) = sqlx::query_as!(
        TotpRow,
        r#"SELECT secret_nonce, secret_cipher, secret_key_id,
                  confirmed_at IS NOT NULL AS "confirmed!", last_used_step
           FROM user_totp WHERE user_id = $1 FOR UPDATE"#,
        user
    )
    .fetch_optional(&mut *db)
    .await?
    else {
        return Ok(false);
    };
    if row.confirmed != confirmed {
        return Ok(false);
    }
    let secret = settings.open(
        &seal_context(user),
        &Sealed {
            nonce: row.secret_nonce,
            ciphertext: row.secret_cipher,
            key_id: row.secret_key_id,
        },
    )?;
    let now = u64::try_from(OffsetDateTime::now_utc().unix_timestamp())?;
    let last = row.last_used_step.and_then(|s| u64::try_from(s).ok());
    let Some(step) = sf::matching_step(&secret, typed, now, last) else {
        return Ok(false);
    };
    sqlx::query!(
        "UPDATE user_totp SET last_used_step = $2,
             confirmed_at = coalesce(confirmed_at, now())
         WHERE user_id = $1",
        user,
        i64::try_from(step)?,
    )
    .execute(&mut *db)
    .await?;
    Ok(true)
}

pub async fn remove_totp(db: &mut PgConnection, user: Uuid) -> sqlx::Result<u64> {
    Ok(
        sqlx::query!("DELETE FROM user_totp WHERE user_id = $1", user)
            .execute(db)
            .await?
            .rows_affected(),
    )
}

/// A QR code of `text` as an SVG document, for the authenticator app.
pub fn qr_svg(text: &str) -> anyhow::Result<String> {
    use qrcodegen::{QrCode, QrCodeEcc};
    let qr = QrCode::encode_text(text, QrCodeEcc::Medium)
        .map_err(|e| anyhow::anyhow!("cannot make a QR code: {e:?}"))?;
    let border = 4;
    let size = qr.size() + border * 2;
    let mut path = String::new();
    for y in 0..qr.size() {
        for x in 0..qr.size() {
            if qr.get_module(x, y) {
                path.push_str(&format!("M{},{}h1v1h-1z", x + border, y + border));
            }
        }
    }
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" shape-rendering=\"crispEdges\"><rect width=\"100%\" height=\"100%\" fill=\"#fff\"/><path d=\"{path}\" fill=\"#000\"/></svg>"
    ))
}

// --- Recovery codes -----------------------------------------------------------

fn code_hash(normalized: &str) -> Vec<u8> {
    Sha256::digest(normalized.as_bytes()).to_vec()
}

/// Replaces the user's recovery codes with ten new ones and returns them,
/// to be shown once.
pub async fn new_recovery_codes(db: &mut PgConnection, user: Uuid) -> sqlx::Result<Vec<String>> {
    let codes = sf::new_recovery_codes(&mut rand::rng());
    sqlx::query!("DELETE FROM recovery_codes WHERE user_id = $1", user)
        .execute(&mut *db)
        .await?;
    let hashes: Vec<Vec<u8>> = codes
        .iter()
        .filter_map(|c| sf::normalize_recovery_code(c))
        .map(|c| code_hash(&c))
        .collect();
    sqlx::query!(
        "INSERT INTO recovery_codes (user_id, code_hash) SELECT $1, unnest($2::bytea[])",
        user,
        &hashes,
    )
    .execute(&mut *db)
    .await?;
    Ok(codes)
}

/// Uses a recovery code: true, and the code is gone, when it was one of
/// the user's.
pub async fn use_recovery_code(
    db: impl PgExecutor<'_>,
    user: Uuid,
    typed: &str,
) -> sqlx::Result<bool> {
    let Some(code) = sf::normalize_recovery_code(typed) else {
        return Ok(false);
    };
    Ok(sqlx::query!(
        "DELETE FROM recovery_codes WHERE user_id = $1 AND code_hash = $2",
        user,
        code_hash(&code),
    )
    .execute(db)
    .await?
    .rows_affected()
        == 1)
}

/// After a second factor was removed: without any left, the recovery codes
/// go too.
pub async fn tidy_after_removal(db: &mut PgConnection, user: Uuid) -> sqlx::Result<()> {
    if !factors(&mut *db, user).await?.any() {
        sqlx::query!("DELETE FROM recovery_codes WHERE user_id = $1", user)
            .execute(&mut *db)
            .await?;
        sqlx::query!(
            "DELETE FROM user_totp WHERE user_id = $1 AND confirmed_at IS NULL",
            user
        )
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

/// Removes every second factor of a user: the command line's last way back
/// in. Returns how many there were.
pub async fn remove_all(db: &mut PgConnection, user: Uuid) -> sqlx::Result<u64> {
    let mut removed = remove_totp(&mut *db, user).await?;
    removed += sqlx::query!("DELETE FROM user_passkeys WHERE user_id = $1", user)
        .execute(&mut *db)
        .await?
        .rows_affected();
    sqlx::query!("DELETE FROM recovery_codes WHERE user_id = $1", user)
        .execute(&mut *db)
        .await?;
    Ok(removed)
}

// --- Passkeys -------------------------------------------------------------------

/// The WebAuthn relying party: the site's public address and name. Passkeys
/// work only on that address, so they need `LEAFSHUTTER_PUBLIC_URL`.
pub async fn webauthn(state: &AppState) -> Result<Webauthn, ApiError> {
    let Some(public) = state.public_url.as_deref() else {
        return Err(ApiError::Refused(crate::api::error::Notice::new(
            "passkeys_unavailable",
            "passkeys need the site's public address (LEAFSHUTTER_PUBLIC_URL)",
            &[],
        )));
    };
    let origin = Url::parse(public).map_err(anyhow::Error::from)?;
    let rp_id = origin
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("LEAFSHUTTER_PUBLIC_URL has no host"))?
        .to_owned();
    let name = state.settings.get(&SITE_NAME).await?;
    let name = if name.trim().is_empty() {
        "Leafshutter".to_owned()
    } else {
        name
    };
    Ok(WebauthnBuilder::new(&rp_id, &origin)
        .map_err(|e| anyhow::anyhow!("passkeys: {e}"))?
        .rp_name(&name)
        .timeout(Duration::from_secs(
            u64::try_from(CHALLENGE_SECONDS).unwrap_or(120),
        ))
        .build()
        .map_err(|e| anyhow::anyhow!("passkeys: {e}"))?)
}

/// A user's passkeys, with their row IDs.
pub async fn passkeys(db: impl PgExecutor<'_>, user: Uuid) -> anyhow::Result<Vec<(Uuid, Passkey)>> {
    let rows = sqlx::query!(
        "SELECT id, credential FROM user_passkeys WHERE user_id = $1 ORDER BY created_at",
        user
    )
    .fetch_all(db)
    .await?;
    rows.into_iter()
        .map(|r| Ok((r.id, serde_json::from_value(r.credential)?)))
        .collect()
}

pub async fn add_passkey(
    db: &mut PgConnection,
    user: Uuid,
    name: &str,
    passkey: &Passkey,
) -> anyhow::Result<()> {
    sqlx::query!(
        "INSERT INTO user_passkeys (id, user_id, name, credential_id, credential)
         VALUES ($1, $2, $3, $4, $5)",
        crate::db::new_id(),
        user,
        name,
        AsRef::<[u8]>::as_ref(passkey.cred_id()),
        serde_json::to_value(passkey)?,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// After a sign-in with a passkey: its counter and flags, and when it was
/// last used.
pub async fn passkey_used(
    db: impl PgExecutor<'_>,
    id: Uuid,
    passkey: &Passkey,
) -> anyhow::Result<()> {
    sqlx::query!(
        "UPDATE user_passkeys SET credential = $2, last_used_at = now() WHERE id = $1",
        id,
        serde_json::to_value(passkey)?,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Where a passkey ceremony belongs.
#[derive(Debug, Clone, Copy)]
pub enum Owner<'a> {
    Session(Uuid),
    Pending(&'a [u8]),
}

/// Stores a ceremony's state, replacing an earlier one of the same owner.
pub async fn save_challenge(
    db: &mut PgConnection,
    owner: Owner<'_>,
    purpose: &str,
    name: Option<&str>,
    state: &serde_json::Value,
) -> sqlx::Result<()> {
    let (session, pending) = match owner {
        Owner::Session(id) => (Some(id), None),
        Owner::Pending(hash) => (None, Some(hash.to_vec())),
    };
    sqlx::query!(
        "DELETE FROM passkey_challenges WHERE session_id = $1 OR pending_hash = $2 OR expires_at < now()",
        session,
        pending,
    )
    .execute(&mut *db)
    .await?;
    sqlx::query!(
        "INSERT INTO passkey_challenges (id, session_id, pending_hash, purpose, name, state, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(secs => $7))",
        crate::db::new_id(),
        session,
        pending,
        purpose,
        name,
        state,
        f64::from(CHALLENGE_SECONDS),
    )
    .execute(&mut *db)
    .await?;
    Ok(())
}

/// Takes a ceremony's state (it works once): its name and state, while it
/// lasts.
pub async fn take_challenge(
    db: impl PgExecutor<'_>,
    owner: Owner<'_>,
    purpose: &str,
) -> sqlx::Result<Option<(Option<String>, serde_json::Value)>> {
    let (session, pending) = match owner {
        Owner::Session(id) => (Some(id), None),
        Owner::Pending(hash) => (None, Some(hash.to_vec())),
    };
    let row = sqlx::query!(
        "DELETE FROM passkey_challenges
         WHERE (session_id = $1 OR pending_hash = $2) AND purpose = $3 AND expires_at > now()
         RETURNING name, state",
        session,
        pending,
        purpose,
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| (r.name, r.state)))
}

// --- Pending sign-ins ---------------------------------------------------------

/// A sign-in waiting for its second factor (or for one to be added).
#[derive(Debug, Clone)]
pub struct Pending {
    pub token_hash: Vec<u8>,
    pub user_id: Uuid,
    /// `verify` or `enroll`.
    pub purpose: String,
    pub user_agent: Option<String>,
}

pub fn pending_cookie(token: String) -> Cookie<'static> {
    Cookie::build((PENDING_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(true)
        .same_site(SameSite::Strict)
        .max_age(time::Duration::minutes(i64::from(PENDING_MINUTES)))
        .build()
}

pub fn pending_removal_cookie() -> Cookie<'static> {
    let mut cookie = pending_cookie(String::new());
    cookie.make_removal();
    cookie
}

/// Starts a pending sign-in and returns the token for its cookie.
pub async fn start_pending(
    db: &PgPool,
    user: Uuid,
    purpose: &str,
    user_agent: Option<&str>,
) -> sqlx::Result<String> {
    let token = random_token();
    sqlx::query!(
        "DELETE FROM pending_sign_ins WHERE expires_at < now() OR user_id = $1",
        user
    )
    .execute(db)
    .await?;
    sqlx::query!(
        "INSERT INTO pending_sign_ins (token_hash, user_id, purpose, user_agent, expires_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(mins => $5))",
        hash_token(&token),
        user,
        purpose,
        user_agent.map(|ua| ua.chars().take(300).collect::<String>()),
        PENDING_MINUTES,
    )
    .execute(db)
    .await?;
    Ok(token)
}

/// The pending sign-in behind a cookie value, while it lasts, of an account
/// that is still active.
pub async fn pending(db: impl PgExecutor<'_>, token: &str) -> sqlx::Result<Option<Pending>> {
    sqlx::query_as!(
        Pending,
        "SELECT p.token_hash, p.user_id, p.purpose, p.user_agent FROM pending_sign_ins p
         JOIN users u ON u.id = p.user_id
         WHERE p.token_hash = $1 AND p.expires_at > now() AND p.failures < $2 AND NOT u.deactivated",
        hash_token(token),
        PENDING_FAILURES,
    )
    .fetch_optional(db)
    .await
}

/// Counts a wrong code; the fifth ends the pending sign-in.
pub async fn pending_failed(db: impl PgExecutor<'_>, token_hash: &[u8]) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE pending_sign_ins SET failures = failures + 1 WHERE token_hash = $1",
        token_hash
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn end_pending(db: impl PgExecutor<'_>, token_hash: &[u8]) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM pending_sign_ins WHERE token_hash = $1",
        token_hash
    )
    .execute(db)
    .await?;
    Ok(())
}

// --- Confirming the password or a passkey ---------------------------------------

pub async fn mark_reauthenticated(db: impl PgExecutor<'_>, session: Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE sessions SET reauthenticated_at = now() WHERE id = $1",
        session
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Whether the session confirmed the password or a passkey within the last
/// [`REAUTH_MINUTES`].
pub async fn recently_reauthenticated(
    db: impl PgExecutor<'_>,
    session: Uuid,
) -> sqlx::Result<bool> {
    sqlx::query_scalar!(
        r#"SELECT coalesce(reauthenticated_at > now() - make_interval(mins => $2), false) AS "recent!"
           FROM sessions WHERE id = $1"#,
        session,
        REAUTH_MINUTES,
    )
    .fetch_optional(db)
    .await
    .map(|r| r.unwrap_or(false))
}
