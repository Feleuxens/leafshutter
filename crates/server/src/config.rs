//! Infrastructure settings, read from environment variables (or the matching
//! command-line flags). Settings an admin edits live in the database instead.
//! Every variable here is listed in `.env.example`.

use std::net::SocketAddr;

use clap::{Args, ValueEnum};

#[derive(Args)]
pub struct Common {
    /// Log output: `json` for production, `pretty` for reading in a terminal.
    /// Log levels come from `RUST_LOG` (default: `info`).
    #[arg(long, env = "LEAFSHUTTER_LOG_FORMAT", value_enum, default_value_t = LogFormat::Json, global = true)]
    pub log_format: LogFormat,
}

#[derive(Args)]
pub struct Database {
    /// PostgreSQL connection URL.
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    pub database_url: String,
}

#[derive(Args)]
pub struct Serve {
    #[command(flatten)]
    pub database: Database,

    /// Address and port the HTTP server listens on.
    #[arg(long, env = "LEAFSHUTTER_LISTEN", default_value = "0.0.0.0:8080")]
    pub listen: SocketAddr,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum LogFormat {
    Json,
    Pretty,
}
