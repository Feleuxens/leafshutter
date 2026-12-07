//! Second factors (#19): adding and removing passkeys and an authenticator
//! app, recovery codes, the second step of signing in, and confirming the
//! password or a passkey before removing one. See `crate::second_factor`.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum_extra::extract::CookieJar;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;
use webauthn_rs::prelude::{
    PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential,
};

use super::AppState;
use super::auth::{SessionInfo, start_session};
use super::error::{ApiError, ErrorBody};
use crate::auth::{ClientIp, CurrentUser, MaybeUser, SessionUser};
use crate::limits::Bucket;
use crate::second_factor::{self as sf, Owner, PENDING_COOKIE, Pending};

/// Who is setting up a second factor: a signed-in user, or an account
/// that must add one before it gets a session.
struct Enroller {
    user_id: Uuid,
    username: String,
    display_name: String,
    session: Option<Uuid>,
    pending: Option<Pending>,
}

impl Enroller {
    fn owner(&self) -> Owner<'_> {
        match (&self.session, &self.pending) {
            (Some(id), _) => Owner::Session(*id),
            (None, Some(p)) => Owner::Pending(&p.token_hash),
            (None, None) => unreachable!("an enroller has a session or a pending sign-in"),
        }
    }
}

async fn pending_from(state: &AppState, jar: &CookieJar) -> Result<Option<Pending>, ApiError> {
    match jar.get(PENDING_COOKIE).map(|c| c.value().to_owned()) {
        Some(token) => Ok(sf::pending(&state.db, &token).await?),
        None => Ok(None),
    }
}

async fn enroller(
    state: &AppState,
    user: Option<SessionUser>,
    jar: &CookieJar,
) -> Result<Enroller, ApiError> {
    if let Some(user) = user {
        if user.token_scopes.is_some() {
            return Err(ApiError::TokenScope(Vec::new()));
        }
        return Ok(Enroller {
            user_id: user.user_id,
            username: user.username,
            display_name: user.display_name,
            session: Some(user.session_id),
            pending: None,
        });
    }
    let pending = pending_from(state, jar)
        .await?
        .filter(|p| p.purpose == "enroll")
        .ok_or(ApiError::Unauthorized)?;
    let names = sqlx::query!(
        "SELECT username, display_name FROM users WHERE id = $1",
        pending.user_id
    )
    .fetch_one(&state.db)
    .await?;
    Ok(Enroller {
        user_id: pending.user_id,
        username: names.username,
        display_name: names.display_name,
        session: None,
        pending: Some(pending),
    })
}

/// A pending sign-in waiting for its second factor.
async fn verifying(state: &AppState, jar: &CookieJar) -> Result<Pending, ApiError> {
    pending_from(state, jar)
        .await?
        .filter(|p| p.purpose == "verify")
        .ok_or(ApiError::Unauthorized)
}

// --- Status ---------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct PasskeyInfo {
    pub id: Uuid,
    pub name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
}

/// What the user has set up.
#[derive(Debug, Serialize, ToSchema)]
pub struct SecondFactors {
    /// An authenticator app is set up.
    pub totp: bool,
    pub passkeys: Vec<PasskeyInfo>,
    /// Unused recovery codes.
    pub recovery_codes: i64,
    /// The site requires a second factor for this account.
    pub required: bool,
    /// Passkeys work on this site (it knows its public address).
    pub passkeys_available: bool,
}

/// The second factors of the signed-in user, or of an account that must
/// add one before signing in.
#[utoipa::path(
    get,
    path = "/api/v1/auth/second-factors",
    tag = "second factors",
    responses((status = OK, body = SecondFactors), (status = UNAUTHORIZED, body = ErrorBody)),
    security(("session" = []))
)]
pub async fn second_factors(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    jar: CookieJar,
) -> Result<Json<SecondFactors>, ApiError> {
    let who = enroller(&state, user, &jar).await?;
    let factors = sf::factors(&state.db, who.user_id).await?;
    let role: String = sqlx::query_scalar!("SELECT role FROM users WHERE id = $1", who.user_id)
        .fetch_one(&state.db)
        .await?;
    let passkeys = sqlx::query_as!(
        PasskeyInfo,
        "SELECT id, name, created_at, last_used_at FROM user_passkeys
         WHERE user_id = $1 ORDER BY created_at",
        who.user_id
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(SecondFactors {
        totp: factors.totp,
        passkeys,
        recovery_codes: factors.recovery_codes,
        required: sf::required(&state.settings, &role).await?,
        passkeys_available: state.public_url.is_some(),
    }))
}

