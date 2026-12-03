//! Manual order of the photos and videos in an album.

use std::collections::HashSet;

use leafshutter_core::sort_key;
use sqlx::PgPool;
use uuid::Uuid;

/// Where moved items go.
#[derive(Debug, Clone, Copy)]
pub enum Position<'a> {
    /// Directly before this item.
    Before(&'a str),
    /// Directly after this item.
    After(&'a str),
    /// At the end of the album.
    End,
}

#[derive(Debug, thiserror::Error)]
pub enum OrderError {
    #[error("{0} is not a photo or video in this album")]
    UnknownItem(String),
    #[error("an item is listed twice")]
    Duplicate,
    #[error("the position can't be next to an item that is being moved")]
    AnchorMoved,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

struct Item {
    id: Uuid,
    short_id: String,
    key: Option<String>,
}

/// Moves `items` (short IDs, in the order given) to `position`, and switches
/// the album to manual order. Other items keep their keys.
pub async fn move_items(
    db: &PgPool,
    album: Uuid,
    items: &[String],
    position: Position<'_>,
) -> Result<(), OrderError> {
    let moved: HashSet<&str> = items.iter().map(String::as_str).collect();
    if moved.len() != items.len() {
        return Err(OrderError::Duplicate);
    }

    let mut tx = db.begin().await?;
    // One move per album at a time.
    sqlx::query!("SELECT id FROM albums WHERE id = $1 FOR UPDATE", album)
        .fetch_one(&mut *tx)
        .await?;
    let mut current: Vec<Item> = sqlx::query_as!(
        Item,
        r#"SELECT m.id, m.short_id, m.manual_sort_key AS key
           FROM media_items m JOIN albums a ON a.id = m.album_id
           WHERE m.album_id = $1 AND m.trashed_at IS NULL
           ORDER BY
               CASE WHEN a.sort_order = 'manual' THEN m.manual_sort_key END ASC NULLS LAST,
               CASE WHEN a.sort_order = 'capture_desc' THEN m.captured_at END DESC NULLS LAST,
               CASE WHEN a.sort_order = 'capture_desc' THEN m.original_filename END DESC,
               m.captured_at ASC NULLS LAST, m.original_filename, m.created_at, m.id"#,
        album
    )
    .fetch_all(&mut *tx)
    .await?;

    for short_id in items {
        if !current.iter().any(|i| &i.short_id == short_id) {
            return Err(OrderError::UnknownItem(short_id.clone()));
        }
    }
    let anchor = match position {
        Position::Before(a) | Position::After(a) => Some(a),
        Position::End => None,
    };
    if let Some(anchor) = anchor {
        if moved.contains(anchor) {
            return Err(OrderError::AnchorMoved);
        }
        if !current.iter().any(|i| i.short_id == anchor) {
            return Err(OrderError::UnknownItem(anchor.to_owned()));
        }
    }

    // The first manual move, or items added since: give every item a key in
    // the order the album shows now.
    let keys_valid = current
        .iter()
        .all(|i| i.key.as_deref().is_some_and(sort_key::is_valid))
        && current.windows(2).all(|w| w[0].key < w[1].key);
    if !keys_valid {
        let keys = sort_key::many_between(None, None, current.len());
        for (item, key) in current.iter_mut().zip(keys) {
            item.key = Some(key);
        }
        for item in &current {
            sqlx::query!(
                "UPDATE media_items SET manual_sort_key = $2 WHERE id = $1",
                item.id,
                item.key
            )
            .execute(&mut *tx)
            .await?;
        }
    }

    let remaining: Vec<&Item> = current
        .iter()
        .filter(|i| !moved.contains(i.short_id.as_str()))
        .collect();
    let (before, after) = match position {
        Position::End => (remaining.last().copied(), None),
        Position::Before(anchor) => {
            let at = remaining
                .iter()
                .position(|i| i.short_id == anchor)
                .expect("checked above");
            (at.checked_sub(1).map(|p| remaining[p]), Some(remaining[at]))
        }
        Position::After(anchor) => {
            let at = remaining
                .iter()
                .position(|i| i.short_id == anchor)
                .expect("checked above");
            (Some(remaining[at]), remaining.get(at + 1).copied())
        }
    };
    let new_keys = sort_key::many_between(
        before.and_then(|i| i.key.as_deref()),
        after.and_then(|i| i.key.as_deref()),
        items.len(),
    );
    for (short_id, key) in items.iter().zip(new_keys) {
        let id = current
            .iter()
            .find(|i| &i.short_id == short_id)
            .expect("checked above")
            .id;
        sqlx::query!(
            "UPDATE media_items SET manual_sort_key = $2 WHERE id = $1",
            id,
            key
        )
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query!(
        "UPDATE albums SET sort_order = 'manual', updated_at = now() WHERE id = $1",
        album
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
