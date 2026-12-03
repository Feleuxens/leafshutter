use anyhow::Context;

use crate::api::{self, AppState};
use crate::config;

pub async fn run(serve: &config::Serve) -> anyhow::Result<()> {
    let cipher = serve.secret_key.cipher()?;
    let db = crate::db::lazy_pool(&serve.database.database_url)?;
    let passwords = crate::auth::password::Passwords::new(
        serve.argon2.memory_kib,
        serve.argon2.iterations,
        serve.argon2.parallelism,
    )?;
    let state = AppState {
        settings: crate::settings::Settings::new(db.clone(), cipher),
        auth: std::sync::Arc::new(crate::auth::Auth::new(
            passwords,
            serve.trusted_proxies.clone(),
        )),
        db,
    };
    let app = api::router(state);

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
    .context("server stopped with an error")
}
