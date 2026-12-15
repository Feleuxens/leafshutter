//! `GET /media/{key}/{version}-{generation}/{size}.{format}`: derivatives,
//! with an access check on every request. See the architecture document's
//! "Media delivery". HDR versions are `{size}-hdr.jpeg`, served only while
//! HDR delivery is on for the instance and the photo.
//!
//! - One indexed query finds the item by its media key, together with the
//!   album's stored effective settings and the file.
//! - Public and unlisted albums: the key is the secret. Private albums: only
//!   signed-in users with access. Items in the trash: nobody.
//! - Originals are never served here; only derivatives.
//! - An unknown or renewed key, or an outdated version or generation, is
//!   answered like a file that doesn't exist.

use std::io::SeekFrom;

use anyhow::Context;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use leafshutter_core::permissions::{Actor, viewer};
use leafshutter_core::visibility::{Visibility, can_load_media};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use uuid::Uuid;

use crate::albums::parse_visibility;
use crate::api::AppState;

/// Public files: a year in browsers (their URL changes with their content),
/// a day in shared caches (so files of an album that became stricter leave
/// proxy caches soon).
const PUBLIC_CACHE: &str = "public, max-age=31536000, immutable, s-maxage=86400";
const PRIVATE_CACHE: &str = "private, max-age=86400";

struct MediaFile {
    downloads: String,
    album_id: Option<Uuid>,
    file_id: Uuid,
    storage_path: String,
    byte_size: i64,
    owner_id: Uuid,
    effective_visibility: String,
    effective_locked: bool,
    trashed: bool,
    hidden: bool,
}

/// For media that needs the bot check: 403, which also stops hotlinking.
pub(crate) fn check_required() -> Response {
    let mut response = StatusCode::FORBIDDEN.into_response();
    response
        .headers_mut()
        .insert("x-robots-tag", HeaderValue::from_static("noindex"));
    response
}

pub(crate) fn not_found() -> Response {
    let mut response = StatusCode::NOT_FOUND.into_response();
    response
        .headers_mut()
        .insert("x-robots-tag", HeaderValue::from_static("noindex"));
    response
}

fn content_type(format: &str) -> Option<&'static str> {
    match format {
        "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}

/// The URL of a derivative; `hdr` for the gain-map version of a size.
pub fn url(
    media_key: &str,
    version: i32,
    generation: i32,
    size: &str,
    format: &str,
    hdr: bool,
) -> String {
    let suffix = if hdr { "-hdr" } else { "" };
    format!("/media/{media_key}/{version}-{generation}/{size}{suffix}.{format}")
}

/// A single byte range from a `Range` header, as (first, last) inclusive.
/// `None` for no or an unsupported header; `Some(Err)` for an unsatisfiable one.
fn byte_range(headers: &HeaderMap, length: u64) -> Option<Result<(u64, u64), ()>> {
    let value = headers.get(header::RANGE)?.to_str().ok()?;
    let spec = value.strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None; // Several ranges: send the whole file.
    }
    let (start, end) = spec.split_once('-')?;
    let range = match (start.trim(), end.trim()) {
        ("", "") => return Some(Err(())),
        ("", suffix) => {
            let n: u64 = suffix.parse().ok()?;
            if n == 0 {
                return Some(Err(()));
            }
            (length.saturating_sub(n), length.checked_sub(1)?)
        }
        (first, "") => (first.parse().ok()?, length.checked_sub(1)?),
        (first, last) => (
            first.parse().ok()?,
            last.parse::<u64>().ok()?.min(length.checked_sub(1)?),
        ),
    };
    if range.0 > range.1 || range.0 >= length {
        return Some(Err(()));
    }
    Some(Ok(range))
}

