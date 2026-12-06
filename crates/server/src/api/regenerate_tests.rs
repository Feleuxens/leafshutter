//! Regenerating derivatives (#44) through the API: admins only, for the
//! instance, an album or a photo, with progress.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use super::AppState;
use super::album_tests::{User, add_item};

#[sqlx::test(migrations = "../../migrations")]
async fn admins_regenerate_the_instance_an_album_or_a_photo(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut admin = User::new(&state, "ada", "admin").await;
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Race").await;
    let photo = add_item(&db, &album, "image", None).await;
    add_item(&db, &album, "image", None).await;
    let path = "/api/v1/admin/regenerations";

    // Editors can't, not even for their own album.
    let reply = anna
        .call(
            Method::POST,
            path,
            Some(json!({ "scope": "album", "id": album })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);

    let reply = admin
        .call(
            Method::POST,
            path,
            Some(json!({ "scope": "photo", "id": photo })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["scope"], "photo");
    assert_eq!(reply.body["photo"], photo.as_str());
    assert_eq!(reply.body["total"], 1);
    assert_eq!(reply.body["finished"], false);

    let reply = admin
        .call(
            Method::POST,
            path,
            Some(json!({ "scope": "album", "id": album })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    assert_eq!(reply.body["album_title"], "Race");
    assert_eq!(
        reply.body["total"], 1,
        "the photo queued already isn't queued twice"
    );

    let reply = admin
        .call(Method::POST, path, Some(json!({ "scope": "instance" })))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    assert_eq!(reply.body["total"], 0);
    assert_eq!(reply.body["finished"], true);

    for body in [
        json!({ "scope": "album", "id": "AbCdEfGhIj" }),
        json!({ "scope": "photo", "id": "nonsense" }),
    ] {
        let reply = admin.call(Method::POST, path, Some(body)).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
    }
    for body in [
        json!({ "scope": "album" }),
        json!({ "scope": "instance", "id": album }),
    ] {
        let reply = admin.call(Method::POST, path, Some(body)).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    let list = admin.get(path).await;
    assert_eq!(list.status, StatusCode::OK);
    let runs = list.body.as_array().unwrap();
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0]["scope"], "instance");
    assert_eq!(runs[2]["done"], 0);
    assert_eq!(anna.get(path).await.status, StatusCode::FORBIDDEN);
}
