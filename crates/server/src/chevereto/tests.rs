//! The dry run's rules on made-up Chevereto data, and the read-only
//! connection against a real MariaDB when one is given.

use std::path::Path;

use time::macros::datetime;

use super::read::{Album, Item, Snapshot, User};
use super::report::{FileCheck, Level, build, check_file, level, original_path, render};

fn album(id: u32, privacy: &str) -> Album {
    Album {
        id,
        user_id: Some(1),
        parent_id: None,
        name: format!("Album {id}"),
        description: None,
        privacy: privacy.into(),
        has_password: false,
        date_gmt: datetime!(2026-05-01 10:00),
        cover_id: None,
    }
}

fn item(id: u32, album: Option<u32>, name: &str, extension: &str) -> Item {
    Item {
        id,
        user_id: Some(1),
        album_id: album,
        name: name.into(),
        extension: extension.into(),
        original_filename: format!("{name}.{}", extension.to_uppercase()),
        title: None,
        description: None,
        // Just after midnight local time, still the day before in GMT.
        date: datetime!(2026-07-24 00:30),
        date_gmt: datetime!(2026-07-23 22:30),
        size: 1,
        width: 10,
        height: 10,
        duration: 0,
        kind: Some(if matches!(extension, "mp4" | "mov") {
            2
        } else {
            1
        }),
        storage_mode: "datefolder".into(),
        storage_id: None,
        nsfw: false,
        expires: false,
        approved: true,
        category_id: None,
    }
}

#[test]
fn privacy_levels_map_to_the_safe_side() {
    assert_eq!(level(&album(1, "public")), (Level::Public, false));
    assert_eq!(
        level(&album(1, "private_but_link")),
        (Level::Unlisted, false)
    );
    assert_eq!(level(&album(1, "private")), (Level::Private, false));
    assert_eq!(level(&album(1, "password")), (Level::Private, true));
    assert_eq!(level(&album(1, "custom")), (Level::Private, true));
    assert_eq!(level(&album(1, "something new")), (Level::Private, true));
    let mut leftover = album(1, "private_but_link");
    leftover.has_password = true;
    assert_eq!(
        level(&leftover),
        (Level::Unlisted, false),
        "a password left over from an earlier setting doesn't count"
    );
}

#[test]
fn originals_lie_in_folders_of_the_local_upload_date() {
    let path = original_path(Path::new("/srv/images"), &item(7, None, "IMG_1", "jpg"));
    assert_eq!(path, Path::new("/srv/images/2026/07/24/IMG_1.jpg"));
}

#[test]
fn files_are_checked_by_layout_presence_and_content() {
    let images = tempfile::tempdir().unwrap();
    let day = images.path().join("2026/07/24");
    std::fs::create_dir_all(&day).unwrap();
    crate::testing::test_image(&day, "photo.jpg", 16, 16, &[]);
    std::fs::write(day.join("notes.jpg"), b"just some text, not a photo").unwrap();

    assert_eq!(
        check_file(images.path(), &item(1, None, "photo", "jpg")),
        FileCheck::Found(leafshutter_core::media_type::MediaType::Jpeg)
    );
    assert_eq!(
        check_file(images.path(), &item(2, None, "gone", "jpg")),
        FileCheck::Missing
    );
    assert!(matches!(
        check_file(images.path(), &item(3, None, "notes", "jpg")),
        FileCheck::Unsupported(_)
    ));
    let mut external = item(4, None, "photo", "jpg");
    external.storage_id = Some(2);
    assert!(matches!(
        check_file(images.path(), &external),
        FileCheck::OtherLayout(_)
    ));
    let mut direct = item(5, None, "photo", "jpg");
    direct.storage_mode = "direct".into();
    assert!(matches!(
        check_file(images.path(), &direct),
        FileCheck::OtherLayout(_)
    ));
}

fn snapshot() -> Snapshot {
    let mut locked = album(3, "password");
    locked.name = "Family".into();
    Snapshot {
        server_version: "11.3.2-MariaDB".into(),
        settings: [("upload_storage_mode".to_owned(), "datefolder".to_owned())].into(),
        users: vec![User {
            id: 1,
            username: "anna".into(),
            name: None,
            is_private: false,
            timezone: "Europe/Berlin".into(),
        }],
        albums: vec![album(1, "public"), album(2, "private_but_link"), locked],
        items: vec![
            item(10, Some(1), "a", "jpg"),
            item(11, Some(1), "b", "jpg"),
            item(12, Some(2), "c", "mp4"),
            item(13, Some(3), "d", "jpg"),
            item(14, None, "e", "jpg"),
        ],
        categories: (1..=5)
            .map(|id| super::read::Category {
                id,
                name: format!("Category {id}"),
                url_key: format!("category-{id}"),
                description: None,
            })
            .collect(),
        tags: 90,
        tagged_items: 12,
    }
}

