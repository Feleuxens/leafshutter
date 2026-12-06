use anyhow::Context;

use crate::api::{self, AppState};
use crate::config;

pub async fn run(serve: &config::Serve) -> anyhow::Result<()> {
    let cipher = serve.secret_key.cipher()?;
    let db = crate::db::lazy_pool(&serve.database.database_url)?;
    let passwords = serve.argon2.passwords()?;
    let state = AppState::new(
        db.clone(),
        crate::settings::Settings::new(db, cipher),
        crate::auth::Auth::new(passwords, serve.trusted_proxies.clone()),
        crate::uploads::UploadConfig {
            dir: std::path::absolute(&serve.upload_dir.upload_dir)?,
            hook_secret: serve.hook_secret.clone().filter(|s| !s.is_empty()),
        },
        crate::storage::Storage::new(&serve.media_dir.media_dir)?,
        serve.public_url.get(),
    );
    if state.uploads.hook_secret.is_none() {
        tracing::warn!("LEAFSHUTTER_HOOK_SECRET is not set; uploads are refused");
    }
    let counters = tokio::spawn(crate::counters::run(state.clone()));
    let app = api::router(state.clone());

    let listener = tokio::net::TcpListener::bind(serve.listen)
        .await
        .with_context(|| format!("cannot listen on {}", serve.listen))?;
    tracing::info!(address = %serve.listen, version = leafshutter_core::VERSION, "server listening");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(crate::shutdown::signal())
    .await
    .context("server stopped with an error")?;
    // The counts of the last few seconds.
    counters.abort();
    if let Err(error) = crate::counters::flush(&state).await {
        tracing::warn!("cannot write the last counts: {error:#}");
    }
    Ok(())
}
