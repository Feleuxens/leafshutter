use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod albums;
mod api;
mod archives;
mod auth;
mod avatars;
mod branding;
mod categories;
mod check;
mod chevereto;
mod config;
mod counters;
mod crawlers;
mod db;
mod exports;
mod healthcheck;
mod imports;
mod jobs;
mod limits;
mod links;
mod mail;
mod maintenance;
mod media;
mod migrate;
mod owner;
mod pages;
mod redirects;
mod regenerate;
mod removals;
mod search;
mod second_factor;
mod serve;
mod settings;
mod shares;
mod shutdown;
mod storage;
mod tags;
mod telemetry;
#[cfg(test)]
mod testing;
mod trash;
mod unlocks;
mod updates;
mod uploads;
mod worker;
mod worker_limits;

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
    /// Set a new password for an account, for example when its owner can't
    /// sign in. Every session of the account ends.
    ResetPassword(config::ResetPassword),
    /// Make the derivatives of photos and videos again, for example after
    /// changing sizes, quality or copyright. Queues background jobs at low
    /// priority for the worker; new uploads go first.
    Regenerate(config::Regenerate),
    /// Switch maintenance mode on or off. Visitors then see a maintenance
    /// page (status 503); signed-in admins and editors see the site as usual.
    Maintenance(config::Maintenance),
    /// Read a Chevereto instance and report what an import would bring over.
    /// Changes nothing in Chevereto, and with --dry-run nothing anywhere.
    ImportChevereto(config::ImportChevereto),
    /// Exit 0 when this container's server or worker is healthy. For
    /// container health checks.
    Healthcheck(config::Healthcheck),
    /// Run a media tool with limits and restricted file access. Used by the
    /// worker; not for direct use.
    #[command(hide = true)]
    Sandbox(media::sandbox::SandboxArgs),
    /// Cleans an SVG logo; run by the worker inside the sandbox.
    #[command(hide = true)]
    SvgClean {
        input: std::path::PathBuf,
        output: std::path::PathBuf,
    },
    /// Print the OpenAPI schema as JSON. Used by `just gen`.
    #[command(hide = true)]
    Openapi,
}

fn print_openapi() -> anyhow::Result<()> {
    println!("{}", api::openapi().to_pretty_json()?);
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // The sandbox restricts this process and then becomes the tool; it must
    // not start the async runtime or logging first.
    if let Command::Healthcheck(args) = &cli.command {
        return healthcheck::run(args);
    }
    if let Command::SvgClean { input, output } = &cli.command {
        if let Err(error) = branding::svg_clean_command(input, output) {
            eprintln!("{error:#}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }
    if let Command::Sandbox(args) = &cli.command {
        if let Err(error) = media::sandbox::run(args) {
            eprintln!("{error:#}");
        }
        return ExitCode::FAILURE;
    }

    telemetry::init(cli.common.log_format);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("cannot start the async runtime");
    let result = runtime.block_on(async {
        match cli.command {
            Command::Serve(serve) => serve::run(&serve).await,
            Command::Worker(args) => worker::run(&args).await,
            Command::Migrate(database) => migrate::run(&database).await,
            Command::CreateOwner(args) => owner::run_command(&args).await,
            Command::ResetPassword(args) => owner::reset_password_command(&args).await,
            Command::Regenerate(args) => regenerate::command(&args).await,
            Command::Maintenance(args) => maintenance::command(&args).await,
            Command::ImportChevereto(args) => chevereto::run(&args).await,
            Command::Openapi => print_openapi(),
            Command::Sandbox(_) | Command::SvgClean { .. } | Command::Healthcheck(_) => {
                unreachable!("handled above")
            }
        }
    });

    // Errors go through the log, so they appear in JSON in production.
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error:#}");
            ExitCode::FAILURE
        }
    }
}
