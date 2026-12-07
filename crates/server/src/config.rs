//! Infrastructure settings, read from environment variables (or the matching
//! command-line flags). Settings an admin edits live in the database instead.
//! Every variable here is listed in `.env.example`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::str::FromStr;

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

/// Where tusd stores incoming uploads. Shared between tusd, the server and
/// the worker.
#[derive(Args)]
pub struct UploadDir {
    #[arg(long, env = "LEAFSHUTTER_UPLOAD_DIR", default_value = "/data/uploads")]
    pub upload_dir: std::path::PathBuf,
}

/// Where originals and derivatives are stored (the local storage target).
#[derive(Args)]
pub struct MediaDir {
    #[arg(long, env = "LEAFSHUTTER_MEDIA_DIR", default_value = "/data/media")]
    pub media_dir: std::path::PathBuf,
}

/// The key that encrypts secret settings.
#[derive(Args)]
pub struct SecretKey {
    /// 32 random bytes in base64. Generate with `openssl rand -base64 32`.
    #[arg(
        long = "secret-key",
        env = "LEAFSHUTTER_SECRET_KEY",
        hide_env_values = true
    )]
    pub secret_key: Option<String>,
}

impl SecretKey {
    /// The cipher, or an error explaining how to create a key.
    pub fn cipher(&self) -> anyhow::Result<crate::settings::cipher::Cipher> {
        let key = self
            .secret_key
            .as_deref()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "LEAFSHUTTER_SECRET_KEY is not set. {}",
                    crate::settings::cipher::KEY_HELP
                )
            })?;
        Ok(crate::settings::cipher::Cipher::from_base64(key)?)
    }
}

#[derive(Args)]
pub struct Serve {
    #[command(flatten)]
    pub database: Database,

    #[command(flatten)]
    pub secret_key: SecretKey,

    /// Address and port the HTTP server listens on.
    #[arg(long, env = "LEAFSHUTTER_LISTEN", default_value = "0.0.0.0:8080")]
    pub listen: SocketAddr,

    /// Addresses or networks of reverse proxies (and the web app) whose
    /// `X-Forwarded-For` header names the client, comma-separated.
    #[arg(long, env = "LEAFSHUTTER_TRUSTED_PROXIES", default_value = "")]
    pub trusted_proxies: crate::auth::client_ip::TrustedProxies,

    #[command(flatten)]
    pub argon2: Argon2,

    #[command(flatten)]
    pub media_dir: MediaDir,

    #[command(flatten)]
    pub upload_dir: UploadDir,

    /// The secret tusd sends with every hook call (in the hook URL). Uploads
    /// are refused while it isn't set. Generate one with
    /// `openssl rand -hex 32`.
    #[arg(long, env = "LEAFSHUTTER_HOOK_SECRET", hide_env_values = true)]
    pub hook_secret: Option<String>,

    #[command(flatten)]
    pub public_url: PublicUrl,
}

/// The address visitors open, for example `https://photos.example.com`.
#[derive(Args)]
pub struct PublicUrl {
    /// Links in emails and the default copyright URL in photos point here.
    #[arg(long = "public-url", env = "LEAFSHUTTER_PUBLIC_URL")]
    pub public_url: Option<String>,
}

impl PublicUrl {
    /// The address without a trailing slash; `None` when it isn't set.
    pub fn get(&self) -> Option<String> {
        self.public_url
            .as_deref()
            .map(|u| u.trim().trim_end_matches('/').to_owned())
            .filter(|u| !u.is_empty())
    }
}

/// `leafshutter reset-password`: sets a new password for an account.
#[derive(Args)]
pub struct ResetPassword {
    #[command(flatten)]
    pub database: Database,

    #[command(flatten)]
    pub argon2: Argon2,

    /// The account's username or email address.
    pub username: String,

    /// Read the new password from standard input instead of asking for it.
    #[arg(long)]
    pub password_stdin: bool,

    /// Also remove the account's passkeys, authenticator app and recovery
    /// codes, for when they are lost. The account can then sign in with the
    /// password alone (and must add a second factor first where one is
    /// required).
    #[arg(long)]
    pub remove_second_factors: bool,
}

/// `leafshutter regenerate`: makes the derivatives of photos and videos
/// again. Name exactly one of `--all`, `--album` and `--photo`.
#[derive(Args)]
#[group(required = true, multiple = false, id = "what")]
pub struct Regenerate {
    #[command(flatten)]
    pub database: Database,

    /// Every photo and video of the instance.
    #[arg(long, group = "what")]
    pub all: bool,

    /// One album and the albums in it: its slug, as in /a/{slug}, or its ID.
    #[arg(long, group = "what")]
    pub album: Option<String>,

