//! End-to-end tests of sign-in, sessions and CSRF through the router.

use std::collections::HashMap;
use std::net::SocketAddr;

use axum::Router;
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

use super::{AppState, router};
use crate::auth::{ACCOUNT_FAILURES, CSRF_COOKIE, IP_ATTEMPTS, SESSION_COOKIE};
use crate::db::new_id;

pub const PASSWORD: &str = "correct horse battery";

/// A browser: keeps cookies between requests.
pub struct Browser {
    app: Router,
    pub cookies: HashMap<String, String>,
    pub user_agent: &'static str,
}

pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Browser {
    pub fn new(state: AppState) -> Self {
        Self::from_address(state, "203.0.113.7:50000")
    }

    /// A browser that has solved the bot check, as every browser that
    /// opened an album has. Tests of the check use [`Self::without_check`].
    pub fn from_address(state: AppState, address: &str) -> Self {
        let mut browser = Self::without_check(state.clone(), address);
        let cookie = crate::check::cookie(&state, time::OffsetDateTime::now_utc(), 6);
        browser
            .cookies
            .insert(cookie.name().to_owned(), cookie.value().to_owned());
        browser
    }

    /// A browser that hasn't solved the bot check.
    pub fn without_check(state: AppState, address: &str) -> Self {
        let address: SocketAddr = address.parse().unwrap();
        Self {
            app: router(state).layer(MockConnectInfo(address)),
            cookies: HashMap::new(),
            user_agent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Safari/605.1.15",
        }
    }

    pub async fn send(
        &mut self,
        method: Method,
        path: &str,
        body: Option<Value>,
        csrf: Option<&str>,
    ) -> Reply {
        let body = body.map(|b| ("application/json", Body::from(b.to_string())));
        self.request(method, path, body, csrf).await
    }

    /// Sends a raw request body (an upload), with the CSRF token.
    pub async fn send_bytes(&mut self, method: Method, path: &str, bytes: Vec<u8>) -> Reply {
        let csrf = self.csrf().await;
        let body = Some(("application/octet-stream", Body::from(bytes)));
        self.request(method, path, body, Some(&csrf)).await
    }

    async fn request(
        &mut self,
        method: Method,
        path: &str,
        body: Option<(&str, Body)>,
        csrf: Option<&str>,
    ) -> Reply {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::USER_AGENT, self.user_agent);
        if !self.cookies.is_empty() {
            let cookie = self
                .cookies
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ");
            request = request.header(header::COOKIE, cookie);
        }
        if let Some(token) = csrf {
            request = request.header("x-csrf-token", token);
        }
        let request = match body {
            Some((content_type, body)) => request
                .header(header::CONTENT_TYPE, content_type)
                .body(body),
            None => request.body(Body::empty()),
        }
        .unwrap();

        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        for set_cookie in headers.get_all(header::SET_COOKIE) {
            let raw = set_cookie.to_str().unwrap();
            let (pair, attributes) = raw.split_once(';').unwrap_or((raw, ""));
            let (name, value) = pair.split_once('=').unwrap();
            if attributes.contains("Max-Age=0") {
                self.cookies.remove(name);
            } else {
                self.cookies.insert(name.to_owned(), value.to_owned());
            }
        }
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Reply {
            status,
            headers,
            body,
        }
    }

    pub async fn get(&mut self, path: &str) -> Reply {
        self.send(Method::GET, path, None, None).await
    }

    /// The CSRF token the API hands out right now.
    pub async fn csrf(&mut self) -> String {
        self.get("/api/v1/auth/session").await.body["csrf_token"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    pub async fn sign_in(&mut self, login: &str, password: &str) -> Reply {
        let token = self.csrf().await;
        self.send(
            Method::POST,
            "/api/v1/auth/sign-in",
            Some(json!({ "login": login, "password": password })),
            Some(&token),
        )
        .await
    }
}

/// Creates a user with [`PASSWORD`]. Returns the user's ID.
pub async fn create_user(state: &AppState, username: &str, role: &str) -> Uuid {
    let id = new_id();
    let hash = state.auth.passwords.hash(PASSWORD).await.unwrap();
    sqlx::query!(
        "INSERT INTO users (id, username, display_name, email, password_hash, role)
         VALUES ($1, $2, $2, $2 || '@example.test', $3, $4)",
        id,
        username,
        hash,
        role,
    )
    .execute(&state.db)
    .await
    .unwrap();
    id
}

#[sqlx::test(migrations = "../../migrations")]
async fn signing_in_sets_a_secure_session_cookie(db: PgPool) {
    let state = AppState::for_tests(db);
    create_user(&state, "anna", "editor").await;
    let mut browser = Browser::new(state);

    let reply = browser.sign_in("anna", PASSWORD).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["user"]["username"], "anna");

    let session_cookie = reply
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|c| c.starts_with(SESSION_COOKIE))
        .unwrap();
    for attribute in ["HttpOnly", "Secure", "SameSite=Lax", "Path=/"] {
        assert!(
            session_cookie.contains(attribute),
            "{session_cookie} lacks {attribute}"
        );
    }
    assert!(
        !session_cookie.contains("Domain"),
        "__Host- cookies have no Domain"
    );

    let me = browser.get("/api/v1/auth/session").await;
    assert_eq!(me.body["user"]["username"], "anna");
    assert_eq!(me.body["user"]["role"], "editor");
}

