//! HTML snippets, custom JavaScript and the sources they may load (#82).
//!
//! Leafshutter's public pages load nothing from other servers. Operators may
//! change that on purpose, never by accident: snippets can't run scripts
//! while custom JavaScript is off, and nothing loads from another server
//! unless its origin is in the allowlist for the Content Security Policy.
//!
//! [`contains_script`] is a guard against pasting a script by mistake, not
//! a sanitiser: whoever edits snippets is an admin who may turn scripts on.

/// Whether `html` would run a script: a `<script>` element, an event
/// handler attribute (`onclick=…`), a `javascript:` or `vbscript:` URL, an
/// HTML document in a `data:` URL, or an `<iframe srcdoc>`. Entities inside
/// tags are decoded first, so `java&#115;cript:` counts too.
pub fn contains_script(html: &str) -> bool {
    let lower = html.to_lowercase();
    if lower.contains("<script") {
        return true;
    }
    tags(&lower).any(|tag| {
        let decoded: String = decode_entities(tag)
            .chars()
            .filter(|c| !c.is_ascii_whitespace() && !c.is_control())
            .collect();
        ["javascript:", "vbscript:", "data:text/html", "srcdoc="]
            .iter()
            .any(|bad| decoded.contains(bad))
            || attribute_names(tag).any(|name| name.starts_with("on"))
    })
}

/// The text inside each `<…>`, without the brackets.
fn tags(html: &str) -> impl Iterator<Item = &str> {
    html.split('<')
        .skip(1)
        .map(|rest| rest.split('>').next().unwrap_or(rest))
}

/// The attribute names of a tag's text (`a href="…" onclick=…`), skipping
/// the element name and quoted values.
fn attribute_names(tag: &str) -> impl Iterator<Item = String> + '_ {
    let mut names = Vec::new();
    let mut chars = tag.chars().peekable();
    // The element name.
    while chars.next_if(|c| !c.is_whitespace() && *c != '/').is_some() {}
    loop {
        while chars.next_if(|c| c.is_whitespace() || *c == '/').is_some() {}
        let mut name = String::new();
        while let Some(c) = chars.next_if(|c| !c.is_whitespace() && *c != '=' && *c != '/') {
            name.push(c);
        }
        if name.is_empty() && chars.peek().is_none() {
            break;
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.next_if_eq(&'=').is_some() {
            while chars.next_if(|c| c.is_whitespace()).is_some() {}
            match chars.next() {
                Some(quote @ ('"' | '\'')) => {
                    for c in chars.by_ref() {
                        if c == quote {
                            break;
                        }
                    }
                }
                Some(_) => while chars.next_if(|c| !c.is_whitespace()).is_some() {},
                None => {}
            }
        }
        if name.is_empty() {
            // A stray character; skip it so the loop ends.
            if chars.next().is_none() {
                break;
            }
            continue;
        }
        names.push(name);
    }
    names.into_iter()
}

/// Decodes numeric entities (`&#115;`, `&#x73;`) and the named ones that
/// hide URL schemes (`&colon;`, `&tab;`, `&newline;`).
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest[1..].find(|c: char| !c.is_ascii_alphanumeric() && c != '#');
        let (entity, after) = match end {
            Some(end) => (&rest[1..=end], &rest[end + 1..]),
            None => (&rest[1..], ""),
        };
        let after = after.strip_prefix(';').unwrap_or(after);
        let decoded = match entity {
            "colon" => Some(':'),
            "tab" => Some('\t'),
            "newline" => Some('\n'),
            _ => entity.strip_prefix('#').and_then(|number| {
                let value = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => number.parse().ok(),
                };
                value.and_then(char::from_u32)
            }),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = after;
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Checks one entry of the allowlist: an HTTPS origin such as
/// `https://example.com`, `https://cdn.example.com:8443`, or with a
/// wildcard for subdomains, `https://*.example.com`. No paths, no other
/// schemes and no keywords. Returns it lower-cased, without a trailing
/// slash.
pub fn csp_source(entry: &str) -> Result<String, String> {
    let entry = entry.trim().trim_end_matches('/').to_ascii_lowercase();
    let invalid = || {
        format!("{entry:?} is not an origin such as https://example.com or https://*.example.com")
    };
    let host_port = entry.strip_prefix("https://").ok_or_else(invalid)?;
    let (host, port) = match host_port.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (host_port, None),
    };
    if let Some(port) = port
        && !port.parse::<u16>().is_ok_and(|p| p != 0)
    {
        return Err(invalid());
    }
    let name = host.strip_prefix("*.").unwrap_or(host);
    let labels: Vec<&str> = name.split('.').collect();
    let valid = labels.len() >= 2
        && labels.iter().all(|label| {
            (1..=63).contains(&label.len())
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        });
    if valid { Ok(entry) } else { Err(invalid()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_scripts_however_they_are_written() {
        for html in [
            "<script>alert(1)</script>",
            "<SCRIPT src=\"https://example.com/a.js\"></SCRIPT>",
            "<img src=x onerror=alert(1)>",
            "<body onload='go()'>",
            "<div\nonclick=\"x()\">hi</div>",
            "<a href=\"javascript:alert(1)\">x</a>",
            "<a href=\"JaVaScRiPt:alert(1)\">x</a>",
            "<a href=\"java&#115;cript:alert(1)\">x</a>",
            "<a href=\"java&#x73;cript&colon;alert(1)\">x</a>",
            "<a href=\"java\tscript:alert(1)\">x</a>",
            "<iframe srcdoc=\"<p>x</p>\"></iframe>",
            "<object data=\"data:text/html,hi\"></object>",
            "<svg><script>x()</script></svg>",
        ] {
            assert!(contains_script(html), "{html}");
        }
    }

    #[test]
    fn lets_plain_html_through() {
        for html in [
            "",
            "<meta name=\"google-site-verification\" content=\"abc123\">",
            "<link rel=\"me\" href=\"https://social.example/@me\">",
            "<p>Photos &amp; stories, &copy; 2026. Online: yes</p>",
            "<a href=\"https://example.com/?a=1&b=2\" title=\"one\">Contact</a>",
            "<p>Write to me about javascript: it is fun.</p>",
            "<img src=\"/media/site/logo.png\" alt=\"only\">",
            "<div data-online=\"true\" class=\"notice\">open</div>",
        ] {
            assert!(!contains_script(html), "{html}");
        }
    }

    #[test]
    fn accepts_https_origins_only() {
        assert_eq!(
            csp_source("https://Example.com/").unwrap(),
            "https://example.com"
        );
        assert_eq!(
            csp_source(" https://*.cdn.example.com:8443 ").unwrap(),
            "https://*.cdn.example.com:8443"
        );
        for bad in [
            "http://example.com",
            "example.com",
            "https://",
            "https://localhost",
            "https://example.com/path",
            "https://*",
            "*",
            "'unsafe-eval'",
            "data:",
            "https://exa mple.com",
            "https://example.com:0",
            "https://example.com:99999",
            "https://ex*ample.com",
            "https://-example.com",
        ] {
            assert!(csp_source(bad).is_err(), "{bad}");
        }
    }
}
