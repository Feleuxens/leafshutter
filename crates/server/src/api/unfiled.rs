//! Photos and videos without an album: private to their owner, listed only
//! in the owner's settings area (and to admins). They have no public page
//! and appear in no other list; see docs/privacy-security.md.

use axum::Json;
use axum::extract::{Query, State};
use leafshutter_core::permissions::InstanceAction;
use uuid::Uuid;

use super::AppState;
use super::albums::{AlbumItem, PageQuery};
use super::error::{ApiError, ErrorBody};
use crate::auth::CurrentUser;

/// The signed-in user's photos and videos without an album, or everyone's
/// for admins, newest capture time first. Items in the trash are left out.
#[utoipa::path(
    get,
    path = "/api/v1/unfiled-media",
    tag = "media",
    params(PageQuery),
    responses(
        (status = OK, body = Vec<AlbumItem>, headers(("x-total-count" = i64, description = "All items, for page numbers"))),
        (status = UNAUTHORIZED, body = ErrorBody),
        (status = FORBIDDEN, body = ErrorBody),
    ),
    security(("session" = []), ("token" = ["albums:read"]))
)]
pub async fn list_unfiled(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Query(page): Query<PageQuery>,
) -> Result<([(&'static str, String); 1], Json<Vec<AlbumItem>>), ApiError> {
    user.permit(InstanceAction::CreateAlbum)?;
    let all = user.actor()?.role.is_admin();
    let page = page.page();
    let total = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM media_items
           WHERE album_id IS NULL AND trashed_at IS NULL AND ($1 OR owner_id = $2)"#,
        all,
        user.user_id,
    )
    .fetch_one(&state.db)
    .await?;
    let rows = sqlx::query!(
        r#"SELECT m.id, m.short_id, m.kind, m.title, m.description, m.original_filename, m.captured_at,
                  m.processed_at IS NOT NULL AS "processed!", m.hdr_format IS NOT NULL AS "hdr!",
                  m.hdr_enabled, m.duration_ms, m.poster_time_ms, c.slug AS "category?",
                  (m.category_id IS NOT NULL OR m.category_none) AS "category_set!",
                  (SELECT o.color_space FROM media_files o
                   WHERE o.item_id = m.id AND o.role = 'original' AND o.item_version = m.version) AS color_space,
                  EXISTS (SELECT 1 FROM media_files r
                          WHERE r.item_id = m.id AND r.role = 'replacement') AS "replacing!",
                  m.hidden_at IS NOT NULL AS "hidden!", m.capture_shift_seconds,
                  m.owner_id, u.display_name
           FROM media_items m
           JOIN users u ON u.id = m.owner_id
           LEFT JOIN categories c ON c.id = m.category_id
           WHERE m.album_id IS NULL AND m.trashed_at IS NULL AND ($1 OR m.owner_id = $2)
           ORDER BY m.captured_at DESC NULLS LAST, m.created_at DESC, m.id
           OFFSET $3 LIMIT $4"#,
        all,
        user.user_id,
        page.offset,
        page.limit,
    )
    .fetch_all(&state.db)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let mut images =
        crate::media::images::for_items(&state.db, &ids, state.hdr_delivery().await?).await?;
    let mut tags = crate::tags::on_items(&state.db, &ids).await?;
    Ok((
        [("x-total-count", total.to_string())],
        Json(
            rows.into_iter()
                .map(|r| AlbumItem {
                    image: images.remove(&r.id),
                    id: r.short_id,
                    kind: r.kind,
                    title: r.title,
                    description: Some(r.description),
                    filename: Some(r.original_filename),
                    captured_at: r.captured_at,
                    processed: r.processed,
                    replacing: Some(r.replacing),
                    hidden: Some(r.hidden),
                    color_space: r.color_space,
                    hdr: r.hdr,
                    hdr_enabled: Some(r.hdr_enabled),
                    duration_ms: r.duration_ms,
                    poster_time_ms: r.poster_time_ms,
                    category: r.category,
                    category_set: Some(r.category_set),
                    tags: Some(
                        tags.remove(&r.id)
                            .unwrap_or_default()
                            .iter()
                            .map(Into::into)
                            .collect(),
                    ),
                    capture_shift_seconds: Some(r.capture_shift_seconds),
                    owner: (r.owner_id != user.user_id).then_some(r.display_name),
                })
                .collect(),
        ),
    ))
}

#[cfg(test)]
mod tests;
