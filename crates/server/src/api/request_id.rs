//! Request IDs: every request runs in a tracing span with an ID, so its log
//! lines can be found again. The web app sends its own ID (`X-Request-Id`)
//! and shows it on its error page; other callers get a new one. The ID is
//! sent back in the response either way.

use axum::extract::Request;
use axum::http::HeaderValue;
use axum::middleware::Next;
use axum::response::Response;
use tracing::Instrument;

const HEADER: &str = "x-request-id";

/// Accepts a caller's ID only when it is short and plain, so it can't
/// smuggle anything into the logs.
fn accepted(value: &str) -> bool {
    (8..=64).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub async fn request_id(request: Request, next: Next) -> Response {
    let id = request
        .headers()
        .get(HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|v| accepted(v))
        .map_or_else(|| format!("{:016x}", rand::random::<u64>()), str::to_owned);
    let span = tracing::info_span!("request", id = %id, method = %request.method(), path = %request.uri().path());
    let mut response = next.run(request).instrument(span).await;
    if let Ok(value) = HeaderValue::from_str(&id) {
        response.headers_mut().insert(HEADER, value);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::accepted;

    #[test]
    fn only_plain_ids_are_taken_over() {
        assert!(accepted("a1b2c3d4e5f6"));
        assert!(accepted("0190d7a4-1f2b-7c3d"));
        assert!(!accepted("short"));
        assert!(!accepted("bad id with spaces"));
        assert!(!accepted("line\nbreak-injection"));
        assert!(!accepted(&"x".repeat(65)));
    }
}
