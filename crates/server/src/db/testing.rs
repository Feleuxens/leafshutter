//! Rows for database tests.

use leafshutter_core::ids::{InternalId, Secret, ShortId};
use sqlx::PgPool;
use uuid::Uuid;

/// The storage target every migrated database has.
pub const LOCAL_TARGET: Uuid = uuid::uuid!("019ae4a0-0000-7000-8000-000000000001");

pub fn new_id() -> Uuid {
    let millis = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    *InternalId::new_v7(millis, &mut rand::rng()).as_uuid()
}

/// A user with one album containing one photo.
pub struct Fixture {
    pub user_id: Uuid,
    pub album_id: Uuid,
    pub item_id: Uuid,
}

impl Fixture {
    pub async fn create(db: &PgPool) -> Self {
        let user_id = new_id();
        let suffix = &user_id.simple().to_string()[24..];
        sqlx::query!(
            "INSERT INTO users (id, username, display_name, email, role)
             VALUES ($1, $2, 'Test User', $3, 'editor')",
            user_id,
            format!("user-{suffix}"),
            format!("{suffix}@example.test"),
        )
        .execute(db)
        .await
        .unwrap();

        let album_id = new_album(db, user_id, None).await;
        let item_id = new_item(db, album_id, user_id).await;
        Self {
            user_id,
            album_id,
            item_id,
        }
    }
}

pub async fn new_album(db: &PgPool, owner: Uuid, parent: Option<Uuid>) -> Uuid {
    let id = new_id();
    sqlx::query!(
        "INSERT INTO albums (id, owner_id, parent_id, slug, title) VALUES ($1, $2, $3, $4, 'Album')",
        id,
        owner,
        parent,
        format!("album-{}", id.simple()),
    )
    .execute(db)
    .await
    .unwrap();
    id
}

pub async fn new_item(db: &PgPool, album: Uuid, owner: Uuid) -> Uuid {
    let mut rng = rand::rng();
    let id = new_id();
    let short_id = ShortId::generate(&mut rng);
    let media_key = Secret::generate(&mut rng);
    sqlx::query!(
        "INSERT INTO media_items (id, album_id, owner_id, kind, short_id, media_key, original_sha256)
         VALUES ($1, $2, $3, 'image', $4, $5, $6)",
        id,
        album,
        owner,
        short_id.as_str(),
        media_key.expose(),
        &[0u8; 32][..],
    )
    .execute(db)
    .await
    .unwrap();
    id
}