/// The answer after adding a second factor.
#[derive(Debug, Serialize, ToSchema)]
pub struct Enrolled {
    /// With the first second factor: ten recovery codes, shown once. Each
    /// signs in once when no other second factor is at hand.
    pub recovery_codes: Option<Vec<String>>,
    /// When adding it finished a sign-in: the new session.
    pub session: Option<SessionInfo>,
}

/// After a second factor was added (`tx` holds it): recovery codes if it
/// was the first, and the session if this finishes a sign-in.
async fn enrolled(
    state: &AppState,
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    who: &Enroller,
    first: bool,
    jar: CookieJar,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let recovery_codes = if first {
        Some(sf::new_recovery_codes(&mut tx, who.user_id).await?)
    } else {
        None
    };
    if let Some(pending) = &who.pending {
        sf::end_pending(&mut *tx, &pending.token_hash).await?;
    }
    tx.commit().await?;
    let (jar, session) = match &who.pending {
        Some(pending) => {
            let user_agent = pending.user_agent.as_deref().or_else(|| {
                headers
                    .get(header::USER_AGENT)
                    .and_then(|v| v.to_str().ok())
            });
            let (jar, info) = start_session(state, jar, who.user_id, user_agent).await?;
            (jar, Some(info))
        }
        None => (jar, None),
    };
    Ok((
        jar,
        Json(Enrolled {
            recovery_codes,
            session,
        }),
    )
        .into_response())
}

// --- Authenticator app ------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct TotpSetup {
    /// The secret in base32, for typing it into the app.
    pub secret: String,
    /// The `otpauth://` link the QR code holds.
    pub uri: String,
    /// The QR code as an SVG document.
    pub qr_svg: String,
}

/// Starts adding an authenticator app: a new secret, as text and QR code.
/// Confirm it with a code from the app (`POST /api/v1/auth/totp`).
#[utoipa::path(
    post,
    path = "/api/v1/auth/totp/start",
    tag = "second factors",
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = TotpSetup),
        (status = CONFLICT, body = ErrorBody, description = "An app is already set up"),
        (status = UNAUTHORIZED, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn start_totp(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    jar: CookieJar,
) -> Result<Json<TotpSetup>, ApiError> {
    let who = enroller(&state, user, &jar).await?;
    let secret = sf::start_totp(&state.db, &state.settings, who.user_id).await?;
    let site = state.settings.get(&crate::settings::SITE_NAME).await?;
    let issuer = if site.trim().is_empty() {
        "Leafshutter"
    } else {
        site.trim()
    };
    let uri = leafshutter_core::second_factor::otpauth_uri(&secret, issuer, &who.username);
    Ok(Json(TotpSetup {
        secret: leafshutter_core::second_factor::base32(&secret),
        qr_svg: sf::qr_svg(&uri)?,
        uri,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct Code {
    /// The six digits from the app (spaces are ignored), or a recovery code
    /// where one is accepted.
    pub code: String,
}

/// Confirms the authenticator app with a code from it. As the first second
/// factor, it comes with recovery codes; for an account that had to add
/// one, it finishes the sign-in.
#[utoipa::path(
    post,
    path = "/api/v1/auth/totp",
    tag = "second factors",
    request_body = Code,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = Enrolled),
        (status = UNAUTHORIZED, body = ErrorBody, description = "Wrong code, or no app being added"),
    ),
    security(("session" = []))
)]
pub async fn confirm_totp(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<Code>,
) -> Result<Response, ApiError> {
    state.limits.hit(&state, Bucket::SignIn, ip).await?;
    let who = enroller(&state, user, &jar).await?;
    let first = !sf::factors(&state.db, who.user_id).await?.any();
    let mut tx = state.db.begin().await?;
    if !sf::check_totp(&mut tx, &state.settings, who.user_id, &body.code, false).await? {
        drop(tx);
        if let Some(p) = &who.pending {
            sf::pending_failed(&state.db, &p.token_hash).await?;
        }
        return Err(ApiError::WrongCode);
    }
    tracing::info!(user = %who.user_id, "authenticator app added");
    enrolled(&state, tx, &who, first, jar, &headers).await
}

/// Removes the authenticator app. Needs the password or a passkey confirmed
/// in the last ten minutes. Where the site requires a second factor, the
/// last one can't be removed.
#[utoipa::path(
    delete,
    path = "/api/v1/auth/totp",
    tag = "second factors",
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = FORBIDDEN, body = ErrorBody, description = "`reauthentication_required`"),
        (status = CONFLICT, body = ErrorBody, description = "The last required second factor"),
    ),
    security(("session" = []))
)]
pub async fn remove_totp(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<StatusCode, ApiError> {
    removal_allowed(&state, &user, |f| f.passkeys > 0).await?;
    let mut tx = state.db.begin().await?;
    sf::remove_totp(&mut tx, user.user_id).await?;
    sf::tidy_after_removal(&mut tx, user.user_id).await?;
    tx.commit().await?;
    tracing::info!(user = %user.user_id, "authenticator app removed");
    Ok(StatusCode::NO_CONTENT)
}

/// Checks that a second factor may be removed: a recent confirmation, and
/// another factor left (`others`) where one is required.
async fn removal_allowed(
    state: &AppState,
    user: &SessionUser,
    others: impl Fn(&sf::Factors) -> bool,
) -> Result<(), ApiError> {
    user.actor()?;
    if user.token_scopes.is_some() {
        return Err(ApiError::TokenScope(Vec::new()));
    }
    if !sf::recently_reauthenticated(&state.db, user.session_id).await? {
        return Err(ApiError::ReauthenticationRequired);
    }
    let factors = sf::factors(&state.db, user.user_id).await?;
    if sf::required(&state.settings, &user.role).await? && !others(&factors) {
        return Err(ApiError::Conflict(
            "this site requires a second factor for your account: add another one first".into(),
        ));
    }
    Ok(())
}

// --- Passkeys --------------------------------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewPasskey {
    /// A name to recognise it by, such as "MacBook" or "Security key".
    pub name: String,
}

