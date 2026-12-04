//! Invites, password reset links and user management.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use super::super::AppState;
use super::super::album_tests::User;
use super::super::auth_tests::{Browser, PASSWORD};

fn token(path: &str) -> &str {
    path.rsplit('/').next().unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn invites_work_once_and_never_above_the_inviter(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut admin = User::new(&state, "ada", "admin").await;
    let mut editor = User::new(&state, "eddie", "editor").await;

    let invite = |role: &str| json!({ "role": role });
    for role in ["owner"] {
        let reply = admin
            .call(Method::POST, "/api/v1/admin/invites", Some(invite(role)))
            .await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "admins can't invite an {role}"
        );
    }
    let reply = editor
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(invite("viewer")),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "editors can't invite");
    let reply = admin
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(json!({ "role": "viewer", "expires_in_days": 31 })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);

    let reply = admin
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(invite("editor")),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let path = reply.body["path"].as_str().unwrap().to_owned();
    assert!(
        path.starts_with("/invite/") && token(&path).len() >= 43,
        "256-bit token: {path}"
    );
    let stored: Vec<u8> = sqlx::query_scalar!("SELECT token_hash FROM invites")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_ne!(stored, token(&path).as_bytes(), "only the hash is stored");
    assert_eq!(
        admin
            .get("/api/v1/admin/invites")
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let mut guest = Browser::from_address(state.clone(), "10.8.0.1:1000");
    let reply = guest
        .get(&format!("/api/v1/invites/{}", token(&path)))
        .await;
    assert_eq!(
        (reply.body["state"].as_str(), reply.body["role"].as_str()),
        (Some("open"), Some("editor"))
    );
    assert_eq!(
        guest.get("/api/v1/invites/nonsense").await.status,
        StatusCode::NOT_FOUND
    );

    let csrf = guest.csrf().await;
    let account = json!({ "display_name": "Nina", "username": "nina", "email": "nina@example.test", "password": PASSWORD });
    let taken = json!({ "display_name": "Ada 2", "username": "ADA", "email": "x@example.test", "password": PASSWORD });
    let reply = guest
        .send(
            Method::POST,
            &format!("/api/v1/invites/{}", token(&path)),
            Some(taken),
            Some(&csrf),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::CONFLICT,
        "username taken, case ignored"
    );
    let reply = guest
        .send(
            Method::POST,
            &format!("/api/v1/invites/{}", token(&path)),
            Some(account.clone()),
            Some(&csrf),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let reply = guest
        .send(
            Method::POST,
            &format!("/api/v1/invites/{}", token(&path)),
            Some(account),
            Some(&csrf),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "works once");
    assert_eq!(
        guest
            .get(&format!("/api/v1/invites/{}", token(&path)))
            .await
            .body["state"],
        "used"
    );
    assert_eq!(guest.sign_in("nina", PASSWORD).await.status, StatusCode::OK);
    assert_eq!(
        guest.get("/api/v1/auth/session").await.body["user"]["role"],
        "editor"
    );
    assert!(
        admin
            .get("/api/v1/admin/invites")
            .await
            .body
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Revoked and expired links stop working.
    let revoked = admin
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(invite("viewer")),
        )
        .await
        .body["path"]
        .as_str()
        .unwrap()
        .to_owned();
    let id = admin.get("/api/v1/admin/invites").await.body[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        admin
            .call(Method::DELETE, &format!("/api/v1/admin/invites/{id}"), None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        guest
            .get(&format!("/api/v1/invites/{}", token(&revoked)))
            .await
            .body["state"],
        "revoked"
    );
    let old = admin
        .call(
            Method::POST,
            "/api/v1/admin/invites",
            Some(invite("viewer")),
        )
        .await
        .body["path"]
        .as_str()
        .unwrap()
        .to_owned();
    sqlx::query!("UPDATE invites SET expires_at = now() - interval '1 minute' WHERE revoked_at IS NULL AND used_at IS NULL")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        guest
            .get(&format!("/api/v1/invites/{}", token(&old)))
            .await
            .body["state"],
        "expired"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn admins_manage_only_users_below_them(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut owner = User::new(&state, "olga", "owner").await;
    let mut admin = User::new(&state, "ada", "admin").await;
    let mut other_admin = User::new(&state, "adam", "admin").await;
    let mut viewer = User::new(&state, "vic", "viewer").await;
    let id_of = |list: &serde_json::Value, name: &str| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|u| u["username"] == name)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let list = admin.get("/api/v1/admin/users").await.body;
    assert_eq!(list.as_array().unwrap().len(), 4);
    let manageable = |name: &str| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|u| u["username"] == name)
            .unwrap()["manageable"]
            .as_bool()
    };
    assert_eq!(
        (
            manageable("olga"),
            manageable("adam"),
            manageable("ada"),
            manageable("vic")
        ),
        (Some(false), Some(false), Some(false), Some(true))
    );
    assert_eq!(
        viewer.get("/api/v1/admin/users").await.status,
        StatusCode::FORBIDDEN
    );
    assert!(viewer.get("/api/v1/auth/session").await.body["user"].is_object());

    let vic = id_of(&list, "vic");
    let adam = id_of(&list, "adam");
    let patch = |id: &str| format!("/api/v1/admin/users/{id}");
    assert_eq!(
        admin
            .call(
                Method::PATCH,
                &patch(&adam),
                Some(json!({ "role": "viewer" }))
            )
            .await
            .status,
        StatusCode::FORBIDDEN,
        "not an equal"
    );
    assert_eq!(
        admin
            .call(
                Method::PATCH,
                &patch(&vic),
                Some(json!({ "role": "admin" }))
            )
            .await
            .status,
        StatusCode::FORBIDDEN,
        "not to their own role"
    );
    assert_eq!(
        admin
            .call(
                Method::PATCH,
                &patch(&vic),
                Some(json!({ "role": "editor" }))
            )
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        owner
            .call(
                Method::PATCH,
                &patch(&adam),
                Some(json!({ "role": "editor" }))
            )
            .await
            .status,
        StatusCode::NO_CONTENT,
        "the owner changes admins"
    );

    // Deactivating ends sessions at once and blocks sign-in.
    assert_eq!(
        admin
            .call(
                Method::PATCH,
                &patch(&vic),
                Some(json!({ "deactivated": true }))
            )
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert!(
        viewer.get("/api/v1/auth/session").await.body["user"].is_null(),
        "signed out"
    );
    let mut fresh = Browser::from_address(state.clone(), "10.8.0.2:1000");
    assert_eq!(
        fresh.sign_in("vic", PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );
    admin
        .call(
            Method::PATCH,
            &patch(&vic),
            Some(json!({ "deactivated": false })),
        )
        .await;

    // Reset link: once, ends sessions, new password works.
    assert_eq!(
        other_admin
            .call(
                Method::POST,
                &format!("{}/password-reset", patch(&vic)),
                None
            )
            .await
            .status,
        StatusCode::FORBIDDEN,
        "no longer an admin"
    );
    let path = admin
        .call(
            Method::POST,
            &format!("{}/password-reset", patch(&vic)),
            None,
        )
        .await
        .body["path"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(fresh.sign_in("vic", PASSWORD).await.status, StatusCode::OK);
    assert_eq!(
        fresh
            .get(&format!("/api/v1/password-resets/{}", token(&path)))
            .await
            .body["username"],
        "vic"
    );
    let csrf = fresh.csrf().await;
    let url = format!("/api/v1/password-resets/{}", token(&path));
    let new_password = "another long enough password";
    assert_eq!(
        fresh
            .send(
                Method::POST,
                &url,
                Some(json!({ "password": new_password })),
                Some(&csrf)
            )
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert!(
        fresh.get("/api/v1/auth/session").await.body["user"].is_null(),
        "sessions ended"
    );
    let csrf = fresh.csrf().await;
    assert_eq!(
        fresh
            .send(
                Method::POST,
                &url,
                Some(json!({ "password": new_password })),
                Some(&csrf)
            )
            .await
            .status,
        StatusCode::CONFLICT,
        "works once"
    );
    assert_eq!(
        fresh.sign_in("vic", PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        fresh.sign_in("vic", new_password).await.status,
        StatusCode::OK
    );
}
