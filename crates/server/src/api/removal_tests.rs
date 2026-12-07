//! Removal requests (#90): the form, who sees and handles requests, hiding
//! and deleting photos from a request, emails and retention.

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::album_tests::{User, set_visibility};
use super::auth_tests::{Browser, Reply};
use crate::testing::{Fixture, fixture, stored_photo};

/// A processed photo in `album`, as visitors see it. Returns its short ID
/// and media key.
async fn photo(f: &Fixture, album: &str, title: &str) -> (String, String) {
    let (short, _) = stored_photo(&f.state, album, None).await;
    sqlx::query_scalar(
        "UPDATE media_items SET processed_at = now(), title = $2 WHERE short_id = $1
         RETURNING media_key",
    )
    .bind(&short)
    .bind(title)
    .fetch_one(&f.state.db)
    .await
    .map(|key: String| (short, key))
    .unwrap()
}

async fn ask(browser: &mut Browser, album: &str, item: &str, body: Value) -> Reply {
    let csrf = browser.csrf().await;
    let mut request = json!({
        "album": album,
        "item": item,
        "name": "A parent",
        "contact": "parent@example.test",
        "reason": "My child is in this photo.\nPlease take it down.",
    });
    for (k, v) in body.as_object().unwrap() {
        request[k] = v.clone();
    }
    browser
        .send(
            Method::POST,
            "/api/v1/removal-requests",
            Some(request),
            Some(&csrf),
        )
        .await
}

async fn act(user: &mut User, id: &str, action: &str) -> Reply {
    user.call(
        Method::POST,
        &format!("/api/v1/admin/removal-requests/{id}"),
        Some(json!({ "action": action })),
    )
    .await
}

