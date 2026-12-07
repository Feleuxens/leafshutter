//! Environment over settings over defaults, and the report.

use std::collections::BTreeMap;

use sqlx::PgPool;

use super::*;

const DEFAULTS: &[(&str, usize)] = &[("process_media", 2), ("send_email", 1)];

#[sqlx::test(migrations = "../../migrations")]
async fn the_environment_fixes_what_it_sets_and_settings_decide_the_rest(db: PgPool) {
    let settings = Settings::new(db.clone(), crate::settings::cipher::test_cipher());
    let none = Fixed::default();

    // Nothing set: the defaults.
    let report = effective(&settings, &none, DEFAULTS).await.unwrap();
    assert_eq!(report.concurrency["process_media"].value, 2);
    assert_eq!(report.tool_timeout_seconds.value, 120);
    assert_eq!(report.max_megapixels.value, 200);
    assert!(report.tool_memory_mib.env.is_none());

    // Settings change the values.
    settings
        .set(
            &WORKER_CONCURRENCY,
            &BTreeMap::from([("process_media".to_owned(), 4)]),
            None,
        )
        .await
        .unwrap();
    settings
        .set(&TOOL_TIMEOUT_SECONDS, &300, None)
        .await
        .unwrap();
    let report = effective(&settings, &none, DEFAULTS).await.unwrap();
    assert_eq!(report.concurrency["process_media"].value, 4);
    assert_eq!(report.concurrency["process_media"].default, 2);
    assert_eq!(report.concurrency["send_email"].value, 1);
    assert_eq!(report.tool_timeout_seconds.value, 300);

    // The environment wins and says so.
    let fixed = Fixed {
        concurrency: std::collections::HashMap::from([("process_media".to_owned(), 8)]),
        timeout_seconds: Some(60),
        memory_mib: None,
        max_pixels: Some(50_000_000),
        video_encoder: Some(crate::media::hardware::Encoder::Vaapi),
        ..Fixed::default()
    };
    let report = effective(&settings, &fixed, DEFAULTS).await.unwrap();
    assert_eq!(
        report.video_encoder.value,
        crate::media::hardware::Encoder::Vaapi
    );
    assert_eq!(
        report.video_encoder.env.as_deref(),
        Some("LEAFSHUTTER_VIDEO_ENCODER")
    );
    assert_eq!(report.concurrency["process_media"].value, 8);
    assert_eq!(
        report.concurrency["process_media"].env.as_deref(),
        Some("LEAFSHUTTER_WORKER_CONCURRENCY")
    );
    assert!(report.concurrency["send_email"].env.is_none());
    assert_eq!(report.tool_timeout_seconds.value, 60);
    assert_eq!(report.max_megapixels.value, 50);

    // Applied to the live limits and reported.
    let mut registry = Registry::new();
    registry.register(
        "process_media",
        crate::jobs::KindConfig::default(),
        |_ctx: crate::jobs::JobContext| async { Ok(()) },
    );
    let limits = LiveLimits::new(Limits::default());
    apply(&report, &fixed, &registry, &limits);
    assert_eq!(registry.limit("process_media"), Some(8));
    assert_eq!(limits.get().timeout, Duration::from_secs(60));
    assert_eq!(limits.get().max_pixels, 50_000_000, "the exact pixel count");

    super::report(&db, "host-1", &report).await.unwrap();
    super::report(&db, "host-1", &report).await.unwrap();
    let stored: serde_json::Value =
        sqlx::query_scalar("SELECT settings FROM workers WHERE id = 'host-1'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        stored["tool_timeout_seconds"]["env"],
        "LEAFSHUTTER_TOOL_TIMEOUT"
    );
}
