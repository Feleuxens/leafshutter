//! Album archives (#57): what they hold, who gets them, when they are
//! reused, refused and deleted.

use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::*;
use crate::api::album_tests::{User, secret_of, set_visibility};
use crate::api::auth_tests::Browser;
use crate::media::downloads::tests::{PRIVATE, set_downloads, tag, tags_of, uploaded};
use crate::testing::{Fixture, small_fixture, test_image};

fn archive(album: &str) -> String {
    format!("/api/v1/albums/{album}/archive")
}

/// Runs the queued archive jobs.
async fn run_jobs(f: &Fixture) -> usize {
    let payloads: Vec<Value> =
        sqlx::query_scalar("DELETE FROM jobs WHERE kind = $1 RETURNING payload")
            .bind(BUILD_ARCHIVE)
            .fetch_all(&f.state.db)
            .await
            .unwrap();
    for payload in &payloads {
        job(
            JobContext::for_tests(f.state.db.clone(), payload.clone()),
            Arc::clone(&f.media),
        )
        .await
        .unwrap();
    }
    payloads.len()
}

async fn post(visitor: &mut Browser, path: &str) -> crate::api::auth_tests::Reply {
    let csrf = visitor.csrf().await;
    visitor.send(Method::POST, path, None, Some(&csrf)).await
}

/// Asks for the archive, builds it, and returns the downloaded ZIP's
/// entries: name and bytes.
async fn built(f: &Fixture, visitor: &mut Browser, album: &str) -> Vec<(String, Vec<u8>)> {
    let reply = post(visitor, &archive(album)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["state"], "building");
    assert_eq!(run_jobs(f).await, 1);
    let status = visitor.get(&archive(album)).await;
    assert_eq!(status.body["state"], "ready", "{}", status.body);
    assert_eq!(status.body["progress"], 1.0);
    let url = status.body["download"].as_str().unwrap().to_owned();
    let reply = fetch_raw(f, visitor, &url).await;
    assert_eq!(reply.0, StatusCode::OK);
    assert_eq!(reply.1, "application/zip");
    assert!(reply.2.contains(".zip"), "{}", reply.2);
    entries(&reply.3)
}

/// GET with the visitor's cookies, keeping the body as bytes.
async fn fetch_raw(
    f: &Fixture,
    visitor: &Browser,
    url: &str,
) -> (StatusCode, String, String, Vec<u8>) {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let cookie = visitor
        .cookies
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    let request = axum::http::Request::get(url)
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = crate::api::router(f.state.clone())
        .layer(axum::extract::connect_info::MockConnectInfo(
            "198.51.100.30:1".parse::<std::net::SocketAddr>().unwrap(),
        ))
        .oneshot(request)
        .await
        .unwrap();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .map(|v| v.to_str().unwrap().to_owned())
            .unwrap_or_default()
    };
    let (status, kind, disposition) = (
        response.status(),
        header("content-type"),
        header("content-disposition"),
    );
    let body = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, kind, disposition, body)
}

fn entries(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut file = archive.by_index(i).unwrap();
            assert_eq!(file.compression(), zip::CompressionMethod::Stored);
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            (file.name().unwrap().into_owned(), bytes)
        })
        .collect()
}

