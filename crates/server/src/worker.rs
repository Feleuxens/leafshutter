use tokio_util::sync::CancellationToken;

use crate::config;
use crate::jobs::{self, Registry, WorkerConfig};

/// Runs background jobs until the process is told to stop.
pub async fn run(args: &config::Worker) -> anyhow::Result<()> {
    // Checked at start, so a missing key shows up before the first job needs it.
    let cipher = args.secret_key.cipher()?;
    tracing::info!(key_id = cipher.key_id(), "secret key loaded");
    let db = crate::db::connect(&args.database.database_url).await?;
    let media = crate::media::process::MediaContext {
        storage: crate::storage::Storage::new(&args.media_dir.media_dir)?,
        settings: crate::settings::Settings::new(db.clone(), cipher),
        limits: crate::media::tools::LiveLimits::new(crate::media::tools::Limits::default()),
        public_url: args.public_url.get(),
        chevereto: args.chevereto.clone(),
    };
    let registry = Registry::standard(std::sync::Arc::new(media.clone()));
    // Limits from the environment, else the settings; applied before the
    // first job and again every half minute.
    let fixed = crate::worker_limits::Fixed::from_args(args);
    let name = format!(
        "{}-{}",
        std::env::var("HOSTNAME").unwrap_or_else(|_| "worker".into()),
        std::process::id()
    );
    crate::worker_limits::refresh(
        &db,
        &media.settings,
        &fixed,
        &registry,
        &media.limits,
        &name,
    )
    .await?;
    // HDR10 and Dolby Vision videos are tone-mapped with libplacebo where it
    // works; checked once, as it depends on the FFmpeg build and the Vulkan
    // drivers, not on settings.
    let libplacebo = crate::media::video::libplacebo_works(&media.limits.get()).await;
    tracing::info!(
        libplacebo,
        "HDR10 and Dolby Vision videos {}",
        if libplacebo {
            "are tone-mapped with libplacebo"
        } else {
            "are tone-mapped by the scaler: no working libplacebo filter in ffmpeg; \
             they come out darker and Dolby Vision 5 colours are off"
        }
    );
    media.limits.set(crate::media::tools::Limits {
        libplacebo,
        ..media.limits.get()
    });
    // The nightly download run, at the time the settings name now.
    if let Err(error) = crate::media::downloads::ahead::schedule_night(&db, &media.settings).await {
        tracing::warn!(
            error = format!("{error:#}"),
            "cannot schedule the nightly download run"
        );
    }
    let shutdown = CancellationToken::new();
    tokio::spawn({
        let shutdown = shutdown.clone();
        async move {
            crate::shutdown::signal().await;
            shutdown.cancel();
        }
    });

    let config = WorkerConfig {
        shutdown_grace: std::time::Duration::from_secs(args.shutdown_grace),
        ..WorkerConfig::default()
    };
    tracing::info!(version = leafshutter_core::VERSION, "starting worker");
    let maintenance = tokio::spawn(maintenance(
        db.clone(),
        args.upload_dir.upload_dir.clone(),
        media.clone(),
        shutdown.clone(),
    ));
    tokio::spawn({
        let (db, media, registry, shutdown) = (
            db.clone(),
            media.clone(),
            registry.clone(),
            shutdown.clone(),
        );
        async move {
            let mut ticks = tokio::time::interval(crate::worker_limits::REFRESH);
            ticks.tick().await;
            loop {
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    _ = ticks.tick() => {}
                }
                if let Err(error) = crate::worker_limits::refresh(
                    &db,
                    &media.settings,
                    &fixed,
                    &registry,
                    &media.limits,
                    &name,
                )
                .await
                {
                    tracing::warn!("cannot refresh the worker limits: {error:#}");
                }
            }
        }
    });
    if let Some(file) = args.heartbeat_file.clone() {
        tokio::spawn(crate::healthcheck::beat(file, shutdown.clone()));
    }
    jobs::run(db.clone(), registry, config, shutdown).await?;
    maintenance.await?;
    db.close().await;
    Ok(())
}

/// Regular housekeeping while the worker runs: removes uploads that never
/// finished, purges the trash after its retention period, deletes album
/// archives that expired or are outdated, album unlocks that ended and
/// removal requests closed longer than their retention period, and updates
/// the
/// search engines' crawler addresses once a day while any album allows them,
/// and checks for new releases once a day when the admin turned that on.
async fn maintenance(
    db: sqlx::PgPool,
    upload_dir: std::path::PathBuf,
    media: crate::media::process::MediaContext,
    shutdown: CancellationToken,
) {
    let mut ticks = tokio::time::interval(std::time::Duration::from_secs(15 * 60));
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            _ = ticks.tick() => {}
        }
        match crate::uploads::remove_stale(&db, &upload_dir).await {
            Ok(0) => {}
            Ok(removed) => tracing::info!(removed, "removed stale uploads"),
            Err(error) => tracing::warn!("cannot remove stale uploads: {error:#}"),
        }
        let retention = match media
            .settings
            .get(&crate::settings::TRASH_RETENTION_DAYS)
            .await
        {
            Ok(days) => days,
            Err(error) => {
                tracing::warn!("cannot read the trash retention: {error:#}");
                continue;
            }
        };
        match crate::trash::purge_expired(&db, &media.storage, retention).await {
            Ok(0) => {}
            Ok(purged) => tracing::info!(purged, "purged expired items from the trash"),
            Err(error) => tracing::warn!("cannot purge the trash: {error:#}"),
        }
        match crate::archives::clean(&db, &media.storage, &media.settings).await {
            Ok(0) => {}
            Ok(deleted) => tracing::info!(deleted, "deleted outdated album archives"),
            Err(error) => tracing::warn!("cannot clean up album archives: {error:#}"),
        }
        match crate::exports::clean(&db, &media.storage).await {
            Ok(0) => {}
            Ok(deleted) => tracing::info!(deleted, "deleted expired data exports"),
            Err(error) => tracing::warn!("cannot clean up data exports: {error:#}"),
        }
        match media
            .settings
            .get(&crate::settings::REMOVAL_RETENTION_DAYS)
            .await
        {
            Ok(days) => match crate::removals::remove_closed(&db, days).await {
                Ok(0) => {}
                Ok(removed) => tracing::info!(removed, "deleted closed removal requests"),
                Err(error) => tracing::warn!("cannot delete closed removal requests: {error:#}"),
            },
            Err(error) => tracing::warn!("cannot read the removal request retention: {error:#}"),
        }
        match crate::counters::remove_old_sources(&db, &media.settings).await {
            Ok(0) => {}
            Ok(removed) => {
                tracing::info!(removed, "removed old counts of where visitors came from")
            }
            Err(error) => {
                tracing::warn!("cannot remove old counts of where visitors came from: {error:#}");
            }
        }
        match crate::unlocks::remove_expired(&db).await {
            Ok(0) => {}
            Ok(removed) => tracing::info!(removed, "removed expired album unlocks"),
            Err(error) => tracing::warn!("cannot remove expired album unlocks: {error:#}"),
        }
        if let Err(error) = crate::crawlers::refresh_if_due(&db, &media.settings).await {
            tracing::warn!("cannot update the crawler addresses: {error:#}");
        }
        if let Err(error) = crate::updates::check_if_due(&db, &media.settings).await {
            tracing::warn!("cannot check for new releases: {error:#}");
        }
    }
}
