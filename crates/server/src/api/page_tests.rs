//! Pages (#83): admins write them, everyone reads them, and a renamed page
//! keeps its old address.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::PgPool;

use super::AppState;
use super::album_tests::User;
use super::auth_tests::Browser;

#[sqlx::test(migrations = "../../migrations")]
async fn a_new_instance_has_no_pages(db: PgPool) {
    let state = AppState::for_tests(db);
    let mut owner = User::new(&state, "olga", "owner").await;
    let list = owner.get("/api/v1/admin/pages").await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.body, json!([]));
}

#[sqlx::test(migrations = "../../migrations")]
async fn admins_write_pages_and_everyone_reads_them(db: PgPool) {
    let state = AppState::for_tests(db);
    let mut owner = User::new(&state, "olga", "owner").await;
    let mut editor = User::new(&state, "ed", "editor").await;
    let mut visitor = Browser::new(state.clone());

    let created = owner
        .call(
            Method::POST,
            "/api/v1/admin/pages",
            Some(json!({
                "titles": { "en": "Legal notice", "de": "Impressum" },
                "bodies": { "en": "# Contact\n\n<script>x</script>", "de": "" },
            })),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(
        created.body["slug"], "legal-notice",
        "from the English title"
    );
    assert_eq!(
        created.body["bodies"],
        json!({ "en": "# Contact\n\n<script>x</script>" }),
        "stored as written, empty languages dropped"
    );

    let page = visitor.get("/api/v1/pages/legal-notice").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert_eq!(page.body["titles"]["de"], "Impressum");
    assert_eq!(page.body["redirect"], false);
    assert_eq!(
        visitor.get("/api/v1/pages/nothing").await.status,
        StatusCode::NOT_FOUND
    );

    // Editors and visitors can't write pages.
    let refused = editor
        .call(
            Method::POST,
            "/api/v1/admin/pages",
            Some(json!({ "titles": { "en": "About" } })),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(
        editor.get("/api/v1/admin/pages").await.status,
        StatusCode::FORBIDDEN
    );

    for (body, status) in [
        (json!({ "titles": {} }), StatusCode::UNPROCESSABLE_ENTITY),
        (
            json!({ "titles": { "fr": "Mentions" } }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({ "titles": { "en": "Bad" }, "slug": "Not A Slug" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({ "titles": { "en": "Again" }, "slug": "legal-notice" }),
            StatusCode::CONFLICT,
        ),
    ] {
        let reply = owner
            .call(Method::POST, "/api/v1/admin/pages", Some(body.clone()))
            .await;
        assert_eq!(reply.status, status, "{body}: {}", reply.body);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_renamed_page_keeps_its_old_address(db: PgPool) {
    let state = AppState::for_tests(db);
    let mut owner = User::new(&state, "olga", "owner").await;
    let mut visitor = Browser::new(state.clone());
    let reply = owner
        .call(
            Method::POST,
            "/api/v1/admin/pages",
            Some(json!({ "titles": { "en": "About" }, "slug": "about" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);

    let renamed = owner
        .call(
            Method::PATCH,
            "/api/v1/admin/pages/about",
            Some(json!({ "slug": "about-me", "bodies": { "en": "Hello" } })),
        )
        .await;
    assert_eq!(renamed.status, StatusCode::OK, "{}", renamed.body);
    assert_eq!(renamed.body["slug"], "about-me");
    assert_eq!(renamed.body["titles"]["en"], "About", "titles unchanged");

    let old = visitor.get("/api/v1/pages/about").await;
    assert_eq!(old.status, StatusCode::OK, "{}", old.body);
    assert_eq!(old.body["redirect"], true);
    assert_eq!(old.body["slug"], "about-me");

    let redirects = owner.get("/api/v1/admin/redirects").await;
    let list = redirects.body.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["path"], "/p/about");
    assert_eq!(list[0]["target_kind"], "page");
    assert_eq!(list[0]["page"], "about-me");

    // A new page that takes the old address ends the redirect.
    let reply = owner
        .call(
            Method::POST,
            "/api/v1/admin/pages",
            Some(json!({ "titles": { "en": "About us" }, "slug": "about" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let now = visitor.get("/api/v1/pages/about").await;
    assert_eq!(now.body["redirect"], false);
    assert_eq!(now.body["titles"]["en"], "About us");

    // Deleting a page deletes the redirects to it.
    owner
        .call(
            Method::PATCH,
            "/api/v1/admin/pages/about-me",
            Some(json!({ "slug": "me" })),
        )
        .await;
    let deleted = owner
        .call(Method::DELETE, "/api/v1/admin/pages/me", None)
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(
        visitor.get("/api/v1/pages/about-me").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        visitor.get("/api/v1/pages/me").await.status,
        StatusCode::NOT_FOUND
    );
}
