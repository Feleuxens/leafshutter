//! Logo and favicon: upload, processing in the worker, serving, removal.

use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::json;
use sqlx::PgPool;
use tower::ServiceExt;

use super::*;
use crate::api::album_tests::User;
use crate::media::tools::tests::limits;

struct Fixture {
    state: AppState,
    media: Arc<MediaContext>,
    _dir: tempfile::TempDir,
}

fn fixture(db: &PgPool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::for_tests(db.clone());
    state.storage = Arc::new(Storage::new(dir.path()).unwrap());
    let media = Arc::new(MediaContext {
        storage: Storage::new(dir.path()).unwrap(),
        limits: limits(),
        settings: state.settings.clone(),
    });
    Fixture {
        state,
        media,
        _dir: dir,
    }
}

/// A PNG made with vips (trusted setup, outside the sandbox).
fn png(dir: &Path, width: u32, height: u32) -> Vec<u8> {
    let path = dir.join(format!("{width}x{height}.png"));
    let ok = std::process::Command::new("vips")
        .args([
            "black",
            path.to_str().unwrap(),
            &width.to_string(),
            &height.to_string(),
            "--bands",
            "3",
        ])
        .status()
        .unwrap()
        .success();
    assert!(ok);
    std::fs::read(path).unwrap()
}

async fn put(f: &Fixture, user: &mut User, kind: &str, bytes: Vec<u8>) -> StatusCode {
    let csrf = user.browser.csrf().await;
    let cookie = user
        .browser
        .cookies
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    let request = Request::builder()
        .method(Method::PUT)
        .uri(format!("/api/v1/admin/branding/{kind}"))
        .header(header::COOKIE, cookie)
        .header("x-csrf-token", csrf)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(bytes))
        .unwrap();
    crate::api::router(f.state.clone())
        .oneshot(request)
        .await
        .unwrap()
        .status()
}

async fn run_job(f: &Fixture, kind: &str) {
    process(
        JobContext::for_tests(f.state.db.clone(), json!({ "kind": kind })),
        Arc::clone(&f.media),
    )
    .await
    .unwrap();
}

async fn get(f: &Fixture, path: &str) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let response = crate::api::router(f.state.clone())
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, headers, body)
}

async fn site(f: &Fixture) -> serde_json::Value {
    serde_json::from_slice(&get(f, "/api/v1/site").await.2).unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_fresh_site_has_only_defaults(db: PgPool) {
    let f = fixture(&db);
    let s = site(&f).await;
    assert_eq!(s["name"], "Leafshutter");
    assert_eq!(s["subtitle"], "");
    assert!(s["logo"].is_null());
    assert_eq!(s["icons"], json!({}));
    assert_eq!(s["copyright_notice"], "");
    assert_eq!(s["header_links"], json!([]));
    assert_eq!(s["footer_links"], json!([]));
    assert_eq!(s["legal_notice_url"], "");
    assert_eq!(s["privacy_url"], "");
    assert_eq!(s["intro"], json!({}));
}

#[sqlx::test(migrations = "../../migrations")]
async fn favicons_come_in_every_size(db: PgPool) {
    let f = fixture(&db);
    let mut owner = User::new(&f.state, "olga", "owner").await;
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        put(&f, &mut owner, "favicon", png(dir.path(), 600, 400)).await,
        StatusCode::ACCEPTED
    );
    run_job(&f, "favicon").await;
    let icons = site(&f).await["icons"].clone();
    for size in ICON_SIZES {
        let url = icons[size.to_string()].as_str().unwrap().to_owned();
        let (status, headers, body) = get(&f, &url).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CONTENT_TYPE], "image/png");
        assert!(
            headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("immutable")
        );
        let path = dir.path().join(format!("icon-{size}.png"));
        std::fs::write(&path, body).unwrap();
        let (w, h) = crate::media::tools::dimensions(&limits(), &path, dir.path())
            .await
            .unwrap();
        assert_eq!(
            (w, h),
            (u64::from(size), u64::from(size)),
            "square at {size}"
        );
    }

    // A new upload replaces the files; the old ones are gone.
    let old = icons["32"].as_str().unwrap().to_owned();
    assert_eq!(
        put(&f, &mut owner, "favicon", png(dir.path(), 512, 512)).await,
        StatusCode::ACCEPTED
    );
    run_job(&f, "favicon").await;
    assert_eq!(get(&f, &old).await.0, StatusCode::NOT_FOUND);
    assert_ne!(site(&f).await["icons"]["32"], old.as_str());
}

