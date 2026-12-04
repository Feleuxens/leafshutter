//! The fallbacks and the exiftool arguments. Files are checked in the
//! derivative tests.

use sqlx::PgPool;

use super::*;
use crate::api::AppState;
use crate::api::album_tests::{User, add_item};

#[test]
fn only_present_fields_are_written() {
    assert!(Copyright::default().exiftool_args().is_empty());
    let c = Copyright {
        creator: Some("Anna Müller".into()),
        notice: None,
        usage_terms: None,
        url: Some("https://photos.example.com".into()),
    };
    assert_eq!(
        c.exiftool_args(),
        [
            "-XMP-dc:Creator=Anna Müller",
            "-IPTC:By-line=Anna Müller",
            "-XMP-xmpRights:WebStatement=https://photos.example.com",
        ]
    );
}

#[test]
fn values_stay_on_one_line() {
    let c = Copyright {
        notice: Some("© 2026\nAnna\r\n-o /etc/passwd".into()),
        ..Copyright::default()
    };
    let args = c.exiftool_args();
    assert_eq!(args[0], "-XMP-dc:Rights=© 2026 Anna  -o /etc/passwd");
    assert_eq!(args.last().unwrap(), "-XMP-xmpRights:Marked=True");
}

async fn item(db: &PgPool) -> (Uuid, String) {
    let state = AppState::for_tests(db.clone());
    let mut anna = User::new(&state, "anna", "editor").await;
    let album = anna.album("Race").await;
    let short = add_item(db, &album, "image", None).await;
    let id = sqlx::query_scalar("SELECT id FROM media_items WHERE short_id = $1")
        .bind(&short)
        .fetch_one(db)
        .await
        .unwrap();
    (id, album)
}

#[sqlx::test(migrations = "../../migrations")]
async fn photo_then_album_then_site(db: PgPool) {
    let settings = Settings::new(db.clone(), crate::settings::cipher::test_cipher());
    let (id, album) = item(&db).await;

    // Nothing set: only the public address.
    let c = for_item(&db, &settings, Some("https://photos.example.com"), id)
        .await
        .unwrap();
    assert_eq!(
        c,
        Copyright {
            url: Some("https://photos.example.com".into()),
            ..Copyright::default()
        }
    );

    settings
        .set(&COPYRIGHT_NOTICE, &"© Site".to_owned(), None)
        .await
        .unwrap();
    settings
        .set(
            &COPYRIGHT_URL,
            &"https://example.com/licence".to_owned(),
            None,
        )
        .await
        .unwrap();
    let c = for_item(&db, &settings, None, id).await.unwrap();
    assert_eq!(
        c.notice.as_deref(),
        Some("© Site"),
        "the site's notice as last resort"
    );

    sqlx::query(
        "UPDATE albums SET copyright_creator = 'Album Creator', copyright_notice = '© Album',
                copyright_usage_terms = 'Album terms' WHERE short_id = $1",
    )
    .bind(&album)
    .execute(&db)
    .await
    .unwrap();
    let c = for_item(&db, &settings, Some("https://photos.example.com"), id)
        .await
        .unwrap();
    assert_eq!(c.creator.as_deref(), Some("Album Creator"));
    assert_eq!(c.notice.as_deref(), Some("© Album"));
    assert_eq!(c.usage_terms.as_deref(), Some("Album terms"));
    assert_eq!(
        c.url.as_deref(),
        Some("https://example.com/licence"),
        "the site setting wins over the address"
    );

    // The photo's own values win; blank ones count as missing.
    sqlx::query(
        "UPDATE media_items SET copyright_creator = 'Anna', copyright_notice = '  ',
                copyright_usage_terms = 'Photo terms' WHERE id = $1",
    )
    .bind(id)
    .execute(&db)
    .await
    .unwrap();
    let c = for_item(&db, &settings, None, id).await.unwrap();
    assert_eq!(c.creator.as_deref(), Some("Anna"));
    assert_eq!(c.notice.as_deref(), Some("© Album"));
    assert_eq!(c.usage_terms.as_deref(), Some("Photo terms"));
}
