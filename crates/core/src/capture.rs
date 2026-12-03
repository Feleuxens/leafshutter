//! Capture times and time zones.

use jiff::tz::TimeZone;

/// Whether `name` is an IANA time zone, such as "Europe/Berlin". Uses the
/// time zone database compiled into this crate, not the system's.
pub fn is_time_zone(name: &str) -> bool {
    !name.is_empty() && TimeZone::get(name).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_zone_names() {
        for ok in ["Europe/Berlin", "America/New_York", "UTC", "Asia/Kolkata"] {
            assert!(is_time_zone(ok), "{ok}");
        }
        for bad in ["", "Mars/Olympus", "Berlin", "../etc/passwd"] {
            assert!(!is_time_zone(bad), "{bad}");
        }
    }
}
