use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod api;
mod config;
mod db;
mod migrate;
mod serve;
mod shutdown;
mod telemetry;
mod worker;

/// Leafshutter, a self-hosted photo portfolio.
#[derive(Parser)]
#[command(name = "leafshutter", version)]
struct Cli {
    #[command(flatten)]
    common: config::Common,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the HTTP API and media files.
    Serve(config::Serve),
    /// Run background jobs.
    Worker,
    /// Apply database migrations, then exit.
    Migrate,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    telemetry::init(cli.common.log_format);

    let result = match cli.command {
        Command::Serve(serve) => serve::run(&cli.common, &serve).await,
        Command::Worker => worker::run(&cli.common).await,
        Command::Migrate => migrate::run(&cli.common).await,
    };

    // Errors go through the log, so they appear in JSON in production.
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
