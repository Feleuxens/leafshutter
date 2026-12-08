use base64::Engine;
use serde_json::json;
use sqlx::PgPool;

use super::cipher::test_cipher;
use super::*;

const TEST_SECRET: SecretSetting = SecretSetting {
    key: "test.password",
    description: "A secret for tests",
    check: |v| {
        if v.is_empty() {
            Err("must not be empty".into())
        } else {
            Ok(())
        }
    },
};

static TEST_DEFINITIONS: &[&dyn Definition] =
    &[&SESSION_IDLE_MINUTES, &SESSION_LIFETIME_DAYS, &TEST_SECRET];

fn store(db: &PgPool) -> Settings {
    Settings::with_definitions(db.clone(), test_cipher(), TEST_DEFINITIONS)
}

const PLAINTEXT: &str = "correct horse battery staple";

#[sqlx::test(migrations = "../../migrations")]
async fn a_missing_setting_returns_its_default(db: PgPool) {
    let settings = store(&db);
    assert_eq!(settings.get(&SESSION_LIFETIME_DAYS).await.unwrap(), 30);
    assert_eq!(settings.get_secret(&TEST_SECRET).await.unwrap(), None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn saved_values_come_back_and_reset_restores_the_default(db: PgPool) {
    let settings = store(&db);
    settings
        .set(&SESSION_LIFETIME_DAYS, &90, None)
        .await
        .unwrap();
    assert_eq!(settings.get(&SESSION_LIFETIME_DAYS).await.unwrap(), 90);
    settings.reset(SESSION_LIFETIME_DAYS.key).await.unwrap();
    assert_eq!(settings.get(&SESSION_LIFETIME_DAYS).await.unwrap(), 30);
}

#[sqlx::test(migrations = "../../migrations")]
async fn invalid_values_are_rejected_with_the_setting_name(db: PgPool) {
    let settings = store(&db);
    let error = settings
        .set(&SESSION_LIFETIME_DAYS, &0, None)
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "sessions.lifetime_days: must be between 1 and 365"
    );

    let error = settings
        .set_json("sessions.lifetime_days", &json!("thirty"), None)
        .await
        .unwrap_err();
    assert!(
        error.to_string().starts_with("sessions.lifetime_days: "),
        "{error}"
    );

    let error = settings
        .set_json("test.password", &json!(""), None)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "test.password: must not be empty");

    assert_eq!(settings.get(&SESSION_LIFETIME_DAYS).await.unwrap(), 30);
}

