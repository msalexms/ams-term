//! Per-session watching that has no UI of its own: telling when a long command finished and
//! when a dropped SSH session should be reconnected.

use std::time::{Duration, Instant};

/// Output must keep coming for at least this long to count as "a long command".
pub const LONG_RUN: Duration = Duration::from_secs(10);
/// Silence after which the output is considered finished.
pub const QUIET: Duration = Duration::from_millis(2500);
/// Reconnect attempts before giving up, and the wait before each.
pub const RECONNECT_DELAYS: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(12)];

#[derive(Debug)]
pub struct SessionWatch {
    seq: u64,
    last_change: Instant,
    busy_since: Option<Instant>,
    /// It has been connected at some point (so a failure to even connect is not retried forever).
    pub was_connected: bool,
}

impl SessionWatch {
    pub fn new(seq: u64, now: Instant) -> Self {
        SessionWatch { seq, last_change: now, busy_since: None, was_connected: false }
    }

    pub fn is_busy(&self) -> bool {
        self.busy_since.is_some()
    }

    /// Feeds the current output counter. Returns how long the output ran for when a long run has
    /// just gone quiet.
    pub fn observe(&mut self, seq: u64, now: Instant) -> Option<Duration> {
        if seq != self.seq {
            self.seq = seq;
            self.last_change = now;
            self.busy_since.get_or_insert(now);
            return None;
        }
        let began = self.busy_since?;
        if now.duration_since(self.last_change) < QUIET {
            return None;
        }
        self.busy_since = None;
        let ran = self.last_change.duration_since(began);
        (ran >= LONG_RUN).then_some(ran)
    }
}

/// Whether a session that just ended should be reconnected on its own: it dropped (an error, or
/// no exit code) after having been connected — not when the user typed `exit`.
pub fn should_auto_reconnect(was_connected: bool, errored: bool, exit_code: Option<Option<i32>>) -> bool {
    if !was_connected {
        return false;
    }
    errored || matches!(exit_code, Some(None)) || matches!(exit_code, Some(Some(c)) if c != 0)
}

/// How long to wait before attempt number `tries` (0-based); `None` when out of attempts.
pub fn reconnect_delay(tries: usize) -> Option<Duration> {
    RECONNECT_DELAYS.get(tries).copied()
}

/// "1 min 5 s" style duration for notifications.
pub fn human(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min {} s", s / 60, s % 60)
    } else {
        format!("{} h {} min", s / 3600, s % 3600 / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_run_is_reported_once_when_it_goes_quiet() {
        let t0 = Instant::now();
        let mut w = SessionWatch::new(0, t0);
        let at = |s: f64| t0 + Duration::from_secs_f64(s);
        // Output every second for 12 s.
        for i in 1..=12 {
            assert_eq!(w.observe(i, at(i as f64)), None);
        }
        assert!(w.is_busy());
        // Still quiet for less than the threshold: not yet.
        assert_eq!(w.observe(12, at(13.5)), None);
        let ran = w.observe(12, at(15.0)).expect("finished");
        assert!(ran >= LONG_RUN && ran <= Duration::from_secs(12));
        // Reported only once.
        assert_eq!(w.observe(12, at(20.0)), None);
        assert!(!w.is_busy());
    }

    #[test]
    fn short_bursts_are_ignored() {
        let t0 = Instant::now();
        let mut w = SessionWatch::new(0, t0);
        w.observe(1, t0 + Duration::from_secs(1));
        w.observe(2, t0 + Duration::from_secs(3));
        assert_eq!(w.observe(2, t0 + Duration::from_secs(9)), None);
        assert!(!w.is_busy());
    }

    #[test]
    fn gaps_longer_than_quiet_split_runs() {
        let t0 = Instant::now();
        let mut w = SessionWatch::new(0, t0);
        let at = |s: u64| t0 + Duration::from_secs(s);
        for i in 1..=6 {
            w.observe(i, at(i));
        }
        assert_eq!(w.observe(6, at(10)), None); // 5 s run: too short, resets
        for i in 7..=20 {
            w.observe(i, at(i + 5));
        }
        assert!(w.observe(20, at(30)).is_some(), "second run was 14 s long");
    }

    #[test]
    fn reconnect_only_after_a_real_drop() {
        assert!(!should_auto_reconnect(false, true, None), "never connected: don't loop");
        assert!(should_auto_reconnect(true, true, None));
        assert!(should_auto_reconnect(true, false, Some(None)));
        assert!(should_auto_reconnect(true, false, Some(Some(255))));
        assert!(!should_auto_reconnect(true, false, Some(Some(0))), "the user typed exit");
        assert!(!should_auto_reconnect(true, false, None), "still alive");
    }

    #[test]
    fn reconnect_backs_off_then_stops() {
        assert_eq!(reconnect_delay(0), Some(Duration::from_secs(2)));
        assert!(reconnect_delay(1) > reconnect_delay(0));
        assert_eq!(reconnect_delay(3), None);
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(human(Duration::from_secs(42)), "42 s");
        assert_eq!(human(Duration::from_secs(65)), "1 min 5 s");
        assert_eq!(human(Duration::from_secs(3720)), "1 h 2 min");
    }
}
