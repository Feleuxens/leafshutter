//! Limits on sign-in attempts, kept in memory only.
//!
//! Each server process counts on its own and forgets everything on restart.
//! Nothing here is written to the database.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Counts events per key within a sliding window.
#[derive(Debug)]
pub struct Window<K> {
    limit: usize,
    period: Duration,
    events: Mutex<HashMap<K, VecDeque<Instant>>>,
}

impl<K: Eq + Hash + Clone> Window<K> {
    pub fn new(limit: usize, period: Duration) -> Self {
        Self {
            limit,
            period,
            events: Mutex::new(HashMap::new()),
        }
    }

    /// Whether `key` has reached the limit. When it has, returns how long
    /// until the oldest counted event leaves the window.
    pub fn check(&self, key: &K, now: Instant) -> Result<(), Duration> {
        self.check_with(key, now, self.limit)
    }

    /// [`Self::check`] with another limit, for limits an admin can change.
    pub fn check_with(&self, key: &K, now: Instant, limit: usize) -> Result<(), Duration> {
        let mut events = self.events.lock().expect("rate limit lock");
        let Some(times) = events.get_mut(key) else {
            return Ok(());
        };
        while times
            .front()
            .is_some_and(|&t| now.duration_since(t) >= self.period)
        {
            times.pop_front();
        }
        if times.len() >= limit {
            let oldest = *times.front().expect("at least one event");
            Err(self.period.saturating_sub(now.duration_since(oldest)))
        } else {
            Ok(())
        }
    }

    pub fn record(&self, key: K, now: Instant) {
        let mut events = self.events.lock().expect("rate limit lock");
        // Keep memory bounded: drop keys whose events have all expired.
        if events.len() > 10_000 {
            let period = self.period;
            events.retain(|_, times| {
                times
                    .back()
                    .is_some_and(|&t| now.duration_since(t) < period)
            });
        }
        events.entry(key).or_default().push_back(now);
    }

    pub fn clear(&self, key: &K) {
        self.events.lock().expect("rate limit lock").remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_applies_within_the_window_only() {
        let window = Window::new(2, Duration::from_secs(60));
        let start = Instant::now();
        assert!(window.check(&"a", start).is_ok());
        window.record("a", start);
        window.record("a", start + Duration::from_secs(10));
        let wait = window
            .check(&"a", start + Duration::from_secs(20))
            .unwrap_err();
        assert_eq!(wait, Duration::from_secs(40));
        assert!(
            window.check(&"b", start).is_ok(),
            "other keys are unaffected"
        );
        assert!(window.check(&"a", start + Duration::from_secs(61)).is_ok());
    }

    #[test]
    fn clearing_resets_a_key() {
        let window = Window::new(1, Duration::from_secs(60));
        let now = Instant::now();
        window.record("a", now);
        assert!(window.check(&"a", now).is_err());
        window.clear(&"a");
        assert!(window.check(&"a", now).is_ok());
    }
}
