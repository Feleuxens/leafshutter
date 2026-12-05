//! The test email, "Forgot password" and invites by email, against a fake
//! mail server.

use std::sync::Arc;
use std::time::Duration;

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use crate::api::AppState;
use crate::api::album_tests::User;
use crate::api::auth_tests::Browser;
use crate::mail::tests::FakeSmtp;

const SITE: &str = "https://photos.example.test";

fn state_with_address(db: &PgPool) -> AppState {
    let mut state = AppState::for_tests(db.clone());
    state.public_url = Some(Arc::from(SITE));
    state
}

/// The queued emails, decrypted as the worker would. (Delivery itself is
/// tested in `mail::tests`.)
async fn queued(state: &AppState) -> Vec<crate::mail::Email> {
    let payloads: Vec<serde_json::Value> =
        sqlx::query_scalar("SELECT payload FROM jobs WHERE kind = 'send_email'")
            .fetch_all(&state.db)
            .await
            .unwrap();
    payloads
        .iter()
        .map(|p| crate::mail::unseal(&state.settings, p).unwrap())
        .collect()
}

/// Waits for the background work of "Forgot password" to queue its email.
async fn queued_emails(state: &AppState, expected: i64) -> i64 {
    let mut count = 0;
    for _ in 0..100 {
        count = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind = 'send_email'")
            .fetch_one(&state.db)
            .await
            .unwrap();
        if count >= expected {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    count
}

async fn forgot(browser: &mut Browser, email: &str) -> StatusCode {
    let csrf = browser.csrf().await;
    browser
        .send(
            Method::POST,
            "/api/v1/auth/forgot-password",
            Some(json!({ "email": email, "language": "de" })),
            Some(&csrf),
        )
        .await
        .status
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_test_email_reports_the_servers_answer(db: PgPool) {
    let state = state_with_address(&db);
    let mut chief = User::new(&state, "chief", "admin").await;
    // Not set up yet.
    let reply = chief
        .call(Method::POST, "/api/v1/admin/email/test", Some(json!({})))
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(chief.get("/api/v1/admin/email").await.body["ready"], false);

    let good = FakeSmtp::start(false).await;
    good.configure(&state.settings).await;
    let status = chief.get("/api/v1/admin/email").await.body;
    assert_eq!(
        (status["configured"].as_bool(), status["ready"].as_bool()),
        (Some(true), Some(true))
    );
    let reply = chief
        .call(
            Method::POST,
            "/api/v1/admin/email/test",
            Some(json!({ "language": "en" })),
        )
        .await;
    assert_eq!(reply.body["sent"], true, "{}", reply.body);
    assert_eq!(reply.body["to"], "chief@example.test");
    assert_eq!(good.messages().len(), 1);

    let bad = FakeSmtp::start(true).await;
    bad.configure(&state.settings).await;
    let reply = chief
        .call(Method::POST, "/api/v1/admin/email/test", Some(json!({})))
        .await;
    assert_eq!(reply.body["sent"], false);
    assert!(
        reply.body["error"]
            .as_str()
            .unwrap()
            .contains("No such user here"),
        "{}",
        reply.body
    );

    // Editors may not send it.
    let mut anna = User::new(&state, "anna", "editor").await;
    assert_eq!(
        anna.call(Method::POST, "/api/v1/admin/email/test", Some(json!({})))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn forgot_password_sends_a_link_that_works_once_for_an_hour(db: PgPool) {
    let state = state_with_address(&db);
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut visitor = Browser::new(state.clone());
    assert_eq!(
        visitor.get("/api/v1/auth/forgot-password").await.body["available"],
        false,
        "no mail server yet"
    );
    let smtp = FakeSmtp::start(false).await;
    smtp.configure(&state.settings).await;
    assert_eq!(
        visitor.get("/api/v1/auth/forgot-password").await.body["available"],
        true
    );

    // The same answer for unknown and known addresses.
    assert_eq!(
        forgot(&mut visitor, "nobody@example.test").await,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        forgot(&mut visitor, " ANNA@example.test ").await,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        queued_emails(&state, 1).await,
        1,
        "one email, for anna only"
    );
    let expires: time::OffsetDateTime =
        sqlx::query_scalar("SELECT expires_at FROM password_resets")
            .fetch_one(&db)
            .await
            .unwrap();
    let minutes = (expires - time::OffsetDateTime::now_utc()).whole_minutes();
    assert!((58..=60).contains(&minutes), "{minutes} minutes");

    let email = queued(&state).await.pop().unwrap();
    assert_eq!(email.to, "anna@example.test");
    assert!(
        email.subject.contains("Neues Passwort"),
        "in the page's language"
    );
    let start = email.text.find(&format!("{SITE}/reset-password/")).unwrap();
    let link = email.text[start..].split_whitespace().next().unwrap();
    let token = link.rsplit('/').next().unwrap().to_owned();
    assert_eq!(token.len(), 43, "{link}");

    // Once, and every session ends.
    let url = format!("/api/v1/password-resets/{token}");
    let csrf = visitor.csrf().await;
    let reply = visitor
        .send(
            Method::POST,
            &url,
            Some(json!({ "password": "a brand new password" })),
            Some(&csrf),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    assert!(anna.get("/api/v1/auth/session").await.body["user"].is_null());
    let csrf = visitor.csrf().await;
    let again = visitor
        .send(
            Method::POST,
            &url,
            Some(json!({ "password": "yet another password" })),
            Some(&csrf),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(
        visitor.sign_in("anna", "a brand new password").await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn forgot_password_is_limited_and_skips_deactivated_accounts(db: PgPool) {
    let state = state_with_address(&db);
    let _ = User::new(&state, "ben", "editor").await;
    sqlx::query("UPDATE users SET deactivated = true WHERE username = 'ben'")
        .execute(&db)
        .await
        .unwrap();
    let smtp = FakeSmtp::start(false).await;
    smtp.configure(&state.settings).await;
    let mut visitor = Browser::new(state.clone());
    for _ in 0..crate::auth::RESET_ADDRESS_REQUESTS {
        assert_eq!(
            forgot(&mut visitor, "ben@example.test").await,
            StatusCode::ACCEPTED
        );
    }
    assert_eq!(
        forgot(&mut visitor, "ben@example.test").await,
        StatusCode::TOO_MANY_REQUESTS,
        "per address"
    );
    for i in 0..crate::auth::RESET_IP_REQUESTS {
        let status = forgot(&mut visitor, &format!("other{i}@example.test")).await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            break;
        }
    }
    assert_eq!(
        forgot(&mut visitor, "last@example.test").await,
        StatusCode::TOO_MANY_REQUESTS,
        "per client address"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        queued_emails(&state, 0).await,
        0,
        "no email for a deactivated account"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn invites_can_be_sent_by_email(db: PgPool) {
    let state = state_with_address(&db);
    let mut chief = User::new(&state, "chief", "admin").await;
    let invite = json!({ "role": "editor", "email": "new@example.test", "language": "en" });
    let reply = chief
        .call(Method::POST, "/api/v1/admin/invites", Some(invite.clone()))
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "email isn't set up");

    let smtp = FakeSmtp::start(false).await;
    smtp.configure(&state.settings).await;
    let reply = chief
        .call(Method::POST, "/api/v1/admin/invites", Some(invite))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["emailed"], true);
    let path = reply.body["path"].as_str().unwrap().to_owned();
    let email = queued(&state).await.pop().unwrap();
    assert_eq!(email.to, "new@example.test");
    assert!(email.subject.starts_with("Invitation to"));
    assert!(
        email.text.contains(&format!("{SITE}{path}")),
        "{}",
        email.text
    );

    // Without an address: only the link, as before.
    let reply = chief
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(json!({ "role": "viewer" })),
        )
        .await;
    assert_eq!(reply.body["emailed"], false);
    let reply = chief
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(json!({ "role": "viewer", "email": "not an address" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
}