fn shown(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_request_hides_a_photo_from_everyone_but_owner_and_admins(db: PgPool) {
    let f = fixture(&db);
    let state = f.state.clone();
    let mut olga = User::new(&state, "olga", "admin").await;
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("School run").await;
    set_visibility(&db, &album, "public").await;
    let (item, key) = photo(&f, &album, "Start").await;
    let (other, _) = photo(&f, &album, "Finish").await;

    // The form needs the bot check, and complete fields.
    let mut unchecked = Browser::without_check(state.clone(), "198.51.100.30:1");
    let reply = ask(&mut unchecked, &album, &item, json!({})).await;
    assert_eq!(reply.body["error"], "check_required", "{}", reply.body);
    let mut visitor = Browser::new(state.clone());
    for invalid in [
        json!({ "name": " " }),
        json!({ "contact": "" }),
        json!({ "reason": "x".repeat(2001) }),
        json!({ "name": "line\nbreak" }),
    ] {
        let reply = ask(&mut visitor, &album, &item, invalid.clone()).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{invalid}");
    }
    let reply = ask(&mut visitor, &album, "AbCdEfGhIj", json!({})).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = ask(&mut visitor, &album, &item, json!({})).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);

    // Admins handle requests; album owners only when the setting says so.
    assert_eq!(
        anna.get("/api/v1/admin/removal-requests").await.status,
        StatusCode::FORBIDDEN
    );
    let list = olga.get("/api/v1/admin/removal-requests").await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let request = &list.body[0];
    assert_eq!(request["status"], "open");
    assert_eq!(request["name"], "A parent");
    assert_eq!(request["album"]["title"], "School run");
    assert_eq!(request["photo"]["id"], item.as_str());
    let id = request["id"].as_str().unwrap().to_owned();

    let reply = act(&mut olga, &id, "hide").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["status"], "hidden");
    assert_eq!(reply.body["photo"]["hidden"], true);
    assert_eq!(
        act(&mut olga, &id, "dismiss").await.status,
        StatusCode::CONFLICT
    );

    // Gone for visitors: the album's list and count, its page, its files.
    let media = visitor.get(&format!("/api/v1/albums/{album}/media")).await;
    assert_eq!(shown(&media.body), vec![other.clone()]);
    let page = visitor.get(&format!("/api/v1/albums/{album}")).await;
    assert_eq!(page.body["photo_count"], 1);
    assert_ne!(page.body["cover"], item.as_str());
    let photo_page = visitor
        .get(&format!("/api/v1/albums/{album}/media/{item}"))
        .await;
    assert_eq!(photo_page.status, StatusCode::NOT_FOUND);
    let new_key: String =
        sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
            .bind(&item)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_ne!(new_key, key, "hiding renews the media key");
    let file = crate::media::serve::url(&new_key, 1, 1, "400", "jpeg", false);
    assert_eq!(visitor.get(&file).await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        ask(&mut visitor, &album, &item, json!({})).await.status,
        StatusCode::NOT_FOUND
    );

    // The album's owner still sees it, marked, and shows it again.
    let own = anna.get(&format!("/api/v1/albums/{album}/media")).await;
    let hidden = own
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == item.as_str())
        .unwrap();
    assert_eq!(hidden["hidden"], true);
    assert_eq!(anna.get(&file).await.status, StatusCode::OK);
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [item], "changes": { "hidden": false } })),
        )
        .await;
    assert_eq!(reply.body["failed"], json!([]), "{}", reply.body);
    let media = visitor.get(&format!("/api/v1/albums/{album}/media")).await;
    assert_eq!(shown(&media.body).len(), 2);

    // The closed request stays in the closed list.
    let closed = olga.get("/api/v1/admin/removal-requests?closed=true").await;
    assert_eq!(closed.body[0]["status"], "hidden");
    assert_eq!(closed.body[0]["closed_by"], "olga");
    assert_eq!(
        olga.get("/api/v1/admin/removal-requests").await.body,
        json!([])
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn deleting_from_a_request_skips_the_trash(db: PgPool) {
    let f = fixture(&db);
    let state = f.state.clone();
    state
        .settings
        .set(&crate::settings::REMOVAL_ALBUM_OWNERS, &true, None)
        .await
        .unwrap();
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut carl = User::new(&state, "carl", "editor").await;
    let album = anna.album("Race").await;
    let elsewhere = carl.album("Other race").await;
    for a in [&album, &elsewhere] {
        set_visibility(&db, a, "public").await;
    }
    let (item, _) = photo(&f, &album, "Runner").await;
    let (kept, _) = photo(&f, &album, "Crowd").await;
    let (carls, _) = photo(&f, &elsewhere, "Other").await;
    let files: Vec<String> = sqlx::query_scalar(
        "SELECT f.storage_path FROM media_files f JOIN media_items m ON m.id = f.item_id
         WHERE m.short_id = $1",
    )
    .bind(&item)
    .fetch_all(&db)
    .await
    .unwrap();

    let mut visitor = Browser::new(state.clone());
    let mut second = Browser::from_address(state.clone(), "198.51.100.31:1");
    for (browser, target) in [(&mut visitor, &item), (&mut second, &item)] {
        let reply = ask(browser, &album, target, json!({})).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    }
    let reply = ask(&mut visitor, &album, &kept, json!({})).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(
        ask(&mut visitor, &elsewhere, &carls, json!({}))
            .await
            .status,
        StatusCode::CREATED
    );

    // Album owners see the requests for their own albums only.
    let list = anna.get("/api/v1/admin/removal-requests").await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let requests = list.body.as_array().unwrap().clone();
    assert_eq!(requests.len(), 3);
    assert!(requests.iter().all(|r| r["album"]["id"] == album.as_str()));
    let carls_request: String =
        sqlx::query_scalar("SELECT r.id::text FROM removal_requests r JOIN albums a ON a.id = r.album_id WHERE a.short_id = $1")
            .bind(&elsewhere)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        act(&mut anna, &carls_request, "dismiss").await.status,
        StatusCode::NOT_FOUND
    );

    let for_item = requests
        .iter()
        .find(|r| r["photo"]["id"] == item.as_str())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = act(&mut anna, &for_item, "delete").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["status"], "deleted");
    assert_eq!(reply.body["photo"], Value::Null, "only a note stays");

    // Gone for good: no trash, no files; both requests for it are closed.
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM media_items WHERE short_id = $1")
        .bind(&item)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(left, 0);
    for path in &files {
        assert!(!f.media.storage.path(path).unwrap().exists(), "{path}");
    }
    let open = anna.get("/api/v1/admin/removal-requests").await;
    let open = open.body.as_array().unwrap();
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0]["photo"]["id"], kept.as_str());

    // Dismissing leaves the photo as it is.
    let dismissed = act(&mut anna, open[0]["id"].as_str().unwrap(), "dismiss").await;
    assert_eq!(dismissed.body["status"], "dismissed");
    assert_eq!(dismissed.body["photo"]["hidden"], false);
    let closed = anna.get("/api/v1/admin/removal-requests?closed=true").await;
    let statuses: Vec<&str> = closed
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, vec!["dismissed", "deleted", "deleted"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn requests_are_only_for_photos_the_visitor_can_see(db: PgPool) {
    let f = fixture(&db);
    let state = f.state.clone();
    let mut anna = User::new(&state, "anna", "editor").await;
    let unlisted = anna.album("Unlisted").await;
    let private = anna.album("Private").await;
    set_visibility(&db, &unlisted, "unlisted").await;
    let (in_unlisted, _) = photo(&f, &unlisted, "A").await;
    let (in_private, _) = photo(&f, &private, "B").await;
    let secret: String = sqlx::query_scalar("SELECT secret FROM albums WHERE short_id = $1")
        .bind(&unlisted)
        .fetch_one(&db)
        .await
        .unwrap();

    let mut visitor = Browser::new(state.clone());
    for (album, item) in [(&unlisted, &in_unlisted), (&private, &in_private)] {
        let reply = ask(&mut visitor, album, item, json!({})).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{album}");
    }
    let reply = ask(
        &mut visitor,
        &unlisted,
        &in_unlisted,
        json!({ "secret": secret }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
}

#[sqlx::test(migrations = "../../migrations")]
async fn new_requests_are_emailed_and_limited(db: PgPool) {
    let mut f = fixture(&db);
    f.state.public_url = Some(Arc::from("https://photos.example.test"));
    let state = f.state.clone();
    let settings = &state.settings;
    settings
        .set(&crate::settings::SMTP_HOST, &"127.0.0.1".to_owned(), None)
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
    settings
        .set(
            &crate::settings::RATE_LIMITS,
            &crate::limits::RateLimits {
                removal_requests_per_hour: 2,
                ..crate::limits::RateLimits::default()
            },
            None,
        )
        .await
        .unwrap();
    User::new(&state, "olga", "admin").await;
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let (item, _) = photo(&f, &album, "Runner").await;

    let mut visitor = Browser::from_address(state.clone(), "198.51.100.40:1");
    assert_eq!(
        ask(&mut visitor, &album, &item, json!({})).await.status,
        StatusCode::CREATED
    );
    let recipients = |db: PgPool, settings: crate::settings::Settings| async move {
        let payloads: Vec<Value> = sqlx::query_scalar(
            "SELECT payload FROM jobs WHERE kind = 'send_email' ORDER BY created_at",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        payloads
            .iter()
            .map(|p| crate::mail::unseal(&settings, p).unwrap())
            .collect::<Vec<_>>()
    };
    let sent = recipients(db.clone(), settings.clone()).await;
    assert_eq!(
        sent.len(),
        1,
        "only the admin, while album owners don't handle requests"
    );
    assert!(
        sent[0]
            .text
            .contains("https://photos.example.test/settings/removal-requests")
    );
    assert!(sent[0].text.contains("Race") && sent[0].text.contains("Runner"));
    assert!(
        !sent[0].text.contains("A parent"),
        "the request stays in the admin area"
    );

    settings
        .set(&crate::settings::REMOVAL_ALBUM_OWNERS, &true, None)
        .await
        .unwrap();
    assert_eq!(
        ask(&mut visitor, &album, &item, json!({})).await.status,
        StatusCode::CREATED
    );
    assert_eq!(recipients(db.clone(), settings.clone()).await.len(), 3);
    assert_eq!(
        ask(&mut visitor, &album, &item, json!({})).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn closed_requests_are_deleted_after_the_retention_period(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    let album_id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM albums WHERE short_id = $1")
        .bind(&album)
        .fetch_one(&db)
        .await
        .unwrap();
    for (status, closed_days_ago) in [
        ("open", None),
        ("dismissed", Some(91)),
        ("hidden", Some(10)),
    ] {
        sqlx::query(
            "INSERT INTO removal_requests (id, album_id, name, contact, reason, status, created_at, closed_at)
             VALUES ($1, $2, 'A', 'a@example.test', 'Why', $3, now() - interval '200 days',
                     now() - make_interval(days => $4))",
        )
        .bind(crate::db::new_id())
        .bind(album_id)
        .bind(status)
        .bind(closed_days_ago)
        .execute(&db)
        .await
        .unwrap();
    }
    sqlx::query("UPDATE removal_requests SET closed_at = NULL WHERE status = 'open'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(crate::removals::remove_closed(&db, 90).await.unwrap(), 1);
    let left: Vec<String> =
        sqlx::query_scalar("SELECT status FROM removal_requests ORDER BY status")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(left, vec!["hidden", "open"]);
}