#[sqlx::test(migrations = "../../migrations")]
async fn email_works_as_login_and_case_is_ignored(db: PgPool) {
    let state = AppState::for_tests(db);
    create_user(&state, "anna", "viewer").await;
    let mut browser = Browser::new(state);
    let reply = browser.sign_in("ANNA@Example.test", PASSWORD).await;
    assert_eq!(reply.status, StatusCode::OK);
}

#[sqlx::test(migrations = "../../migrations")]
async fn unknown_users_and_wrong_passwords_get_the_same_answer(db: PgPool) {
    let state = AppState::for_tests(db);
    create_user(&state, "anna", "editor").await;
    let mut browser = Browser::new(state);

    let wrong_password = browser.sign_in("anna", "wrong password").await;
    let unknown_user = browser.sign_in("nobody", PASSWORD).await;
    assert_eq!(wrong_password.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong_password.status, unknown_user.status);
    assert_eq!(wrong_password.body, unknown_user.body);
    assert!(!browser.cookies.contains_key(SESSION_COOKIE));
}

#[sqlx::test(migrations = "../../migrations")]
async fn deactivated_users_cannot_sign_in_and_lose_their_sessions(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let id = create_user(&state, "anna", "editor").await;
    let mut browser = Browser::new(state.clone());
    assert_eq!(
        browser.sign_in("anna", PASSWORD).await.status,
        StatusCode::OK
    );

    sqlx::query!("UPDATE users SET deactivated = true WHERE id = $1", id)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        browser.get("/api/v1/auth/sessions").await.status,
        StatusCode::UNAUTHORIZED
    );

    let mut other = Browser::new(state);
    let reply = other.sign_in("anna", PASSWORD).await;
    assert_eq!(reply.body["error"], "invalid_credentials");
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_a_hash_of_the_session_token_is_stored(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    create_user(&state, "anna", "editor").await;
    let mut browser = Browser::new(state);
    browser.sign_in("anna", PASSWORD).await;
    let token = browser.cookies[SESSION_COOKIE].clone();

    let dump: Vec<String> = sqlx::query_scalar("SELECT row_to_json(s)::text FROM sessions s")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(dump.len(), 1);
    assert!(!dump[0].contains(&token));
}

#[sqlx::test(migrations = "../../migrations")]
async fn state_changing_requests_need_a_csrf_token(db: PgPool) {
    let state = AppState::for_tests(db);
    create_user(&state, "anna", "editor").await;
    let mut browser = Browser::new(state);
    let body = json!({ "login": "anna", "password": PASSWORD });

    // Before sign-in: the header must match the CSRF cookie.
    let anonymous = browser.csrf().await;
    assert!(browser.cookies.contains_key(CSRF_COOKIE));
    for token in [None, Some("forged"), Some("")] {
        let reply = browser
            .send(
                Method::POST,
                "/api/v1/auth/sign-in",
                Some(body.clone()),
                token,
            )
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "token {token:?}");
        assert_eq!(reply.body["error"], "csrf");
    }
    let reply = browser
        .send(
            Method::POST,
            "/api/v1/auth/sign-in",
            Some(body),
            Some(&anonymous),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let session_token = reply.body["csrf_token"].as_str().unwrap().to_owned();
    assert_ne!(session_token, anonymous);

    // Signed in: only the session's token counts.
    let ended = browser
        .send(
            Method::POST,
            "/api/v1/auth/sessions/end-others",
            None,
            Some(&anonymous),
        )
        .await;
    assert_eq!(ended.status, StatusCode::FORBIDDEN);
    let ended = browser
        .send(
            Method::POST,
            "/api/v1/auth/sessions/end-others",
            None,
            Some(&session_token),
        )
        .await;
    assert_eq!(ended.status, StatusCode::OK);
    assert_eq!(browser.csrf().await, session_token);
}