/// The browser's part of a passkey ceremony.
#[derive(Debug, Deserialize, ToSchema)]
pub struct PasskeyResponse {
    /// The credential as `PublicKeyCredential.toJSON()` gives it.
    #[schema(value_type = Object)]
    pub credential: serde_json::Value,
}

/// Options for the browser's `navigator.credentials` call, in WebAuthn's
/// JSON form (`publicKey` with base64url fields).
#[derive(Debug, Serialize, ToSchema)]
pub struct PasskeyOptions {
    #[schema(value_type = Object)]
    pub options: serde_json::Value,
}

fn passkey_error(error: impl std::fmt::Display) -> ApiError {
    tracing::info!("passkey refused: {error}");
    ApiError::WrongCode
}

/// Starts adding a passkey. Finish with the browser's answer
/// (`POST /api/v1/auth/passkeys`) within two minutes.
#[utoipa::path(
    post,
    path = "/api/v1/auth/passkeys/start",
    tag = "second factors",
    request_body = NewPasskey,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = PasskeyOptions),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody, description = "`passkeys_unavailable`, or no name"),
        (status = UNAUTHORIZED, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn start_passkey(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    jar: CookieJar,
    Json(body): Json<NewPasskey>,
) -> Result<Json<PasskeyOptions>, ApiError> {
    let who = enroller(&state, user, &jar).await?;
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err(ApiError::Invalid("name: use 1 to 100 characters".into()));
    }
    let webauthn = sf::webauthn(&state).await?;
    let existing: Vec<_> = sf::passkeys(&state.db, who.user_id)
        .await?
        .into_iter()
        .map(|(_, p)| p.cred_id().clone())
        .collect();
    let (options, registration) = webauthn
        .start_passkey_registration(
            who.user_id,
            &who.username,
            &who.display_name,
            Some(existing),
        )
        .map_err(|e| anyhow::anyhow!("passkeys: {e}"))?;
    let mut conn = state.db.acquire().await?;
    sf::save_challenge(
        &mut conn,
        who.owner(),
        "register",
        Some(name),
        &serde_json::to_value(&registration).map_err(anyhow::Error::from)?,
    )
    .await?;
    Ok(Json(PasskeyOptions {
        options: serde_json::to_value(&options).map_err(anyhow::Error::from)?,
    }))
}