    /// One photo or video: its ID, as in /a/{slug}/{id}.
    #[arg(long, group = "what")]
    pub photo: Option<String>,
}

/// `leafshutter maintenance on|off`.
#[derive(Args)]
pub struct Maintenance {
    #[command(flatten)]
    pub database: Database,

    /// `on` shows visitors the maintenance page, `off` the site again.
    #[arg(value_enum)]
    pub mode: Switch,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Switch {
    On,
    Off,
}

#[derive(Args)]
pub struct CreateOwner {
    #[command(flatten)]
    pub database: Database,

    #[command(flatten)]
    pub argon2: Argon2,

    /// The owner's name as shown on the site. Asked for when missing.
    #[arg(long = "name")]
    pub display_name: Option<String>,

    /// Asked for when missing.
    #[arg(long)]
    pub username: Option<String>,

    /// Asked for when missing.
    #[arg(long)]
    pub email: Option<String>,

    /// Read the password from the first line of standard input instead of
    /// asking for it, for scripts.
    #[arg(long)]
    pub password_stdin: bool,
}

/// Where a Chevereto instance to import from lies. The worker reads it for
/// imports started in the settings; `leafshutter import-chevereto --dry-run`
/// reads it too.
#[derive(Args, Clone, Debug, Default)]
pub struct CheveretoSource {
    /// Chevereto's database: `mysql://user:password@host:3306/database`. A
    /// user that may only read (SELECT) is enough; the connection is
    /// read-only either way.
    #[arg(
        long = "chevereto-database",
        env = "LEAFSHUTTER_CHEVERETO_DATABASE_URL",
        hide_env_values = true
    )]
    pub database: Option<String>,

    /// Chevereto's image folder (its `images` directory), as this machine
    /// sees it.
    #[arg(long = "chevereto-images", env = "LEAFSHUTTER_CHEVERETO_IMAGES")]
    pub images: Option<std::path::PathBuf>,

    /// The prefix of Chevereto's tables.
    #[arg(
        long = "chevereto-table-prefix",
        env = "LEAFSHUTTER_CHEVERETO_TABLE_PREFIX",
        default_value = "chv_"
    )]
    pub table_prefix: String,

    /// Chevereto users whose albums go to another Leafshutter user than the
    /// owner: `anna=anna,ben=ben.mueller` (Chevereto name = Leafshutter name).
    #[arg(
        long = "chevereto-users",
        env = "LEAFSHUTTER_CHEVERETO_USERS",
        default_value = ""
    )]
    pub users: String,
}

/// `leafshutter import-chevereto --dry-run`: reports what an import would
/// bring over. Imports themselves run in the worker, started in the settings.
#[derive(Args)]
pub struct ImportChevereto {
    #[command(flatten)]
    pub source: CheveretoSource,

    /// Report what an import would do, and change nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// Cost of password hashing. Higher values make stolen hashes harder to crack
/// and each sign-in slower. Defaults follow the OWASP recommendation.
#[derive(Args)]
pub struct Argon2 {
    /// Memory per hash in KiB.
    #[arg(
        long = "argon2-memory-kib",
        env = "LEAFSHUTTER_ARGON2_MEMORY_KIB",
        default_value_t = 19_456
    )]
    pub memory_kib: u32,
    /// Passes over the memory.
    #[arg(
        long = "argon2-iterations",
        env = "LEAFSHUTTER_ARGON2_ITERATIONS",
        default_value_t = 2
    )]
    pub iterations: u32,
    /// Parallel lanes.
    #[arg(
        long = "argon2-parallelism",
        env = "LEAFSHUTTER_ARGON2_PARALLELISM",
        default_value_t = 1
    )]
    pub parallelism: u32,
}

impl Argon2 {
    /// The password hasher with these costs.
    pub fn passwords(&self) -> anyhow::Result<crate::auth::password::Passwords> {
        crate::auth::password::Passwords::new(self.memory_kib, self.iterations, self.parallelism)
    }
}

#[derive(Args)]
pub struct Worker {
    #[command(flatten)]
    pub database: Database,

    #[command(flatten)]
    pub media_dir: MediaDir,

    #[command(flatten)]
    pub upload_dir: UploadDir,

    #[command(flatten)]
    pub secret_key: SecretKey,

    /// Parallel jobs per kind, for example `process_media=4,send_email=1`.
    /// Kinds listed here are fixed; the others are settings under
    /// Settings → Server.
    #[arg(long, env = "LEAFSHUTTER_WORKER_CONCURRENCY", default_value = "")]
    pub concurrency: Concurrency,

    #[command(flatten)]
    pub tools: ToolLimits,

