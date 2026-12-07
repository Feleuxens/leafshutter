//! Album archives (#57) for visitors: ask for one, follow its progress, and
//! download it. The album's own rules decide, as for its page: visibility,
//! secret link, sharing, the bot check and the download setting, checked on
//! every request. See [`crate::archives`].

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, header};
use axum::response::Response;
use serde::Serialize;
use utoipa::ToSchema;

use super::AppState;
use super::albums::{AlbumQuery, Opened, open_album, require_check};
use super::error::{ApiError, ErrorBody, Notice};
use crate::archives::{self, Refusal};
use crate::auth::{ClientIp, MaybeUser};

/// Where an album's archive stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveState {
    /// Nobody asked for the album's current content yet.
    None,
    /// The worker builds it; `progress` says how far.
    Building,
    /// Ready to download.
    Ready,
    /// Building failed; asking again starts over.
    Failed,
}

/// An album's archive.
#[derive(Debug, Serialize, ToSchema)]
pub struct ArchiveStatus {
    pub state: ArchiveState,
    /// 0 to 1.
    pub progress: f32,
    /// Photos and videos in it.
    pub items: i32,
    /// Its size, once it is ready.
    pub bytes: Option<i64>,
    /// Where to download it, once it is ready.
    pub download: Option<String>,
}

/// The album, if the visitor may open it and it allows downloads.
async fn opened(
    state: &AppState,
    user: Option<&crate::auth::SessionUser>,
    headers: &HeaderMap,
    ip: std::net::IpAddr,
    id: &str,
    secret: Option<&str>,
) -> Result<Opened, ApiError> {
    let visit = crate::unlocks::Visit::from_headers(headers);
    let opened = open_album(state, user, &visit, id, secret).await?;
    require_check(state, headers, user, ip, &opened).await?;
    if opened.row.downloads == "off" {
        return Err(ApiError::NotFound);
    }
    Ok(opened)
}

fn status(archive: Option<&archives::Archive>, items: usize, download: String) -> ArchiveStatus {
    let state = match archive.map(|a| a.state.as_str()) {
        Some("ready") => ArchiveState::Ready,
        Some("building") => ArchiveState::Building,
        Some("failed") => ArchiveState::Failed,
        _ => ArchiveState::None,
    };
    ArchiveStatus {
        state,
        progress: archive.map_or(0.0, |a| a.progress),
        items: archive.map_or_else(
            || i32::try_from(items).unwrap_or(i32::MAX),
            |a| a.item_count,
        ),
        bytes: archive.and_then(|a| a.byte_size),
        download: (state == ArchiveState::Ready).then_some(download),
    }
}

fn download_url(id: &str, secret: Option<&str>) -> String {
    match secret {
        Some(secret) => format!("/api/v1/albums/{id}/archive/download?secret={secret}"),
        None => format!("/api/v1/albums/{id}/archive/download"),
    }
}

/// The album's archive for its current content, without asking for one.
/// 404 when the album doesn't allow downloads.
#[utoipa::path(
    get,
    path = "/api/v1/albums/{id}/archive",
    tag = "albums",
    params(("id" = String, Path), AlbumQuery),
    responses(
        (status = OK, body = ArchiveStatus),
        (status = NOT_FOUND, body = ErrorBody),
    ),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn archive_status(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Path(id): Path<String>,
    Query(query): Query<AlbumQuery>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
) -> Result<Json<ArchiveStatus>, ApiError> {
    let secret = query.secret.as_deref();
    let opened = opened(&state, user.as_ref(), &headers, ip, &id, secret).await?;
    let content =
        archives::content(&state.db, &opened.row, &state.metadata_default().await?).await?;
    let archive = archives::find(&state.db, opened.row.id, &content.key).await?;
    Ok(Json(status(
        archive.as_ref(),
        content.entries.len(),
        download_url(&id, secret),
    )))
}

