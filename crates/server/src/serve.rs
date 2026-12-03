use anyhow::Context;

use crate::api::{self, AppState};
use crate::config;

pub async fn run(common: &config::Common, serve: &config::Serve) -> anyhow::Result<()> {
    let state = AppState {
        db: crate::db::lazy_pool(&common.database_url)?,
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
