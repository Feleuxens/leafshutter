//! Work that runs every day at a time the admin picks, in the site's time
//! zone: when it runs next.

use jiff::Timestamp;
use jiff::civil::Time;
use jiff::tz::TimeZone;

/// A time of day written `HH:MM` (24 hours), such as `03:00`.
pub fn parse_time_of_day(text: &str) -> Option<(i8, i8)> {
    let (hour, minute) = text.split_once(':')?;
    if hour.len() != 2 || minute.len() != 2 {
        return None;
    }
    let (hour, minute): (i8, i8) = (hour.parse().ok()?, minute.parse().ok()?);
    ((0..24).contains(&hour) && (0..60).contains(&minute)).then_some((hour, minute))
}

/// The next moment after `now` (Unix seconds) when the clock in `zone`
/// shows `hour:minute`, as Unix seconds. On the night the clocks change, a
/// time that doesn't exist runs just after the change, and a time that
/// exists twice runs the first time. An unknown zone counts as UTC.
pub fn next_daily(now: i64, zone: &str, hour: i8, minute: i8) -> i64 {
    let tz = TimeZone::get(zone).unwrap_or(TimeZone::UTC);
    let now = Timestamp::from_second(now).unwrap_or(Timestamp::UNIX_EPOCH);
    let time = Time::new(hour, minute, 0, 0).unwrap_or(Time::midnight());
    let mut day = now.to_zoned_datetime(tz.clone()).date();
    // Today's time if it is still ahead, else tomorrow's (or the day after,
    // around a clock change).
    for _ in 0..3 {
        if let Ok(at) = day.to_datetime(time).to_zoned_datetime(tz.clone()) {
            let at = at.timestamp();
            if at > now {
                return at.as_second();
            }
        }
        day = day.tomorrow().unwrap_or(day);
    }
    now.as_second() + 24 * 60 * 60
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unix(text: &str) -> i64 {
        text.parse::<Timestamp>().unwrap().as_second()
    }

    #[test]
    fn times_of_day_are_hours_and_minutes() {
        assert_eq!(parse_time_of_day("03:00"), Some((3, 0)));
        assert_eq!(parse_time_of_day("23:59"), Some((23, 59)));
        for wrong in ["3:00", "24:00", "12:60", "12", "12:00:00", "ab:cd", ""] {
            assert_eq!(parse_time_of_day(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_next_run_is_today_or_tomorrow_in_the_site_zone() {
        // 01:00 in Berlin (UTC+1 in winter): 03:00 is still ahead today.
        let now = unix("2026-12-07T00:00:00Z");
        assert_eq!(
            next_daily(now, "Europe/Berlin", 3, 0),
            unix("2026-12-07T02:00:00Z")
        );
        // 04:00 in Berlin: tomorrow.
        let now = unix("2026-12-07T03:00:00Z");
        assert_eq!(
            next_daily(now, "Europe/Berlin", 3, 0),
            unix("2026-12-08T02:00:00Z")
        );
        // Exactly at the time: the next day, so a finished run doesn't repeat.
        let now = unix("2026-12-07T02:00:00Z");
        assert_eq!(
            next_daily(now, "Europe/Berlin", 3, 0),
            unix("2026-12-08T02:00:00Z")
        );
        assert_eq!(next_daily(now, "UTC", 3, 0), unix("2026-12-07T03:00:00Z"));
    }

    #[test]
    fn a_time_skipped_by_the_clock_change_runs_after_it() {
        // Berlin skips 02:00–03:00 on 29 March 2026; 02:30 runs at 03:30 CEST.
        let now = unix("2026-03-28T12:00:00Z");
        assert_eq!(
            next_daily(now, "Europe/Berlin", 2, 30),
            unix("2026-03-29T01:30:00Z")
        );
    }
}
