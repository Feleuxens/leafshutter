//! Avatars: processing in the worker drops every tag but the colour profile.

use std::sync::Arc;

use axum::http::Method;
use serde_json::json;
use sqlx::PgPool;

use super::*;
use crate::api::album_tests::User;
use crate::media::tools::tests::limits;

#[sqlx::test(migrations = "../../migrations")]
async fn avatars_are_square_and_lose_their_metadata(db: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::for_tests(db.clone());
    state.storage = Arc::new(Storage::new(dir.path()).unwrap());
    let media = Arc::new(MediaContext {
        storage: Storage::new(dir.path()).unwrap(),
        limits: crate::media::tools::LiveLimits::new(limits()),
        settings: state.settings.clone(),
        public_url: None,
    });
    // A JPEG with GPS, camera and author tags (trusted setup, outside the sandbox).
    let work = tempfile::tempdir().unwrap();
    let source = work.path().join("me.jpg");
    let made = std::process::Command::new("vips")
        .args([
            "black",
            source.to_str().unwrap(),
            "1200",
            "800",
            "--bands",
            "3",
        ])
        .status()
        .unwrap();
    assert!(made.success());
    let tagged = std::process::Command::new("exiftool")
        .args([
            "-q",
            "-overwrite_original",
            "-GPSLatitude=48.1",
            "-GPSLatitudeRef=N",
            "-GPSLongitude=11.5",
            "-GPSLongitudeRef=E",
            "-Model=Test Camera",
            "-Artist=Someone",
            "-SerialNumber=12345",
            source.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(tagged.success());

    let mut anna = User::new(&state, "anna", "viewer").await;
    let bytes = std::fs::read(&source).unwrap();
    let reply = anna
        .browser
        .send_bytes(Method::PUT, "/api/v1/profile/avatar", bytes)
        .await;
    assert_eq!(reply.status, axum::http::StatusCode::ACCEPTED);
    let user = sqlx::query_scalar!("SELECT id FROM users WHERE username = 'anna'")
        .fetch_one(&db)
        .await
        .unwrap();
    process(
        JobContext::for_tests(db.clone(), json!({ "user": user })),
        Arc::clone(&media),
    )
    .await
    .unwrap();

    let profile = anna.get("/api/v1/profile").await.body;
    assert_eq!(profile["avatar_processing"], false);
    let url = profile["avatar"].as_str().unwrap();
    let stored = url.strip_prefix("/media/avatars/").unwrap();
    let file = dir.path().join(stored);
    let tags = std::process::Command::new("exiftool")
        .args(["-a", "-G1", "-s", file.to_str().unwrap()])
        .output()
        .unwrap();
    let tags = String::from_utf8_lossy(&tags.stdout);
    for gone in ["GPS", "Model", "Artist", "SerialNumber"] {
        assert!(!tags.contains(gone), "{gone} survived: {tags}");
    }
    assert!(
        tags.contains("ImageWidth") && tags.contains(": 512"),
        "512 square: {tags}"
    );

    // Served publicly, cached for good; the upload itself is gone.
    let served = anna.get(url).await;
    assert_eq!(served.status, axum::http::StatusCode::OK);
    assert_eq!(served.headers["content-type"], "image/webp");
    let files = walk(dir.path());
    assert_eq!(files.len(), 1, "only the avatar is left: {files:?}");

    // Removing deletes the file.
    anna.call(Method::DELETE, "/api/v1/profile/avatar", None)
        .await;
    assert!(walk(dir.path()).is_empty());
    assert_eq!(
        anna.get(url).await.status,
        axum::http::StatusCode::NOT_FOUND
    );
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(walk(&path));
        } else {
            found.push(path);
        }
    }
    found
}
