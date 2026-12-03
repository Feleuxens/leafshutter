use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod albums;
mod api;
mod auth;
mod config;
mod db;
mod jobs;
mod migrate;
mod owner;
mod redirects;
mod serve;
mod settings;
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
    Worker(config::Worker),
    /// Apply database migrations, then exit.
    Migrate(config::Database),
    /// Create the owner account. Asks for name, username, email and password.
    CreateOwner(config::CreateOwner),
    /// Print the OpenAPI schema as JSON. Used by `just gen`.
    #[command(hide = true)]
    Openapi,
}

fn print_openapi() -> anyhow::Result<()> {
    println!("{}", api::openapi().to_pretty_json()?);
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    telemetry::init(cli.common.log_format);

    let result = match cli.command {
        Command::Serve(serve) => serve::run(&serve).await,
        Command::Worker(args) => worker::run(&args).await,
        Command::Migrate(database) => migrate::run(&database).await,
        Command::CreateOwner(args) => owner::run_command(&args).await,
        Command::Openapi => print_openapi(),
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