/// Finishes adding a passkey with the browser's answer. As the first second
/// factor, it comes with recovery codes; for an account that had to add
/// one, it finishes the sign-in.
#[utoipa::path(
    post,
    path = "/api/v1/auth/passkeys",
    tag = "second factors",
    request_body = PasskeyResponse,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = Enrolled),
        (status = UNAUTHORIZED, body = ErrorBody, description = "Refused, or nothing started"),
    ),
    security(("session" = []))
)]
pub async fn finish_passkey(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<PasskeyResponse>,
) -> Result<Response, ApiError> {
    let who = enroller(&state, user, &jar).await?;
    let webauthn = sf::webauthn(&state).await?;
    let (name, saved) = sf::take_challenge(&state.db, who.owner(), "register")
        .await?
        .ok_or(ApiError::WrongCode)?;
    let registration: PasskeyRegistration =
        serde_json::from_value(saved).map_err(anyhow::Error::from)?;
    let credential: RegisterPublicKeyCredential =
        serde_json::from_value(body.credential).map_err(passkey_error)?;
    let passkey = webauthn
        .finish_passkey_registration(&credential, &registration)
        .map_err(passkey_error)?;
    let first = !sf::factors(&state.db, who.user_id).await?.any();
    let mut tx = state.db.begin().await?;
    sf::add_passkey(
        &mut tx,
        who.user_id,
        name.as_deref().unwrap_or("Passkey"),
        &passkey,
    )
    .await
    .map_err(|e| {
        // The same authenticator twice.
        if e.downcast_ref::<sqlx::Error>().is_some_and(|e| {
            matches!(e, sqlx::Error::Database(d) if d.constraint() == Some("user_passkeys_credential_id_key"))
        }) {
            ApiError::Conflict("this passkey is already added".into())
        } else {
            ApiError::Internal(e)
        }
    })?;
    tracing::info!(user = %who.user_id, "passkey added");
    enrolled(&state, tx, &who, first, jar, &headers).await
}

/// Removes a passkey. Needs the password or a passkey confirmed in the last
/// ten minutes. Where the site requires a second factor, the last one
/// can't be removed.
#[utoipa::path(
    delete,
    path = "/api/v1/auth/passkeys/{id}",
    tag = "second factors",
    params(("id" = Uuid, Path), ("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = NOT_FOUND, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody, description = "`reauthentication_required`"),
        (status = CONFLICT, body = ErrorBody, description = "The last required second factor"),
    ),
    security(("session" = []))
)]
pub async fn remove_passkey(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    removal_allowed(&state, &user, |f| f.totp || f.passkeys > 1).await?;
    let mut tx = state.db.begin().await?;
    let removed = sqlx::query!(
        "DELETE FROM user_passkeys WHERE id = $1 AND user_id = $2",
        id,
        user.user_id
    )
    .execute(&mut *tx)
    .await?;
    if removed.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    sf::tidy_after_removal(&mut tx, user.user_id).await?;
    tx.commit().await?;
    tracing::info!(user = %user.user_id, "passkey removed");
    Ok(StatusCode::NO_CONTENT)
}

// --- Recovery codes ----------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct RecoveryCodes {
    /// Shown once. Each works once; the earlier ones no longer work.
    pub recovery_codes: Vec<String>,
}