#[sqlx::test(migrations = "../../migrations")]
async fn sessions_end_after_the_idle_timeout_and_the_lifetime(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    create_user(&state, "anna", "editor").await;
    let mut browser = Browser::new(state);

    browser.sign_in("anna", PASSWORD).await;
    sqlx::query!("UPDATE sessions SET last_used_at = now() - interval '8 days'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        browser.get("/api/v1/auth/sessions").await.status,
        StatusCode::UNAUTHORIZED
    );

    browser.sign_in("anna", PASSWORD).await;
    assert_eq!(
        browser.get("/api/v1/auth/sessions").await.status,
        StatusCode::OK
    );
    sqlx::query!("UPDATE sessions SET expires_at = now() - interval '1 second'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        browser.get("/api/v1/auth/sessions").await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn session_lifetimes_come_from_the_settings(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    state
        .settings
        .set(&crate::settings::SESSION_IDLE_MINUTES, &30, None)
        .await
        .unwrap();
    create_user(&state, "anna", "editor").await;
    let mut browser = Browser::new(state);
    browser.sign_in("anna", PASSWORD).await;
    sqlx::query!("UPDATE sessions SET last_used_at = now() - interval '31 minutes'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        browser.get("/api/v1/auth/sessions").await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn users_see_and_end_their_sessions(db: PgPool) {
    let state = AppState::for_tests(db);
    create_user(&state, "anna", "editor").await;
    let mut laptop = Browser::new(state.clone());
    let mut phone = Browser::new(state.clone());
    phone.user_agent = "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) Version/27.0 Mobile/15E148 Safari/604.1";
    let mut tablet = Browser::new(state);
    laptop.sign_in("anna", PASSWORD).await;
    phone.sign_in("anna", PASSWORD).await;
    tablet.sign_in("anna", PASSWORD).await;

    let list = laptop.get("/api/v1/auth/sessions").await.body;
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list.iter().filter(|s| s["current"] == true).count(), 1);
    assert!(list.iter().any(|s| s["device"] == "Safari on iPhone"));
    assert!(list.iter().all(|s| s["last_used_at"].is_string()));

    // End the phone's session from the laptop.
    let phone_id = list
        .iter()
        .find(|s| s["device"] == "Safari on iPhone")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let token = laptop.csrf().await;
    let path = format!("/api/v1/auth/sessions/{phone_id}");
    assert_eq!(
        laptop
            .send(Method::DELETE, &path, None, Some(&token))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        phone.get("/api/v1/auth/sessions").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        laptop
            .send(Method::DELETE, &path, None, Some(&token))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // End all others: the tablet.
    let reply = laptop
        .send(
            Method::POST,
            "/api/v1/auth/sessions/end-others",
            None,
            Some(&token),
        )
        .await;
    assert_eq!(reply.body["ended"], 1);
    assert_eq!(
        tablet.get("/api/v1/auth/sessions").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        laptop.get("/api/v1/auth/sessions").await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn users_cannot_end_someone_elses_session(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    create_user(&state, "anna", "editor").await;
    create_user(&state, "ben", "editor").await;
    let mut anna = Browser::new(state.clone());
    let mut ben = Browser::new(state);
    anna.sign_in("anna", PASSWORD).await;
    ben.sign_in("ben", PASSWORD).await;
    let bens: Uuid = sqlx::query_scalar(
        "SELECT s.id FROM sessions s JOIN users u ON u.id = s.user_id WHERE u.username = 'ben'",
    )
    .fetch_one(&db)
    .await
    .unwrap();

    let token = anna.csrf().await;
    let reply = anna
        .send(
            Method::DELETE,
            &format!("/api/v1/auth/sessions/{bens}"),
            None,
            Some(&token),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(
        ben.get("/api/v1/auth/sessions").await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn changing_the_password_ends_all_other_sessions(db: PgPool) {
    let state = AppState::for_tests(db);
    create_user(&state, "anna", "editor").await;
    let mut laptop = Browser::new(state.clone());
    let mut phone = Browser::new(state.clone());
    laptop.sign_in("anna", PASSWORD).await;
    phone.sign_in("anna", PASSWORD).await;

    let token = laptop.csrf().await;
    let change =
        |current: &str, new: &str| json!({ "current_password": current, "new_password": new });

    let wrong = laptop
        .send(
            Method::PUT,
            "/api/v1/auth/password",
            Some(change("nope", "a new long password")),
            Some(&token),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    let short = laptop
        .send(
            Method::PUT,
            "/api/v1/auth/password",
            Some(change(PASSWORD, "short")),
            Some(&token),
        )
        .await;
    assert_eq!(short.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        phone.get("/api/v1/auth/sessions").await.status,
        StatusCode::OK,
        "nothing changed yet"
    );

    let ok = laptop
        .send(
            Method::PUT,
            "/api/v1/auth/password",
            Some(change(PASSWORD, "a new long password")),
            Some(&token),
        )
        .await;
    assert_eq!(ok.status, StatusCode::NO_CONTENT);
    assert_eq!(
        phone.get("/api/v1/auth/sessions").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        laptop.get("/api/v1/auth/sessions").await.status,
        StatusCode::OK
    );

    let mut fresh = Browser::new(state);
    assert_eq!(
        fresh.sign_in("anna", PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        fresh.sign_in("anna", "a new long password").await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn signing_out_ends_the_session_and_removes_the_cookie(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    create_user(&state, "anna", "editor").await;
    let mut browser = Browser::new(state);
    browser.sign_in("anna", PASSWORD).await;
    let old_token = browser.cookies[SESSION_COOKIE].clone();

    let csrf = browser.csrf().await;
    let reply = browser
        .send(Method::POST, "/api/v1/auth/sign-out", None, Some(&csrf))
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert!(!browser.cookies.contains_key(SESSION_COOKIE));

    // The old cookie no longer works, even if someone kept it.
    browser.cookies.insert(SESSION_COOKIE.to_owned(), old_token);
    assert_eq!(
        browser.get("/api/v1/auth/sessions").await.status,
        StatusCode::UNAUTHORIZED
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn failed_attempts_per_account_are_limited(db: PgPool) {
    let state = AppState::for_tests(db);
    create_user(&state, "anna", "editor").await;
    for i in 0..ACCOUNT_FAILURES {
        // From different addresses, so only the account limit applies.
        let mut browser = Browser::from_address(state.clone(), &format!("198.51.100.{i}:5000"));
        assert_eq!(
            browser.sign_in("anna", "wrong").await.status,
            StatusCode::UNAUTHORIZED
        );
    }
    let mut browser = Browser::from_address(state.clone(), "198.51.100.200:5000");
    let reply = browser.sign_in("anna", PASSWORD).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(reply.headers.contains_key(header::RETRY_AFTER));

    // Unknown accounts are limited the same way, so the limit reveals nothing.
    for _ in 0..ACCOUNT_FAILURES {
        browser.sign_in("nobody", "wrong").await;
    }
    assert_eq!(
        browser.sign_in("nobody", "wrong").await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn attempts_per_address_are_limited(db: PgPool) {
    let state = AppState::for_tests(db);
    create_user(&state, "anna", "editor").await;
    let mut browser = Browser::new(state.clone());
    for i in 0..IP_ATTEMPTS {
        // Different account names, so only the address limit applies.
        browser.sign_in(&format!("user{i}"), "wrong").await;
    }
    assert_eq!(
        browser.sign_in("anna", PASSWORD).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );

    let mut elsewhere = Browser::from_address(state, "198.51.100.1:5000");
    assert_eq!(
        elsewhere.sign_in("anna", PASSWORD).await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_successful_sign_in_resets_the_account_limit(db: PgPool) {
    let state = AppState::for_tests(db);
    create_user(&state, "anna", "editor").await;
    let mut browser = Browser::new(state);
    for _ in 0..ACCOUNT_FAILURES - 1 {
        browser.sign_in("anna", "wrong").await;
    }
    assert_eq!(
        browser.sign_in("anna", PASSWORD).await.status,
        StatusCode::OK
    );
    for _ in 0..ACCOUNT_FAILURES - 1 {
        browser.sign_in("anna", "wrong").await;
    }
    assert_eq!(
        browser.sign_in("anna", PASSWORD).await.status,
        StatusCode::OK
    );
}
