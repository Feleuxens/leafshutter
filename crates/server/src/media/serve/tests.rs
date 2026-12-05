//! Media delivery (#53): who gets which file, and how.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::json;
use sqlx::PgPool;
use tower::ServiceExt;

use super::url;
use crate::api::AppState;
use crate::api::album_tests::{User, add_item, set_visibility};
use crate::storage::{LOCAL_TARGET, Storage};

const BYTES: &[u8] = b"0123456789abcdefghij";

struct Fixture {
    state: AppState,
    _media: tempfile::TempDir,
}

fn fixture(db: &PgPool) -> Fixture {
    let media = tempfile::tempdir().unwrap();
    let mut state = AppState::for_tests(db.clone());
    state.storage = Arc::new(Storage::new(media.path()).unwrap());
    Fixture {
        state,
        _media: media,
    }
}

/// A photo with an original and one 400 px JPEG derivative. Returns its short
/// ID and the derivative's URL.
async fn photo(f: &Fixture, album: &str) -> (String, String) {
    let short = add_item(&f.state.db, album, "image", None).await;
    for role in ["original", "derivative"] {
        let relative = Storage::random_path("jpeg");
        let source = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(source.path(), BYTES).unwrap();
        f.state.storage.put(source.path(), &relative).unwrap();
        sqlx::query(
            "INSERT INTO media_files (id, item_id, role, item_version, generation, size, format, byte_size, storage_target_id, storage_path)
             SELECT $1, id, $2, 1, 1, CASE WHEN $2 = 'derivative' THEN '400' END, 'jpeg', $3, $4, $5 FROM media_items WHERE short_id = $6",
        )
        .bind(crate::db::new_id())
        .bind(role)
        .bind(BYTES.len() as i64)
        .bind(LOCAL_TARGET)
        .bind(&relative)
        .bind(&short)
        .execute(&f.state.db)
        .await
        .unwrap();
    }
    let key: String = sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
        .bind(&short)
        .fetch_one(&f.state.db)
        .await
        .unwrap();
    (short, url(&key, 1, 1, "400", "jpeg", false))
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Vec<u8>,
}

