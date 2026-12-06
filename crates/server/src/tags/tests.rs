//! Tags: automatic tags from the metadata, renaming and merging, editing
//! on a selection, and what visitors see on tag pages and in the photo view.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::api::AppState;
use crate::api::album_media_tests::process;
use crate::api::album_tests::{User, add_item, set_visibility};
use crate::api::auth_tests::Browser;

async fn id_of(db: &PgPool, short: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(short)
        .fetch_one(db)
        .await
        .unwrap()
}

/// A processed photo whose metadata names a camera and a lens.
async fn photo_with(db: &PgPool, album: &str, raw: Value) -> (String, Uuid) {
    let short = add_item(db, album, "image", Some("2026-05-17T12:00:00Z")).await;
    process(db, &short).await;
    let id = id_of(db, &short).await;
    crate::db::metadata::store(db, id, &raw, &leafshutter_core::metadata::normalize(&raw))
        .await
        .unwrap();
    super::refresh_automatic(db, &[id]).await.unwrap();
    (short, id)
}

fn canon(lens: &str) -> Value {
    json!({ "EXIF:Make": "Canon", "EXIF:Model": "Canon EOS R7", "EXIF:LensModel": lens,
            "EXIF:SerialNumber": "SERIAL-1", "Composite:GPSLatitude": 50.9,
            "Composite:GPSLongitude": 6.9 })
}