#[sqlx::test(migrations = "../../migrations")]
async fn logos_are_reencoded_or_cleaned(db: PgPool) {
    let f = fixture(&db);
    let mut owner = User::new(&f.state, "olga", "owner").await;
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(
        put(&f, &mut owner, "logo", png(dir.path(), 2400, 600)).await,
        StatusCode::ACCEPTED
    );
    run_job(&f, "logo").await;
    let logo = site(&f).await["logo"].clone();
    assert!(logo["url"].as_str().unwrap().ends_with(".webp"));
    assert_eq!(
        (logo["width"].as_i64(), logo["height"].as_i64()),
        (Some(1200), Some(300)),
        "fits 1200 × 400"
    );

    let svg = br##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" onload="alert(1)"><script>alert(2)</script><rect width="10" height="10" fill="#123"/></svg>"##;
    assert_eq!(
        put(&f, &mut owner, "logo", svg.to_vec()).await,
        StatusCode::ACCEPTED
    );
    run_job(&f, "logo").await;
    let url = site(&f).await["logo"]["url"].as_str().unwrap().to_owned();
    assert!(url.ends_with(".svg"));
    let (status, headers, body) = get(&f, &url).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/svg+xml");
    assert!(
        headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("sandbox")
    );
    let text = String::from_utf8(body).unwrap();
    assert!(text.contains("<rect"), "{text}");
    assert!(
        !text.contains("alert") && !text.contains("onload"),
        "{text}"
    );

    // Removing it brings back the text logo.
    let reply = owner
        .call(Method::DELETE, "/api/v1/admin/branding/logo", None)
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert!(site(&f).await["logo"].is_null());
    assert_eq!(get(&f, &url).await.0, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn bad_uploads_are_refused_or_reported(db: PgPool) {
    let f = fixture(&db);
    let mut owner = User::new(&f.state, "olga", "owner").await;
    let mut editor = User::new(&f.state, "eddie", "editor").await;
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(
        put(&f, &mut editor, "logo", png(dir.path(), 100, 100)).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        put(&f, &mut owner, "logo", b"GIF89a....".to_vec()).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec();
    assert_eq!(
        put(&f, &mut owner, "favicon", svg).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        put(&f, &mut owner, "logo", vec![0; MAX_UPLOAD + 1]).await,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        put(&f, &mut owner, "other", png(dir.path(), 10, 10)).await,
        StatusCode::NOT_FOUND
    );

    // Looks like a PNG, isn't one: the worker reports it, nothing is served.
    let mut broken = png(dir.path(), 100, 100);
    broken.truncate(60);
    assert_eq!(
        put(&f, &mut owner, "favicon", broken).await,
        StatusCode::ACCEPTED
    );
    run_job(&f, "favicon").await;
    let status = owner.get("/api/v1/admin/branding").await.body;
    assert_eq!(status[0]["kind"], "favicon");
    assert_eq!(status[0]["status"], "failed");
    assert!(status[0]["error"].as_str().unwrap().len() > 5);
    assert_eq!(site(&f).await["icons"], json!({}));

    // An SVG with a DOCTYPE fails in the cleaner.
    let doctype = br#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "x">]><svg xmlns="http://www.w3.org/2000/svg">&a;</svg>"#;
    assert_eq!(
        put(&f, &mut owner, "logo", doctype.to_vec()).await,
        StatusCode::ACCEPTED
    );
    run_job(&f, "logo").await;
    let status = owner.get("/api/v1/admin/branding").await.body;
    assert_eq!(status[1]["status"], "failed", "{status}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn settings_check_links_and_texts(db: PgPool) {
    let f = fixture(&db);
    let mut owner = User::new(&f.state, "olga", "owner").await;
    let set = |key: &'static str, value: serde_json::Value| (key, value);
    let bad = [
        set("site.name", json!("")),
        set("site.privacy_url", json!("javascript:alert(1)")),
        set("site.privacy_url", json!("//evil.example/x")),
        set(
            "site.header_links",
            json!([{ "url": "https://example.org", "labels": {} }]),
        ),
        set(
            "site.header_links",
            json!([{ "url": "", "labels": { "en": "Home" } }]),
        ),
        set(
            "site.footer_links",
            json!([{ "url": "https://example.org", "labels": { "fr": "Accueil" } }]),
        ),
        set(
            "site.intro",
            json!({ "xx": { "label": "", "heading": "", "text": "" } }),
        ),
    ];
    for (key, value) in bad {
        let reply = owner
            .call(
                Method::PUT,
                &format!("/api/v1/admin/settings/{key}"),
                Some(json!({ "value": value })),
            )
            .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{key} = {value}"
        );
    }
    let good = [
        set("site.name", json!("Example Studio")),
        set("site.privacy_url", json!("https://example.org/privacy")),
        set(
            "site.header_links",
            json!([{ "url": "/", "labels": { "en": "Albums", "de": "Alben" } }]),
        ),
        set(
            "site.intro",
            json!({ "de": { "label": "Fotografie", "heading": "", "text": "Zeile 1\nZeile 2" } }),
        ),
    ];
    for (key, value) in good {
        let reply = owner
            .call(
                Method::PUT,
                &format!("/api/v1/admin/settings/{key}"),
                Some(json!({ "value": value })),
            )
            .await;
        assert!(reply.status.is_success(), "{key}: {}", reply.body);
    }
    let s = site(&f).await;
    assert_eq!(s["name"], "Example Studio");
    assert_eq!(s["header_links"][0]["labels"]["de"], "Alben");
    assert_eq!(s["intro"]["de"]["text"], "Zeile 1\nZeile 2");
}

async fn send(
    f: &Fixture,
    user: &mut User,
    method: Method,
    uri: &str,
    bytes: Vec<u8>,
) -> (StatusCode, serde_json::Value) {
    let csrf = user.browser.csrf().await;
    let cookie = user
        .browser
        .cookies
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header("x-csrf-token", csrf)
        .header(header::CONTENT_TYPE, "font/woff2")
        .body(Body::from(bytes))
        .unwrap();
    let response = crate::api::router(f.state.clone())
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null),
    )
}

#[sqlx::test(migrations = "../../migrations")]
async fn fonts_are_stored_and_served_here(db: PgPool) {
    let f = fixture(&db);
    let mut owner = User::new(&f.state, "olga", "owner").await;
    let mut editor = User::new(&f.state, "eddie", "editor").await;
    let font = [b"wOF2".as_slice(), &[7u8; 2000]].concat();

    let (status, _) = send(
        &f,
        &mut editor,
        Method::POST,
        "/api/v1/admin/fonts?name=Studio",
        font.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (uri, bytes) in [
        (
            "/api/v1/admin/fonts?name=Studio",
            b"<html>not a font".to_vec(),
        ),
        ("/api/v1/admin/fonts?name=", font.clone()),
    ] {
        assert_eq!(
            send(&f, &mut owner, Method::POST, uri, bytes).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let too_big = [b"wOF2".as_slice(), &vec![0u8; 2 * 1024 * 1024]].concat();
    assert_eq!(
        send(
            &f,
            &mut owner,
            Method::POST,
            "/api/v1/admin/fonts?name=Big",
            too_big
        )
        .await
        .0,
        StatusCode::PAYLOAD_TOO_LARGE
    );

    let (status, uploaded) = send(
        &f,
        &mut owner,
        Method::POST,
        "/api/v1/admin/fonts?name=Studio%20Sans",
        font.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{uploaded}");
    let url = uploaded["url"].as_str().unwrap().to_owned();
    let (status, headers, body) = get(&f, &url).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "font/woff2");
    assert_eq!(body, font);
    let theme = site(&f).await["theme"].clone();
    assert_eq!(theme["uploaded_fonts"][0]["name"], "Studio Sans");
    assert_eq!(theme["palette"], "darkroom");
    assert_eq!(
        theme["fonts"],
        json!({ "heading": "inter", "text": "inter" })
    );

    // In use: can't be deleted until another font is chosen.
    let id = uploaded["id"].as_str().unwrap().to_owned();
    let reply = owner
        .call(
            Method::PUT,
            "/api/v1/admin/settings/theme.fonts",
            Some(json!({ "value": { "heading": format!("upload:{id}"), "text": "inter" } })),
        )
        .await;
    assert!(reply.status.is_success(), "{}", reply.body);
    assert_eq!(
        owner
            .call(Method::DELETE, &format!("/api/v1/admin/fonts/{id}"), None)
            .await
            .status,
        StatusCode::CONFLICT
    );
    owner
        .call(
            Method::PUT,
            "/api/v1/admin/settings/theme.fonts",
            Some(json!({ "value": { "heading": "inter", "text": "inter" } })),
        )
        .await;
    assert_eq!(
        owner
            .call(Method::DELETE, &format!("/api/v1/admin/fonts/{id}"), None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(get(&f, &url).await.0, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn theme_settings_are_checked(db: PgPool) {
    let f = fixture(&db);
    let mut owner = User::new(&f.state, "olga", "owner").await;
    let bad = [
        ("theme.palette", json!("neon")),
        (
            "theme.custom_palette",
            json!({ "light": { "bg": "red" }, "dark": {} }),
        ),
        (
            "theme.custom_palette",
            json!({ "light": { "glow": "#ffffff" }, "dark": {} }),
        ),
        (
            "theme.custom_palette",
            json!({ "light": {}, "dark": { "text": "#fff;}body{" } }),
        ),
        (
            "theme.fonts",
            json!({ "heading": "Comic Sans", "text": "inter" }),
        ),
        (
            "theme.fonts",
            json!({ "heading": "inter", "text": "upload:not-an-id" }),
        ),
    ];
    for (key, value) in bad {
        let reply = owner
            .call(
                Method::PUT,
                &format!("/api/v1/admin/settings/{key}"),
                Some(json!({ "value": value })),
            )
            .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{key} = {value}"
        );
    }
    let good = [
        ("theme.palette", json!("custom")),
        (
            "theme.custom_palette",
            json!({ "light": { "bg": "#fafafa", "text": "#111111" }, "dark": { "bg": "#000000" } }),
        ),
        (
            "theme.fonts",
            json!({ "heading": "fraunces", "text": "source-serif-4" }),
        ),
    ];
    for (key, value) in good {
        let reply = owner
            .call(
                Method::PUT,
                &format!("/api/v1/admin/settings/{key}"),
                Some(json!({ "value": value })),
            )
            .await;
        assert!(reply.status.is_success(), "{key}: {}", reply.body);
    }
    let theme = site(&f).await["theme"].clone();
    assert_eq!(theme["palette"], "custom");
    assert_eq!(theme["custom_palette"]["light"]["bg"], "#fafafa");
    assert_eq!(theme["fonts"]["heading"], "fraunces");
}

#[sqlx::test(migrations = "../../migrations")]
async fn layout_options_are_checked(db: PgPool) {
    let f = fixture(&db);
    let mut owner = User::new(&f.state, "olga", "owner").await;
    assert_eq!(
        site(&f).await["layout"],
        json!({ "banner": "newest", "banner_album": null, "tile_titles": "over", "grid_gap": "tight",
                "pagination": "endless", "category_filter": true, "color_mode": "system" })
    );
    let set = |value: serde_json::Value| ("site.layout", value);
    for (key, value) in [
        set(json!({ "banner": "random" })),
        set(json!({ "banner": "album" })),
        set(json!({ "banner": "album", "banner_album": "../etc" })),
        set(json!({ "tile_titles": "inside" })),
        set(json!({ "grid_gap": "huge" })),
        set(json!({ "pagination": "infinite" })),
        set(json!({ "color_mode": "sepia" })),
    ] {
        let reply = owner
            .call(
                Method::PUT,
                &format!("/api/v1/admin/settings/{key}"),
                Some(json!({ "value": value })),
            )
            .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{value}");
    }
    let good = json!({ "banner": "album", "banner_album": "AbCdEfGhIj", "tile_titles": "below", "grid_gap": "airy",
                       "pagination": "pages", "category_filter": false, "color_mode": "dark" });
    let reply = owner
        .call(
            Method::PUT,
            "/api/v1/admin/settings/site.layout",
            Some(json!({ "value": good })),
        )
        .await;
    assert!(reply.status.is_success(), "{}", reply.body);
    assert_eq!(site(&f).await["layout"], good);
    // Missing fields keep their defaults.
    owner
        .call(
            Method::PUT,
            "/api/v1/admin/settings/site.layout",
            Some(json!({ "value": { "grid_gap": "airy" } })),
        )
        .await;
    assert_eq!(site(&f).await["layout"]["banner"], "newest");
}
