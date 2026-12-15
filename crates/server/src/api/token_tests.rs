//! API tokens (#20): made once, stored as a hash, limited to their scopes
//! and to their user's rights, no CSRF token or bot check, revocable.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

use super::AppState;
use super::album_tests::{User, set_visibility};
use super::auth_tests::Reply;

/// Makes a token for a signed-in user. Returns the token and its ID.
pub(crate) async fn make(
    user: &mut User,
    scopes: &[&str],
    expires_at: Option<&str>,
) -> (String, String) {
    let reply = user
        .call(
            Method::POST,
            "/api/v1/auth/tokens",
            Some(json!({ "name": "Script", "scopes": scopes, "expires_at": expires_at })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    (
        reply.body["token"].as_str().unwrap().to_owned(),
        reply.body["id"].as_str().unwrap().to_owned(),
    )
}

/// A request with a token and nothing else: no cookies (so no session and
/// no bot check), no CSRF token. `cookie` adds a cookie header.
pub(crate) async fn call(
    state: &AppState,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
    cookie: Option<&str>,
) -> Reply {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => request.body(Body::empty()),
    }
    .unwrap();
    let response = super::router(state.clone())
        .layer(axum::extract::connect_info::MockConnectInfo(
            "198.51.100.4:4000".parse::<std::net::SocketAddr>().unwrap(),
        ))
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        headers,
        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_token_is_shown_once_and_stored_as_a_hash(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let (token, id) = make(&mut anna, &["albums:read"], None).await;
    assert!(token.starts_with("lsh_"), "{token}");
    assert_eq!(token.len(), 47);

    let list = anna.get("/api/v1/auth/tokens").await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.body[0]["id"], id.as_str());
    assert_eq!(list.body[0]["hint"], &token[..8]);
    assert_eq!(list.body[0]["scopes"], json!(["albums:read"]));
    assert!(list.body[0].get("token").is_none());
    assert!(!list.to_string_contains(&token));

    let stored: Vec<u8> = sqlx::query_scalar("SELECT token_hash FROM api_tokens")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(stored, crate::auth::session::hash_token(&token));
    let dump: String = sqlx::query_scalar("SELECT row_to_json(t)::text FROM api_tokens t")
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(
        !dump.contains(&token[4..]),
        "the token itself is never stored"
    );

    // Never used yet; using it shows when.
    assert!(list.body[0]["last_used_at"].is_null());
    let reply = call(
        &state,
        &token,
        Method::GET,
        "/api/v1/admin/albums",
        None,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let list = anna.get("/api/v1/auth/tokens").await;
    assert!(list.body[0]["last_used_at"].is_string());
}

trait ContainsToken {
    fn to_string_contains(&self, needle: &str) -> bool;
}

impl ContainsToken for Reply {
    fn to_string_contains(&self, needle: &str) -> bool {
        self.body.to_string().contains(needle)
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn tokens_do_only_what_their_scopes_name(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let (reader, _) = make(&mut anna, &["albums:read"], None).await;
    let (writer, _) = make(&mut anna, &["albums:read", "albums:write"], None).await;
    let new_album = || Some(json!({ "title": "From a script" }));

    // Writing needs albums:write, and no CSRF token.
    let refused = call(
        &state,
        &reader,
        Method::POST,
        "/api/v1/albums",
        new_album(),
        None,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert_eq!(refused.body["error"], "insufficient_scope");
    assert_eq!(refused.body["params"]["scopes"], "albums:write");
    let made = call(
        &state,
        &writer,
        Method::POST,
        "/api/v1/albums",
        new_album(),
        None,
    )
    .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.body);

    // Routes that name no scope take no tokens at all: account, tokens,
    // users, settings.
    for (method, path, body) in [
        (Method::GET, "/api/v1/auth/tokens", None),
        (
            Method::POST,
            "/api/v1/auth/tokens",
            Some(json!({ "name": "More", "scopes": ["albums:write"] })),
        ),
        (Method::GET, "/api/v1/auth/sessions", None),
        (Method::GET, "/api/v1/profile", None),
        (Method::GET, "/api/v1/admin/settings", None),
    ] {
        let reply = call(&state, &writer, method.clone(), path, body, None).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{method} {path}: {}",
            reply.body
        );
        assert_eq!(reply.body["error"], "insufficient_scope");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_token_never_has_more_rights_than_its_user(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut vera = User::new(&state, "vera", "viewer").await;
    let mut anna = User::new(&state, "anna", "editor").await;
    let (viewer_token, _) = make(&mut vera, &["albums:read", "albums:write"], None).await;
    let (anna_token, _) = make(&mut anna, &["albums:read", "albums:write"], None).await;
    let private = anna.album("Private").await;

    // A viewer's token can't create albums, whatever its scopes say.
    let reply = call(
        &state,
        &viewer_token,
        Method::POST,
        "/api/v1/albums",
        Some(json!({ "title": "Mine" })),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.body["error"], "forbidden");
    // Nor see other users' private albums.
    let path = format!("/api/v1/albums/{private}");
    let reply = call(&state, &viewer_token, Method::GET, &path, None, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);

    // A lower role takes rights away at once.
    let reply = call(&state, &anna_token, Method::GET, &path, None, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    sqlx::query("UPDATE users SET role = 'viewer' WHERE username = 'anna'")
        .execute(&db)
        .await
        .unwrap();
    let reply = call(
        &state,
        &anna_token,
        Method::PATCH,
        &path,
        Some(json!({ "title": "Renamed" })),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);

    // A deactivated user's tokens stop working.
    sqlx::query("UPDATE users SET deactivated = true WHERE username = 'anna'")
        .execute(&db)
        .await
        .unwrap();
    let reply = call(&state, &anna_token, Method::GET, &path, None, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../../migrations")]
async fn revoked_expired_and_unknown_tokens_get_nothing(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let (token, id) = make(&mut anna, &["albums:read"], None).await;
    let (soon, _) = make(&mut anna, &["albums:read"], Some("2099-01-01T00:00:00Z")).await;
    let path = "/api/v1/admin/albums";

    assert_eq!(
        call(&state, &soon, Method::GET, path, None, None)
            .await
            .status,
        StatusCode::OK
    );
    sqlx::query("UPDATE api_tokens SET expires_at = now() - interval '1 second' WHERE hint = $1")
        .bind(&soon[..8])
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        call(&state, &soon, Method::GET, path, None, None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    let list = anna.get("/api/v1/auth/tokens").await;
    assert!(
        list.body
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["expired"] == true)
    );

    let reply = anna
        .call(Method::DELETE, &format!("/api/v1/auth/tokens/{id}"), None)
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(
        call(&state, &token, Method::GET, path, None, None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );

    // A wrong token is refused, even next to a valid session cookie: the
    // token alone decides.
    let cookie = anna
        .browser
        .cookies
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    let wrong = format!("lsh_{}", "x".repeat(43));
    assert_eq!(
        call(&state, &wrong, Method::GET, path, None, Some(&cookie))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    // Expiry in the past is refused when making one.
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/auth/tokens",
            Some(json!({ "name": "Old", "scopes": ["albums:read"], "expires_at": "2000-01-01T00:00:00Z" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/auth/tokens",
            Some(json!({ "name": "None", "scopes": [] })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrations = "../../migrations")]
async fn token_requests_skip_the_bot_check(db: PgPool) {
    let f = crate::testing::fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let (token, _) = make(&mut anna, &["albums:read"], None).await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let (photo, _) = crate::testing::stored_photo(&f.state, &album, None).await;
    let key: String = sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
        .bind(&photo)
        .fetch_one(&db)
        .await
        .unwrap();

    // Without the check's cookie, visitors get `check_required`; the token
    // doesn't.
    let path = format!("/api/v1/albums/{album}/media");
    let mut first = super::auth_tests::Browser::without_check(f.state.clone(), "198.51.100.9:1");
    assert_eq!(first.get(&path).await.body["error"], "check_required");
    let reply = call(&f.state, &token, Method::GET, &path, None, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // Media above the preview size too.
    let file = crate::media::serve::url(&key, 1, 1, "400", "jpeg", false);
    f.state
        .settings
        .set(&crate::settings::PREVIEW_SIZE, &200, None)
        .await
        .unwrap();
    let mut visitor = super::auth_tests::Browser::without_check(f.state.clone(), "198.51.100.9:1");
    let fetched = visitor.get(&file).await;
    assert_eq!(
        fetched.status,
        StatusCode::FORBIDDEN,
        "visitors need the check"
    );
    let reply = call(&f.state, &token, Method::GET, &file, None, None).await;
    assert_eq!(reply.status, StatusCode::OK);
}

#[sqlx::test(migrations = "../../migrations")]
async fn tokens_load_private_media_their_user_may_see(db: PgPool) {
    let f = crate::testing::fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut otto = User::new(&f.state, "otto", "editor").await;
    let (anna_token, _) = make(&mut anna, &["albums:read"], None).await;
    let (otto_token, _) = make(&mut otto, &["albums:read"], None).await;
    let album = anna.album("Private").await;
    let (photo, _) = crate::testing::stored_photo(&f.state, &album, None).await;
    let key: String = sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
        .bind(&photo)
        .fetch_one(&db)
        .await
        .unwrap();
    let file = crate::media::serve::url(&key, 1, 1, "400", "jpeg", false);
    assert_eq!(
        call(&f.state, &anna_token, Method::GET, &file, None, None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        call(&f.state, &otto_token, Method::GET, &file, None, None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn uploads_take_tokens_with_the_upload_scope(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let (uploader, _) = make(&mut anna, &["media:upload"], None).await;
    let (reader, _) = make(&mut anna, &["albums:read"], None).await;
    let upload = json!({
        "ID": "", "Size": 1000, "SizeIsDeferred": false, "Offset": 0,
        "MetaData": { "album": album, "filename": "IMG_1.jpg", "filetype": "" },
    });
    let headers = |token: &str| json!({ "Authorization": [format!("Bearer {token}")] });

    let (status, body) = crate::uploads::tests::hook(
        &state,
        "test-hook-secret",
        "pre-create",
        upload.clone(),
        headers(&uploader),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("RejectUpload").is_none(), "{body}");

    let (_, body) = crate::uploads::tests::hook(
        &state,
        "test-hook-secret",
        "pre-create",
        upload,
        headers(&reader),
    )
    .await;
    assert_eq!(body["RejectUpload"], true, "{body}");
    assert_eq!(body["HTTPResponse"]["StatusCode"], 403);
}

#[test]
fn account_and_admin_routes_take_no_tokens() {
    use leafshutter_core::tokens::Scope;
    let scopes = |method: Method, path: &str| super::token_scopes(&method, path);
    assert_eq!(
        scopes(Method::GET, "/api/v1/albums/{id}"),
        [Scope::AlbumsRead]
    );
    assert_eq!(scopes(Method::POST, "/api/v1/albums"), [Scope::AlbumsWrite]);
    assert_eq!(
        scopes(Method::GET, "/api/v1/uploads/defaults"),
        [Scope::MediaUpload]
    );
    for (method, path) in [
        (Method::POST, "/api/v1/auth/tokens"),
        (Method::DELETE, "/api/v1/auth/tokens/{id}"),
        (Method::POST, "/api/v1/auth/password"),
        (Method::GET, "/api/v1/admin/users"),
        (Method::PUT, "/api/v1/admin/settings/{key}"),
        (Method::POST, "/api/v1/admin/ownership"),
        (Method::POST, "/api/v1/admin/trash/empty"),
    ] {
        assert!(scopes(method.clone(), path).is_empty(), "{method} {path}");
    }
}
