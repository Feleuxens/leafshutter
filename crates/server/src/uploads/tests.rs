//! The tusd hook: who may upload what.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

use crate::api::AppState;
use crate::api::album_tests::User;

/// Calls the hook the way tusd does. `headers` are the browser's.
pub(super) async fn hook(
    state: &AppState,
    secret: &str,
    kind: &str,
    upload: Value,
    headers: Value,
) -> (StatusCode, Value) {
    let body = json!({
        "Type": kind,
        "Event": { "Upload": upload, "HTTPRequest": { "Method": "POST", "URI": "/upload/", "RemoteAddr": "127.0.0.1:1", "Header": headers } },
    });
    let request = Request::post(format!("/api/internal/tusd?secret={secret}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = crate::api::router(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// The headers a signed-in browser sends with its upload.
pub(super) async fn browser_headers(user: &mut User) -> Value {
    let token = user.browser.csrf().await;
    let cookie = user
        .browser
        .cookies
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    json!({ "Cookie": [cookie], "X-Csrf-Token": [token] })
}

fn new_upload(album: &str, filename: &str, size: i64) -> Value {
    json!({
        "ID": "",
        "Size": size,
        "SizeIsDeferred": false,
        "Offset": 0,
        "MetaData": { "album": album, "filename": filename, "filetype": "", "timeZone": "Europe/Berlin", "lastModified": "1747476000000" },
    })
}

fn rejection(body: &Value) -> (i64, String) {
    assert_eq!(body["RejectUpload"], true, "{body}");
    let response = &body["HTTPResponse"];
    let inner: Value = serde_json::from_str(response["Body"].as_str().unwrap()).unwrap();
    (
        response["StatusCode"].as_i64().unwrap(),
        inner["error"].as_str().unwrap().to_owned(),
    )
}

#[sqlx::test(migrations = "../../migrations")]
async fn hook_calls_without_the_secret_are_refused(db: PgPool) {
    let state = AppState::for_tests(db);
    let (status, _) = hook(
        &state,
        "wrong",
        "pre-create",
        new_upload("x", "a.jpg", 1),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = hook(
        &state,
        "",
        "pre-create",
        new_upload("x", "a.jpg", 1),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_allowed_upload_gets_a_random_id_and_is_recorded(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let headers = browser_headers(&mut anna).await;

    let (status, body) = hook(
        &state,
        "test-hook-secret",
        "pre-create",
        new_upload(&album, "IMG_1.jpg", 5_000_000),
        headers,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["ChangeFileInfo"]["ID"].as_str().unwrap();
    assert_eq!(id.len(), 22);
    assert!(body.get("RejectUpload").is_none());

    let row: (String, i64, Value) =
        sqlx::query_as("SELECT filename, declared_size, options FROM uploads WHERE tus_id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(row.0, "IMG_1.jpg");
    assert_eq!(row.1, 5_000_000);
    assert_eq!(row.2["time_zone"], "Europe/Berlin");
    assert_eq!(row.2["last_modified_ms"], 1_747_476_000_000i64);
    assert_eq!(row.2["add_duplicates"], false);
}

#[sqlx::test(migrations = "../../migrations")]
async fn uploads_need_a_session_a_csrf_token_and_write_access(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "editor").await;
    let mut vera = User::new(&state, "vera", "viewer").await;
    let album = anna.album("Event").await;
    let upload = new_upload(&album, "a.jpg", 1000);

    let (_, body) = hook(
        &state,
        "test-hook-secret",
        "pre-create",
        upload.clone(),
        json!({}),
    )
    .await;
    assert_eq!(rejection(&body), (401, "unauthorized".into()));

    let mut headers = browser_headers(&mut anna).await;
    headers["X-Csrf-Token"] = json!(["forged"]);
    let (_, body) = hook(
        &state,
        "test-hook-secret",
        "pre-create",
        upload.clone(),
        headers,
    )
    .await;
    assert_eq!(rejection(&body), (403, "csrf".into()));

    // Ben can't see Anna's private album; for him it doesn't exist.
    let headers = browser_headers(&mut ben).await;
    let (_, body) = hook(
        &state,
        "test-hook-secret",
        "pre-create",
        upload.clone(),
        headers,
    )
    .await;
    assert_eq!(rejection(&body), (404, "not_found".into()));

    crate::api::album_tests::set_visibility(&db, &album, "public").await;
    let headers = browser_headers(&mut vera).await;
    let (_, body) = hook(&state, "test-hook-secret", "pre-create", upload, headers).await;
    assert_eq!(
        rejection(&body),
        (403, "forbidden".into()),
        "viewers change nothing"
    );

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM uploads")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0, "refused uploads leave no record");
}

#[sqlx::test(migrations = "../../migrations")]
async fn declared_sizes_are_checked_against_the_limits(db: PgPool) {
    let state = AppState::for_tests(db);
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let headers = browser_headers(&mut anna).await;
    let mb = 1024 * 1024;

    let cases = [
        (new_upload(&album, "big.jpg", 201 * mb), Some("too_large")),
        (new_upload(&album, "fits.jpg", 200 * mb), None),
        (new_upload(&album, "film.mov", 201 * mb), None),
        (
            new_upload(&album, "film.mov", 10_241 * mb),
            Some("too_large"),
        ),
        (
            new_upload(&album, "notes.txt", 10),
            Some("unsupported_type"),
        ),
    ];
    for (upload, expected) in cases {
        let name = upload["MetaData"]["filename"].clone();
        let (_, body) = hook(
            &state,
            "test-hook-secret",
            "pre-create",
            upload,
            headers.clone(),
        )
        .await;
        match expected {
            Some(code) => assert_eq!(rejection(&body), (422, code.to_owned()), "{name}"),
            None => assert!(body.get("RejectUpload").is_none(), "{name}: {body}"),
        }
    }

    let mut deferred = new_upload(&album, "a.jpg", 0);
    deferred["SizeIsDeferred"] = json!(true);
    deferred["Size"] = Value::Null;
    let (_, body) = hook(&state, "test-hook-secret", "pre-create", deferred, headers).await;
    assert_eq!(rejection(&body).0, 422);
}

#[sqlx::test(migrations = "../../migrations")]
async fn cancelled_and_stale_uploads_are_removed(db: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::for_tests(db.clone());
    state.uploads = std::sync::Arc::new(crate::uploads::UploadConfig {
        dir: dir.path().to_owned(),
        hook_secret: Some("test-hook-secret".into()),
    });
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Event").await;
    let headers = browser_headers(&mut anna).await;

    let mut ids = Vec::new();
    for name in ["cancelled.jpg", "stale.jpg", "fresh.jpg"] {
        let (_, body) = hook(
            &state,
            "test-hook-secret",
            "pre-create",
            new_upload(&album, name, 100),
            headers.clone(),
        )
        .await;
        let id = body["ChangeFileInfo"]["ID"].as_str().unwrap().to_owned();
        std::fs::write(dir.path().join(&id), b"data").unwrap();
        std::fs::write(dir.path().join(format!("{id}.info")), b"{}").unwrap();
        ids.push(id);
    }
    let orphan = dir.path().join("leftover-from-a-crash");
    std::fs::write(&orphan, b"x").unwrap();
    let day_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(25 * 3600);
    std::fs::File::options()
        .write(true)
        .open(&orphan)
        .unwrap()
        .set_modified(day_ago)
        .unwrap();

    // The client cancels the first upload.
    let mut cancelled = new_upload(&album, "cancelled.jpg", 100);
    cancelled["ID"] = json!(ids[0]);
    let (status, _) = hook(
        &state,
        "test-hook-secret",
        "post-terminate",
        cancelled,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!dir.path().join(&ids[0]).exists());

    // The second one is older than a day.
    sqlx::query("UPDATE uploads SET created_at = now() - interval '25 hours' WHERE tus_id = $1")
        .bind(&ids[1])
        .execute(&db)
        .await
        .unwrap();
    let removed = crate::uploads::remove_stale(&db, dir.path()).await.unwrap();
    assert_eq!(removed, 2, "the stale upload and the orphan");
    assert!(
        !dir.path().join(&ids[1]).exists() && !dir.path().join(format!("{}.info", ids[1])).exists()
    );
    assert!(!orphan.exists());
    assert!(dir.path().join(&ids[2]).exists(), "fresh uploads stay");
    let left: Vec<String> = sqlx::query_scalar("SELECT tus_id FROM uploads")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(left, [ids[2].clone()]);
}

#[test]
fn declared_kinds_come_from_type_or_name() {
    use crate::uploads::{DeclaredKind, declared_kind};
    assert_eq!(
        declared_kind(Some("image/heic"), "x"),
        Some(DeclaredKind::Image)
    );
    assert_eq!(
        declared_kind(Some("video/quicktime"), "x"),
        Some(DeclaredKind::Video)
    );
    assert_eq!(
        declared_kind(None, "IMG_8021.HEIC"),
        Some(DeclaredKind::Image)
    );
    assert_eq!(
        declared_kind(Some(""), "clip.MOV"),
        Some(DeclaredKind::Video)
    );
    assert_eq!(declared_kind(None, "notes.txt"), None);
    assert_eq!(declared_kind(None, "no-extension"), None);
}
