//! Removal requests (#90): a visitor asks from a photo's page for the photo
//! to be taken down. Admins, and album owners when the setting
//! `removal_requests.album_owners` allows it, delete the photo for good
//! (skipping the trash), hide it, or dismiss the request. Closed requests
//! are deleted after `removal_requests.retention_days`.
//!
//! A hidden photo (`media_items.hidden_at`) is seen only by its album's
//! owner and admins: lists, pages, search, feeds, archives and media files
//! leave it out (`leafshutter_core::visibility::can_load_media`), and
//! hiding renews its media key, so links shared before stop working.

use leafshutter_core::ids::Secret;
use leafshutter_core::permissions::Role;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::api::AppState;
use crate::auth::SessionUser;
use crate::settings::{REMOVAL_ALBUM_OWNERS, SITE_LANGUAGE, SITE_NAME};

/// Hides an item from everyone but its album's owner and admins, with a new
/// media key, or shows it again.
pub async fn set_hidden(db: &mut PgConnection, item: Uuid, hidden: bool) -> sqlx::Result<()> {
    if hidden {
        let key = Secret::generate(&mut rand::rng()).expose().to_owned();
        sqlx::query!(
            "UPDATE media_items SET hidden_at = now(), media_key = $2, updated_at = now()
             WHERE id = $1 AND hidden_at IS NULL",
            item,
            key,
        )
        .execute(&mut *db)
        .await?;
    } else {
        sqlx::query!(
            "UPDATE media_items SET hidden_at = NULL, updated_at = now() WHERE id = $1",
            item
        )
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

/// Whether album owners handle requests for their own albums.
pub async fn album_owners_allowed(state: &AppState) -> anyhow::Result<bool> {
    Ok(state.settings.get(&REMOVAL_ALBUM_OWNERS).await?)
}

/// Whether the user sees the removal requests page.
pub async fn handles(state: &AppState, user: &SessionUser) -> anyhow::Result<bool> {
    let role: Role = user.role.parse().map_err(anyhow::Error::msg)?;
    Ok(leafshutter_core::permissions::handles_removals(
        role,
        album_owners_allowed(state).await?,
    ))
}

/// Emails owner and admins about a new request, and the album's owner when
/// album owners handle requests. Only when email is set up and the site's
/// public address is known.
pub async fn notify(
    db: &mut PgConnection,
    state: &AppState,
    album_owner: Uuid,
    album: &str,
    photo: &str,
) -> anyhow::Result<usize> {
    let Some(base) = crate::mail::link_base(&state.settings, state.public_url.as_deref()).await?
    else {
        return Ok(0);
    };
    let owners = album_owners_allowed(state).await?;
    let recipients: Vec<String> = sqlx::query_scalar!(
        "SELECT email FROM users
         WHERE NOT deactivated AND email <> ''
           AND (role IN ('owner', 'admin') OR ($2 AND id = $1 AND role <> 'viewer'))",
        album_owner,
        owners,
    )
    .fetch_all(&mut *db)
    .await?;
    let language = state.settings.get(&SITE_LANGUAGE).await?;
    let site = state.settings.get(&SITE_NAME).await?;
    let link = format!("{}/settings/removal-requests", base.trim_end_matches('/'));
    for to in &recipients {
        let email =
            crate::mail::templates::removal_request(&language, to, &site, album, photo, &link);
        crate::mail::enqueue(&mut *db, &state.settings, &email).await?;
    }
    Ok(recipients.len())
}

/// Deletes requests that were closed more than `days` ago. Open requests
/// stay. Run regularly by the worker.
pub async fn remove_closed(db: &sqlx::PgPool, days: u32) -> sqlx::Result<u64> {
    Ok(sqlx::query!(
        "DELETE FROM removal_requests
         WHERE status <> 'open' AND closed_at < now() - make_interval(days => $1)",
        i32::try_from(days).unwrap_or(i32::MAX),
    )
    .execute(db)
    .await?
    .rows_affected())
}
