//! Data exports (#91): what they hold, who can get them, and when they go.

use std::io::Read;
use std::sync::Arc;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::*;
use crate::api::album_tests::{User, add_item, set_visibility};
use crate::testing::{Fixture, fixture};

/// Gives an item an original with `content`, stored in the fixture.
async fn original(f: &Fixture, item: &str, name: &str, content: &[u8]) {
    let path = Storage::random_path("jpeg");
    let full = f.media.storage.path(&path).unwrap();
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(&full, content).unwrap();
    sqlx::query(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, format, byte_size,
                                  storage_target_id, storage_path)
         SELECT $1, id, 'original', version, generation, 'jpeg', $2, $3, $4
         FROM media_items WHERE short_id = $5",
    )
    .bind(crate::db::new_id())
    .bind(i64::try_from(content.len()).unwrap())
    .bind(LOCAL_TARGET)
    .bind(&path)
    .bind(item)
    .execute(&f.state.db)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE media_items SET original_filename = $2, processed_at = now() WHERE short_id = $1",
    )
    .bind(item)
    .bind(name)
    .execute(&f.state.db)
    .await
    .unwrap();
}

async fn user_id(db: &PgPool, username: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE username = $1")
        .bind(username)
        .fetch_one(db)
        .await
        .unwrap()
}

/// Runs the queued export jobs with `media`.
async fn run_jobs(db: &PgPool, media: &Arc<MediaContext>) -> usize {
    let payloads: Vec<Value> =
        sqlx::query_scalar("DELETE FROM jobs WHERE kind = $1 RETURNING payload")
            .bind(EXPORT_USER_DATA)
            .fetch_all(db)
            .await
            .unwrap();
    for payload in &payloads {
        job(
            JobContext::for_tests(db.clone(), payload.clone()),
            Arc::clone(media),
        )
        .await
        .unwrap();
    }
    payloads.len()
}

/// GET with the user's cookies, keeping the body as bytes.
async fn fetch(f: &Fixture, user: &User, url: &str) -> (StatusCode, Vec<u8>) {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let cookie = user
        .browser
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
            "198.51.100.31:1".parse::<std::net::SocketAddr>().unwrap(),
        ))
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, body.to_vec())
}

fn entries(zip: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut file = archive.by_index(i).unwrap();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            (file.name().unwrap().into_owned(), bytes)
        })
        .collect()
}

