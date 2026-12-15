//! Editing one photo's texts: changes only while the stored value is the
//! expected one, so tools never overwrite a change made in between; and the
//! descriptions in the media list for those who may change the album.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use super::AppState;
use super::album_tests::{User, add_item, set_visibility};
use super::token_tests::{call, make};

async fn texts(db: &PgPool, item: &str) -> (String, String) {
    sqlx::query_as("SELECT title, description FROM media_items WHERE short_id = $1")
        .bind(item)
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_description_changes_only_while_it_is_the_expected_one(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Race").await;
    let item = add_item(&db, &album, "image", None).await;
    let path = format!("/api/v1/media/{item}");

    // Without an expected value, the change is made.
    let reply = anna
        .call(
            Method::PATCH,
            &path,
            Some(json!({ "title": " Finish ", "description": "First draft" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.body,
        json!({ "id": item, "title": "Finish", "description": "First draft" })
    );

    // With the expected value, too.
    let reply = anna
        .call(
            Method::PATCH,
            &path,
            Some(json!({ "description": "Runner 112", "expected_description": "First draft" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["description"], "Runner 112");

    // Someone changed it in between: nothing changes, and the answer has
    // the current texts.
    let reply = anna
        .call(
            Method::PATCH,
            &path,
            Some(json!({ "description": "Runner 113", "expected_description": "First draft" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.body["error"], "text_changed");
    assert_eq!(
        reply.body["current"],
        json!({ "id": item, "title": "Finish", "description": "Runner 112" })
    );
    assert_eq!(
        texts(&db, &item).await,
        ("Finish".into(), "Runner 112".into())
    );

    // The same for titles; an empty expected value means "still empty".
    let reply = anna
        .call(
            Method::PATCH,
            &path,
            Some(json!({ "title": "Start", "expected_title": "" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    let reply = anna
        .call(
            Method::PATCH,
            &path,
            Some(json!({ "title": "Start", "expected_title": "Finish" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // Too long is refused.
    let reply = anna
        .call(
            Method::PATCH,
            &path,
            Some(json!({ "description": "x".repeat(5001) })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);

    // A photo in the trash can't be edited.
    sqlx::query("UPDATE media_items SET trashed_at = now() WHERE short_id = $1")
        .bind(&item)
        .execute(&db)
        .await
        .unwrap();
    let reply = anna
        .call(Method::PATCH, &path, Some(json!({ "description": "Late" })))
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_those_who_may_change_the_album_edit_its_photos(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut otto = User::new(&state, "otto", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let item = add_item(&db, &album, "image", None).await;
    let path = format!("/api/v1/media/{item}");
    let edit = || Some(json!({ "description": "Mine now" }));

    let reply = otto.call(Method::PATCH, &path, edit()).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);

    // Tokens need albums:write.
    let (reader, _) = make(&mut anna, &["albums:read"], None).await;
    let (writer, _) = make(&mut anna, &["albums:write"], None).await;
    let reply = call(&state, &reader, Method::PATCH, &path, edit(), None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.body["error"], "insufficient_scope");
    let reply = call(&state, &writer, Method::PATCH, &path, edit(), None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(texts(&db, &item).await.1, "Mine now");
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_media_list_has_descriptions_for_those_who_change_the_album(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut otto = User::new(&state, "otto", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let item = add_item(&db, &album, "image", None).await;
    sqlx::query(
        "UPDATE media_items SET description = 'Runner 112', processed_at = now() WHERE short_id = $1",
    )
    .bind(&item)
    .execute(&db)
    .await
    .unwrap();
    let path = format!("/api/v1/albums/{album}/media");

    let own = anna.get(&path).await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
    assert_eq!(own.body[0]["description"], "Runner 112");

    // Visitors read it on the photo page; the list stays small for them.
    let visitor = otto.get(&path).await;
    assert_eq!(visitor.status, StatusCode::OK, "{}", visitor.body);
    assert_eq!(visitor.body[0]["id"], item.as_str());
    assert_eq!(visitor.body[0]["description"], json!(null));
}