async fn tag_names(db: &PgPool, item: Uuid) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT t.kind, t.name FROM tags t JOIN media_item_tags mt ON mt.tag_id = t.id
         WHERE mt.item_id = $1 ORDER BY t.kind, t.name",
    )
    .bind(item)
    .fetch_all(db)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn camera_and_lens_become_tags_with_one_spelling(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Race").await;
    let (_, a) = photo_with(&db, &album, canon("RF70-200mm F2.8 L IS USM Z")).await;
    let (_, b) = photo_with(&db, &album, canon("RF 70-200mm F2.8L IS USM Z")).await;
    let expected = vec![
        ("camera".to_owned(), "Canon EOS R7".to_owned()),
        ("lens".to_owned(), "RF 70-200mm F2.8L IS USM Z".to_owned()),
    ];
    assert_eq!(tag_names(&db, a).await, expected);
    assert_eq!(tag_names(&db, b).await, expected);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM tags")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 2, "one tag per camera and lens");

    // Nothing else from the metadata becomes a tag.
    let all: Vec<String> = sqlx::query_scalar("SELECT name FROM tags")
        .fetch_all(&db)
        .await
        .unwrap();
    assert!(
        all.iter()
            .all(|n| !n.contains("SERIAL") && !n.contains("50.9"))
    );

    // Without a lens in the metadata, the lens tag goes; manual tags stay.
    let manual = {
        let mut conn = db.acquire().await.unwrap();
        super::manual(&mut conn, "Finish").await.unwrap()
    };
    sqlx::query("INSERT INTO media_item_tags (item_id, tag_id) VALUES ($1, $2)")
        .bind(a)
        .bind(manual)
        .execute(&db)
        .await
        .unwrap();
    let raw = json!({ "EXIF:Make": "Canon", "EXIF:Model": "Canon EOS R7" });
    crate::db::metadata::store(&db, a, &raw, &leafshutter_core::metadata::normalize(&raw))
        .await
        .unwrap();
    super::refresh_automatic(&db, &[a]).await.unwrap();
    assert_eq!(
        tag_names(&db, a).await,
        [
            ("camera".to_owned(), "Canon EOS R7".to_owned()),
            ("manual".to_owned(), "Finish".to_owned())
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn merged_and_renamed_tags_are_followed_by_new_photos(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut admin = User::new(&state, "olga", "admin").await;
    let album = anna.album("Race").await;
    // Two ways cameras write the same lens.
    let (_, a) = photo_with(&db, &album, canon("EF70-200mm f/2.8L IS III USM")).await;
    let (_, b) = photo_with(&db, &album, canon("EF 70-200 2.8 L III")).await;
    let slug = |db: PgPool, name: &'static str| async move {
        sqlx::query_scalar::<_, String>("SELECT slug FROM tags WHERE name = $1")
            .bind(name)
            .fetch_one(&db)
            .await
            .unwrap()
    };
    let keep = slug(db.clone(), "EF 70-200mm f/2.8L IS III USM").await;
    let gone = slug(db.clone(), "EF 70-200 2.8 L III").await;

    let reply = admin
        .call(
            Method::POST,
            &format!("/api/v1/admin/tags/{gone}/merge"),
            Some(json!({ "into": keep })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["photos"], 2);
    let reply = admin
        .call(
            Method::PATCH,
            &format!("/api/v1/admin/tags/{keep}"),
            Some(json!({ "name": "Canon EF 70-200mm f/2.8L III", "slug": "ef-70-200" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // A new photo with the merged spelling gets the renamed tag.
    let (_, c) = photo_with(&db, &album, canon("EF 70-200 2.8 L III")).await;
    for item in [a, b, c] {
        assert!(
            tag_names(&db, item)
                .await
                .contains(&("lens".to_owned(), "Canon EF 70-200mm f/2.8L III".to_owned())),
            "{item}"
        );
    }

    // Tags of different kinds don't merge; editors don't manage tags.
    let reply = admin
        .call(
            Method::POST,
            "/api/v1/admin/tags/ef-70-200/merge",
            Some(json!({ "into": "canon-eos-r7" })),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    let reply = anna
        .call(Method::DELETE, "/api/v1/admin/tags/ef-70-200", None)
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../migrations")]
async fn editors_tag_a_selection_with_suggestions(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Race").await;
    let (a, a_id) = photo_with(&db, &album, canon("RF 50mm F1.2L USM")).await;
    let (b, b_id) = photo_with(&db, &album, json!({})).await;

    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [a, b], "changes": { "add_tags": ["Long  jump", "Finish"] } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["done"].as_array().unwrap().len(), 2);
    // The same name in another spelling is the same tag.
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [b], "changes": { "add_tags": ["long jump"] } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let suggestions = anna.get("/api/v1/admin/tags?manual=true").await.body;
    let names: Vec<&str> = suggestions
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Finish", "Long jump"], "manual tags only");

    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [a], "changes": { "remove_tags": ["finish", "canon-eos-r7"] } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let a_tags = tag_names(&db, a_id).await;
    assert!(!a_tags.contains(&("manual".to_owned(), "Finish".to_owned())));
    assert!(
        a_tags.contains(&("camera".to_owned(), "Canon EOS R7".to_owned())),
        "camera tags follow the metadata, not editors"
    );
    assert_eq!(tag_names(&db, b_id).await.len(), 2);

    // The list for editors shows every tag of each photo.
    let list = anna
        .get(&format!("/api/v1/albums/{album}/media"))
        .await
        .body;
    let kinds: Vec<&str> = list[0]["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"camera") && kinds.contains(&"lens"),
        "{list}"
    );

    // A camera's name isn't free for a manual tag.
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [b], "changes": { "add_tags": ["Canon EOS R7"] } })),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );

    // Someone else's photos stay untouched.
    let mut bert = User::new(&state, "bert", "editor").await;
    let reply = bert
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [b], "changes": { "add_tags": ["Mine"] } })),
        )
        .await;
    assert_eq!(
        reply.body["done"].as_array().unwrap().len(),
        0,
        "{}",
        reply.body
    );
}

/// Slugs on a tag page as a visitor sees it, or `None` for a 404.
async fn tag_page(visitor: &mut Browser, slug: &str) -> Option<Vec<String>> {
    let tag = visitor.get(&format!("/api/v1/tags/{slug}")).await;
    let list = visitor.get(&format!("/api/v1/tags/{slug}/media")).await;
    if tag.status == StatusCode::NOT_FOUND {
        // Unknown: 404; known without visible photos: an empty list.
        assert!(
            list.status == StatusCode::NOT_FOUND || list.body.as_array().map(Vec::len) == Some(0),
            "{}",
            list.body
        );
        return None;
    }
    assert_eq!(tag.status, StatusCode::OK, "{}", tag.body);
    Some(
        list.body
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_owned())
            .collect(),
    )
}