/// Asks for the album's archive: the one there is, or a new one the worker
/// builds. It holds what single downloads give: the allowed size, with the
/// metadata the album hides removed. 404 when the album doesn't allow
/// downloads.
#[utoipa::path(
    post,
    path = "/api/v1/albums/{id}/archive",
    tag = "albums",
    params(("id" = String, Path), AlbumQuery, ("X-CSRF-Token" = String, Header)),
    responses(
        (status = OK, body = ArchiveStatus),
        (status = NOT_FOUND, body = ErrorBody),
        (status = UNPROCESSABLE_ENTITY, body = ErrorBody,
         description = "`archive_too_large` (with `limit` in MB) or `archive_empty`"),
    ),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn request_archive(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Path(id): Path<String>,
    Query(query): Query<AlbumQuery>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
) -> Result<Json<ArchiveStatus>, ApiError> {
    let secret = query.secret.as_deref();
    let opened = opened(&state, user.as_ref(), &headers, ip, &id, secret).await?;
    state
        .limits
        .hit(&state, crate::limits::Bucket::Downloads, ip)
        .await?;
    let content =
        archives::content(&state.db, &opened.row, &state.metadata_default().await?).await?;
    match archives::request(&state.db, &state.settings, &opened.row, &content).await? {
        Ok(archive) => Ok(Json(status(
            Some(&archive),
            content.entries.len(),
            download_url(&id, secret),
        ))),
        Err(Refusal::TooLarge { limit_mb }) => Err(ApiError::Refused(Notice::new(
            "archive_too_large",
            format!(
                "This album is larger than {limit_mb} MB, the limit for archives. Download its photos one by one instead."
            ),
            &[("limit", &limit_mb.to_string())],
        ))),
        Err(Refusal::Empty) => Err(ApiError::Refused(Notice::new(
            "archive_empty",
            "This album has nothing to download yet.",
            &[],
        ))),
    }
}

/// Downloads the album's archive, as an attachment named after the album.
/// 404 unless an archive of its current content is ready.
#[utoipa::path(
    get,
    path = "/api/v1/albums/{id}/archive/download",
    tag = "albums",
    params(("id" = String, Path), AlbumQuery),
    responses(
        (status = OK, content_type = "application/zip", body = Vec<u8>),
        (status = NOT_FOUND, body = ErrorBody),
    ),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn download_archive(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Path(id): Path<String>,
    Query(query): Query<AlbumQuery>,
    ClientIp(ip): ClientIp,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let opened = opened(
        &state,
        user.as_ref(),
        &headers,
        ip,
        &id,
        query.secret.as_deref(),
    )
    .await?;
    let content =
        archives::content(&state.db, &opened.row, &state.metadata_default().await?).await?;
    let Some(archive) = archives::find(&state.db, opened.row.id, &content.key).await? else {
        return Err(ApiError::NotFound);
    };
    let (Some(storage_path), Some(byte_size)) = (archive.storage_path, archive.byte_size) else {
        return Err(ApiError::NotFound);
    };
    // Range requests continue a download; count only its start.
    let start = !headers.contains_key(header::RANGE);
    if start {
        state
            .limits
            .hit(&state, crate::limits::Bucket::Downloads, ip)
            .await?;
    }
    archives::touch(&state.db, archive.id).await?;
    let file = crate::media::serve::StoredFile {
        id: archive.id,
        storage_path,
        byte_size,
    };
    // Never in shared caches: the album's settings may change.
    let mut response =
        crate::media::serve::deliver(&state, &file, "application/zip", false, &method, &headers)
            .await?;
    if start && method == Method::GET && response.status().is_success() {
        crate::counters::count(
            &state,
            &headers,
            ip,
            opened.row.owner_id,
            crate::counters::Target::Album(opened.row.id),
            crate::counters::Event::Download,
        );
    }
    let name = archives::file_name(&opened.row.title);
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&crate::media::downloads::disposition(&name))
            .map_err(|e| ApiError::Internal(e.into()))?,
    );
    Ok(response)
}
