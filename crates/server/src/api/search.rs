//! Search (#97): albums and photos for what a visitor typed. See
//! `crate::search` for what a search covers and how results are ranked.

use axum::Json;
use axum::extract::{Query, State};
use leafshutter_core::permissions::{AlbumAction, AlbumFacts, Decision, check_album, viewer};
use leafshutter_core::visibility::Effective;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::AppState;
use super::albums::{Album, album_response};
use super::error::{ApiError, ErrorBody};
use super::tags::ListedPhoto;
use crate::auth::{ClientIp, MaybeUser, SessionUser};

#[derive(Debug, Deserialize, IntoParams)]
pub struct SearchQuery {
    /// What the visitor typed.
    pub q: String,
    /// Photos to skip; albums come with the first page only.
    pub offset: Option<u32>,
    /// Photos to return, at most 100 (default 60).
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SearchResults {
    /// Matching albums, best first; on the first page only.
    pub albums: Vec<Album>,
    /// Matching photos and videos, best first.
    pub photos: Vec<ListedPhoto>,
    /// All matching photos and videos, for "load more".
    pub photo_total: i64,
}

/// Albums and photos matching a search. Visitors who aren't signed in find
/// public content only; signed-in users also find their own albums, and
/// admins every private album. Other users' unlisted albums never appear.
#[utoipa::path(
    get,
    path = "/api/v1/search",
    tag = "search",
    params(SearchQuery),
    responses((status = OK, body = SearchResults), (status = UNPROCESSABLE_ENTITY, body = ErrorBody)),
    security((), ("session" = []), ("token" = ["albums:read"]))
)]
pub async fn search(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    ClientIp(ip): ClientIp,
    Query(query): Query<SearchQuery>,
) -> Result<Json<SearchResults>, ApiError> {
    state
        .limits
        .hit(&state, crate::limits::Bucket::Search, ip)
        .await?;
    let Some(words) = leafshutter_core::search::Query::parse(&query.q) else {
        return Ok(Json(SearchResults {
            albums: vec![],
            photos: vec![],
            photo_total: 0,
        }));
    };
    let actor = user.as_ref().map(SessionUser::actor).transpose()?;
    let viewer = viewer(actor.as_ref());
    let scope = crate::search::scope(&state.db, &viewer).await?;
    let offset = i64::from(query.offset.unwrap_or(0));
    let limit = i64::from(query.limit.unwrap_or(60).clamp(1, 100));
    let site_policy = state.metadata_default().await?;
    let automatic = state.settings.get(&crate::settings::AUTOMATIC_TAGS).await?;
    let hdr = state.hdr_delivery().await?;

    let albums = if offset == 0 {
        let ids = crate::search::albums(&state.db, &words, &scope, 24).await?;
        let mut rows = Vec::with_capacity(ids.len());
        for id in &ids {
            rows.extend(crate::albums::by_id(&state.db, *id).await?);
        }
        let stats = crate::albums::stats(&state.db, &ids, hdr).await?;
        rows.iter()
            .map(|row| {
                let effective = Effective::<uuid::Uuid> {
                    visibility: crate::albums::parse_visibility(&row.effective_visibility),
                    secret_of: None,
                    passwords: vec![],
                };
                let facts = AlbumFacts {
                    effective: &effective,
                    owner: row.owner_id,
                    // Sharing never lets anyone edit an album's settings.
                    share: None,
                };
                let can_edit =
                    check_album(actor.as_ref(), AlbumAction::Edit, &facts) == Decision::Allow;
                album_response(row, stats.get(&row.id), can_edit, &site_policy)
            })
            .collect()
    } else {
        vec![]
    };

    let (hits, photo_total) = crate::search::photos(
        &state.db,
        &words,
        &scope,
        &site_policy,
        automatic,
        offset,
        limit,
    )
    .await?;
    let ids: Vec<uuid::Uuid> = hits.iter().map(|h| h.id).collect();
    let mut images = crate::media::images::for_items(&state.db, &ids, hdr).await?;
    let photos = hits
        .into_iter()
        .map(|h| ListedPhoto {
            image: images.remove(&h.id),
            id: h.short_id,
            kind: h.kind,
            title: h.title,
            duration_ms: h.duration_ms,
            album: h.album_slug,
        })
        .collect();
    Ok(Json(SearchResults {
        albums,
        photos,
        photo_total,
    }))
}
