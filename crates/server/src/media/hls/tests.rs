//! Serving HLS sets (#55): the same visitors get the same answers as for
//! images, for the playlist and for every segment.

use axum::http::{Method, StatusCode};
use sqlx::PgPool;
use uuid::Uuid;

use super::url;
use crate::api::album_tests::{User, add_item, set_visibility};
use crate::media::serve::tests::fetch;
use crate::storage::{LOCAL_TARGET, Storage};
use crate::testing::{Fixture, fixture};

const MASTER: &str =
    "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000,RESOLUTION=1280x720\n720/index.m3u8\n";
const MEDIA: &str =
    "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:4.0,\nseg-00000.m4s\n#EXT-X-ENDLIST\n";
const SEGMENT: &[u8] = b"0123456789segment-bytes";

const SDR_FILES: [(&str, &[u8], &str, &str); 4] = [
    ("master.m3u8", MASTER.as_bytes(), "playlist", "m3u8"),
    ("720/index.m3u8", MEDIA.as_bytes(), "playlist", "m3u8"),
    ("720/init.mp4", b"init", "segment", "mp4"),
    ("720/seg-00000.m4s", SEGMENT, "segment", "m4s"),
];

/// A processed video in `album` with a stored rendition set; returns its
/// short ID and master playlist URL.
async fn video(f: &Fixture, album: &str, set: i32) -> (String, String) {
    video_with(f, album, set, &SDR_FILES).await
}

/// The same, with the files given.
async fn video_with(
    f: &Fixture,
    album: &str,
    set: i32,
    files: &[(&str, &[u8], &str, &str)],
) -> (String, String) {
    let short = add_item(&f.state.db, album, "video", None).await;
    let (id, key): (Uuid, String) =
        sqlx::query_as("SELECT id, media_key FROM media_items WHERE short_id = $1")
            .bind(&short)
            .fetch_one(&f.state.db)
            .await
            .unwrap();
    sqlx::query("UPDATE media_items SET processed_at = now(), duration_ms = 4000 WHERE id = $1")
        .bind(id)
        .execute(&f.state.db)
        .await
        .unwrap();
    for &(name, bytes, role, format) in files {
        let path = Storage::random_path(format);
        let source = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(source.path(), bytes).unwrap();
        f.state.storage.put(source.path(), &path).unwrap();
        sqlx::query(
            "INSERT INTO media_files (id, item_id, role, item_version, generation, name, width, height,
                                      format, byte_size, storage_target_id, storage_path)
             VALUES ($1, $2, $3, 1, $4, $5, 1280, 720, $6, $7, $8, $9)",
        )
        .bind(crate::db::new_id())
        .bind(id)
        .bind(role)
        .bind(set)
        .bind(name)
        .bind(format)
        .bind(bytes.len() as i64)
        .bind(LOCAL_TARGET)
        .bind(&path)
        .execute(&f.state.db)
        .await
        .unwrap();
    }
    (short, url(&key, 1, set, false))
}

/// The URL of another file of the set, resolved like a player does.
fn sibling(master: &str, name: &str) -> String {
    format!("{}{name}", master.trim_end_matches("master.m3u8"))
}

