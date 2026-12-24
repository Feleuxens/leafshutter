//! The bot check: challenges, solutions, the cookie and what it guards.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;

use super::*;
use crate::api::album_tests::{User, set_visibility};
use crate::api::auth_tests::Browser;
use crate::storage::{LOCAL_TARGET, Storage};
use crate::testing::{BYTES, fixture, stored_photo};

/// Tries numbers until the hash matches, as a browser does.
fn solve(challenge: &Value) -> Value {
    let salt = challenge["salt"].as_str().unwrap();
    let target = challenge["challenge"].as_str().unwrap();
    let number = (0..=challenge["maxnumber"].as_u64().unwrap())
        .find(|n| sha256_hex(&format!("{salt}{n}")) == target)
        .expect("the number is within the range");
    json!({ "algorithm": "SHA-256", "challenge": target, "number": number,
            "salt": salt, "signature": challenge["signature"] })
}

#[test]
fn media_above_the_preview_size_needs_the_check() {
    assert!(!size_needs_check("preview", 800));
    assert!(!size_needs_check("400", 800));
    assert!(!size_needs_check("800", 800));
    assert!(size_needs_check("1600", 800));
    assert!(size_needs_check("full", 800));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_solved_challenge_sets_a_cookie_that_opens_the_album(db: PgPool) {
    let state = crate::api::AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;

    let mut visitor = Browser::without_check(state.clone(), "10.70.0.1:1000");
    let reply = visitor.get(&format!("/api/v1/albums/{album}")).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.body["error"], "check_required");
    assert_eq!(
        reply.body["preview"]["title"], "Race",
        "the check page shows the preview"
    );

    let challenge = visitor.get("/api/v1/check").await.body;
    let solution = solve(&challenge);
    let csrf = visitor.csrf().await;
    let reply = visitor
        .send(
            Method::POST,
            "/api/v1/check",
            Some(solution.clone()),
            Some(&csrf),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    let set = reply.headers["set-cookie"].to_str().unwrap();
    assert!(set.starts_with("__Host-ls_check="), "{set}");
    for attribute in [
        "HttpOnly",
        "Secure",
        "SameSite=Lax",
        "Path=/",
        "Max-Age=21600",
    ] {
        assert!(set.contains(attribute), "{attribute} in {set}");
    }
    assert_eq!(
        visitor.get(&format!("/api/v1/albums/{album}")).await.status,
        StatusCode::OK
    );

    // A solution works once.
    let reply = visitor
        .send(Method::POST, "/api/v1/check", Some(solution), Some(&csrf))
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    // A wrong number doesn't work at all.
    let mut wrong = solve(&visitor.get("/api/v1/check").await.body);
    wrong["number"] = json!(wrong["number"].as_u64().unwrap() + 1);
    let reply = visitor
        .send(Method::POST, "/api/v1/check", Some(wrong), Some(&csrf))
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Asked once however many pages that took, solved once, rejected twice.
    use crate::counters::SiteKind;
    let counted = state.counters.pending_site();
    assert_eq!(counted[&SiteKind::CheckAsked], 1, "{counted:?}");
    assert_eq!(counted[&SiteKind::CheckSolved], 1, "{counted:?}");
    assert_eq!(counted[&SiteKind::CheckRejected], 2, "{counted:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn challenges_and_cookies_cant_be_forged_or_kept(db: PgPool) {
    let state = crate::api::AppState::for_tests(db);
    let now = OffsetDateTime::now_utc();
    // A challenge the server didn't sign.
    let salt = "00?expires=99999999999";
    let forged = Solution {
        algorithm: "SHA-256".into(),
        challenge: sha256_hex(&format!("{salt}7")),
        number: 7,
        salt: salt.into(),
        signature: "00".repeat(32),
    };
    assert_eq!(
        state.checks.verify(&state, &forged, now),
        Err(Rejected::Wrong)
    );
    // An expired one.
    let challenge = state
        .checks
        .challenge(&state, now - time::Duration::hours(1));
    let number = (0..=MAX_NUMBER)
        .find(|n| sha256_hex(&format!("{}{n}", challenge.salt)) == challenge.challenge)
        .unwrap();
    let late = Solution {
        algorithm: challenge.algorithm,
        challenge: challenge.challenge,
        number,
        salt: challenge.salt,
        signature: challenge.signature,
    };
    assert_eq!(
        state.checks.verify(&state, &late, now),
        Err(Rejected::Expired)
    );

    // Cookies: ours and current only.
    let cookie = cookie(&state, now, 6);
    assert!(valid_cookie(&state, cookie.value(), now));
    assert!(!valid_cookie(
        &state,
        cookie.value(),
        now + time::Duration::hours(7)
    ));
    let (expires, _) = cookie.value().split_once('.').unwrap();
    assert!(!valid_cookie(
        &state,
        &format!("{expires}.{}", "ab".repeat(32)),
        now
    ));
    let later: i64 = expires.parse::<i64>().unwrap() + 86_400;
    let signature = cookie.value().split_once('.').unwrap().1;
    assert!(
        !valid_cookie(&state, &format!("{later}.{signature}"), now),
        "the expiry is signed"
    );
    assert!(!valid_cookie(&state, "garbage", now));
}

/// Adds a derivative of `size` with a stored file to a photo.
async fn derivative(state: &crate::api::AppState, item: &str, size: &str) {
    let relative = Storage::random_path("jpeg");
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), BYTES).unwrap();
    state.storage.put(source.path(), &relative).unwrap();
    sqlx::query(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, size, format, byte_size, storage_target_id, storage_path)
         SELECT $1, id, 'derivative', 1, 1, $2, 'jpeg', $3, $4, $5 FROM media_items WHERE short_id = $6",
    )
    .bind(crate::db::new_id())
    .bind(size)
    .bind(BYTES.len() as i64)
    .bind(LOCAL_TARGET)
    .bind(&relative)
    .bind(item)
    .execute(&state.db)
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn media_and_pages_follow_the_check(db: PgPool) {
    let f = fixture(&db);
    let state = f.state.clone();
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let (item, _) = stored_photo(&state, &album, None).await;
    sqlx::query(
        "UPDATE media_items SET processed_at = now(), title = 'Finish' WHERE short_id = $1",
    )
    .bind(&item)
    .execute(&db)
    .await
    .unwrap();
    derivative(&state, &item, "1600").await;
    derivative(&state, &item, "preview").await;
    let key: String = sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
        .bind(&item)
        .fetch_one(&db)
        .await
        .unwrap();
    let url = |size: &str| format!("/media/{key}/1-1/{size}.jpeg");

    let mut visitor = Browser::without_check(state.clone(), "10.70.0.2:1000");
    assert_eq!(visitor.get(&url("400")).await.status, StatusCode::OK);
    assert_eq!(visitor.get(&url("preview")).await.status, StatusCode::OK);
    let big = visitor.get(&url("1600")).await;
    assert_eq!(big.status, StatusCode::FORBIDDEN);
    assert_eq!(big.headers["x-robots-tag"], "noindex");
    let photo = visitor
        .get(&format!("/api/v1/albums/{album}/media/{item}"))
        .await;
    assert_eq!(photo.status, StatusCode::FORBIDDEN);
    assert_eq!(photo.body["preview"]["title"], "Finish");
    assert_eq!(
        visitor
            .get(&format!("/api/v1/albums/{album}/media"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    // Lists across albums show thumbnails only; they stay open.
    assert_eq!(visitor.get("/api/v1/albums").await.status, StatusCode::OK);

    // A private album stays a 404: the check reveals nothing.
    let hidden = anna.album("Hidden").await;
    assert_eq!(
        visitor
            .get(&format!("/api/v1/albums/{hidden}"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // Signed-in users skip it.
    assert_eq!(anna.get(&url("1600")).await.status, StatusCode::OK);
    assert_eq!(
        anna.get(&format!("/api/v1/albums/{album}/media/{item}"))
            .await
            .status,
        StatusCode::OK
    );

    // Turned off, nobody needs it.
    state
        .settings
        .set(&crate::settings::BOT_CHECK, &false, None)
        .await
        .unwrap();
    assert_eq!(visitor.get(&url("1600")).await.status, StatusCode::OK);
    assert_eq!(
        visitor.get(&format!("/api/v1/albums/{album}")).await.status,
        StatusCode::OK
    );
}