async fn photo(f: &Fixture, album: &str, dir: &Path, name: &str) -> String {
    let file = test_image(dir, name, 1200, 800, &[]);
    tag(&file, PRIVATE);
    uploaded(f, album, &file).await.1
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_archive_holds_what_single_downloads_give(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let src = tempfile::tempdir().unwrap();
    let first = photo(&f, &album, src.path(), "start.jpg").await;
    photo(&f, &album, src.path(), "finish.jpg").await;
    sqlx::query("UPDATE media_items SET title = 'Start' WHERE short_id = $1")
        .bind(&first)
        .execute(&db)
        .await
        .unwrap();
    let mut visitor = Browser::new(f.state.clone());

    // Off by default: no archive.
    assert_eq!(
        visitor.get(&archive(&album)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        post(&mut visitor, &archive(&album)).await.status,
        StatusCode::NOT_FOUND
    );

    // Web size: the largest derivative of each photo, which carries only
    // colour profile and copyright.
    set_downloads(&mut anna, &album, "web").await;
    assert_eq!(visitor.get(&archive(&album)).await.body["state"], "none");
    let web = built(&f, &mut visitor, &album).await;
    assert_eq!(web.len(), 2);
    let names: Vec<&str> = web.iter().map(|(n, _)| n.as_str()).collect();
    assert!(names.contains(&"Race - Start.jpg"), "{names:?}");
    for (name, bytes) in &web {
        let path = src.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let tags = tags_of(&path);
        // The largest size up to the photo's 1200 pixels, as a single
        // web-size download.
        assert_eq!(tags["File:ImageWidth"], 800, "{name}");
        let text = tags.to_string();
        for hidden in ["50.9375", "SERIAL-123", "Photomator", "Canon EOS R7"] {
            assert!(!text.contains(hidden), "{hidden} in {name}");
        }
    }

    // Full resolution: the originals without what the album hides.
    set_downloads(&mut anna, &album, "full").await;
    let reply = anna
        .call(
            Method::PATCH,
            &format!("/api/v1/albums/{album}"),
            Some(json!({ "metadata_shown": ["camera"] })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let full = built(&f, &mut visitor, &album).await;
    assert_eq!(full.len(), 2);
    for (name, bytes) in &full {
        let path = src.path().join(format!("full-{name}"));
        std::fs::write(&path, bytes).unwrap();
        let tags = tags_of(&path);
        let text = tags.to_string();
        assert_eq!(
            tags["IFD0:Model"], "Canon EOS R7",
            "the album shows the camera"
        );
        for hidden in ["50.9375", "SERIAL-123", "Photomator", "RF 50mm"] {
            assert!(!text.contains(hidden), "{hidden} in {name}");
        }
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn archives_are_reused_until_the_album_changes(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    set_downloads(&mut anna, &album, "web").await;
    let src = tempfile::tempdir().unwrap();
    photo(&f, &album, src.path(), "start.jpg").await;
    let mut visitor = Browser::new(f.state.clone());
    built(&f, &mut visitor, &album).await;
    let first: (Uuid, String) = sqlx::query_as("SELECT id, storage_path FROM album_archives")
        .fetch_one(&db)
        .await
        .unwrap();

    // Asked again: the same archive, no new job.
    let reply = post(&mut visitor, &archive(&album)).await;
    assert_eq!(reply.body["state"], "ready");
    assert_eq!(run_jobs(&f).await, 0);
    assert!(
        clean(&db, &f.media.storage, &f.state.settings)
            .await
            .unwrap()
            == 0
    );

    // The album changes: the old archive is no longer served, and the
    // worker deletes it with its file.
    let reply = anna
        .call(
            Method::PATCH,
            &format!("/api/v1/albums/{album}"),
            Some(json!({ "title": "Race 2026" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let status = visitor.get(&archive(&album)).await;
    assert_eq!(status.body["state"], "none");
    let old_url = format!("/api/v1/albums/{album}/archive/download");
    assert_eq!(
        fetch_raw(&f, &visitor, &old_url).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        clean(&db, &f.media.storage, &f.state.settings)
            .await
            .unwrap(),
        1
    );
    assert!(!f.media.storage.path(&first.1).unwrap().exists());

    // Not downloaded within the expiry: deleted too.
    built(&f, &mut visitor, &album).await;
    sqlx::query("UPDATE album_archives SET last_requested_at = now() - interval '25 hours'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        clean(&db, &f.media.storage, &f.state.settings)
            .await
            .unwrap(),
        1
    );
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM album_archives")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn purging_a_photo_deletes_the_archives_that_hold_it(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    set_downloads(&mut anna, &album, "web").await;
    let src = tempfile::tempdir().unwrap();
    let short = photo(&f, &album, src.path(), "start.jpg").await;
    let mut visitor = Browser::new(f.state.clone());
    built(&f, &mut visitor, &album).await;
    let path: String = sqlx::query_scalar("SELECT storage_path FROM album_archives")
        .fetch_one(&db)
        .await
        .unwrap();
    let item: Uuid = sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(&short)
        .fetch_one(&db)
        .await
        .unwrap();
    crate::trash::purge_items(&db, &f.media.storage, &[item])
        .await
        .unwrap();
    assert!(!f.media.storage.path(&path).unwrap().exists());
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM album_archives")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn archives_follow_the_album_rules(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let private = anna.album("Private").await;
    let unlisted = anna.album("Unlisted").await;
    set_visibility(&db, &unlisted, "unlisted").await;
    for album in [&private, &unlisted] {
        set_downloads(&mut anna, album, "web").await;
        crate::testing::stored_photo(&f.state, album, None).await;
    }
    let mut visitor = Browser::new(f.state.clone());
    // Private: nothing for visitors, as for an album that doesn't exist.
    assert_eq!(
        visitor.get(&archive(&private)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        post(&mut visitor, &archive(&private)).await.status,
        StatusCode::NOT_FOUND
    );
    // Unlisted: only with the secret.
    assert_eq!(
        visitor.get(&archive(&unlisted)).await.status,
        StatusCode::NOT_FOUND
    );
    let secret = secret_of(&db, &unlisted).await;
    let with_secret = format!("{}?secret={secret}", archive(&unlisted));
    let reply = visitor.get(&with_secret).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    // Without the bot check: `check_required`.
    let mut unchecked = Browser::without_check(f.state.clone(), "198.51.100.40:1");
    assert_eq!(
        unchecked.get(&with_secret).await.body["error"],
        "check_required"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn archives_larger_than_the_limit_are_refused(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    set_downloads(&mut anna, &album, "full").await;
    let (short, _) = crate::testing::stored_photo(&f.state, &album, None).await;
    sqlx::query("UPDATE media_items SET processed_at = now() WHERE short_id = $1;")
        .bind(&short)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE media_files SET byte_size = 30 * 1024 * 1024, width = 4000, height = 3000
         WHERE role = 'original'",
    )
    .execute(&db)
    .await
    .unwrap();
    f.state
        .settings
        .set(&crate::settings::ARCHIVE_MAX_MEGABYTES, &20, None)
        .await
        .unwrap();
    let mut visitor = Browser::new(f.state.clone());
    let reply = post(&mut visitor, &archive(&album)).await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.body["error"], "archive_too_large");
    assert_eq!(reply.body["params"]["limit"], "20");
    assert_eq!(run_jobs(&f).await, 0, "nothing is built");
}

#[sqlx::test(migrations = "../../migrations")]
async fn albums_can_leave_videos_out_of_archives(db: PgPool) {
    let f = small_fixture(&db).await;
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_downloads(&mut anna, &album, "web").await;
    // A processed photo and a processed video with a web-size rendition.
    let (photo, _) = crate::testing::stored_photo(&f.state, &album, None).await;
    let video = crate::api::album_tests::add_item(&db, &album, "video", None).await;
    sqlx::query(
        "UPDATE media_items SET processed_at = now() WHERE short_id IN ($1, $2);
         ",
    )
    .bind(&photo)
    .bind(&video)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("UPDATE media_files SET width = 400, height = 300 WHERE role = 'derivative'")
        .execute(&db)
        .await
        .unwrap();
    for (name, role) in [("master.m3u8", "playlist"), ("720/index.m3u8", "playlist")] {
        sqlx::query(
            "INSERT INTO media_files (id, item_id, role, item_version, generation, name, width, height,
                                      format, byte_size, storage_target_id, storage_path)
             SELECT $1, id, $2, 1, 1, $3, 1280, 720, 'm3u8', 10, $4, $5 FROM media_items WHERE short_id = $6",
        )
        .bind(crate::db::new_id())
        .bind(role)
        .bind(name)
        .bind(LOCAL_TARGET)
        .bind(Storage::random_path("m3u8"))
        .bind(&video)
        .execute(&db)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, format, byte_size, storage_target_id, storage_path)
         SELECT $1, id, 'original', 1, 1, 'mp4', 10, $2, $3 FROM media_items WHERE short_id = $4",
    )
    .bind(crate::db::new_id())
    .bind(LOCAL_TARGET)
    .bind(Storage::random_path("mp4"))
    .bind(&video)
    .execute(&db)
    .await
    .unwrap();

    let row = crate::albums::by_short_id(&db, &album)
        .await
        .unwrap()
        .unwrap();
    let policy = f.state.metadata_default().await.unwrap();
    let with = content(&db, &row, &policy).await.unwrap();
    let kinds: Vec<&str> = with.entries.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(with.entries.len(), 2, "{kinds:?}");

    let reply = anna
        .call(
            Method::PATCH,
            &format!("/api/v1/albums/{album}"),
            Some(json!({ "archive_videos": false })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["archive_videos"], false);
    let row = crate::albums::by_short_id(&db, &album)
        .await
        .unwrap()
        .unwrap();
    let without = content(&db, &row, &policy).await.unwrap();
    assert_eq!(without.entries.len(), 1);
    assert_eq!(without.entries[0].short_id, photo);
    assert_ne!(with.key, without.key, "a changed choice is another archive");
}

#[test]
fn names_in_an_archive_are_unique_and_readable() {
    let mut taken = std::collections::HashSet::new();
    assert_eq!(
        unique_name(&mut taken, "Race - Start.jpg".into()),
        "Race - Start.jpg"
    );
    assert_eq!(
        unique_name(&mut taken, "Race - Start.jpg".into()),
        "Race - Start (2).jpg"
    );
    assert_eq!(
        unique_name(&mut taken, "race - start.JPG".into()),
        "race - start (3).JPG"
    );
    assert_eq!(file_name("Läufe: Ziel/2026"), "Läufe Ziel 2026.zip");
    assert_eq!(file_name("  "), "album.zip");
}