#[sqlx::test(migrations = "../../migrations")]
async fn playlists_and_segments_follow_the_album(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let vera = User::new(&f.state, "vera", "viewer").await;
    for (level, visible) in [("public", true), ("unlisted", true), ("private", false)] {
        let album = anna.album(level).await;
        set_visibility(&db, &album, level).await;
        let (_, master) = video(&f, &album, 1).await;
        for name in [
            "master.m3u8",
            "720/index.m3u8",
            "720/init.mp4",
            "720/seg-00000.m4s",
        ] {
            let url = sibling(&master, name);
            let anonymous = if visible {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            };
            assert_eq!(
                fetch(&f, None, &url, &[]).await.status,
                anonymous,
                "{level} {name}"
            );
            assert_eq!(
                fetch(&f, Some(&vera), &url, &[]).await.status,
                anonymous,
                "{level} {name}, viewer"
            );
            assert_eq!(
                fetch(&f, Some(&anna), &url, &[]).await.status,
                StatusCode::OK,
                "{level} {name}, owner"
            );
        }
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn files_have_types_ranges_and_cache_headers(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let (_, master) = video(&f, &album, 1).await;

    let reply = fetch(&f, None, &master, &[]).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.headers["content-type"],
        "application/vnd.apple.mpegurl"
    );
    assert_eq!(reply.body, MASTER.as_bytes());
    assert!(
        reply.headers["cache-control"]
            .to_str()
            .unwrap()
            .contains("public"),
        "public videos are cacheable like images"
    );

    let segment = sibling(&master, "720/seg-00000.m4s");
    let reply = fetch(&f, None, &segment, &[("range", "bytes=10-16")]).await;
    assert_eq!(reply.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(reply.headers["content-type"], "video/mp4");
    assert_eq!(reply.body, b"segment");
    let etag = reply.headers["etag"].to_str().unwrap().to_owned();
    let again = fetch(&f, None, &segment, &[("if-none-match", &etag)]).await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);

    // Unknown names, wrong sets, wrong versions and outside paths: nothing.
    for url in [
        sibling(&master, "720/seg-00001.m4s"),
        sibling(&master, "1080/index.m3u8"),
        sibling(&master, "../../400.jpeg"),
        sibling(&master, "720/seg-00000.exe"),
        master.replace("/1-1/", "/1-2/"),
        master.replace("/1-1/", "/2-1/"),
    ] {
        assert_eq!(
            fetch(&f, None, &url, &[]).await.status,
            StatusCode::NOT_FOUND,
            "{url}"
        );
    }
}

async fn video_short(db: &PgPool) -> String {
    sqlx::query_scalar("SELECT short_id FROM media_items WHERE kind = 'video'")
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_stricter_album_closes_its_videos_within_the_cache_time(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    let level = |visibility: &str| Some(serde_json::json!({ "visibility": visibility }));
    let path = format!("/api/v1/albums/{album}/visibility");
    let reply = anna.call(Method::PUT, &path, level("public")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let (_, master) = video(&f, &album, 1).await;
    let segment = sibling(&master, "720/seg-00000.m4s");
    assert_eq!(fetch(&f, None, &segment, &[]).await.status, StatusCode::OK);

    let reply = anna.call(Method::PUT, &path, level("private")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    // Once the cache time has passed (here: at once), the old URL is gone
    // for everyone: the key was renewed. The owner gets the new one.
    f.state.hls.clear();
    assert_eq!(
        fetch(&f, None, &segment, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fetch(&f, Some(&anna), &segment, &[]).await.status,
        StatusCode::NOT_FOUND
    );
    let short = video_short(&db).await;
    let photo = anna
        .get(&format!("/api/v1/albums/{album}/media/{short}"))
        .await;
    let renewed = photo.body["video"]["playlist"].as_str().unwrap().to_owned();
    assert_ne!(renewed, master);
    let new_segment = sibling(&renewed, "720/seg-00000.m4s");
    assert_eq!(
        fetch(&f, Some(&anna), &new_segment, &[]).await.status,
        StatusCode::OK
    );
    assert_eq!(
        fetch(&f, None, &new_segment, &[]).await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_photo_view_gets_the_newest_complete_set(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let (short, _) = video(&f, &album, 1).await;
    let still_photo = add_item(&db, &album, "image", None).await;
    sqlx::query("UPDATE media_items SET processed_at = now() WHERE short_id = $1")
        .bind(&still_photo)
        .execute(&db)
        .await
        .unwrap();

    let reply = anna
        .get(&format!("/api/v1/albums/{album}/media/{short}"))
        .await;
    let stream = &reply.body["video"];
    assert!(
        stream["playlist"]
            .as_str()
            .unwrap()
            .ends_with("/1-1/hls/master.m3u8"),
        "{stream}"
    );
    assert_eq!(
        (stream["width"].as_i64(), stream["height"].as_i64()),
        (Some(1280), Some(720))
    );
    let photo = anna
        .get(&format!("/api/v1/albums/{album}/media/{still_photo}"))
        .await;
    assert!(photo.body["video"].is_null());
    let reply = fetch(&f, None, stream["playlist"].as_str().unwrap(), &[]).await;
    assert_eq!(reply.status, StatusCode::OK);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_purged_video_leaves_no_playlist_or_segment_behind(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let (short, master) = video(&f, &album, 1).await;
    let segment = sibling(&master, "720/seg-00000.m4s");
    // The set is now in the cache.
    assert_eq!(fetch(&f, None, &segment, &[]).await.status, StatusCode::OK);

    let reply = anna
        .call(
            Method::DELETE,
            &format!("/api/v1/media/{short}?permanently=true"),
            None,
        )
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);

    // At once, cache or not: the files are gone.
    for url in [&master, &segment] {
        assert_eq!(
            fetch(&f, Some(&anna), url, &[]).await.status,
            StatusCode::NOT_FOUND,
            "{url}"
        );
    }
    let left = crate::media::serve::tests::walk(f.state.storage.root.as_path());
    assert!(left.is_empty(), "stored files left: {left:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_removed_share_closes_running_videos_at_once(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let vera = User::new(&f.state, "vera", "viewer").await;
    let album = anna.album("Family").await;
    let (_, master) = video(&f, &album, 1).await;
    let segment = sibling(&master, "720/seg-00000.m4s");
    let shares = format!("/api/v1/albums/{album}/shares/vera");
    let reply = anna
        .call(
            Method::PUT,
            &shares,
            Some(serde_json::json!({ "role": "viewer" })),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        fetch(&f, Some(&vera), &segment, &[]).await.status,
        StatusCode::OK
    );

    // Without waiting for the cache time.
    let reply = anna.call(Method::DELETE, &shares, None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(
        fetch(&f, Some(&vera), &segment, &[]).await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn hdr_renditions_are_served_only_while_hdr_delivery_is_on(db: PgPool) {
    let f = fixture(&db);
    let mut anna = User::new(&f.state, "anna", "editor").await;
    let album = anna.album("Race").await;
    set_visibility(&db, &album, "public").await;
    let mut files = SDR_FILES.to_vec();
    files.extend([
        ("master-hdr.m3u8", MASTER.as_bytes(), "playlist", "m3u8"),
        ("1080-hdr/index.m3u8", MEDIA.as_bytes(), "playlist", "m3u8"),
        ("1080-hdr/seg-00000.m4s", SEGMENT, "segment", "m4s"),
    ]);
    let (short, master) = video_with(&f, &album, 1, &files).await;
    let api = format!("/api/v1/albums/{album}/media/{short}");
    let hdr_files = [
        "master-hdr.m3u8",
        "1080-hdr/index.m3u8",
        "1080-hdr/seg-00000.m4s",
    ];

    let stream = anna.get(&api).await.body["video"].clone();
    assert_eq!(stream["hdr"], true, "{stream}");
    assert!(
        stream["playlist"]
            .as_str()
            .unwrap()
            .ends_with("/1-1/hls/master-hdr.m3u8"),
        "{stream}"
    );
    for name in hdr_files {
        let url = sibling(&master, name);
        assert_eq!(
            fetch(&f, None, &url, &[]).await.status,
            StatusCode::OK,
            "{name}"
        );
    }

    // Off for this video, then for the whole site: SDR only.
    for (item, site) in [(false, true), (true, false)] {
        sqlx::query("UPDATE media_items SET hdr_enabled = $2 WHERE short_id = $1")
            .bind(&short)
            .bind(item)
            .execute(&db)
            .await
            .unwrap();
        crate::settings::store(&db, &crate::settings::HDR_DELIVERY, &site, None)
            .await
            .unwrap();
        f.state.hls.clear();
        let stream = anna.get(&api).await.body["video"].clone();
        assert_eq!(stream["hdr"], false, "{stream}");
        assert!(
            stream["playlist"]
                .as_str()
                .unwrap()
                .ends_with("/1-1/hls/master.m3u8"),
            "{stream}"
        );
        for name in hdr_files {
            let url = sibling(&master, name);
            assert_eq!(
                fetch(&f, Some(&anna), &url, &[]).await.status,
                StatusCode::NOT_FOUND,
                "{name} while item {item}, site {site}"
            );
        }
        let sdr = sibling(&master, "720/seg-00000.m4s");
        assert_eq!(fetch(&f, None, &sdr, &[]).await.status, StatusCode::OK);
    }
}

#[test]
fn hdr_files_are_recognised_by_name() {
    use super::is_hdr_file;
    assert!(is_hdr_file("master-hdr.m3u8"));
    assert!(is_hdr_file("2160-hdr/seg-00003.m4s"));
    assert!(!is_hdr_file("master.m3u8"));
    assert!(!is_hdr_file("1080/index.m3u8"));
}
