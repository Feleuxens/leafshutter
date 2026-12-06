//! Visibility levels, unlisted links and media keys (#24).

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::AppState;
use super::album_tests::{User, add_item};
use super::auth_tests::Browser;

fn path(album: &str) -> String {
    format!("/api/v1/albums/{album}")
}

async fn set(user: &mut User, album: &str, level: &str) -> Value {
    let reply = user
        .call(
            Method::PUT,
            &format!("{}/visibility", path(album)),
            Some(json!({ "visibility": level })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.body
}

async fn media_key(db: &PgPool, item: &str) -> String {
    sqlx::query_scalar("SELECT media_key FROM media_items WHERE short_id = $1")
        .bind(item)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn status(browser: &mut Browser, album: &str, secret: Option<&str>) -> StatusCode {
    let url = match secret {
        Some(s) => format!("{}?secret={s}", path(album)),
        None => path(album),
    };
    browser.get(&url).await.status
}

#[sqlx::test(migrations = "../../migrations")]
async fn unlisted_albums_open_only_with_their_link(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Club party").await;
    let mut visitor = Browser::new(state.clone());

    let body = set(&mut anna, &album, "unlisted").await;
    let secret = body["link_secret"].as_str().unwrap().to_owned();
    assert_eq!(secret.len(), 22);
    assert_eq!(body["album"]["visibility"], "unlisted");

    assert_eq!(
        status(&mut visitor, &album, None).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        status(&mut visitor, &album, Some("AAAAAAAAAAAAAAAAAAAAAA")).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        status(&mut visitor, &album, Some("not-even-a-secret")).await,
        StatusCode::NOT_FOUND
    );
    let reply = visitor
        .get(&format!("{}?secret={secret}", path(&album)))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["noindex"], true);
    assert_eq!(reply.body["effective_visibility"], "unlisted");
    // Visitors learn neither the own level nor the link from the response.
    assert_eq!(reply.body["visibility"], Value::Null);
    assert_eq!(reply.body["link_secret"], Value::Null);
    assert!(
        visitor
            .get("/api/v1/albums")
            .await
            .body
            .as_array()
            .unwrap()
            .is_empty()
    );

    // The owner sees the link to share.
    assert_eq!(
        anna.get(&path(&album)).await.body["link_secret"],
        secret.as_str()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn leaving_unlisted_deletes_the_link_for_good(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Album").await;
    let mut visitor = Browser::new(state.clone());

    let old = set(&mut anna, &album, "unlisted").await["link_secret"]
        .as_str()
        .unwrap()
        .to_owned();
    let again = set(&mut anna, &album, "unlisted").await["link_secret"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(old, again, "staying unlisted keeps the link");

    let body = set(&mut anna, &album, "private").await;
    assert_eq!(body["link_secret"], Value::Null);
    let new = set(&mut anna, &album, "unlisted").await["link_secret"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(old, new);
    assert_eq!(
        status(&mut visitor, &album, Some(&old)).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        status(&mut visitor, &album, Some(&new)).await,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_new_link_revokes_the_old_one_and_renews_media_keys(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Album").await;
    let reached = anna.child(&album, "Reached through the link").await;
    let own_link = anna.child(&album, "Has its own link").await;
    let elsewhere = anna.album("Elsewhere").await;
    set(&mut anna, &album, "unlisted").await;
    set(&mut anna, &reached, "public").await;
    set(&mut anna, &own_link, "unlisted").await;
    let items = [
        add_item(&db, &album, "image", None).await,
        add_item(&db, &reached, "image", None).await,
        add_item(&db, &own_link, "image", None).await,
        add_item(&db, &elsewhere, "image", None).await,
    ];
    let mut before = Vec::new();
    for item in &items {
        before.push(media_key(&db, item).await);
    }
    let old = anna.get(&path(&album)).await.body["link_secret"]
        .as_str()
        .unwrap()
        .to_owned();

    let reply = anna
        .call(Method::POST, &format!("{}/link", path(&album)), None)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let new = reply.body["link_secret"].as_str().unwrap().to_owned();
    assert_ne!(old, new);

    let mut visitor = Browser::new(state.clone());
    for album in [&album, &reached] {
        assert_eq!(
            status(&mut visitor, album, Some(&old)).await,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            status(&mut visitor, album, Some(&new)).await,
            StatusCode::OK
        );
    }
    let mut after = Vec::new();
    for item in &items {
        after.push(media_key(&db, item).await);
    }
    assert_ne!(after[0], before[0], "the album's photos get new keys");
    assert_ne!(
        after[1], before[1],
        "photos reached through the link get new keys"
    );
    assert_eq!(
        after[2], before[2],
        "an album with its own link keeps its keys"
    );
    assert_eq!(after[3], before[3], "other albums keep their keys");

    // Only albums whose own level is unlisted have a link of their own.
    let reply = anna
        .call(Method::POST, &format!("{}/link", path(&reached)), None)
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "../../migrations")]
async fn stricter_visibility_renews_media_keys(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let parent = anna.album("Parent").await;
    let child = anna.child(&parent, "Child").await;
    let parent_item = add_item(&db, &parent, "image", None).await;
    let child_item = add_item(&db, &child, "image", None).await;
    set(&mut anna, &child, "public").await;

    // (change, keys renewed?)
    for (level, renewed) in [
        ("public", false),   // private to public: more visible
        ("unlisted", true),  // public to unlisted
        ("private", true),   // unlisted to private
        ("unlisted", false), // private to unlisted: more visible
        ("public", false),
    ] {
        let parent_before = media_key(&db, &parent_item).await;
        let child_before = media_key(&db, &child_item).await;
        let body = set(&mut anna, &parent, level).await;
        assert_eq!(body["less_visible"], renewed, "to {level}");
        assert_eq!(
            media_key(&db, &parent_item).await != parent_before,
            renewed,
            "parent, to {level}"
        );
        assert_eq!(
            media_key(&db, &child_item).await != child_before,
            renewed,
            "child, to {level}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_move_into_a_stricter_album_renews_media_keys(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let private = anna.album("Private").await;
    let album = anna.album("Album").await;
    set(&mut anna, &album, "public").await;
    let item = add_item(&db, &album, "image", None).await;
    let before = media_key(&db, &item).await;

    let reply = anna.move_to(&album, Some(&private)).await;
    assert_eq!(reply.body["less_visible"], true);
    assert_ne!(media_key(&db, &item).await, before);
}

const LEVELS: [&str; 3] = ["public", "unlisted", "private"];

fn rank(level: &str) -> usize {
    LEVELS.iter().position(|l| *l == level).unwrap()
}

/// Every combination of levels along Top > Middle > Bottom, against the
/// album API, child listings, the overview, category and tag pages, and
/// search, for each kind of visitor.
#[sqlx::test(migrations = "../../migrations")]
async fn every_combination_of_levels_along_a_path(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let mut ben = User::new(&state, "ben", "editor").await;
    let mut admin = User::new(&state, "chief", "admin").await;
    let mut visitor = Browser::new(state.clone());
    let reply = admin
        .call(
            Method::POST,
            "/api/v1/admin/categories",
            Some(json!({ "names": { "en": "Throws" } })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);

    for top_level in LEVELS {
        for middle_level in LEVELS {
            for bottom_level in LEVELS {
                let levels = [top_level, middle_level, bottom_level];
                let case = format!("{levels:?}");
                let top = anna.album("Top").await;
                let middle = anna.child(&top, "Middle").await;
                let bottom = anna.child(&middle, "Bottom").await;
                let albums = [top.clone(), middle.clone(), bottom.clone()];
                let mut secrets = Vec::new();
                for (album, level) in albums.iter().zip(levels) {
                    secrets.push(
                        set(&mut anna, album, level).await["link_secret"]
                            .as_str()
                            .map(str::to_owned),
                    );
                }

                // Expected, from the rules: the strictest level wins; an
                // unlisted album opens with the secret of the nearest album
                // on its path whose own level is unlisted.
                let effective = *levels.iter().max_by_key(|l| rank(l)).unwrap();
                let opening_secret = levels
                    .iter()
                    .rposition(|l| *l == "unlisted")
                    .and_then(|i| secrets[i].clone());

                // The album API, for each kind of visitor.
                let expected_without = if effective == "public" {
                    StatusCode::OK
                } else {
                    StatusCode::NOT_FOUND
                };
                assert_eq!(
                    status(&mut visitor, &bottom, None).await,
                    expected_without,
                    "visitor {case}"
                );
                assert_eq!(
                    ben.get(&path(&bottom)).await.status,
                    expected_without,
                    "other editor {case}"
                );
                assert_eq!(
                    anna.get(&path(&bottom)).await.status,
                    StatusCode::OK,
                    "owner {case}"
                );
                assert_eq!(
                    admin.get(&path(&bottom)).await.status,
                    StatusCode::OK,
                    "admin {case}"
                );
                if effective == "unlisted" {
                    let secret = opening_secret
                        .clone()
                        .expect("an unlisted album has an opening secret");
                    assert_eq!(
                        status(&mut visitor, &bottom, Some(&secret)).await,
                        StatusCode::OK,
                        "with link {case}"
                    );
                    for other in secrets.iter().flatten().filter(|s| **s != secret) {
                        assert_eq!(
                            status(&mut visitor, &bottom, Some(other)).await,
                            StatusCode::NOT_FOUND,
                            "another album's link {case}"
                        );
                    }
                }
                let reply = anna.get(&path(&bottom)).await;
                assert_eq!(reply.body["effective_visibility"], effective, "{case}");
                // Search engines are off by default: nothing is indexed.
                assert_eq!(reply.body["noindex"], true, "{case}");

                // Child listings: Bottom inside Middle, as the owner and as a
                // visitor who can open Middle.
                let middle_children = anna.get(&path(&middle)).await.body["children"].clone();
                let listed = middle_children
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|c| c["id"] == bottom.as_str());
                assert_eq!(listed, bottom_level != "unlisted", "owner's listing {case}");
                let middle_effective = *levels[..2].iter().max_by_key(|l| rank(l)).unwrap();
                let middle_secret = levels[..2]
                    .iter()
                    .rposition(|l| *l == "unlisted")
                    .and_then(|i| secrets[i].clone());
                let can_open_middle =
                    middle_effective == "public" || middle_effective == "unlisted";
                if can_open_middle {
                    let reply = visitor
                        .get(&match &middle_secret {
                            Some(s) if middle_effective == "unlisted" => {
                                format!("{}?secret={s}", path(&middle))
                            }
                            _ => path(&middle),
                        })
                        .await;
                    assert_eq!(reply.status, StatusCode::OK, "visitor opens Middle {case}");
                    let listed = reply.body["children"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|c| c["id"] == bottom.as_str());
                    assert_eq!(listed, bottom_level == "public", "visitor's listing {case}");
                }

                // The overview lists public top-level albums only.
                let overview = visitor.get("/api/v1/albums").await.body;
                let in_overview: Vec<&str> = overview
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|a| a["id"].as_str().unwrap())
                    .collect();
                assert_eq!(
                    in_overview.contains(&top.as_str()),
                    top_level == "public",
                    "overview {case}"
                );
                assert!(
                    !in_overview.contains(&middle.as_str())
                        && !in_overview.contains(&bottom.as_str())
                );

                // Clean up, so the overview only ever holds this case.
                // A photo in Bottom, with a tag and a category: lists across
                // albums show it only when Bottom is effectively public.
                let photo = add_item(&db, &bottom, "image", None).await;
                super::album_media_tests::process(&db, &photo).await;
                sqlx::query("UPDATE media_items SET title = 'Needle' WHERE short_id = $1")
                    .bind(&photo)
                    .execute(&db)
                    .await
                    .unwrap();
                let reply = anna
                    .call(
                        Method::POST,
                        "/api/v1/media/batch",
                        Some(json!({ "items": [photo], "changes": {
                            "add_tags": ["Haystack"], "category": "throws" } })),
                    )
                    .await;
                assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
                let listed_in = |body: &Value| {
                    body.as_array()
                        .is_some_and(|items| items.iter().any(|i| i["id"] == photo.as_str()))
                };
                let public = effective == "public";
                let tag_page = visitor.get("/api/v1/tags/haystack/media").await.body;
                assert_eq!(listed_in(&tag_page), public, "tag page {case}");
                let category_page = visitor.get("/api/v1/categories/throws/media").await.body;
                assert_eq!(listed_in(&category_page), public, "category page {case}");
                // Counts next to lists count public photos only.
                let categories = visitor.get("/api/v1/categories").await.body;
                let counted = categories
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|c| c["slug"] == "throws")
                    .map_or(0, |c| c["photos"].as_i64().unwrap());
                assert_eq!(counted, i64::from(public), "category count {case}");
                let tag = visitor.get("/api/v1/tags/haystack").await;
                assert_eq!(
                    tag.body["photos"].as_i64().unwrap_or(0),
                    i64::from(public),
                    "tag count {case}"
                );

                // Search: visitors and other users find public content;
                // the owner finds their own at every level; admins find
                // private albums, never other users' unlisted ones.
                let found = |body: Value| {
                    body["photos"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|p| p["id"] == photo.as_str())
                };
                assert_eq!(
                    found(visitor.get("/api/v1/search?q=needle").await.body),
                    public,
                    "visitor's search {case}"
                );
                assert_eq!(
                    found(ben.get("/api/v1/search?q=haystack").await.body),
                    public,
                    "other editor's search {case}"
                );
                assert!(
                    found(anna.get("/api/v1/search?q=needle").await.body),
                    "owner's search {case}"
                );
                assert_eq!(
                    found(admin.get("/api/v1/search?q=throws").await.body),
                    effective != "unlisted",
                    "admin's search {case}"
                );

                anna.call(Method::DELETE, &path(&top), None).await;
            }
        }
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn moving_between_unlisted_albums_renews_media_keys(db: PgPool) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let first = anna.album("First").await;
    let second = anna.album("Second").await;
    set(&mut anna, &first, "unlisted").await;
    set(&mut anna, &second, "unlisted").await;
    let album = anna.child(&first, "Album").await;
    set(&mut anna, &album, "public").await;
    let item = add_item(&db, &album, "image", None).await;
    let first_secret = anna.get(&path(&first)).await.body["link_secret"]
        .as_str()
        .unwrap()
        .to_owned();
    let before = media_key(&db, &item).await;

    // Still unlisted afterwards, but holders of the first link must lose it.
    let reply = anna.move_to(&album, Some(&second)).await;
    assert_eq!(reply.body["less_visible"], true);
    assert_ne!(media_key(&db, &item).await, before);
    let mut visitor = Browser::new(state.clone());
    assert_eq!(
        status(&mut visitor, &album, Some(&first_secret)).await,
        StatusCode::NOT_FOUND
    );
}
