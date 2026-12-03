use anyhow::Context;

use crate::api::{self, AppState};
use crate::config;

pub async fn run(serve: &config::Serve) -> anyhow::Result<()> {
    let cipher = serve.secret_key.cipher()?;
    let db = crate::db::lazy_pool(&serve.database.database_url)?;
    let state = AppState {
        settings: crate::settings::Settings::new(db.clone(), cipher),
        db,
    };
    let app = api::router(state);

    let listener = tokio::net::TcpListener::bind(serve.listen)
        .await
        .with_context(|| format!("cannot listen on {}", serve.listen))?;
    tracing::info!(address = %serve.listen, version = leafshutter_core::VERSION, "server listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(crate::shutdown::signal())
        .await
        .context("server stopped with an error")
}