/// Makes ten new recovery codes; the earlier ones stop working. Needs the
/// password or a passkey confirmed in the last ten minutes.
#[utoipa::path(
    post,
    path = "/api/v1/auth/recovery-codes",
    tag = "second factors",
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = RecoveryCodes),
        (status = FORBIDDEN, body = ErrorBody, description = "`reauthentication_required`"),
        (status = CONFLICT, body = ErrorBody, description = "No second factor yet"),
    ),
    security(("session" = []))
)]
pub async fn renew_recovery_codes(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<RecoveryCodes>, ApiError> {
    removal_allowed(&state, &user, |_| true).await?;
    if !sf::factors(&state.db, user.user_id).await?.any() {
        return Err(ApiError::Conflict(
            "add a passkey or an authenticator app first".into(),
        ));
    }
    let mut tx = state.db.begin().await?;
    let recovery_codes = sf::new_recovery_codes(&mut tx, user.user_id).await?;
    tx.commit().await?;
    tracing::info!(user = %user.user_id, "new recovery codes");
    Ok(Json(RecoveryCodes { recovery_codes }))
}

// --- Signing in ----------------------------------------------------------------------

/// The second step of signing in: a code from the authenticator app or a
/// recovery code. Five wrong codes end the sign-in; start again with the
/// password.
#[utoipa::path(
    post,
    path = "/api/v1/auth/sign-in/second-factor",
    tag = "auth",
    request_body = Code,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = SessionInfo, description = "Signed in; the session cookie is set"),
        (status = UNAUTHORIZED, body = ErrorBody, description = "Wrong code, or the sign-in expired"),
        (status = TOO_MANY_REQUESTS, body = ErrorBody),
    )
)]
pub async fn sign_in_with_code(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<Code>,
) -> Result<(CookieJar, Json<SessionInfo>), ApiError> {
    state.limits.hit(&state, Bucket::SignIn, ip).await?;
    let pending = verifying(&state, &jar).await?;
    let mut tx = state.db.begin().await?;
    let right = sf::check_totp(&mut tx, &state.settings, pending.user_id, &body.code, true).await?
        || sf::use_recovery_code(&mut *tx, pending.user_id, &body.code).await?;
    if !right {
        drop(tx);
        sf::pending_failed(&state.db, &pending.token_hash).await?;
        return Err(ApiError::WrongCode);
    }
    sf::end_pending(&mut *tx, &pending.token_hash).await?;
    tx.commit().await?;
    finish_sign_in(&state, jar, &pending, &headers).await
}

async fn finish_sign_in(
    state: &AppState,
    jar: CookieJar,
    pending: &Pending,
    headers: &HeaderMap,
) -> Result<(CookieJar, Json<SessionInfo>), ApiError> {
    let user_agent = pending.user_agent.as_deref().or_else(|| {
        headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
    });
    let (jar, info) = start_session(state, jar, pending.user_id, user_agent).await?;
    Ok((jar, Json(info)))
}

/// Starts signing in with a passkey, after the password. Finish with the
/// browser's answer (`POST /api/v1/auth/sign-in/passkey`).
#[utoipa::path(
    post,
    path = "/api/v1/auth/sign-in/passkey/start",
    tag = "auth",
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = PasskeyOptions),
        (status = UNAUTHORIZED, body = ErrorBody, description = "The sign-in expired, or no passkeys"),
    )
)]
pub async fn start_passkey_sign_in(
    State(state): State<AppState>,
    jar: CookieJar,
) -> Result<Json<PasskeyOptions>, ApiError> {
    let pending = verifying(&state, &jar).await?;
    passkey_challenge(
        &state,
        pending.user_id,
        Owner::Pending(&pending.token_hash),
        "authenticate",
    )
    .await
}

async fn passkey_challenge(
    state: &AppState,
    user: Uuid,
    owner: Owner<'_>,
    purpose: &str,
) -> Result<Json<PasskeyOptions>, ApiError> {
    let webauthn = sf::webauthn(state).await?;
    let passkeys: Vec<_> = sf::passkeys(&state.db, user)
        .await?
        .into_iter()
        .map(|(_, p)| p)
        .collect();
    if passkeys.is_empty() {
        return Err(ApiError::WrongCode);
    }
    let (options, authentication) = webauthn
        .start_passkey_authentication(&passkeys)
        .map_err(|e| anyhow::anyhow!("passkeys: {e}"))?;
    let mut conn = state.db.acquire().await?;
    sf::save_challenge(
        &mut conn,
        owner,
        purpose,
        None,
        &serde_json::to_value(&authentication).map_err(anyhow::Error::from)?,
    )
    .await?;
    Ok(Json(PasskeyOptions {
        options: serde_json::to_value(&options).map_err(anyhow::Error::from)?,
    }))
}

/// Checks the browser's answer to a passkey challenge and records the use.
async fn check_passkey(
    state: &AppState,
    user: Uuid,
    owner: Owner<'_>,
    purpose: &str,
    credential: serde_json::Value,
) -> Result<(), ApiError> {
    let webauthn = sf::webauthn(state).await?;
    let (_, saved) = sf::take_challenge(&state.db, owner, purpose)
        .await?
        .ok_or(ApiError::WrongCode)?;
    let authentication: PasskeyAuthentication =
        serde_json::from_value(saved).map_err(anyhow::Error::from)?;
    let credential: PublicKeyCredential =
        serde_json::from_value(credential).map_err(passkey_error)?;
    let result = webauthn
        .finish_passkey_authentication(&credential, &authentication)
        .map_err(passkey_error)?;
    for (id, mut passkey) in sf::passkeys(&state.db, user).await? {
        if passkey.cred_id() == result.cred_id() {
            passkey.update_credential(&result);
            sf::passkey_used(&state.db, id, &passkey).await?;
            return Ok(());
        }
    }
    Err(ApiError::WrongCode)
}