/// Requests a media URL, as an anonymous visitor or with a user's cookies.
async fn fetch(f: &Fixture, user: Option<&User>, url: &str, extra: &[(&str, &str)]) -> Reply {
    let mut request = Request::builder().method(Method::GET).uri(url);
    if let Some(user) = user {
        let cookie = user
            .browser
            .cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        request = request.header(header::COOKIE, cookie);
    }
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    let response = crate::api::router(f.state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_level_for_every_kind_of_visitor(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let vera = User::new(&f.state, "vera", "viewer").await;
    let mut urls = Vec::new();
    for level in ["public", "unlisted", "private"] {
        let album = anna.album(level).await;
        set_visibility(&db, &album, level).await;
        urls.push((level, photo(&f, &album).await));
    }
    // A trashed photo in a public album, and a photo in a trashed album.
    let public_album: String =
        sqlx::query_scalar("SELECT short_id FROM albums WHERE title = 'public'")
            .fetch_one(&db)
            .await
            .unwrap();
    let (trashed_item, trashed_url) = photo(&f, &public_album).await;
    anna.call(
        Method::DELETE,
        &format!("/api/v1/media/{trashed_item}"),
        None,
    )
    .await;
    let doomed = anna.album("Trashed album").await;
    set_visibility(&db, &doomed, "public").await;
    let (_, in_trashed_album) = photo(&f, &doomed).await;
    anna.call(Method::DELETE, &format!("/api/v1/albums/{doomed}"), None)
        .await;

    // (url, anonymous, viewer, owner)
    let mut cases: Vec<(&str, String, [StatusCode; 3])> = Vec::new();
    for (level, (_, url)) in &urls {
        let expected = match *level {
            "public" | "unlisted" => [StatusCode::OK; 3],
            _ => [StatusCode::NOT_FOUND, StatusCode::NOT_FOUND, StatusCode::OK],
        };
        cases.push((level, url.clone(), expected));
    }
    cases.push(("trashed photo", trashed_url, [StatusCode::NOT_FOUND; 3]));
    cases.push((
        "trashed album",
        in_trashed_album,
        [StatusCode::NOT_FOUND; 3],
    ));

    for (name, url, [anonymous, viewer, owner]) in cases {
        assert_eq!(
            fetch(&f, None, &url, &[]).await.status,
            anonymous,
            "{name}, anonymous"
        );
        assert_eq!(
            fetch(&f, Some(&vera), &url, &[]).await.status,
            viewer,
            "{name}, viewer"
        );
        assert_eq!(
            fetch(&f, Some(&anna), &url, &[]).await.status,
            owner,
            "{name}, owner"
        );
    }
    let reply = fetch(&f, None, &urls[0].1.1, &[]).await;
    assert_eq!(reply.body, BYTES);
}

#[sqlx::test(migrations = "../../migrations")]
async fn originals_old_keys_and_old_versions_return_nothing(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Event").await;
    set_visibility(&db, &album, "unlisted").await;
    let (_, url) = photo(&f, &album).await;
    let key = url.split('/').nth(2).unwrap().to_owned();

    for wrong in [
        format!("/media/{key}/1-1/original.jpeg"),
        format!("/media/{key}/2-1/400.jpeg"),
        format!("/media/{key}/1-2/400.jpeg"),
        format!("/media/{key}/1-1/400.webp"),
        format!("/media/{key}/1-1/400.svg"),
        format!("/media/{key}/x-1/400.jpeg"),
        "/media/notakey/1-1/400.jpeg".to_owned(),
        "/media/AAAAAAAAAAAAAAAAAAAAAA/1-1/400.jpeg".to_owned(),
    ] {
        assert_eq!(
            fetch(&f, Some(&anna), &wrong, &[]).await.status,
            StatusCode::NOT_FOUND,
            "{wrong}"
        );
    }
    assert_eq!(fetch(&f, None, &url, &[]).await.status, StatusCode::OK);

    // A new unlisted link renews the media key: the old URL stops working.
    anna.call(Method::POST, &format!("/api/v1/albums/{album}/link"), None)
        .await;
    assert_eq!(
        fetch(&f, None, &url, &[]).await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn caching_etags_and_ranges(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let public = anna.album("Public").await;
    set_visibility(&db, &public, "public").await;
    let private = anna.album("Private").await;
    let (_, public_url) = photo(&f, &public).await;
    let (_, private_url) = photo(&f, &private).await;

    let reply = fetch(&f, None, &public_url, &[]).await;
    let h = &reply.headers;
    assert_eq!(h[header::CONTENT_TYPE], "image/jpeg");
    assert!(
        h[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    assert!(
        h[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("s-maxage=86400")
    );
    assert_eq!(h["x-robots-tag"], "noindex");
    let etag = h[header::ETAG].to_str().unwrap().to_owned();

    let private_reply = fetch(&f, Some(&anna), &private_url, &[]).await;
    assert!(
        private_reply.headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .starts_with("private")
    );
    assert_eq!(private_reply.headers["x-robots-tag"], "noindex");

    let cached = fetch(&f, None, &public_url, &[("if-none-match", &etag)]).await;
    assert_eq!(cached.status, StatusCode::NOT_MODIFIED);
    assert!(cached.body.is_empty());

    let part = fetch(&f, None, &public_url, &[("range", "bytes=2-5")]).await;
    assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.body, b"2345");
    assert_eq!(part.headers[header::CONTENT_RANGE], "bytes 2-5/20");
    let tail = fetch(&f, None, &public_url, &[("range", "bytes=-3")]).await;
    assert_eq!(tail.body, b"hij");
    let rest = fetch(&f, None, &public_url, &[("range", "bytes=15-")]).await;
    assert_eq!(rest.body, b"fghij");
    let beyond = fetch(&f, None, &public_url, &[("range", "bytes=50-60")]).await;
    assert_eq!(beyond.status, StatusCode::RANGE_NOT_SATISFIABLE);
}

/// The stored effective visibility must always match the rules in core:
/// every combination of levels along a path, then moves and the trash.
#[sqlx::test(migrations = "../../migrations")]
async fn stored_effective_visibility_follows_every_change(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;

    async fn check(db: &PgPool) {
        let ids: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM albums")
            .fetch_all(db)
            .await
            .unwrap();
        for id in ids {
            let path = crate::albums::path(db, id).await.unwrap();
            let effective = crate::albums::effective_on_path(&path).remove(&id).unwrap();
            let stored: (String, Option<uuid::Uuid>, bool, bool) = sqlx::query_as(
                "SELECT effective_visibility, effective_secret_album, effective_locked, effective_trashed FROM albums WHERE id = $1",
            )
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap();
            assert_eq!(
                stored.0,
                crate::albums::visibility_name(effective.visibility),
                "{}",
                path[0].title
            );
            assert_eq!(stored.1, effective.secret_of, "{}", path[0].title);
            assert_eq!(stored.2, !effective.passwords.is_empty());
            assert_eq!(
                stored.3,
                path.iter().any(|p| p.trashed),
                "{}",
                path[0].title
            );
        }
    }

    let levels = ["public", "unlisted", "private"];
    let top = anna.album("Top").await;
    let middle = anna.child(&top, "Middle").await;
    let bottom = anna.child(&middle, "Bottom").await;
    for a in levels {
        for b in levels {
            for c in levels {
                for (album, level) in [(&top, a), (&middle, b), (&bottom, c)] {
                    anna.call(
                        Method::PUT,
                        &format!("/api/v1/albums/{album}/visibility"),
                        Some(json!({ "visibility": level })),
                    )
                    .await;
                }
                check(&db).await;
            }
        }
    }

    let other = anna.album("Other").await;
    anna.call(
        Method::PUT,
        &format!("/api/v1/albums/{other}/visibility"),
        Some(json!({ "visibility": "unlisted" })),
    )
    .await;
    anna.move_to(&middle, Some(&other)).await;
    check(&db).await;
    anna.move_to(&middle, None).await;
    check(&db).await;
    anna.call(Method::DELETE, &format!("/api/v1/albums/{middle}"), None)
        .await;
    check(&db).await;
    anna.call(
        Method::POST,
        &format!("/api/v1/albums/{middle}/restore"),
        None,
    )
    .await;
    check(&db).await;
    sqlx::query("UPDATE albums SET password_hash = 'x' WHERE short_id = $1")
        .bind(&middle)
        .execute(&db)
        .await
        .unwrap();
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM albums WHERE short_id = $1")
        .bind(&middle)
        .fetch_one(&db)
        .await
        .unwrap();
    crate::albums::refresh_effective(&mut db.acquire().await.unwrap(), id)
        .await
        .unwrap();
    check(&db).await;
}

/// Adds a 400 px HDR version to a photo made by [`photo`] and marks the
/// photo processed. Returns the HDR version's URL.
async fn add_hdr_version(f: &Fixture, short: &str) -> String {
    let relative = Storage::random_path("jpeg");
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), BYTES).unwrap();
    f.state.storage.put(source.path(), &relative).unwrap();
    sqlx::query(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, size, width, height, format, is_hdr,
                                  byte_size, storage_target_id, storage_path)
         SELECT $1, id, 'derivative', 1, 1, '400', 400, 300, 'jpeg', true, $2, $3, $4 FROM media_items WHERE short_id = $5",
    )
    .bind(crate::db::new_id())
    .bind(BYTES.len() as i64)
    .bind(LOCAL_TARGET)
    .bind(&relative)
    .bind(short)
    .execute(&f.state.db)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE media_files SET width = 400, height = 300 FROM media_items m
         WHERE media_files.item_id = m.id AND m.short_id = $1;",
    )
    .bind(short)
    .execute(&f.state.db)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE media_items SET processed_at = now(), hdr_format = 'gain_map' WHERE short_id = $1",
    )
    .bind(short)
    .execute(&f.state.db)
    .await
    .unwrap();
    let key: String = sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
        .bind(short)
        .fetch_one(&f.state.db)
        .await
        .unwrap();
    url(&key, 1, 1, "400", "jpeg", true)
}

/// Whether the photo's image lists an HDR version.
async fn lists_hdr(f: &Fixture, short: &str) -> bool {
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(short)
        .fetch_one(&f.state.db)
        .await
        .unwrap();
    let images =
        crate::media::images::for_items(&f.state.db, &[id], f.state.hdr_delivery().await.unwrap())
            .await
            .unwrap();
    let image = &images[&id];
    assert!(
        image.sources.iter().any(|s| !s.hdr),
        "the SDR version is always there"
    );
    image
        .sources
        .iter()
        .any(|s| s.hdr && s.url.ends_with("-hdr.jpeg"))
}

#[sqlx::test(migrations = "../../migrations")]
async fn hdr_versions_follow_the_instance_and_photo_settings(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Sunset").await;
    set_visibility(&db, &album, "public").await;
    let (short, sdr) = photo(&f, &album).await;
    let hdr = add_hdr_version(&f, &short).await;

    assert_eq!(fetch(&f, None, &hdr, &[]).await.status, StatusCode::OK);
    assert!(lists_hdr(&f, &short).await);

    // Off for this photo: SDR only.
    sqlx::query("UPDATE media_items SET hdr_enabled = false WHERE short_id = $1")
        .bind(&short)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        fetch(&f, None, &hdr, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(fetch(&f, None, &sdr, &[]).await.status, StatusCode::OK);
    assert!(!lists_hdr(&f, &short).await);

    // Off for the instance: SDR only, whatever the photo says.
    sqlx::query("UPDATE media_items SET hdr_enabled = true WHERE short_id = $1")
        .bind(&short)
        .execute(&db)
        .await
        .unwrap();
    f.state
        .settings
        .set(&crate::settings::HDR_DELIVERY, &false, None)
        .await
        .unwrap();
    assert_eq!(
        fetch(&f, None, &hdr, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(fetch(&f, None, &sdr, &[]).await.status, StatusCode::OK);
    assert!(!lists_hdr(&f, &short).await);

    f.state
        .settings
        .set(&crate::settings::HDR_DELIVERY, &true, None)
        .await
        .unwrap();
    assert_eq!(fetch(&f, None, &hdr, &[]).await.status, StatusCode::OK);
    assert!(lists_hdr(&f, &short).await);

    // The HDR suffix never reaches an SDR file, nor the other way round.
    let wrong = sdr.replace("400.jpeg", "400-hdr.webp");
    assert_eq!(
        fetch(&f, None, &wrong, &[]).await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn hdr_versions_have_the_same_access_rules(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Family").await;
    set_visibility(&db, &album, "public").await;
    let (short, _) = photo(&f, &album).await;
    let hdr = add_hdr_version(&f, &short).await;
    assert_eq!(fetch(&f, None, &hdr, &[]).await.status, StatusCode::OK);

    // A private album: only the owner gets the file.
    set_visibility(&db, &album, "private").await;
    assert_eq!(
        fetch(&f, None, &hdr, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fetch(&f, Some(&anna), &hdr, &[]).await.status,
        StatusCode::OK
    );

    // A renewed media key: the old URL leads nowhere, for everyone.
    sqlx::query("UPDATE media_items SET media_key = $2 WHERE short_id = $1")
        .bind(&short)
        .bind("A".repeat(22))
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        fetch(&f, Some(&anna), &hdr, &[]).await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_purged_photo_leaves_no_media_behind(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let (short, sdr) = photo(&f, &album).await;
    let hdr = add_hdr_version(&f, &short).await;
    assert_eq!(fetch(&f, None, &sdr, &[]).await.status, StatusCode::OK);

    // Deleted for good, skipping the trash.
    let reply = anna
        .call(
            axum::http::Method::DELETE,
            &format!("/api/v1/media/{short}?permanently=true"),
            None,
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    for url in [&sdr, &hdr] {
        assert_eq!(
            fetch(&f, Some(&anna), url, &[]).await.status,
            StatusCode::NOT_FOUND,
            "{url}"
        );
    }
    let files: i64 = sqlx::query_scalar("SELECT count(*) FROM media_files")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(files, 0, "no record left");
    let left = walk(f.state.storage.root.as_path());
    assert!(left.is_empty(), "stored files left: {left:?}");
}

/// Every file below `dir`.
fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(walk(&path));
            } else {
                found.push(path);
            }
        }
    }
    found
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_private_media_depends_on_the_session(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let (_, url) = photo(&f, &album).await;
    let stale = [("cookie", "__Host-ls_session=not-a-session")];
    assert_eq!(
        fetch(&f, None, &url, &stale).await.status,
        StatusCode::OK,
        "public: the cookie isn't even looked at"
    );
    set_visibility(&db, &album, "private").await;
    assert_eq!(
        fetch(&f, None, &url, &stale).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fetch(&f, Some(&anna), &url, &[]).await.status,
        StatusCode::OK
    );
}
