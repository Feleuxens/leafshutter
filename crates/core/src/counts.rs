//! Counters (#100): which requests count, and who sees the numbers. See
//! `docs/privacy-security.md#counters`.
//!
//! Counting stores numbers per item and day, nothing about who caused them.
//! Repeated views are recognised by a hash that exists only in the server's
//! memory; the rules for it live with the server, these are the parts that
//! need no clock or randomness.

use jiff::Timestamp;
use jiff::tz::TimeZone;

/// A visitor who does the same thing to the same item again within this many
/// minutes counts once.
pub const REPEAT_MINUTES: u64 = 30;

/// Parts of user agents that mark programs, not people: link-preview bots of
/// messengers and social networks, search engines and other crawlers, and
/// command-line clients. Matched in lower case anywhere in the user agent.
///
/// This only ever keeps a request *out* of the counts. Access is never
/// decided by user agent (crawlers are recognised by their IP ranges).
const AUTOMATED: &[&str] = &[
    "bot",
    "crawler",
    "spider",
    "slurp",
    "facebookexternalhit",
    "facebookcatalog",
    "meta-externalagent",
    "whatsapp",
    "telegram",
    "signal",
    "skypeuripreview",
    "embedly",
    "iframely",
    "mastodon",
    "pleroma",
    "misskey",
    "akkoma",
    "bluesky",
    "preview",
    "vkshare",
    "pinterest",
    "redditbot",
    "headless",
    "lighthouse",
    "curl/",
    "wget/",
    "python-",
    "go-http-client",
    "okhttp",
    "java/",
    "libwww",
    "httpclient",
    "node-fetch",
    "axios/",
];

/// Whether a request comes from a program rather than a person, by its user
/// agent. Requests without one count as programs.
pub fn is_automated(user_agent: Option<&str>) -> bool {
    let Some(agent) = user_agent.map(str::trim).filter(|a| !a.is_empty()) else {
        return true;
    };
    let agent = agent.to_ascii_lowercase();
    AUTOMATED.iter().any(|part| agent.contains(part))
}

/// The kind of device a browser runs on, as far as its user agent says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Phone,
    Tablet,
    Desktop,
}

/// The device a user agent names. Tablets that present themselves as
/// computers, as iPads do by default, count as computers.
pub fn device(user_agent: &str) -> Device {
    let agent = user_agent.to_ascii_lowercase();
    let has = |part: &str| agent.contains(part);
    if has("ipad") || has("tablet") || (has("android") && !has("mobile")) {
        Device::Tablet
    } else if has("iphone") || has("ipod") || has("mobile") {
        Device::Phone
    } else {
        Device::Desktop
    }
}

/// The day (year, month, day) a moment falls on in a time zone, for the
/// daily counts. An unknown time zone counts as UTC.
pub fn local_day(unix_seconds: i64, zone: &str) -> (i16, i8, i8) {
    let tz = TimeZone::get(zone).unwrap_or(TimeZone::UTC);
    let at = Timestamp::from_second(unix_seconds).unwrap_or(Timestamp::UNIX_EPOCH);
    let date = at.to_zoned_datetime(tz).date();
    (date.year(), date.month(), date.day())
}

/// Whether visitors see a counter in an album: the album's own choice,
/// otherwise the site's. Admins and those who may change the album always
/// see the numbers in the settings area.
pub fn shown_to_visitors(site: bool, album: Option<bool>) -> bool {
    album.unwrap_or(site)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_count_and_programs_do_not() {
        let people = [
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0",
        ];
        for agent in people {
            assert!(!is_automated(Some(agent)), "{agent}");
        }
        let programs = [
            "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)",
            "WhatsApp/2.23.20.0",
            "TelegramBot (like TwitterBot)",
            "Slackbot-LinkExpanding 1.0 (+https://api.slack.com/robots)",
            "Mozilla/5.0 (compatible; Discordbot/2.0; +https://discordapp.com)",
            "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
            "Mozilla/5.0 (compatible; bingbot/2.0; +http://www.bing.com/bingbot.htm)",
            "LinkedInBot/1.0 (compatible; Mozilla/5.0; Apache-HttpClient +http://www.linkedin.com)",
            "Mastodon/4.3.0 (http.rb/5.2.0; +https://social.example/)",
            "Mozilla/5.0 HeadlessChrome/131.0.0.0",
            "curl/8.7.1",
            "python-requests/2.32.3",
            "",
        ];
        for agent in programs {
            assert!(is_automated(Some(agent)), "{agent}");
        }
        assert!(is_automated(None));
    }

    #[test]
    fn devices_follow_the_user_agent() {
        for (agent, expected) in [
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) Version/18.1 Mobile/15E148 Safari/604.1",
                Device::Phone,
            ),
            (
                "Mozilla/5.0 (Linux; Android 15; Pixel 9) Chrome/131.0.0.0 Mobile Safari/537.36",
                Device::Phone,
            ),
            (
                "Mozilla/5.0 (Linux; Android 15; SM-X910) Chrome/131.0.0.0 Safari/537.36",
                Device::Tablet,
            ),
            (
                "Mozilla/5.0 (iPad; CPU OS 18_1 like Mac OS X) Mobile/15E148 Safari/604.1",
                Device::Tablet,
            ),
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Version/18.1 Safari/605.1.15",
                Device::Desktop,
            ),
        ] {
            assert_eq!(device(agent), expected, "{agent}");
        }
    }

    #[test]
    fn days_follow_the_time_zone() {
        // 2026-03-01 23:30 UTC is already the 2nd in Berlin.
        let at = 1_772_407_800;
        assert_eq!(local_day(at, "UTC"), (2026, 3, 1));
        assert_eq!(local_day(at, "Europe/Berlin"), (2026, 3, 2));
        assert_eq!(local_day(at, "Not/A_Zone"), (2026, 3, 1));
    }

    #[test]
    fn albums_override_the_site() {
        assert!(!shown_to_visitors(false, None));
        assert!(shown_to_visitors(true, None));
        assert!(shown_to_visitors(false, Some(true)));
        assert!(!shown_to_visitors(true, Some(false)));
    }
}
