//! `leafshutter healthcheck`: for container health checks, without curl.
//!
//! - In a worker container (the heartbeat file exists): healthy while the
//!   worker has touched the file recently.
//! - Otherwise: healthy when the server on this machine answers
//!   `GET /api/ready` with 200, which includes reaching the database.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use crate::config::Healthcheck;

const TIMEOUT: Duration = Duration::from_secs(5);

pub fn run(args: &Healthcheck) -> ExitCode {
    let result = match &args.heartbeat_file {
        Some(file) if file.exists() => heartbeat(file, Duration::from_secs(args.max_age_seconds)),
        _ => ready(args.listen),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("unhealthy: {message}");
            ExitCode::FAILURE
        }
    }
}

fn heartbeat(file: &Path, max_age: Duration) -> Result<(), String> {
    let modified = std::fs::metadata(file)
        .and_then(|m| m.modified())
        .map_err(|e| format!("can't read {}: {e}", file.display()))?;
    let age = SystemTime::now()
        .duration_since(modified)
        .unwrap_or_default();
    if age > max_age {
        return Err(format!(
            "the worker's last heartbeat was {} seconds ago",
            age.as_secs()
        ));
    }
    Ok(())
}

fn ready(listen: SocketAddr) -> Result<(), String> {
    // A server listening on all addresses is reached through loopback.
    let mut address = listen;
    if address.ip().is_unspecified() {
        address.set_ip(if address.is_ipv4() {
            std::net::Ipv4Addr::LOCALHOST.into()
        } else {
            std::net::Ipv6Addr::LOCALHOST.into()
        });
    }
    let mut stream = TcpStream::connect_timeout(&address, TIMEOUT)
        .map_err(|e| format!("can't connect to {address}: {e}"))?;
    stream
        .set_read_timeout(Some(TIMEOUT))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(TIMEOUT))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(b"GET /api/ready HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .map_err(|e| e.to_string())?;
    let mut response = Vec::new();
    stream
        .take(4096)
        .read_to_end(&mut response)
        .map_err(|e| e.to_string())?;
    let status = String::from_utf8_lossy(&response);
    let line = status.lines().next().unwrap_or("");
    if line.split_whitespace().nth(1) == Some("200") {
        Ok(())
    } else {
        Err(format!("/api/ready answered {line:?}"))
    }
}

/// Touches the heartbeat file now and every 30 seconds until `shutdown`.
pub async fn beat(file: std::path::PathBuf, shutdown: tokio_util::sync::CancellationToken) {
    let mut ticks = tokio::time::interval(Duration::from_secs(30));
    loop {
        tokio::select! {
            () = shutdown.cancelled() => {
                let _ = std::fs::remove_file(&file);
                return;
            }
            _ = ticks.tick() => {
                if let Err(error) = std::fs::write(&file, b"") {
                    tracing::warn!("can't write the heartbeat file {}: {error}", file.display());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn a_fresh_heartbeat_is_healthy_an_old_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("beat");
        std::fs::write(&file, b"").unwrap();
        assert!(heartbeat(&file, Duration::from_secs(60)).is_ok());
        let old = SystemTime::now() - Duration::from_secs(600);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(heartbeat(&file, Duration::from_secs(60)).is_err());
    }

    fn serve_once(status: &'static str) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut first = String::new();
            BufReader::new(&stream).read_line(&mut first).unwrap();
            assert!(first.starts_with("GET /api/ready "));
            stream
                .write_all(format!("HTTP/1.1 {status}\r\n\r\n{{}}").as_bytes())
                .unwrap();
        });
        address
    }

    #[test]
    fn the_server_must_answer_ready() {
        assert!(ready(serve_once("200 OK")).is_ok());
        assert!(ready(serve_once("503 Service Unavailable")).is_err());
        let closed = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        assert!(ready(closed).is_err(), "nothing listens there any more");
    }
}
