//! Originals as stored, with all their metadata: only for the album's
//! owner and admins, with tokens only through the scope `media:originals`,
//! whatever the album lets visitors download.

use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::json;
use sqlx::PgPool;
use tower::ServiceExt;

use super::AppState;
use super::album_tests::{User, set_visibility};
use super::token_tests::make;
use crate::testing::{BYTES, fixture, stored_photo};

/// A request with a token and nothing else. Returns the raw answer.
async fn fetch(
    state: &AppState,
    token: &str,
    path: &str,
    range: Option<&str>,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut request = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if let Some(range) = range {
        request = request.header(header::RANGE, range);
    }
    let response = super::router(state.clone())
        .layer(axum::extract::connect_info::MockConnectInfo(
            "198.51.100.4:4000".parse::<std::net::SocketAddr>().unwrap(),
        ))
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, bytes.to_vec())
}

async fn share(owner: &mut User, album: &str, username: &str, role: &str) {
    let reply = owner
        .call(
            Method::PUT,
            &format!("/api/v1/albums/{album}/shares/{username}"),
            Some(json!({ "role": role })),
        )
        .await;
    assert!(reply.status.is_success(), "{}", reply.body);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_album_owner_gets_the_original_unchanged(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    let (item, _) = stored_photo(&f.state, &album, None).await;
    sqlx::query("UPDATE media_items SET original_filename = 'IMG_0112.JPG' WHERE short_id = $1")
        .bind(&item)
        .execute(&db)
        .await
        .unwrap();
    let (token, _) = make(&mut anna, &["media:originals"], None).await;
    let path = format!("/api/v1/media/{item}/original");

    let (status, headers, bytes) = fetch(&f.state, &token, &path, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, BYTES);
    assert_eq!(headers[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
    assert!(
        headers[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .contains("IMG_0112.JPG"),
        "{headers:?}"
    );
    // Not counted as a download.
    let counted: i64 = sqlx::query_scalar("SELECT count(*) FROM media_counts")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(counted, 0);

    // A dropped transfer continues where it stopped.
    let (status, _, bytes) = fetch(&f.state, &token, &path, Some("bytes=10-")).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(bytes, &BYTES[10..]);

    // After metadata removal or a replacement, it's the current version.
    let relative = crate::storage::Storage::random_path("jpeg");
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), b"cleaned").unwrap();
    f.state.storage.put(source.path(), &relative).unwrap();
    sqlx::query(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, format, byte_size, storage_target_id, storage_path)
         SELECT $1, id, 'original', 2, 1, 'jpeg', 7, $2, $3 FROM media_items WHERE short_id = $4",
    )
    .bind(crate::db::new_id())
    .bind(crate::storage::LOCAL_TARGET)
    .bind(&relative)
    .bind(&item)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("UPDATE media_items SET version = 2 WHERE short_id = $1")
        .bind(&item)
        .execute(&db)
        .await
        .unwrap();
    let (status, _, bytes) = fetch(&f.state, &token, &path, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, b"cleaned");

    // Nothing from the trash.
    sqlx::query("UPDATE media_items SET trashed_at = now() WHERE short_id = $1")
        .bind(&item)
        .execute(&db)
        .await
        .unwrap();
    let (status, _, _) = fetch(&f.state, &token, &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_the_album_owner_and_admins_get_originals(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut eddi = User::new(&f.state, "eddi", "editor").await;
    let mut otto = User::new(&f.state, "otto", "editor").await;
    let mut adam = User::new(&f.state, "adam", "admin").await;
    let album = anna.album("Race").await;
    // An editor of the album (shares are for private albums) doesn't get
    // them.
    share(&mut anna, &album, "eddi", "editor").await;
    let (item, _) = stored_photo(&f.state, &album, None).await;
    let path = format!("/api/v1/media/{item}/original");
    let (token, _) = make(&mut eddi, &["media:originals"], None).await;
    let (status, _, _) = fetch(&f.state, &token, &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Public, and visitors may download in full size: still not for them.
    set_visibility(&db, &album, "public").await;
    sqlx::query("UPDATE albums SET downloads = 'full' WHERE short_id = $1")
        .bind(&album)
        .execute(&db)
        .await
        .unwrap();

    // The owner's token needs the scope.
    let (other_scopes, _) = make(
        &mut anna,
        &["albums:read", "albums:write", "media:upload"],
        None,
    )
    .await;
    let (status, _, body) = fetch(&f.state, &other_scopes, &path, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"], "insufficient_scope");
    assert_eq!(body["params"]["scopes"], "media:originals");

    for (user, expected) in [
        (&mut otto, StatusCode::NOT_FOUND),
        (&mut adam, StatusCode::OK),
    ] {
        let (token, _) = make(user, &["media:originals"], None).await;
        let (status, _, _) = fetch(&f.state, &token, &path, None).await;
        assert_eq!(status, expected);
    }
}
