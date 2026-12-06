//! Links to other websites that users enter: a profile's website, an
//! album's button.

/// A plain web address: `https://` or `http://`, a host with a dot, no
/// spaces, quotes or angle brackets, at most `max` bytes. Returns it
/// trimmed, or `None` when it isn't one. An empty value is not an address;
/// callers treat it as "remove".
pub fn web_address(value: &str, max: usize) -> Option<&str> {
    let value = value.trim();
    let lower = value.get(..8).unwrap_or(value).to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &value[8..]
    } else if lower.starts_with("http://") {
        &value[7..]
    } else {
        return None;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_fine = host.contains('.') && !host.starts_with('.') && !host.contains('@');
    let chars_fine = !value
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>' | '\\'));
    (host_fine && chars_fine && value.len() <= max).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::web_address;

    #[test]
    fn accepts_web_addresses() {
        assert_eq!(
            web_address(" https://example.com/results?id=1#x ", 300),
            Some("https://example.com/results?id=1#x")
        );
        assert_eq!(
            web_address("http://shop.example.org", 300),
            Some("http://shop.example.org")
        );
        assert_eq!(
            web_address("HTTPS://Example.com", 300),
            Some("HTTPS://Example.com")
        );
    }

    #[test]
    fn refuses_everything_else() {
        for value in [
            "",
            "example.com",
            "javascript:alert(1)",
            "data:text/html,x",
            "ftp://example.com",
            "https://",
            "https://localhost",
            "https://.example.com",
            "https://user@example.com",
            "https://exa mple.com",
            "https://example.com/\"onmouseover",
            "https://example.com/<script>",
            "https://example.com/\u{0}",
            "//example.com",
        ] {
            assert_eq!(web_address(value, 300), None, "{value:?}");
        }
    }

    #[test]
    fn refuses_long_addresses() {
        let long = format!("https://example.com/{}", "a".repeat(300));
        assert_eq!(web_address(&long, 300), None);
    }
}
