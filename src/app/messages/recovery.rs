//! Restart deadlines use a monotonic clock and never sleep on the UI thread.
use std::time::{Duration, Instant};

/// The release profile must unwind for a reader panic to reach its Stopped update.
pub(super) fn watch(body: impl FnOnce()) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
}

#[derive(Default)]
pub(super) struct Recovery {
    failures: usize,
    retry_at: Option<Instant>,
    healthy_since: Option<Instant>,
    reported: bool,
}

impl Recovery {
    pub fn working(&mut self, now: Instant) {
        self.healthy_since.get_or_insert(now);
    }

    pub fn read_error(&mut self) {
        self.healthy_since = None;
    }

    /// Returns true only for the first error in this run of unsuccessful restarts.
    pub fn stopped(&mut self, now: Instant) -> bool {
        if self
            .healthy_since
            .take()
            .is_some_and(|since| now.duration_since(since) >= Duration::from_secs(60))
        {
            self.failures = 0;
            self.reported = false;
        }
        let seconds = [1, 2, 5, 30][self.failures.min(3)];
        self.failures = self.failures.saturating_add(1);
        self.retry_at = Some(now + Duration::from_secs(seconds));
        !std::mem::replace(&mut self.reported, true)
    }

    pub fn restart_due(&mut self, now: Instant) -> bool {
        if self.retry_at.is_some_and(|at| now >= at) {
            self.retry_at = None;
            return true;
        }
        false
    }

    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.retry_at.map(|at| at.saturating_duration_since(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immediate_stops_back_off_and_report_only_once() {
        let mut r = Recovery::default();
        let mut now = Instant::now();
        for (attempt, seconds) in [1, 2, 5, 30, 30, 30].into_iter().enumerate() {
            assert_eq!(r.stopped(now), attempt == 0);
            let delay = Duration::from_secs(seconds);
            assert_eq!(r.wait(now), Some(delay));
            assert!(!r.restart_due(now + delay - Duration::from_nanos(1)));
            now += delay;
            assert!(r.restart_due(now));
            assert!(!r.restart_due(now));
            assert_eq!(r.wait(now), None);
        }
    }

    #[test]
    fn only_a_full_healthy_minute_resets_the_backoff_and_error_notice() {
        let mut r = Recovery::default();
        let mut now = Instant::now();
        r.stopped(now);
        now += Duration::from_secs(1);
        assert!(r.restart_due(now));
        r.working(now);
        r.working(now + Duration::from_secs(30)); // Successful snapshots do not restart the clock.
        now += Duration::from_secs(59);
        assert!(!r.stopped(now));
        assert_eq!(r.wait(now), Some(Duration::from_secs(2)));
        now += Duration::from_secs(2);
        assert!(r.restart_due(now));
        r.working(now);
        now += Duration::from_secs(60);
        assert!(r.stopped(now));
        assert_eq!(r.wait(now), Some(Duration::from_secs(1)));
    }

    #[test]
    fn a_reader_that_stays_alive_but_cannot_read_is_not_healthy() {
        let mut r = Recovery::default();
        let mut now = Instant::now();
        r.stopped(now);
        now += Duration::from_secs(1);
        r.restart_due(now);
        r.working(now);
        r.read_error();
        now += Duration::from_secs(90);
        assert!(!r.stopped(now));
        assert_eq!(r.wait(now), Some(Duration::from_secs(2)));
    }
}