/// The second step of signing in with a passkey.
#[utoipa::path(
    post,
    path = "/api/v1/auth/sign-in/passkey",
    tag = "auth",
    request_body = PasskeyResponse,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = SessionInfo, description = "Signed in; the session cookie is set"),
        (status = UNAUTHORIZED, body = ErrorBody, description = "Refused, or the sign-in expired"),
    )
)]
pub async fn sign_in_with_passkey(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    jar: CookieJar,
    Json(body): Json<PasskeyResponse>,
) -> Result<(CookieJar, Json<SessionInfo>), ApiError> {
    state.limits.hit(&state, Bucket::SignIn, ip).await?;
    let pending = verifying(&state, &jar).await?;
    if let Err(error) = check_passkey(
        &state,
        pending.user_id,
        Owner::Pending(&pending.token_hash),
        "authenticate",
        body.credential,
    )
    .await
    {
        sf::pending_failed(&state.db, &pending.token_hash).await?;
        return Err(error);
    }
    sf::end_pending(&state.db, &pending.token_hash).await?;
    finish_sign_in(&state, jar, &pending, &headers).await
}

// --- Confirming the password or a passkey --------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct Reauthenticate {
    pub password: String,
}

/// Confirms the password, so second factors can be removed for the next ten
/// minutes.
#[utoipa::path(
    post,
    path = "/api/v1/auth/reauthenticate",
    tag = "second factors",
    request_body = Reauthenticate,
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = NO_CONTENT),
        (status = FORBIDDEN, body = ErrorBody, description = "`wrong_password`"),
        (status = TOO_MANY_REQUESTS, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn reauthenticate(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    Json(body): Json<Reauthenticate>,
) -> Result<StatusCode, ApiError> {
    if user.token_scopes.is_some() {
        return Err(ApiError::TokenScope(Vec::new()));
    }
    state.limits.hit(&state, Bucket::SignIn, ip).await?;
    let stored: Option<String> = sqlx::query_scalar!(
        "SELECT password_hash FROM users WHERE id = $1",
        user.user_id
    )
    .fetch_one(&state.db)
    .await?;
    if !state
        .auth
        .passwords
        .verify(&body.password, stored.as_deref())
        .await
    {
        return Err(ApiError::WrongPassword);
    }
    sf::mark_reauthenticated(&state.db, user.session_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Starts confirming with a passkey instead of the password.
#[utoipa::path(
    post,
    path = "/api/v1/auth/reauthenticate/passkey/start",
    tag = "second factors",
    params(("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = PasskeyOptions),
        (status = UNAUTHORIZED, body = ErrorBody, description = "No passkeys"),
    ),
    security(("session" = []))
)]
pub async fn start_passkey_reauthentication(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<PasskeyOptions>, ApiError> {
    if user.token_scopes.is_some() {
        return Err(ApiError::TokenScope(Vec::new()));
    }
    passkey_challenge(
        &state,
        user.user_id,
        Owner::Session(user.session_id),
        "reauthenticate",
    )
    .await
}

/// Confirms with a passkey, so second factors can be removed for the next
/// ten minutes.
#[utoipa::path(
    post,
    path = "/api/v1/auth/reauthenticate/passkey",
    tag = "second factors",
    request_body = PasskeyResponse,
    params(("X-CSRF-Token" = String, Header)),
    responses((status = NO_CONTENT), (status = UNAUTHORIZED, body = ErrorBody)),
    security(("session" = []))
)]
pub async fn reauthenticate_with_passkey(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(body): Json<PasskeyResponse>,
) -> Result<StatusCode, ApiError> {
    if user.token_scopes.is_some() {
        return Err(ApiError::TokenScope(Vec::new()));
    }
    check_passkey(
        &state,
        user.user_id,
        Owner::Session(user.session_id),
        "reauthenticate",
        body.credential,
    )
    .await?;
    sf::mark_reauthenticated(&state.db, user.session_id).await?;
    Ok(StatusCode::NO_CONTENT)
}