#[test]
fn the_report_counts_by_level_and_lists_what_is_lost() {
    use leafshutter_core::media_type::MediaType;
    let snapshot = snapshot();
    let report = build(&snapshot, |item| match item.id {
        11 => FileCheck::Missing,
        12 => FileCheck::Found(MediaType::Mp4),
        // Chevereto says photo, the file says video.
        13 => FileCheck::Found(MediaType::Mov),
        _ => FileCheck::Found(MediaType::Jpeg),
    });
    assert_eq!(report.albums["public"], (1, Level::Public));
    assert_eq!(report.albums["private_but_link"], (1, Level::Unlisted));
    assert_eq!(report.albums["password"], (1, Level::Private));
    assert_eq!(report.albums_made_private, ["Family"]);
    assert_eq!(report.photos[&Some(Level::Public)], 2);
    assert_eq!(report.photos[&Some(Level::Private)], 1);
    assert_eq!(report.photos[&None], 1, "not in an album");
    assert_eq!(report.videos[&Some(Level::Unlisted)], 1);
    assert_eq!(report.found, 4);
    assert_eq!(report.problems.len(), 2);
    assert!(!report.importable());

    let text = render(&report, &snapshot, Path::new("/srv/images"), true);
    assert!(text.contains("dry run: nothing was changed"), "{text}");
    assert!(text.contains("image 11, b.jpg: file missing"), "{text}");
    assert!(text.contains("but the file is a video"), "{text}");
    assert!(text.contains("\"Family\" has a password"), "{text}");
    assert!(
        text.contains("90 tags on 12 files") && text.contains("Categories: 5, brought over"),
        "{text}"
    );
}

#[test]
fn another_storage_layout_stops_the_import() {
    let mut snapshot = snapshot();
    snapshot
        .settings
        .insert("upload_storage_mode".into(), "direct".into());
    let report = build(&snapshot, |_| {
        FileCheck::Found(leafshutter_core::media_type::MediaType::Jpeg)
    });
    assert!(!report.importable());
    let text = render(&report, &snapshot, Path::new("/srv/images"), true);
    assert!(text.contains("Only date folders"), "{text}");
}

#[test]
fn table_prefixes_cannot_carry_sql() {
    assert!(super::read::table_prefix("chv_").is_ok());
    assert!(super::read::table_prefix("").is_ok());
    for bad in ["chv_; DROP TABLE x", "Chv_", "chv-", "chv_`"] {
        assert!(super::read::table_prefix(bad).is_err(), "{bad}");
    }
}

/// Against a real MariaDB with a Chevereto database, when
/// `LEAFSHUTTER_TEST_CHEVERETO_URL` names one (with a user that may write):
/// reading works, writing through the import's connection doesn't.
#[tokio::test]
async fn the_connection_cannot_write() {
    let Ok(url) = std::env::var("LEAFSHUTTER_TEST_CHEVERETO_URL") else {
        eprintln!("skipped: LEAFSHUTTER_TEST_CHEVERETO_URL is not set");
        return;
    };
    let mut connection = super::read::connect(&url).await.unwrap();
    let snapshot = super::read::snapshot(&mut connection, "chv_")
        .await
        .unwrap();
    assert!(!snapshot.albums.is_empty());
    let write = sqlx::query("UPDATE chv_albums SET album_name = album_name WHERE album_id = 0")
        .execute(&mut connection)
        .await;
    assert!(write.is_err(), "the session is read-only");
}