pub async fn serve(
    State(state): State<AppState>,
    Path((key, version_generation, file)): Path<(String, String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    match respond(&state, &key, &version_generation, &file, &method, &headers).await {
        Ok(response) => response,
        Err(error) => {
            tracing::error!("cannot serve a media file: {error:#}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn respond(
    state: &AppState,
    key: &str,
    version_generation: &str,
    file: &str,
    method: &Method,
    headers: &HeaderMap,
) -> anyhow::Result<Response> {
    let parsed = (|| {
        let (version, generation) = version_generation.split_once('-')?;
        let (size, format) = file.rsplit_once('.')?;
        let (size, hdr) = match size.strip_suffix("-hdr") {
            Some(size) => (size, true),
            None => (size, false),
        };
        Some((
            version.parse::<i32>().ok()?,
            generation.parse::<i32>().ok()?,
            size,
            format,
            hdr,
        ))
    })();
    let Some((version, generation, size, format, hdr)) = parsed else {
        return Ok(not_found());
    };
    let Some(mime) = content_type(format) else {
        return Ok(not_found());
    };
    if leafshutter_core::ids::Secret::parse(key).is_err() {
        return Ok(not_found());
    }

    let found = sqlx::query_as!(
        MediaFile,
        r#"SELECT f.id AS file_id, f.storage_path, f.byte_size, a.id AS "album_id?",
                  coalesce(a.owner_id, m.owner_id) AS "owner_id!",
                  -- Without an album: private to the owner (UNFILED_VISIBILITY).
                  coalesce(a.effective_visibility, 'private') AS "effective_visibility!",
                  coalesce(a.effective_locked, false) AS "effective_locked!",
                  (m.trashed_at IS NOT NULL OR coalesce(a.effective_trashed, false)) AS "trashed!",
                  m.hidden_at IS NOT NULL AS "hidden!",
                  album_downloads(a.downloads) AS "downloads!"
           FROM media_items m
           LEFT JOIN albums a ON a.id = m.album_id
           JOIN media_files f ON f.item_id = m.id AND f.role = 'derivative'
                              AND f.item_version = m.version AND f.generation = m.generation
                              AND f.size = $4 AND f.format = $5 AND f.is_hdr = $6
           WHERE m.media_key = $1 AND m.version = $2 AND m.generation = $3
             -- HDR files only while HDR delivery is on for the instance and the photo.
             AND (NOT f.is_hdr OR (m.hdr_enabled AND $7))"#,
        key,
        version,
        generation,
        size,
        format,
        hdr,
        !hdr || state.settings.get(&crate::settings::HDR_DELIVERY).await?,
    )
    .fetch_optional(&state.db)
    .await?;
    let Some(found) = found else {
        return Ok(not_found());
    };
    // Full resolution only where full-resolution downloads are allowed (#112).
    if size == "full" && found.downloads != "full" {
        return Ok(not_found());
    }

    let access = Access {
        album_id: found.album_id,
        owner_id: found.owner_id,
        visibility: parse_visibility(&found.effective_visibility),
        locked: found.effective_locked,
        trashed: found.trashed,
        hidden: found.hidden,
    };
    if !allowed(state, &access, headers).await? {
        return Ok(not_found());
    }
    // Above the preview size, the bot check comes first (#93).
    let preview_size = state.settings.get(&crate::settings::PREVIEW_SIZE).await?;
    if crate::check::size_needs_check(size, preview_size)
        && !crate::check::passed(state, headers).await?
    {
        return Ok(check_required());
    }
    let file = StoredFile {
        id: found.file_id,
        storage_path: found.storage_path,
        byte_size: found.byte_size,
    };
    deliver(state, &file, mime, access.public(), method, headers).await
}

/// `GET /media/{key}/{version}-{generation}/download/{kind}`: a download
/// (#56), as an attachment with a readable name. The same access rules as
/// derivatives, the bot check, and the album's download setting, checked
/// again on every request: a link stops working when the album stops
/// allowing the download.
pub async fn serve_download(
    State(state): State<AppState>,
    Path((key, version_generation, kind)): Path<(String, String, String)>,
    extensions: axum::http::Extensions,
    method: Method,
    headers: HeaderMap,
) -> Response {
    // Without a known address the download is sent, just not counted.
    let ip = crate::counters::client_ip(&state, &extensions, &headers);
    match respond_download(
        &state,
        &key,
        &version_generation,
        &kind,
        ip,
        &method,
        &headers,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => {
            tracing::error!("cannot serve a download: {error:#}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn respond_download(
    state: &AppState,
    key: &str,
    version_generation: &str,
    kind: &str,
    ip: Option<std::net::IpAddr>,
    method: &Method,
    headers: &HeaderMap,
) -> anyhow::Result<Response> {
    use super::downloads::{self as dl, Kind};
    let parsed = version_generation
        .split_once('-')
        .and_then(|(v, g)| Some((v.parse::<i32>().ok()?, g.parse::<i32>().ok()?)));
    let (Some((version, generation)), Some(kind)) = (parsed, Kind::parse(kind)) else {
        return Ok(not_found());
    };
    if leafshutter_core::ids::Secret::parse(key).is_err() {
        return Ok(not_found());
    }
    let Some(found) = sqlx::query!(
        r#"SELECT m.id, m.short_id, m.title, a.id AS "album_id?",
                  coalesce(a.title, '') AS "album_title!",
                  coalesce(a.owner_id, m.owner_id) AS "owner_id!",
                  coalesce(a.effective_visibility, 'private') AS "effective_visibility!",
                  coalesce(a.effective_locked, false) AS "effective_locked!",
                  album_downloads(a.downloads) AS "downloads!",
                  (m.trashed_at IS NOT NULL OR coalesce(a.effective_trashed, false)) AS "trashed!",
                  m.hidden_at IS NOT NULL AS "hidden!"
           FROM media_items m LEFT JOIN albums a ON a.id = m.album_id
           WHERE m.media_key = $1 AND m.version = $2 AND m.generation = $3"#,
        key,
        version,
        generation,
    )
    .fetch_optional(&state.db)
    .await?
    else {
        return Ok(not_found());
    };
    let access = Access {
        album_id: found.album_id,
        owner_id: found.owner_id,
        visibility: parse_visibility(&found.effective_visibility),
        locked: found.effective_locked,
        trashed: found.trashed,
        hidden: found.hidden,
    };
    if !allowed(state, &access, headers).await?
        || !dl::offers(&state.db, found.id, &found.downloads)
            .await?
            .iter()
            .any(|o| o.kind == kind)
    {
        return Ok(not_found());
    }
    if !crate::check::passed(state, headers).await? {
        return Ok(check_required());
    }
    let site_policy = state.metadata_default().await?;
    // Without an album, the site's default policy applies.
    let policy = match found.album_id {
        Some(album_id) => crate::albums::by_id(&state.db, album_id)
            .await?
            .context("the album is gone")?
            .metadata_policy(&site_policy),
        None => site_policy,
    };
    let Some(file) = dl::ready(&state.db, found.id, kind, &dl::key_for(kind, &policy)).await?
    else {
        return Ok(not_found());
    };
    let mime = mime_for(&file.format);
    let name = dl::file_name(
        &found.album_title,
        &found.title,
        &found.short_id,
        &file.format,
    );
    let stored = StoredFile {
        id: file.id,
        storage_path: file.storage_path,
        byte_size: file.byte_size,
    };
    // Never in shared caches: the album's setting may change.
    let mut response = deliver(state, &stored, mime, false, method, headers).await?;
    // Range requests continue a download; count only its start.
    if let Some(ip) = ip
        && method == Method::GET
        && response.status().is_success()
        && !headers.contains_key(header::RANGE)
    {
        crate::counters::count(
            state,
            headers,
            ip,
            found.owner_id,
            crate::counters::Target::Item(found.id),
            crate::counters::Event::Download,
        );
    }
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&dl::disposition(&name))?,
    );
    Ok(response)
}

/// Who may load an item's files: its album's stored effective settings.
#[derive(Debug, Clone)]
pub(crate) struct Access {
    /// None for an item without an album, which only its owner and admins
    /// may load: it has no password and no shares.
    pub album_id: Option<Uuid>,
    pub owner_id: Uuid,
    pub visibility: Visibility,
    pub locked: bool,
    pub trashed: bool,
    /// Hidden after a removal request: only for owner and admins.
    pub hidden: bool,
}

impl Access {
    /// Whether `actor` may load the files; `shared`: the album is shared
    /// with them.
    pub fn allows(&self, actor: Option<&Actor<Uuid>>, shared: bool) -> bool {
        self.allows_with(actor, shared, false)
    }

    /// [`Self::allows`] for a visitor who may have unlocked every password
    /// on the album path (`unlocked`).
    pub fn allows_with(&self, actor: Option<&Actor<Uuid>>, shared: bool, unlocked: bool) -> bool {
        can_load_media(
            self.visibility,
            self.locked,
            unlocked,
            self.trashed,
            self.hidden,
            &self.owner_id,
            &viewer(actor),
            shared,
        )
    }

    /// Anyone may load it, without a session: shared caches may keep it.
    pub fn public(&self) -> bool {
        self.visibility == Visibility::Public && !self.locked && !self.trashed && !self.hidden
    }
}

/// Whether a request may load files, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grant {
    Denied,
    Allowed,
    /// Allowed because the album is shared with the user. Removing the
    /// share must take effect with the next request, so this answer is
    /// never kept.
    Shared,
    /// Allowed because the visitor unlocked the album's password. A changed
    /// password must end access with the next request, so this answer is
    /// never kept either.
    Unlocked,
}

/// Whether the request may load files with `access`. Whatever anyone may
/// load needs no session: a signed-in user never may less. Only otherwise
/// does the request's user count, so files of public and unlisted albums
/// cost no session lookup; and only for private albums the user doesn't
/// manage do their shares count.
pub(crate) async fn decide(
    state: &AppState,
    access: &Access,
    headers: &HeaderMap,
) -> anyhow::Result<Grant> {
    if access.allows(None, false) {
        return Ok(Grant::Allowed);
    }
    // Behind a password: the visitor's unlocks, signed in or not.
    if access.locked
        && access.visibility != Visibility::Private
        && !access.trashed
        && !access.hidden
    {
        let visit = crate::unlocks::Visit::from_headers(headers);
        if let Some(album_id) = access.album_id
            && visit.0.is_some()
            && crate::unlocks::covers(&state.db, &visit, album_id).await?
            && access.allows_with(None, false, true)
        {
            return Ok(Grant::Unlocked);
        }
    }
    let Some(user) = crate::auth::user_from_headers(state, headers)
        .await
        .ok()
        .flatten()
    else {
        return Ok(Grant::Denied);
    };
    let Ok(actor) = user.actor() else {
        return Ok(Grant::Denied);
    };
    if access.allows(Some(&actor), false) {
        return Ok(Grant::Allowed);
    }
    let Some(album_id) = access.album_id else {
        return Ok(Grant::Denied);
    };
    if access.visibility != Visibility::Private || access.trashed || access.hidden {
        return Ok(Grant::Denied);
    }
    let shared = crate::shares::for_album(&state.db, user.user_id, album_id)
        .await?
        .is_some();
    Ok(if access.allows(Some(&actor), shared) {
        Grant::Shared
    } else {
        Grant::Denied
    })
}

/// Whether the request may load files with `access` (see [`decide`]).
pub(crate) async fn allowed(
    state: &AppState,
    access: &Access,
    headers: &HeaderMap,
) -> anyhow::Result<bool> {
    Ok(decide(state, access, headers).await? != Grant::Denied)
}

/// A stored file to send.
pub(crate) struct StoredFile {
    pub id: Uuid,
    pub storage_path: String,
    pub byte_size: i64,
}

/// The media type of a stored file's format.
pub(crate) fn mime_for(format: &str) -> &'static str {
    match format {
        "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "heif" => "image/heic",
        "tiff" => "image/tiff",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// Sends a file the request may load: cache headers, ETag, ranges.
pub(crate) async fn deliver(
    state: &AppState,
    file: &StoredFile,
    mime: &'static str,
    public: bool,
    method: &Method,
    headers: &HeaderMap,
) -> anyhow::Result<Response> {
    let etag = format!("\"{}\"", file.id.simple());
    let mut base = HeaderMap::new();
    base.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    base.insert(header::ETAG, HeaderValue::from_str(&etag)?);
    base.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(if public { PUBLIC_CACHE } else { PRIVATE_CACHE }),
    );
    base.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    base.insert("x-robots-tag", HeaderValue::from_static("noindex"));
    base.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if !public {
        // The answer depends on who asks.
        base.insert(header::VARY, HeaderValue::from_static("Cookie"));
    }

    let not_modified = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim() == etag || t.trim() == "*"));
    if not_modified {
        return Ok((StatusCode::NOT_MODIFIED, base).into_response());
    }

    let path = state.storage.path(&file.storage_path)?;
    let mut opened = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            tracing::warn!(file = %file.id, "a media file is missing from storage");
            return Ok(not_found());
        }
        Err(e) => return Err(e.into()),
    };
    let length = u64::try_from(file.byte_size)?;

    let (status, start, count) = match byte_range(headers, length) {
        None => (StatusCode::OK, 0, length),
        Some(Err(())) => {
            base.insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes */{length}"))?,
            );
            return Ok((StatusCode::RANGE_NOT_SATISFIABLE, base).into_response());
        }
        Some(Ok((first, last))) => {
            base.insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes {first}-{last}/{length}"))?,
            );
            (StatusCode::PARTIAL_CONTENT, first, last - first + 1)
        }
    };
    base.insert(header::CONTENT_LENGTH, HeaderValue::from(count));
    if *method == Method::HEAD {
        return Ok((status, base).into_response());
    }
    opened.seek(SeekFrom::Start(start)).await?;
    let stream = tokio_util::io::ReaderStream::new(opened.take(count));
    Ok((status, base, Body::from_stream(stream)).into_response())
}

#[cfg(test)]
pub(crate) mod tests;