fn json_of(entries: &BTreeMap<String, Vec<u8>>, name: &str) -> Value {
    serde_json::from_slice(entries.get(name).unwrap_or_else(|| panic!("no {name}"))).unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_export_holds_the_users_albums_photos_and_account(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let mut bob = User::new(&f.state, "bob", "editor").await;
    let olga = User::new(&f.state, "olga", "owner").await;
    let anna_id = user_id(&db, "anna").await;
    let reply = anna
        .call(
            Method::PATCH,
            "/api/v1/profile",
            Some(json!({ "links": [
                { "url": "mailto:hello@anna.example", "icon": "email" },
                { "url": "https://www.instagram.com/anna", "icon": "instagram", "icon_only": true },
            ] })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    let race = anna.album("Race").await;
    set_visibility(&db, &race, "unlisted").await;
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/albums",
            Some(json!({ "title": "Finish", "parent": race })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let finish = reply.body["id"].as_str().unwrap().to_owned();
    let start = add_item(&db, &race, "image", Some("2026-10-18T09:00:00Z")).await;
    original(&f, &start, "IMG_0001.jpg", b"start").await;
    let second = add_item(&db, &race, "image", Some("2026-10-18T09:01:00Z")).await;
    original(&f, &second, "IMG_0001.jpg", b"same name").await;
    let line = add_item(&db, &finish, "image", Some("2026-10-18T10:00:00Z")).await;
    original(&f, &line, "line.jpg", b"line").await;
    let trashed = add_item(&db, &race, "image", None).await;
    original(&f, &trashed, "gone.jpg", b"gone").await;
    anna.call(Method::DELETE, &format!("/api/v1/media/{trashed}"), None)
        .await;
    sqlx::query(
        "UPDATE media_items SET title = 'Start', description = 'The gun' WHERE short_id = $1",
    )
    .bind(&start)
    .execute(&db)
    .await
    .unwrap();
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [start], "changes": { "add_tags": ["Sprint"] } })),
        )
        .await;
    assert!(reply.status.is_success(), "{}", reply.body);
    // A photo without an album.
    let unfiled = add_item(&db, &race, "image", None).await;
    sqlx::query("UPDATE media_items SET album_id = NULL WHERE short_id = $1")
        .bind(&unfiled)
        .execute(&db)
        .await
        .unwrap();
    original(&f, &unfiled, "loose.jpg", b"loose").await;
    // Someone else's album stays out.
    let other = bob.album("Bob's").await;
    let bobs = add_item(&db, &other, "image", None).await;
    original(&f, &bobs, "bob.jpg", b"bob").await;

    // Asking twice while it is built gives the same export.
    let first = anna
        .call(Method::POST, "/api/v1/profile/exports", None)
        .await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{}", first.body);
    assert_eq!(first.body["state"], "building");
    let again = anna
        .call(Method::POST, "/api/v1/profile/exports", None)
        .await;
    assert_eq!(again.body["id"], first.body["id"]);
    assert_eq!(run_jobs(&db, &f.media).await, 1);

    let list = anna.get("/api/v1/profile/exports").await;
    let export = &list.body[0];
    assert_eq!(export["state"], "ready", "{}", list.body);
    assert_eq!(export["items"], 4);
    assert_eq!(export["by_admin"], false);
    let download = export["download"].as_str().unwrap().to_owned();

    let (status, zip) = fetch(&f, &anna, &download).await;
    assert_eq!(status, StatusCode::OK);
    let files = entries(&zip);
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "account.json",
            "albums/Race/IMG_0001 (2).jpg",
            "albums/Race/IMG_0001.jpg",
            "albums/Race/album.json",
            "albums/Race/Finish/album.json",
            "albums/Race/Finish/line.jpg",
            "without-album/album.json",
            "without-album/loose.jpg",
        ]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
    );
    assert_eq!(
        files["albums/Race/IMG_0001.jpg"], b"start",
        "originals as stored"
    );

    let album = json_of(&files, "albums/Race/album.json");
    assert_eq!(album["format"], "leafshutter-export");
    assert_eq!(album["version"], 1);
    assert_eq!(album["album"]["id"], race.as_str());
    assert_eq!(album["album"]["title"], "Race");
    assert_eq!(album["album"]["visibility"], "unlisted");
    let items = album["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], start.as_str());
    assert_eq!(items[0]["file"], "IMG_0001.jpg");
    assert_eq!(items[0]["title"], "Start");
    assert_eq!(items[0]["description"], "The gun");
    assert_eq!(items[0]["tags"], json!(["Sprint"]));
    assert_eq!(items[0]["captured_at"], "2026-10-18T09:00:00Z");
    assert_eq!(items[1]["file"], "IMG_0001 (2).jpg");
    let child = json_of(&files, "albums/Race/Finish/album.json");
    assert_eq!(child["album"]["parent"], race.as_str());
    assert_eq!(
        child["album"]["effective_visibility"], "private",
        "the most restrictive level on the path"
    );
    let loose = json_of(&files, "without-album/album.json");
    assert!(loose["album"].is_null());
    assert_eq!(loose["items"][0]["id"], unfiled.as_str());

    let account = json_of(&files, "account.json");
    assert_eq!(account["account"]["username"], "anna");
    assert_eq!(account["account"]["links"][1]["icon"], "instagram");
    assert_eq!(account["account"]["links"][1]["icon_only"], true);
    // The first web address, for readers of the one-website format.
    assert_eq!(
        account["account"]["website"],
        "https://www.instagram.com/anna"
    );
    assert!(account["account"]["email"].as_str().unwrap().contains('@'));
    assert_eq!(account["sessions"].as_array().unwrap().len(), 1);

    // No secrets: no unlisted link, media key or password hash.
    let secret: String = sqlx::query_scalar("SELECT secret FROM albums WHERE short_id = $1")
        .bind(&race)
        .fetch_one(&db)
        .await
        .unwrap();
    let key: String = sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
        .bind(&start)
        .fetch_one(&db)
        .await
        .unwrap();
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(anna_id)
        .fetch_one(&db)
        .await
        .unwrap();
    for (name, bytes) in &files {
        let text = String::from_utf8_lossy(bytes);
        for leaked in [&secret, &key, &hash] {
            assert!(!text.contains(leaked.as_str()), "{name} holds a secret");
        }
    }

    // Only anna and admins can download it.
    assert_eq!(fetch(&f, &bob, &download).await.0, StatusCode::NOT_FOUND);
    assert_eq!(fetch(&f, &olga, &download).await.0, StatusCode::OK);
    assert_eq!(
        crate::api::auth_tests::Browser::new(f.state.clone())
            .get(&download)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn admins_export_any_user_and_get_the_email(db: PgPool) {
    let f = fixture(&db);
    let mut olga = User::new(&f.state, "olga", "owner").await;
    let mut ed = User::new(&f.state, "ed", "editor").await;
    let olga_id = user_id(&db, "olga").await;
    let anna = {
        User::new(&f.state, "anna", "viewer").await;
        user_id(&db, "anna").await
    };
    let path = format!("/api/v1/admin/users/{anna}/exports");
    assert_eq!(
        ed.call(Method::POST, &path, None).await.status,
        StatusCode::FORBIDDEN
    );
    let reply = olga.call(Method::POST, &path, None).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);

    // With email set up, the admin who asked gets it.
    let settings = &f.state.settings;
    settings
        .set(
            &crate::settings::SMTP_HOST,
            &"smtp.example.test".to_owned(),
            None,
        )
        .await
        .unwrap();
    settings
        .set(
            &crate::settings::SMTP_FROM,
            &"photos@example.test".to_owned(),
            None,
        )
        .await
        .unwrap();
    let media = Arc::new(MediaContext {
        storage: f.media.storage.clone(),
        limits: crate::media::tools::LiveLimits::new(crate::media::tools::tests::limits()),
        settings: settings.clone(),
        public_url: Some("https://photos.example.test".into()),
        chevereto: crate::config::CheveretoSource::default(),
    });
    assert_eq!(run_jobs(&db, &media).await, 1);
    let payload: Value = sqlx::query_scalar("SELECT payload FROM jobs WHERE kind = 'send_email'")
        .fetch_one(&db)
        .await
        .unwrap();
    let email = crate::mail::unseal(settings, &payload).unwrap();
    let olga_email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(olga_id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(email.to, olga_email);
    assert!(
        email.text.contains(&format!(
            "https://photos.example.test/settings/users?export={anna}#exports"
        )),
        "{}",
        email.text
    );

    let list = olga.get(&path).await;
    assert_eq!(list.body[0]["state"], "ready", "{}", list.body);
    assert_eq!(list.body[0]["by_admin"], true);
    assert_eq!(list.body[0]["items"], 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn exports_go_when_a_photo_is_purged_or_they_expire(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let race = anna.album("Race").await;
    let item = add_item(&db, &race, "image", None).await;
    original(&f, &item, "a.jpg", b"a").await;

    let export_path = || async {
        sqlx::query_scalar::<_, Option<String>>("SELECT storage_path FROM user_exports")
            .fetch_optional(&db)
            .await
            .unwrap()
            .flatten()
    };
    anna.call(Method::POST, "/api/v1/profile/exports", None)
        .await;
    run_jobs(&db, &f.media).await;
    let stored = export_path().await.expect("built");
    assert!(f.media.storage.path(&stored).unwrap().exists());

    // A new export replaces the older one.
    anna.call(Method::POST, "/api/v1/profile/exports", None)
        .await;
    run_jobs(&db, &f.media).await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM user_exports")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 1);
    assert!(!f.media.storage.path(&stored).unwrap().exists());
    let stored = export_path().await.unwrap();

    // Purging the photo deletes the export that holds its original.
    let id: Uuid = sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(&item)
        .fetch_one(&db)
        .await
        .unwrap();
    crate::trash::purge_items(&db, &f.media.storage, &[id])
        .await
        .unwrap();
    assert!(export_path().await.is_none());
    assert!(!f.media.storage.path(&stored).unwrap().exists());

    // Expired exports are deleted by the worker's housekeeping.
    anna.call(Method::POST, "/api/v1/profile/exports", None)
        .await;
    run_jobs(&db, &f.media).await;
    let stored = export_path().await.unwrap();
    assert_eq!(clean(&db, &f.media.storage).await.unwrap(), 0);
    sqlx::query("UPDATE user_exports SET expires_at = now() - interval '1 minute'")
        .execute(&db)
        .await
        .unwrap();
    let list = anna.get("/api/v1/profile/exports").await;
    assert_eq!(list.body, json!([]), "expired exports aren't listed");
    assert_eq!(clean(&db, &f.media.storage).await.unwrap(), 1);
    assert!(!f.media.storage.path(&stored).unwrap().exists());
}

#[test]
fn names_stay_unique_and_safe() {
    let mut names = Names::default();
    assert_eq!(names.take("a/", "IMG.jpg"), "a/IMG.jpg");
    assert_eq!(names.take("a/", "img.JPG"), "a/img (2).JPG");
    assert_eq!(names.take("b/", "IMG.jpg"), "b/IMG.jpg");
    assert_eq!(names.take("a/", "Notes"), "a/Notes");
    assert_eq!(names.take("a/", "Notes"), "a/Notes (2)");
    assert_eq!(entry_name("../../etc/passwd", "x"), "etc passwd");
    assert_eq!(entry_name("  ", "fallback"), "fallback");
    assert_eq!(item_file_name("", "AbCdEfGhIj", "heic"), "AbCdEfGhIj.heic");
    assert_eq!(item_file_name("clip", "AbCdEfGhIj", "mp4"), "clip.mp4");
    assert_eq!(
        file_name("anna", time::macros::datetime!(2026-12-08 10:00 UTC)),
        "leafshutter-anna-2026-12-08.zip"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_failed_export_shows_after_its_last_attempt_and_can_be_retried(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let race = anna.album("Race").await;
    let item = add_item(&db, &race, "image", None).await;
    original(&f, &item, "a.jpg", b"a").await;
    let path: String = sqlx::query_scalar(
        "SELECT f.storage_path FROM media_files f JOIN media_items m ON m.id = f.item_id
         WHERE m.short_id = $1",
    )
    .bind(&item)
    .fetch_one(&db)
    .await
    .unwrap();
    let stored = f.media.storage.path(&path).unwrap();
    std::fs::rename(&stored, stored.with_extension("away")).unwrap();

    anna.call(Method::POST, "/api/v1/profile/exports", None)
        .await;
    let payload: Value = sqlx::query_scalar("DELETE FROM jobs WHERE kind = $1 RETURNING payload")
        .bind(EXPORT_USER_DATA)
        .fetch_one(&db)
        .await
        .unwrap();
    let state = || async {
        sqlx::query_scalar::<_, String>("SELECT state FROM user_exports")
            .fetch_one(&db)
            .await
            .unwrap()
    };
    let run = |attempt: i32| {
        let mut ctx = JobContext::for_tests(db.clone(), payload.clone());
        ctx.attempt = attempt;
        job(ctx, Arc::clone(&f.media))
    };
    let error = run(1).await.unwrap_err();
    assert!(
        format!("{error:#}").contains("missing from storage"),
        "{error:#}"
    );
    assert_eq!(state().await, "building", "the next attempt follows");
    run(ATTEMPTS).await.unwrap_err();
    assert_eq!(state().await, "failed");
    let list = anna.get("/api/v1/profile/exports").await;
    assert_eq!(list.body[0]["state"], "failed");

    // "Try again" under Status runs the job once more.
    std::fs::rename(stored.with_extension("away"), &stored).unwrap();
    run(1).await.unwrap();
    assert_eq!(state().await, "ready");
}
