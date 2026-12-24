//! Second factors (#19): adding them, signing in with them, the admin
//! requirement, removing them, and the command line's way back in.

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use webauthn_authenticator_rs::AuthenticatorBackend;
use webauthn_authenticator_rs::softpasskey::SoftPasskey;
use webauthn_rs::prelude::{CreationChallengeResponse, RequestChallengeResponse, Url};

use super::AppState;
use super::auth_tests::{Browser, PASSWORD, Reply, create_user};
use crate::second_factor::PENDING_COOKIE;

const ORIGIN: &str = "https://photos.example.test";

async fn call(browser: &mut Browser, method: Method, path: &str, body: Option<Value>) -> Reply {
    let csrf = browser.csrf().await;
    browser.send(method, path, body, Some(&csrf)).await
}

fn decode_base32(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let (mut buffer, mut bits, mut out) = (0u32, 0u32, Vec::new());
    for c in text.bytes() {
        let value = ALPHABET.iter().position(|&a| a == c).unwrap() as u32;
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

/// The app's code for the step `offset` steps from now.
fn code(secret: &[u8], offset: i64) -> String {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let step = u64::try_from(now / 30 + offset).unwrap();
    format!("{:06}", leafshutter_core::second_factor::code(secret, step))
}

/// Adds an authenticator app for the signed-in (or enrolling) browser.
/// Returns the secret, the code that confirmed it and the answer. Reuse that
/// code to test repeats: a new one differs once the 30-second step is over.
async fn add_totp(browser: &mut Browser) -> (Vec<u8>, String, Reply) {
    let setup = call(browser, Method::POST, "/api/v1/auth/totp/start", None).await;
    assert_eq!(setup.status, StatusCode::OK, "{}", setup.body);
    assert!(
        setup.body["uri"]
            .as_str()
            .unwrap()
            .starts_with("otpauth://totp/")
    );
    assert!(setup.body["qr_svg"].as_str().unwrap().starts_with("<svg"));
    let secret = decode_base32(setup.body["secret"].as_str().unwrap());
    let wrong = call(
        browser,
        Method::POST,
        "/api/v1/auth/totp",
        Some(json!({ "code": "000000" })),
    )
    .await;
    assert_eq!(wrong.body["error"], "wrong_code");
    let used = code(&secret, 0);
    let confirmed = call(
        browser,
        Method::POST,
        "/api/v1/auth/totp",
        Some(json!({ "code": used })),
    )
    .await;
    (secret, used, confirmed)
}

async fn signed_in_as(browser: &mut Browser) -> Value {
    browser.get("/api/v1/auth/session").await.body["user"]["username"].clone()
}

async fn sign_out(browser: &mut Browser) {
    call(browser, Method::POST, "/api/v1/auth/sign-out", None).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_authenticator_app_guards_the_sign_in(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    create_user(&state, "anna", "editor").await;
    let mut browser = Browser::from_address(state.clone(), "10.70.0.1:1");
    assert_eq!(
        browser.sign_in("anna", PASSWORD).await.status,
        StatusCode::OK
    );

    let (secret, used_code, confirmed) = add_totp(&mut browser).await;
    assert_eq!(confirmed.status, StatusCode::OK, "{}", confirmed.body);
    let codes: Vec<String> =
        serde_json::from_value(confirmed.body["recovery_codes"].clone()).unwrap();
    assert_eq!(
        codes.len(),
        10,
        "the first second factor brings recovery codes"
    );
    assert_eq!(confirmed.body["session"], Value::Null);
    let status = browser.get("/api/v1/auth/second-factors").await;
    assert_eq!(status.body["totp"], true);
    assert_eq!(status.body["recovery_codes"], 10);
    let again = call(&mut browser, Method::POST, "/api/v1/auth/totp/start", None).await;
    assert_eq!(again.status, StatusCode::CONFLICT);

    // The password alone no longer makes a session.
    sign_out(&mut browser).await;
    let step = browser.sign_in("anna", PASSWORD).await;
    assert_eq!(step.status, StatusCode::ACCEPTED, "{}", step.body);
    assert_eq!(step.body["step"], "second_factor");
    assert_eq!(step.body["methods"], json!(["totp", "recovery_code"]));
    assert!(browser.cookies.contains_key(PENDING_COOKIE));
    assert_eq!(signed_in_as(&mut browser).await, Value::Null);

    // The code used when adding the app doesn't work twice; the next does.
    let used = call(
        &mut browser,
        Method::POST,
        "/api/v1/auth/sign-in/second-factor",
        Some(json!({ "code": used_code })),
    )
    .await;
    assert_eq!(used.body["error"], "wrong_code");
    let next = code(&secret, 1);
    let spaced = format!("{} {}", &next[..3], &next[3..]);
    let reply = call(
        &mut browser,
        Method::POST,
        "/api/v1/auth/sign-in/second-factor",
        Some(json!({ "code": spaced })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(signed_in_as(&mut browser).await, "anna");
    assert!(!browser.cookies.contains_key(PENDING_COOKIE));

    // A recovery code works once.
    for expected in [StatusCode::OK, StatusCode::UNAUTHORIZED] {
        sign_out(&mut browser).await;
        browser.sign_in("anna", PASSWORD).await;
        let reply = call(
            &mut browser,
            Method::POST,
            "/api/v1/auth/sign-in/second-factor",
            Some(json!({ "code": codes[0].to_uppercase() })),
        )
        .await;
        assert_eq!(reply.status, expected, "{}", reply.body);
    }

    // Five wrong codes end the pending sign-in.
    let mut fresh = Browser::from_address(state.clone(), "10.70.0.2:1");
    fresh.sign_in("anna", PASSWORD).await;
    for _ in 0..5 {
        call(
            &mut fresh,
            Method::POST,
            "/api/v1/auth/sign-in/second-factor",
            Some(json!({ "code": "123456" })),
        )
        .await;
    }
    let late = call(
        &mut fresh,
        Method::POST,
        "/api/v1/auth/sign-in/second-factor",
        Some(json!({ "code": codes[1] })),
    )
    .await;
    assert_eq!(
        late.body["error"], "unauthorized",
        "start again with the password"
    );

    // Removing the app needs the password confirmed first.
    let mut session = Browser::from_address(state.clone(), "10.70.0.3:1");
    session.sign_in("anna", PASSWORD).await;
    call(
        &mut session,
        Method::POST,
        "/api/v1/auth/sign-in/second-factor",
        Some(json!({ "code": codes[2] })),
    )
    .await;
    let refused = call(&mut session, Method::DELETE, "/api/v1/auth/totp", None).await;
    assert_eq!(refused.body["error"], "reauthentication_required");
    let wrong = call(
        &mut session,
        Method::POST,
        "/api/v1/auth/reauthenticate",
        Some(json!({ "password": "not it" })),
    )
    .await;
    assert_eq!(wrong.body["error"], "wrong_password");
    let right = call(
        &mut session,
        Method::POST,
        "/api/v1/auth/reauthenticate",
        Some(json!({ "password": PASSWORD })),
    )
    .await;
    assert_eq!(right.status, StatusCode::NO_CONTENT);
    let renewed = call(
        &mut session,
        Method::POST,
        "/api/v1/auth/recovery-codes",
        None,
    )
    .await;
    assert_eq!(renewed.body["recovery_codes"].as_array().unwrap().len(), 10);
    let removed = call(&mut session, Method::DELETE, "/api/v1/auth/totp", None).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    let status = session.get("/api/v1/auth/second-factors").await;
    assert_eq!(status.body["totp"], false);
    assert_eq!(
        status.body["recovery_codes"], 0,
        "the last factor takes the codes along"
    );
    sign_out(&mut session).await;
    assert_eq!(
        session.sign_in("anna", PASSWORD).await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn admins_must_add_a_second_factor_when_the_site_requires_one(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    state
        .settings
        .set(&crate::settings::REQUIRE_SECOND_FACTOR, &true, None)
        .await
        .unwrap();
    create_user(&state, "olga", "owner").await;
    create_user(&state, "omar", "admin").await;
    create_user(&state, "anna", "editor").await;

    // Editors aren't affected.
    let mut anna = Browser::from_address(state.clone(), "10.71.0.1:1");
    assert_eq!(anna.sign_in("anna", PASSWORD).await.status, StatusCode::OK);

    // The owner adds one before getting a session.
    let mut olga = Browser::from_address(state.clone(), "10.71.0.2:1");
    let step = olga.sign_in("olga", PASSWORD).await;
    assert_eq!(step.status, StatusCode::ACCEPTED, "{}", step.body);
    assert_eq!(step.body["step"], "add_second_factor");
    assert_eq!(signed_in_as(&mut olga).await, Value::Null);
    let status = olga.get("/api/v1/auth/second-factors").await;
    assert_eq!(status.body["required"], true, "{}", status.body);
    // Nothing else works yet.
    assert_eq!(
        olga.get("/api/v1/admin/users").await.status,
        StatusCode::UNAUTHORIZED
    );
    let (_, _, enrolled) = add_totp(&mut olga).await;
    assert_eq!(enrolled.status, StatusCode::OK, "{}", enrolled.body);
    assert_eq!(enrolled.body["session"]["user"]["username"], "olga");
    assert_eq!(
        enrolled.body["recovery_codes"].as_array().unwrap().len(),
        10
    );
    assert_eq!(signed_in_as(&mut olga).await, "olga");

    // The user list shows who still lacks one.
    let users = olga.get("/api/v1/admin/users").await;
    let entry = |name: &str| {
        users
            .body
            .as_array()
            .unwrap()
            .iter()
            .find(|u| u["username"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(entry("olga")["totp"], true);
    assert_eq!(entry("olga")["second_factor_missing"], false);
    assert_eq!(entry("omar")["second_factor_missing"], true);
    assert_eq!(entry("anna")["second_factor_missing"], false);

    // The last required factor stays.
    call(
        &mut olga,
        Method::POST,
        "/api/v1/auth/reauthenticate",
        Some(json!({ "password": PASSWORD })),
    )
    .await;
    let refused = call(&mut olga, Method::DELETE, "/api/v1/auth/totp", None).await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "../../migrations")]
async fn passkeys_sign_in_and_confirm(db: PgPool) {
    let mut state = AppState::for_tests(db.clone());
    create_user(&state, "anna", "editor").await;

    // Without the public address, passkeys can't work.
    let mut browser = Browser::from_address(state.clone(), "10.72.0.1:1");
    browser.sign_in("anna", PASSWORD).await;
    let unavailable = call(
        &mut browser,
        Method::POST,
        "/api/v1/auth/passkeys/start",
        Some(json!({ "name": "Laptop" })),
    )
    .await;
    assert_eq!(unavailable.body["error"], "passkeys_unavailable");

    state.public_url = Some(Arc::from(ORIGIN));
    let origin = Url::parse(ORIGIN).unwrap();
    let mut key = SoftPasskey::new(true);
    let mut browser = Browser::from_address(state.clone(), "10.72.0.2:1");
    browser.sign_in("anna", PASSWORD).await;
    let start = call(
        &mut browser,
        Method::POST,
        "/api/v1/auth/passkeys/start",
        Some(json!({ "name": "Laptop" })),
    )
    .await;
    assert_eq!(start.status, StatusCode::OK, "{}", start.body);
    let options: CreationChallengeResponse =
        serde_json::from_value(start.body["options"].clone()).unwrap();
    let credential = key
        .perform_register(origin.clone(), options.public_key, 60_000)
        .unwrap();
    let added = call(
        &mut browser,
        Method::POST,
        "/api/v1/auth/passkeys",
        Some(json!({ "credential": credential })),
    )
    .await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    assert_eq!(added.body["recovery_codes"].as_array().unwrap().len(), 10);
    let status = browser.get("/api/v1/auth/second-factors").await;
    assert_eq!(status.body["passkeys"][0]["name"], "Laptop");
    let passkey_id = status.body["passkeys"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Signing in: password, then the passkey.
    sign_out(&mut browser).await;
    let step = browser.sign_in("anna", PASSWORD).await;
    assert_eq!(step.body["methods"], json!(["passkey", "recovery_code"]));
    let start = call(
        &mut browser,
        Method::POST,
        "/api/v1/auth/sign-in/passkey/start",
        None,
    )
    .await;
    assert_eq!(start.status, StatusCode::OK, "{}", start.body);
    let options: RequestChallengeResponse =
        serde_json::from_value(start.body["options"].clone()).unwrap();
    let assertion = key
        .perform_auth(origin.clone(), options.public_key, 60_000)
        .unwrap();
    let signed_in = call(
        &mut browser,
        Method::POST,
        "/api/v1/auth/sign-in/passkey",
        Some(json!({ "credential": assertion })),
    )
    .await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.body);
    assert_eq!(signed_in_as(&mut browser).await, "anna");
    // The same answer doesn't work twice.
    let replay = call(
        &mut browser,
        Method::POST,
        "/api/v1/auth/reauthenticate/passkey",
        Some(json!({ "credential": assertion })),
    )
    .await;
    assert_eq!(replay.status, StatusCode::UNAUTHORIZED);

    // Confirming with the passkey allows removing it.
    let start = call(
        &mut browser,
        Method::POST,
        "/api/v1/auth/reauthenticate/passkey/start",
        None,
    )
    .await;
    let options: RequestChallengeResponse =
        serde_json::from_value(start.body["options"].clone()).unwrap();
    let assertion = key
        .perform_auth(origin, options.public_key, 60_000)
        .unwrap();
    let confirmed = call(
        &mut browser,
        Method::POST,
        "/api/v1/auth/reauthenticate/passkey",
        Some(json!({ "credential": assertion })),
    )
    .await;
    assert_eq!(
        confirmed.status,
        StatusCode::NO_CONTENT,
        "{}",
        confirmed.body
    );
    let removed = call(
        &mut browser,
        Method::DELETE,
        &format!("/api/v1/auth/passkeys/{passkey_id}"),
        None,
    )
    .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    assert_eq!(
        browser.get("/api/v1/auth/second-factors").await.body["passkeys"],
        json!([])
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_command_line_removes_second_factors(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    create_user(&state, "anna", "admin").await;
    let mut browser = Browser::from_address(state.clone(), "10.73.0.1:1");
    browser.sign_in("anna", PASSWORD).await;
    let (_, _, confirmed) = add_totp(&mut browser).await;
    assert_eq!(confirmed.status, StatusCode::OK);

    crate::owner::reset_password(
        &db,
        &state.auth.passwords,
        "anna",
        "a brand new password",
        false,
    )
    .await
    .unwrap();
    let mut after = Browser::from_address(state.clone(), "10.73.0.2:1");
    let step = after.sign_in("anna", "a brand new password").await;
    assert_eq!(
        step.status,
        StatusCode::ACCEPTED,
        "a new password keeps the second factor"
    );

    crate::owner::reset_password(
        &db,
        &state.auth.passwords,
        "anna",
        "another new password",
        true,
    )
    .await
    .unwrap();
    let mut after = Browser::from_address(state.clone(), "10.73.0.3:1");
    let reply = after.sign_in("anna", "another new password").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let left = crate::second_factor::factors(
        &db,
        uuid::Uuid::parse_str(reply.body["user"]["id"].as_str().unwrap()).unwrap(),
    )
    .await
    .unwrap();
    assert!(!left.any() && left.recovery_codes == 0);
}
