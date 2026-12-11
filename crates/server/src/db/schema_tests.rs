//! Tests for the rules the schema enforces by itself.

use leafshutter_core::metadata::MetadataPolicy;
use serde_json::json;
use sqlx::PgPool;

use crate::db::testing::{Fixture, LOCAL_TARGET, new_album, new_id, new_item};

#[sqlx::test(migrations = false)]
async fn migrations_apply_to_an_empty_database_and_then_do_nothing(db: PgPool) {
    crate::migrate::MIGRATOR.run(&db).await.unwrap();
    let applied = sqlx::query_scalar!("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(&db)
        .await
        .unwrap();

    crate::migrate::MIGRATOR.run(&db).await.unwrap();
    let again = sqlx::query_scalar!("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(applied, again);
    assert_eq!(
        applied,
        Some(crate::migrate::MIGRATOR.iter().count() as i64)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn one_local_storage_target_exists(db: PgPool) {
    let targets = sqlx::query!("SELECT id, name, kind FROM storage_targets")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].id, LOCAL_TARGET);
    assert_eq!(
        (targets[0].name.as_str(), targets[0].kind.as_str()),
        ("local", "local")
    );
}

async fn add_file(db: &PgPool, item: uuid::Uuid, path: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO media_files (id, item_id, role, item_version, generation, format, byte_size,
                                  storage_target_id, storage_path)
         VALUES ($1, $2, 'derivative', 1, 1, 'jpeg', 1000, $3, $4)",
        new_id(),
        item,
        LOCAL_TARGET,
        path,
    )
    .execute(db)
    .await
    .map(|_| ())
}

#[sqlx::test(migrations = "../../migrations")]
async fn deleting_an_album_removes_its_children_items_files_and_metadata(db: PgPool) {
    let fixture = Fixture::create(&db).await;
    let child = new_album(&db, fixture.user_id, Some(fixture.album_id)).await;
    let child_item = new_item(&db, child, fixture.user_id).await;
    add_file(&db, fixture.item_id, "ab/cdef1234").await.unwrap();
    add_file(&db, child_item, "cd/ef567890").await.unwrap();
    let raw = json!({"EXIF:Model": "X"});
    crate::db::metadata::store(
        &db,
        fixture.item_id,
        &raw,
        &leafshutter_core::metadata::normalize(&raw),
    )
    .await
    .unwrap();

    sqlx::query!("DELETE FROM albums WHERE id = $1", fixture.album_id)
        .execute(&db)
        .await
        .unwrap();

    let counts = sqlx::query!(
        r#"SELECT (SELECT count(*) FROM albums) AS "albums!",
                  (SELECT count(*) FROM media_items) AS "items!",
                  (SELECT count(*) FROM media_files) AS "files!""#
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((counts.albums, counts.items, counts.files), (0, 0, 0));
    let metadata = crate::db::metadata::visible(&db, fixture.item_id, &MetadataPolicy::default())
        .await
        .unwrap();
    assert_eq!(metadata, None);
}

async fn set_external(db: &PgPool, item: uuid::Uuid) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE media_items SET external_id = 'client-1' WHERE id = $1",
        item
    )
    .execute(db)
    .await
    .map(|_| ())
}

#[sqlx::test(migrations = "../../migrations")]
async fn external_ids_are_unique_per_owner_but_checksums_are_not(db: PgPool) {
    let fixture = Fixture::create(&db).await;
    let second = new_item(&db, fixture.album_id, fixture.user_id).await;
    // Both fixture items have the same checksum: allowed.

    set_external(&db, fixture.item_id).await.unwrap();
    assert!(set_external(&db, second).await.is_err());

    // Another owner may use the same external ID.
    let other = Fixture::create(&db).await;
    set_external(&db, other.item_id).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn there_is_at_most_one_owner(db: PgPool) {
    let insert = |name: &'static str| {
        sqlx::query!(
            "INSERT INTO users (id, username, display_name, email, role)
             VALUES ($1, $2, 'Owner', $2 || '@example.test', 'owner')",
            new_id(),
            name,
        )
        .execute(&db)
    };
    insert("first").await.unwrap();
    assert!(insert("second").await.is_err());
}

#[sqlx::test(migrations = "../../migrations")]
async fn usernames_and_emails_are_unique_ignoring_case(db: PgPool) {
    let insert = |username: &'static str, email: &'static str| {
        sqlx::query!(
            "INSERT INTO users (id, username, display_name, email, role)
             VALUES ($1, $2, 'Name', $3, 'viewer')",
            new_id(),
            username,
            email,
        )
        .execute(&db)
    };
    insert("anna", "anna@example.test").await.unwrap();
    assert!(insert("anna", "other@example.test").await.is_err());
    assert!(insert("other", "ANNA@example.test").await.is_err());
    // Usernames are lower case by rule.
    assert!(insert("Anna2", "anna2@example.test").await.is_err());
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_unlisted_album_needs_a_secret(db: PgPool) {
    let fixture = Fixture::create(&db).await;
    let set = |secret: Option<&'static str>| {
        sqlx::query!(
            "UPDATE albums SET visibility = 'unlisted', secret = $2 WHERE id = $1",
            fixture.album_id,
            secret,
        )
        .execute(&db)
    };
    assert!(set(None).await.is_err());
    assert!(set(Some("too-short")).await.is_err());
    set(Some("abcdefghijABCDEFGHIJ01")).await.unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn storage_paths_cannot_leave_the_storage_root(db: PgPool) {
    let fixture = Fixture::create(&db).await;
    for bad in [
        "../etc/passwd",
        "/abs/path",
        "ab/../cd",
        "ab/./cd",
        "ab//cd",
        "",
    ] {
        assert!(
            add_file(&db, fixture.item_id, bad).await.is_err(),
            "{bad} was accepted"
        );
    }
    add_file(&db, fixture.item_id, "a1/b2c3d4.jpg")
        .await
        .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_album_cannot_be_its_own_parent(db: PgPool) {
    let fixture = Fixture::create(&db).await;
    let result = sqlx::query!(
        "UPDATE albums SET parent_id = id WHERE id = $1",
        fixture.album_id
    )
    .execute(&db)
    .await;
    assert!(result.is_err());
}

#[sqlx::test(migrations = false)]
async fn a_profile_website_becomes_the_first_link(db: PgPool) {
    for sql in [
        include_str!("../../../../migrations/20261205000000_initial.sql"),
        include_str!("../../../../migrations/20261208000000_pages_and_exports.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&db).await.unwrap();
    }
    for (name, website) in [("anna", Some("https://anna.example")), ("ben", None)] {
        sqlx::query(
            "INSERT INTO users (id, username, display_name, email, role, website)
             VALUES ($1, $2, $2, $2 || '@example.test', 'editor', $3)",
        )
        .bind(new_id())
        .bind(name)
        .bind(website)
        .execute(&db)
        .await
        .unwrap();
    }
    sqlx::raw_sql(include_str!(
        "../../../../migrations/20261211000000_profile_links.sql"
    ))
    .execute(&db)
    .await
    .unwrap();

    let links: Vec<(String, serde_json::Value)> =
        sqlx::query_as("SELECT username, links FROM users ORDER BY username")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(
        links,
        [
            ("anna".into(), json!([{ "url": "https://anna.example" }])),
            ("ben".into(), json!([])),
        ]
    );
    // What the migration wrote reads as a link without label or icon.
    let link: crate::links::ProfileLink = serde_json::from_value(links[0].1[0].clone()).unwrap();
    assert_eq!(link.label, "");
    assert_eq!(link.icon, None);
    assert!(!link.icon_only);
}