#[sqlx::test(migrations = "../../migrations")]
async fn tag_pages_show_public_albums_only(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut photos = Vec::new();
    for level in ["public", "unlisted", "private"] {
        let album = anna.album(level).await;
        set_visibility(&db, &album, level).await;
        let (short, _) = photo_with(&db, &album, canon("RF 50mm F1.2L USM")).await;
        let reply = anna
            .call(
                Method::POST,
                "/api/v1/media/batch",
                Some(json!({ "items": [short], "changes": { "add_tags": ["Finish"] } })),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK);
        photos.push(short);
    }
    // A public album inside a private one is private.
    let parent = anna.album("Hidden parent").await;
    let child = anna.child(&parent, "Public child").await;
    set_visibility(&db, &child, "public").await;
    let (inside, _) = photo_with(&db, &child, canon("RF 50mm F1.2L USM")).await;

    let mut visitor = Browser::from_address(state.clone(), "10.40.0.1:1000");
    for slug in ["finish", "canon-eos-r7", "rf-50mm-f1-2l-usm"] {
        let shown = tag_page(&mut visitor, slug).await.unwrap();
        assert_eq!(shown, [photos[0].clone()], "{slug}");
        assert!(!shown.contains(&inside));
    }
    // A tag only private photos have doesn't exist for visitors.
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [photos[2]], "changes": { "add_tags": ["Secret"] } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(tag_page(&mut visitor, "secret").await, None);
    assert_eq!(tag_page(&mut visitor, "nothing-here").await, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn automatic_tags_follow_the_metadata_policy_and_the_setting(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let (short, _) = photo_with(&db, &album, canon("RF 50mm F1.2L USM")).await;
    let reply = anna
        .call(
            Method::POST,
            "/api/v1/media/batch",
            Some(json!({ "items": [short], "changes": { "add_tags": ["Finish"] } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let mut visitor = Browser::from_address(state.clone(), "10.40.0.2:1000");
    let shown = |body: &Value| -> Vec<String> {
        body["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["slug"].as_str().unwrap().to_owned())
            .collect()
    };
    let photo = format!("/api/v1/albums/{album}/media/{short}");

    // The default policy shows camera and lens.
    let body = visitor.get(&photo).await.body;
    assert_eq!(
        shown(&body),
        ["finish", "canon-eos-r7", "rf-50mm-f1-2l-usm"]
    );

    // Every combination of camera and lens in the album's policy.
    for (fields, camera, lens) in [
        (json!(["camera"]), true, false),
        (json!(["lens"]), false, true),
        (json!(["iso"]), false, false),
        (json!(["camera", "lens"]), true, true),
    ] {
        let reply = anna
            .call(
                Method::PATCH,
                &format!("/api/v1/albums/{album}"),
                Some(json!({ "metadata_shown": fields })),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK);
        let tags = shown(&visitor.get(&photo).await.body);
        assert_eq!(
            tags.contains(&"canon-eos-r7".to_owned()),
            camera,
            "{fields}"
        );
        assert_eq!(
            tags.contains(&"rf-50mm-f1-2l-usm".to_owned()),
            lens,
            "{fields}"
        );
        assert!(tags.contains(&"finish".to_owned()));
        assert_eq!(
            tag_page(&mut visitor, "canon-eos-r7").await.is_some(),
            camera
        );
        assert_eq!(
            tag_page(&mut visitor, "rf-50mm-f1-2l-usm").await.is_some(),
            lens
        );
    }

    // Off for the instance: no automatic tags anywhere.
    state
        .settings
        .set(&crate::settings::AUTOMATIC_TAGS, &false, None)
        .await
        .unwrap();
    assert_eq!(shown(&visitor.get(&photo).await.body), ["finish"]);
    assert_eq!(tag_page(&mut visitor, "canon-eos-r7").await, None);
}