#[sqlx::test(migrations = "../../migrations")]
async fn infrastructure_settings_cannot_be_set(db: PgPool) {
    let settings = store(&db);
    for key in [
        "DATABASE_URL",
        "database_url",
        "LEAFSHUTTER_SECRET_KEY",
        "LEAFSHUTTER_LISTEN",
        "trusted_proxies",
    ] {
        let error = settings.set_json(key, &json!("x"), None).await.unwrap_err();
        assert!(matches!(error, SettingsError::Unknown(_)), "{key}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_stored_value_that_became_invalid_falls_back_to_the_default(db: PgPool) {
    sqlx::query("INSERT INTO settings (key, value) VALUES ('sessions.lifetime_days', '\"oops\"')")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(store(&db).get(&SESSION_LIFETIME_DAYS).await.unwrap(), 30);
}

#[sqlx::test(migrations = "../../migrations")]
async fn secrets_are_stored_encrypted(db: PgPool) {
    let settings = store(&db);
    settings
        .set_secret(&TEST_SECRET, Some(PLAINTEXT), None)
        .await
        .unwrap();

    // Read the raw table the way a database dump would.
    let dump: Vec<String> = sqlx::query_scalar("SELECT row_to_json(s)::text FROM settings s")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(dump.len(), 1);
    assert!(!dump[0].contains(PLAINTEXT), "{}", dump[0]);
    assert!(!dump[0].contains(&base64::engine::general_purpose::STANDARD.encode(PLAINTEXT)));

    let secret = settings.get_secret(&TEST_SECRET).await.unwrap().unwrap();
    assert_eq!(secret.expose(), PLAINTEXT);
    assert!(!format!("{secret:?}").contains(PLAINTEXT));
}

#[sqlx::test(migrations = "../../migrations")]
async fn listings_never_contain_secret_values(db: PgPool) {
    let settings = store(&db);
    settings
        .set_json("test.password", &json!(PLAINTEXT), None)
        .await
        .unwrap();
    settings
        .set(&SESSION_IDLE_MINUTES, &60, None)
        .await
        .unwrap();

    let views = settings.list().await.unwrap();
    let output = serde_json::to_string(&views).unwrap();
    assert!(!output.contains(PLAINTEXT), "{output}");

    let secret = views.iter().find(|v| v.key == "test.password").unwrap();
    assert!(secret.secret && secret.is_set && secret.value.is_none());
    let idle = views
        .iter()
        .find(|v| v.key == "sessions.idle_timeout_minutes")
        .unwrap();
    assert_eq!((idle.value.clone(), idle.is_set), (Some(json!(60)), true));
    let lifetime = views
        .iter()
        .find(|v| v.key == "sessions.lifetime_days")
        .unwrap();
    assert_eq!(
        (lifetime.value.clone(), lifetime.is_set),
        (Some(json!(30)), false)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn secrets_from_another_key_must_be_entered_again(db: PgPool) {
    let other_key = base64::engine::general_purpose::STANDARD.encode([9u8; 32]);
    let other = Settings::with_definitions(
        db.clone(),
        Cipher::from_base64(&other_key).unwrap(),
        TEST_DEFINITIONS,
    );
    other
        .set_secret(&TEST_SECRET, Some(PLAINTEXT), None)
        .await
        .unwrap();

    let error = store(&db).get_secret(&TEST_SECRET).await.unwrap_err();
    assert!(error.to_string().contains("enter it again"), "{error}");
    // Plain settings are unaffected by the key.
    assert_eq!(store(&db).get(&SESSION_LIFETIME_DAYS).await.unwrap(), 30);
}

#[test]
fn every_default_passes_its_own_check() {
    for definition in ALL {
        if let Some(default) = definition.default_json() {
            assert_eq!(
                definition.check_json(&default),
                Ok(()),
                "{}",
                definition.key()
            );
        }
    }
    let mut keys: Vec<_> = ALL.iter().map(|d| d.key()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), ALL.len(), "setting keys must be unique");
}

#[test]
fn feed_origins_are_bare_origins() {
    for good in [
        "https://www.example.com",
        "http://localhost:8000",
        "https://photos.example.co.uk:8443",
        "http://[::1]:3000",
        "http://192.168.1.10",
    ] {
        assert!(is_origin(good), "{good}");
    }
    for bad in [
        "",
        "www.example.com",
        "https://www.example.com/",
        "https://www.example.com/blog",
        "https://Example.com",
        "https://example.com:0",
        "https://example.com:99999",
        "https://example.com:",
        "ftp://example.com",
        "https://",
        "https://exa mple.com",
        "https://.example.com",
        "https://example.com?x",
        "*",
    ] {
        assert!(!is_origin(bad), "{bad}");
    }
    assert!((FEED_ORIGINS.check)(&vec!["https://a.example".into()]).is_ok());
    assert!((FEED_ORIGINS.check)(&vec!["https://a.example/".into()]).is_err());
}

#[test]
fn snippets_run_scripts_only_with_custom_javascript_on() {
    use super::{CUSTOM_CODE, CspSources, CustomCode, Definition};
    let check = |code: &CustomCode| CUSTOM_CODE.check_json(&serde_json::to_value(code).unwrap());
    let verification = CustomCode {
        head: r#"<meta name="google-site-verification" content="abc">"#.into(),
        ..CustomCode::default()
    };
    assert_eq!(check(&verification), Ok(()));
    let analytics = CustomCode {
        head: r#"<script defer src="https://stats.example.com/a.js"></script>"#.into(),
        sources: CspSources {
            scripts: vec!["https://stats.example.com".into()],
            ..CspSources::default()
        },
        ..CustomCode::default()
    };
    let refused = check(&analytics).unwrap_err();
    assert!(refused.contains("turn on custom JavaScript"), "{refused}");
    assert_eq!(
        check(&CustomCode {
            script_enabled: true,
            ..analytics.clone()
        }),
        Ok(())
    );
    // Sources: HTTPS origins only, as stored.
    let mut wrong = analytics.clone();
    wrong.script_enabled = true;
    wrong.sources.images = vec!["http://images.example.com".into()];
    assert!(check(&wrong).is_err());
    wrong.sources.images = vec!["https://Images.example.com/".into()];
    assert!(
        check(&wrong)
            .unwrap_err()
            .contains("write https://images.example.com")
    );
}

#[test]
fn custom_css_is_kept_and_has_a_limit() {
    use super::{CUSTOM_CODE, CustomCode, Definition};
    let check = |code: &CustomCode| CUSTOM_CODE.check_json(&serde_json::to_value(code).unwrap());
    let styled = CustomCode {
        css: ":root { --radius-pill: 4px; }".into(),
        ..CustomCode::default()
    };
    assert_eq!(check(&styled), Ok(()));
    // Stored settings from before custom CSS read as no CSS.
    let old: CustomCode = serde_json::from_value(serde_json::json!({ "head": "" })).unwrap();
    assert_eq!(old.css, "");
    let huge = CustomCode {
        css: "a".repeat(200_001),
        ..CustomCode::default()
    };
    assert!(check(&huge).unwrap_err().starts_with("css:"));
}