/// The made-up instance's files in date folders, as Chevereto stores them.
fn lay_out_images(dir: &Path) {
    let day = dir.join("2026/07/24");
    std::fs::create_dir_all(&day).unwrap();
    for name in ["a.jpg", "b.jpg", "d.jpg", "e.jpg"] {
        crate::testing::test_image(&day, name, 32, 24, &[]);
    }
    crate::testing::test_video(&day, "c.mp4", 160, 120, 0.5);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_import_creates_albums_and_items_once(db: sqlx::PgPool) {
    use std::collections::HashMap;

    use super::import::{NOT_IN_AN_ALBUM, import};

    let f = crate::testing::fixture(&db);
    let owner = crate::api::album_tests::User::new(&f.state, "olga", "owner").await;
    let owner_id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username = 'olga'")
        .fetch_one(&db)
        .await
        .unwrap();
    let _ = owner;
    let images = tempfile::tempdir().unwrap();
    lay_out_images(images.path());
    let mut snapshot = snapshot();
    snapshot.items[0].title = Some("Start".into());
    snapshot.items[0].description = Some("The start of the race".into());
    // Album 1 shows its second photo as cover. Album 2's cover lies in
    // another album, which Leafshutter doesn't allow: it gets none.
    snapshot.albums[0].cover_id = Some(11);
    snapshot.albums[1].cover_id = Some(13);

    let outcome = import(
        &db,
        &f.media.storage,
        &f.state.settings,
        &snapshot,
        images.path(),
        &HashMap::new(),
        owner_id,
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome.imported, 5, "{outcome:?}");
    assert_eq!(
        outcome.albums_created, 4,
        "three albums and \"Not in an album\""
    );
    assert!(
        outcome.failed.is_empty() && outcome.skipped.is_empty(),
        "{outcome:?}"
    );
    assert_eq!(outcome.made_private, ["Family"]);
    assert_eq!(outcome.unlisted.len(), 1);
    assert!(
        outcome.unlisted[0].1.contains('~'),
        "a secret link: {:?}",
        outcome.unlisted
    );

    let albums: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT a.title, a.visibility, i.external_id FROM albums a
         JOIN imported_albums i ON i.album_id = a.id AND i.source = 'chevereto'
         ORDER BY i.external_id",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        albums,
        [
            ("Album 1".into(), "public".into(), "1".into()),
            ("Album 2".into(), "unlisted".into(), "2".into()),
            ("Family".into(), "private".into(), "3".into()),
            (
                NOT_IN_AN_ALBUM.into(),
                "private".into(),
                format!("none:{owner_id}")
            ),
        ]
    );
    let start: (String, String, String, String, Option<String>) = sqlx::query_as(
        "SELECT m.title, m.description, m.original_filename, m.kind, m.upload_time_zone
         FROM media_items m WHERE m.external_id = 'chevereto:10'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        start,
        (
            "Start".into(),
            "The start of the race".into(),
            "a.JPG".into(),
            "image".into(),
            Some("Europe/Berlin".into())
        )
    );
    let video: String =
        sqlx::query_scalar("SELECT kind FROM media_items WHERE external_id = 'chevereto:12'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(video, "video");
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind = 'process_media'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(jobs, 5, "processed by the worker like uploads");
    let orphan: String = sqlx::query_scalar(
        "SELECT a.title FROM media_items m JOIN albums a ON a.id = m.album_id
         WHERE m.external_id = 'chevereto:14'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(orphan, NOT_IN_AN_ALBUM);

    let covers = || async {
        sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT i.external_id, m.external_id FROM albums a
             JOIN imported_albums i ON i.album_id = a.id AND i.source = 'chevereto'
             LEFT JOIN media_items m ON m.id = a.cover_item_id
             WHERE i.external_id IN ('1', '2') ORDER BY i.external_id",
        )
        .fetch_all(&db)
        .await
        .unwrap()
    };
    assert_eq!(
        covers().await,
        [
            ("1".into(), Some("chevereto:11".into())),
            ("2".into(), None)
        ]
    );
    // A cover chosen in Leafshutter since stays through the second run.
    sqlx::query(
        "UPDATE albums SET cover_item_id = (SELECT id FROM media_items WHERE external_id = 'chevereto:10')
         WHERE id = (SELECT album_id FROM imported_albums WHERE external_id = '1')",
    )
    .execute(&db)
    .await
    .unwrap();

    // A second run, with one new item and one file that isn't a photo.
    let day = images.path().join("2026/07/24");
    std::fs::write(day.join("f.jpg"), b"a note, not a photo").unwrap();
    snapshot.items.push(item(15, Some(1), "f", "jpg"));
    let again = import(
        &db,
        &f.media.storage,
        &f.state.settings,
        &snapshot,
        images.path(),
        &HashMap::new(),
        owner_id,
        None,
    )
    .await
    .unwrap();
    assert_eq!(again.imported, 0);
    assert_eq!(again.already, 5);
    assert_eq!(again.albums_created, 0);
    assert_eq!(again.skipped.len(), 1, "{again:?}");
    assert!(again.skipped[0].2.contains("isn't supported"), "{again:?}");
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM media_items")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(items, 5);
    assert_eq!(covers().await[0].1.as_deref(), Some("chevereto:10"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_running_import_records_each_file_and_stops_when_paused(db: sqlx::PgPool) {
    use std::collections::HashMap;

    use super::import::import;

    let f = crate::testing::fixture(&db);
    let _owner = crate::api::album_tests::User::new(&f.state, "olga", "owner").await;
    let owner_id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username = 'olga'")
        .fetch_one(&db)
        .await
        .unwrap();
    let images = tempfile::tempdir().unwrap();
    lay_out_images(images.path());
    std::fs::write(images.path().join("2026/07/24/d.jpg"), b"not a photo").unwrap();
    let snapshot = snapshot();
    let run = crate::db::new_id();
    sqlx::query("INSERT INTO imports (id, source, state, paused_at) VALUES ($1, 'chevereto', 'paused', now())")
        .bind(run)
        .execute(&db)
        .await
        .unwrap();

    // Paused: nothing is copied.
    let paused = import(
        &db,
        &f.media.storage,
        &f.state.settings,
        &snapshot,
        images.path(),
        &HashMap::new(),
        owner_id,
        Some(run),
    )
    .await
    .unwrap();
    assert!(paused.interrupted);
    assert_eq!(paused.imported, 0);

    sqlx::query("UPDATE imports SET state = 'running', paused_at = NULL WHERE id = $1")
        .bind(run)
        .execute(&db)
        .await
        .unwrap();
    let running = import(
        &db,
        &f.media.storage,
        &f.state.settings,
        &snapshot,
        images.path(),
        &HashMap::new(),
        owner_id,
        Some(run),
    )
    .await
    .unwrap();
    assert!(!running.interrupted);
    assert_eq!(running.imported, 4);
    let recorded: Vec<(String, i32)> =
        sqlx::query_as("SELECT kind, copy_ms FROM import_items WHERE import_id = $1 ORDER BY kind")
            .bind(run)
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(recorded.len(), 4);
    assert_eq!(recorded.iter().filter(|(k, _)| k == "video").count(), 1);
    let skipped: serde_json::Value =
        sqlx::query_scalar("SELECT skipped FROM imports WHERE id = $1")
            .bind(run)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(skipped[0]["id"], 13, "{skipped}");
    assert_eq!(skipped[0]["name"], "d.jpg");
}

/// The worker's jobs against a real Chevereto database and image folder,
/// when `LEAFSHUTTER_TEST_CHEVERETO_URL` and `LEAFSHUTTER_TEST_CHEVERETO_IMAGES`
/// name them: the check writes a report, the copy brings everything over.
#[sqlx::test(migrations = "../../migrations")]
async fn the_worker_checks_and_copies_a_real_instance(db: sqlx::PgPool) {
    let (Ok(url), Ok(images)) = (
        std::env::var("LEAFSHUTTER_TEST_CHEVERETO_URL"),
        std::env::var("LEAFSHUTTER_TEST_CHEVERETO_IMAGES"),
    ) else {
        eprintln!("skipped: LEAFSHUTTER_TEST_CHEVERETO_URL or _IMAGES is not set");
        return;
    };
    let mut f = crate::testing::fixture(&db);
    std::sync::Arc::get_mut(&mut f.media).unwrap().chevereto = crate::config::CheveretoSource {
        database: Some(url),
        images: Some(images.into()),
        table_prefix: "chv_".into(),
        users: String::new(),
    };
    let _owner = crate::api::album_tests::User::new(&f.state, "olga", "owner").await;
    let run = crate::db::new_id();
    sqlx::query("INSERT INTO imports (id, source, state) VALUES ($1, 'chevereto', 'checking')")
        .bind(run)
        .execute(&db)
        .await
        .unwrap();
    let ctx =
        || crate::jobs::JobContext::for_tests(db.clone(), serde_json::json!({ "import": run }));

    crate::imports::check(ctx(), std::sync::Arc::clone(&f.media))
        .await
        .unwrap();
    let (state, report, total): (String, Option<String>, i32) =
        sqlx::query_as("SELECT state, report, items_total FROM imports WHERE id = $1")
            .bind(run)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(state, "ready", "{report:?}");
    assert!(report.unwrap().contains("Problems"));

    sqlx::query("UPDATE imports SET state = 'running', started_at = now() WHERE id = $1")
        .bind(run)
        .execute(&db)
        .await
        .unwrap();
    let started = std::time::Instant::now();
    crate::imports::run(ctx(), std::sync::Arc::clone(&f.media))
        .await
        .unwrap();
    eprintln!("copied {total} files in {:?}", started.elapsed());
    let (state, copied): (String, i64) = sqlx::query_as(
        "SELECT state, (SELECT count(*) FROM import_items WHERE import_id = $1) FROM imports WHERE id = $1",
    )
    .bind(run)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(state, "copied");
    assert_eq!(copied, i64::from(total));
    let status = crate::imports::latest(&db).await.unwrap().unwrap();
    assert_eq!(
        status.photos.copied + status.videos.copied,
        i64::from(total)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn categories_come_over_with_album_defaults(db: sqlx::PgPool) {
    use std::collections::HashMap;

    use super::import::import;

    let f = crate::testing::fixture(&db);
    let _owner = crate::api::album_tests::User::new(&f.state, "olga", "owner").await;
    let owner_id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username = 'olga'")
        .fetch_one(&db)
        .await
        .unwrap();
    let images = tempfile::tempdir().unwrap();
    lay_out_images(images.path());
    let mut snapshot = snapshot();
    snapshot.categories[0].url_key = "running".into();
    snapshot.categories[0].description = Some("On the road".into());
    // Album 1: one photo each of categories 1 and 2 (a tie: the lower ID
    // becomes the default). Album 2: category 2. Not in an album: category 3.
    for (index, category) in [
        (0, Some(1)),
        (1, Some(2)),
        (2, Some(2)),
        (3, None),
        (4, Some(3)),
    ] {
        snapshot.items[index].category_id = category;
    }
    // And a photo without a category in album 1, which has a default.
    snapshot.items.push(item(16, Some(1), "d", "jpg"));
    let no_users = HashMap::new();
    let run = || {
        import(
            &db,
            &f.media.storage,
            &f.state.settings,
            &snapshot,
            images.path(),
            &no_users,
            owner_id,
            None,
        )
    };
    run().await.unwrap();

    let categories: Vec<(String, serde_json::Value, serde_json::Value)> =
        sqlx::query_as("SELECT slug, names, descriptions FROM categories ORDER BY position")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(categories.len(), 5);
    assert_eq!(categories[0].0, "running", "the URL key is the slug");
    assert_eq!(
        categories[0].1["de"], "Category 1",
        "named in every language"
    );
    assert_eq!(categories[0].2["en"], "On the road");

    let defaults: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT a.title, c.slug FROM albums a LEFT JOIN categories c ON c.id = a.default_category_id
         ORDER BY a.title",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        defaults,
        [
            ("Album 1".into(), Some("running".into())),
            ("Album 2".into(), Some("category-2".into())),
            ("Family".into(), None),
            (super::import::NOT_IN_AN_ALBUM.into(), None),
        ]
    );
    let own: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT m.external_id, own.slug, eff.slug FROM media_items m
         JOIN albums a ON a.id = m.album_id
         LEFT JOIN categories own ON own.id = m.category_id
         LEFT JOIN categories eff ON eff.id = coalesce(m.category_id, CASE WHEN m.category_none THEN NULL ELSE a.default_category_id END)
         ORDER BY m.external_id",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        own,
        [
            ("chevereto:10".into(), None, Some("running".into())),
            (
                "chevereto:11".into(),
                Some("category-2".into()),
                Some("category-2".into())
            ),
            ("chevereto:12".into(), None, Some("category-2".into())),
            ("chevereto:13".into(), None, None),
            (
                "chevereto:14".into(),
                Some("category-3".into()),
                Some("category-3".into())
            ),
            ("chevereto:16".into(), None, None),
        ],
        "only differing photos carry their own category"
    );
    let none: Vec<String> = sqlx::query_scalar(
        "SELECT external_id FROM media_items WHERE category_none ORDER BY external_id",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(none, ["chevereto:16"], "no category stays no category");

    // A second run creates no categories twice.
    run().await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM categories")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 5);
}
