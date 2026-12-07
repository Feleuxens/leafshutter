//! Which newer Leafshutter release an admin should hear about (#105).
//!
//! The worker reads the release list from GitHub once a day, when the admin
//! turned the check on. This module compares it with the running version:
//! only stable releases count, the newest one newer than the running version
//! is offered, and the notice is marked as a security notice when any
//! release between the two is a security fix, so skipping one doesn't hide
//! it. A release is a security fix when its title contains the word
//! "Security" (see docs/releases.md).

use std::cmp::Ordering;

/// A version number as releases are tagged: `1.2.3`, `v1.2.3`, or with a
/// prerelease part, `1.3.0-rc.1`. Build metadata (`+…`) is ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// The prerelease part, such as `rc.1`; `None` for a stable release.
    pub pre: Option<String>,
}

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix('v').unwrap_or(text);
        let text = text.split('+').next()?;
        let (numbers, pre) = match text.split_once('-') {
            Some((numbers, pre)) if !pre.is_empty() => (numbers, Some(pre.to_owned())),
            Some(_) => return None,
            None => (text, None),
        };
        let mut parts = numbers.split('.');
        let mut number = || -> Option<u64> {
            let part = parts.next()?;
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            part.parse().ok()
        };
        let version = Self {
            major: number()?,
            minor: number()?,
            patch: number()?,
            pre,
        };
        parts.next().is_none().then_some(version)
    }

    pub fn is_stable(&self) -> bool {
        self.pre.is_none()
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                // A prerelease comes before its release.
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_pre(a, b),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Prerelease parts by semantic versioning's rules: identifier by
/// identifier, numbers by value and before words, a shorter list first.
fn compare_pre(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.split('.'), b.split('.'));
    loop {
        match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let order = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(x), Ok(y)) => x.cmp(&y),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
}

/// Whether a release title marks a security fix: it contains the word
/// "security", in any case.
pub fn is_security(title: &str) -> bool {
    title
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case("security"))
}

/// A published release.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Release {
    /// Its version, as tagged (`v1.2.3`).
    pub version: String,
    /// Its release notes.
    pub url: String,
    /// Marked as a security fix.
    pub security: bool,
}

/// A newer release for the admin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The newest stable release, without a leading `v`.
    pub version: String,
    /// Its release notes.
    pub url: String,
    /// A release newer than the running one fixes security issues.
    pub security: bool,
}

/// The newest stable release newer than `current`, if there is one. Nothing
/// when `current` isn't a version number.
pub fn notice(current: &str, releases: &[Release]) -> Option<Notice> {
    let current = Version::parse(current)?;
    let newer: Vec<(Version, &Release)> = releases
        .iter()
        .filter_map(|r| Some((Version::parse(&r.version)?, r)))
        .filter(|(v, _)| v.is_stable() && *v > current)
        .collect();
    let (latest, release) = newer.iter().max_by(|a, b| a.0.cmp(&b.0))?;
    Some(Notice {
        version: format!("{}.{}.{}", latest.major, latest.minor, latest.patch),
        url: release.url.clone(),
        security: newer.iter().any(|(_, r)| r.security),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str, security: bool) -> Release {
        Release {
            version: version.to_owned(),
            url: format!("https://example.org/{version}"),
            security,
        }
    }

    #[test]
    fn parses_tags() {
        let v = Version::parse("v1.2.3").unwrap();
        assert_eq!((v.major, v.minor, v.patch, v.pre), (1, 2, 3, None));
        assert_eq!(
            Version::parse("1.3.0-rc.1").unwrap().pre.as_deref(),
            Some("rc.1")
        );
        assert!(Version::parse("1.2.3+build.5").unwrap().is_stable());
        for bad in [
            "", "1.2", "1.2.3.4", "1.x.3", "1.2.3-", "edge", "v", "01a.2.3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn orders_like_semantic_versioning() {
        let order = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.2.0",
            "1.10.0",
            "2.0.0",
        ];
        for pair in order.windows(2) {
            let (a, b) = (
                Version::parse(pair[0]).unwrap(),
                Version::parse(pair[1]).unwrap(),
            );
            assert!(a < b, "{} < {}", pair[0], pair[1]);
        }
    }

    #[test]
    fn recognises_security_titles() {
        assert!(is_security("v1.2.3 Security fix"));
        assert!(is_security("SECURITY: session handling"));
        assert!(is_security("1.2.3 (security)"));
        assert!(!is_security("v1.2.3"));
        assert!(!is_security("Insecurity of nothing"));
    }

    #[test]
    fn offers_the_newest_stable_release() {
        let releases = [
            release("v1.2.0", false),
            release("v1.3.0", false),
            release("v1.4.0-rc.1", false),
            release("v1.1.0", true),
        ];
        let notice = notice("1.2.0", &releases).unwrap();
        assert_eq!(notice.version, "1.3.0");
        assert_eq!(notice.url, "https://example.org/v1.3.0");
        // The security release is older than the running version.
        assert!(!notice.security);
    }

    #[test]
    fn a_skipped_security_release_marks_the_notice() {
        let releases = [release("v1.3.0", false), release("v1.2.1", true)];
        let notice = notice("1.2.0", &releases).unwrap();
        assert_eq!(notice.version, "1.3.0");
        assert!(notice.security);
    }

    #[test]
    fn nothing_when_up_to_date_or_unknown() {
        let releases = [release("v1.2.0", true), release("v1.3.0-rc.1", false)];
        assert_eq!(notice("1.2.0", &releases), None);
        assert_eq!(notice("1.3.0", &releases), None);
        assert_eq!(notice("dev", &releases), None);
        assert_eq!(notice("1.2.0", &[]), None);
    }

    #[test]
    fn a_prerelease_hears_about_its_release() {
        let releases = [release("v1.3.0", false)];
        assert_eq!(
            notice("1.3.0-rc.2", &releases).unwrap().version,
            "1.3.0".to_owned()
        );
    }
}