    /// Seconds running jobs may take to finish after a stop signal before they
    /// are cancelled and returned to the queue.
    #[arg(long, env = "LEAFSHUTTER_WORKER_SHUTDOWN_GRACE", default_value_t = 30)]
    pub shutdown_grace: u64,
    #[command(flatten)]
    pub public_url: PublicUrl,
    /// The Chevereto instance for imports started in the settings.
    #[command(flatten)]
    pub chevereto: CheveretoSource,
    /// A file the worker touches every 30 seconds, for `leafshutter
    /// healthcheck`. Set in the container image.
    #[arg(long, env = "LEAFSHUTTER_HEARTBEAT_FILE")]
    pub heartbeat_file: Option<std::path::PathBuf>,
}

/// `leafshutter healthcheck`: exits 0 when healthy.
#[derive(Args)]
pub struct Healthcheck {
    /// The server's address, to ask `/api/ready`.
    #[arg(long, env = "LEAFSHUTTER_LISTEN", default_value = "0.0.0.0:8080")]
    pub listen: SocketAddr,
    /// The worker's heartbeat file. When it exists, its age decides instead.
    #[arg(long, env = "LEAFSHUTTER_HEARTBEAT_FILE")]
    pub heartbeat_file: Option<std::path::PathBuf>,
    /// Oldest heartbeat that still counts as healthy, in seconds.
    #[arg(long, default_value_t = 120)]
    pub max_age_seconds: u64,
}

/// Limits for every run of vips and exiftool on an uploaded file.
#[derive(Args)]
pub struct ToolLimits {
    /// Seconds a tool may run. When set, it fixes the value; otherwise it is
    /// a setting under Settings → Server (default 120).
    #[arg(long = "tool-timeout", env = "LEAFSHUTTER_TOOL_TIMEOUT")]
    pub timeout_seconds: Option<u64>,
    /// Memory (address space) a tool may use, in MiB. Enforced on Linux.
    /// When set, it fixes the value; otherwise a setting (default 2048).
    #[arg(long = "tool-memory-mib", env = "LEAFSHUTTER_TOOL_MEMORY_MIB")]
    pub memory_mib: Option<u64>,
    /// Largest image accepted, in pixels, checked before decoding. When set,
    /// it fixes the value; otherwise a setting (default 200 megapixels).
    #[arg(long = "max-pixels", env = "LEAFSHUTTER_MAX_PIXELS")]
    pub max_pixels: Option<u64>,
    /// The video encoder: `software`, `vaapi`, `qsv` or `nvenc`. When set,
    /// it fixes the value; otherwise a setting under Settings → Server
    /// (default software).
    #[arg(long = "video-encoder", env = "LEAFSHUTTER_VIDEO_ENCODER", value_parser = parse_encoder)]
    pub video_encoder: Option<crate::media::hardware::Encoder>,
    /// The render node VAAPI and Quick Sync use.
    #[arg(
        long = "vaapi-device",
        env = "LEAFSHUTTER_VAAPI_DEVICE",
        default_value = crate::media::hardware::DEFAULT_VAAPI_DEVICE
    )]
    pub vaapi_device: std::path::PathBuf,
}

fn parse_encoder(text: &str) -> Result<crate::media::hardware::Encoder, String> {
    crate::media::hardware::Encoder::parse(text)
        .ok_or_else(|| format!("{text:?} is not an encoder; use software, vaapi, qsv or nvenc"))
}

/// Parallel jobs per kind, parsed from `kind=n,kind=n`.
#[derive(Debug, Clone, Default)]
pub struct Concurrency(pub HashMap<String, usize>);

impl FromStr for Concurrency {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let mut limits = HashMap::new();
        for entry in input.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            let (kind, limit) = entry
                .split_once('=')
                .ok_or_else(|| format!("expected kind=number, found {entry:?}"))?;
            let limit: usize = limit
                .trim()
                .parse()
                .ok()
                .filter(|&n| n > 0)
                .ok_or_else(|| format!("expected a number of at least 1 for {kind:?}"))?;
            limits.insert(kind.trim().to_owned(), limit);
        }
        Ok(Self(limits))
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum LogFormat {
    Json,
    Pretty,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrency_limits_are_parsed() {
        let parsed: Concurrency = " process_image=4, process_video = 1 ,".parse().unwrap();
        assert_eq!(parsed.0.get("process_image"), Some(&4));
        assert_eq!(parsed.0.get("process_video"), Some(&1));
        assert!("".parse::<Concurrency>().unwrap().0.is_empty());
        assert!("process_image".parse::<Concurrency>().is_err());
        assert!("process_image=0".parse::<Concurrency>().is_err());
        assert!("process_image=x".parse::<Concurrency>().is_err());
    }
}
