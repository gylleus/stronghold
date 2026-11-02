//! Focus changes and Mac sleep are separate triggers. A clock jump is not a sleep.
#[derive(Debug, Default)]
pub struct Away {
    last_ms: Option<i64>,
    left_ms: Option<i64>,
    sleep_since: Option<i64>,
    sleep_ticks: Option<u64>,
    pub window: Option<(i64, i64)>,
}
impl Away {
    pub fn tick(&mut self, now: i64, focused: bool) {
        let (lower, upper) = sleep_ticks();
        let woke = self.sleep_sample(lower, upper);
        self.observe(now, focused, woke);
    }
    fn sleep_sample(&mut self, lower: u64, upper: u64) -> bool {
        let woke = self
            .sleep_ticks
            .is_some_and(|previous_upper| lower.saturating_sub(previous_upper) > 1_000_000);
        self.sleep_ticks = Some(self.sleep_ticks.unwrap_or(upper).max(upper));
        woke
    }
    pub fn observe(&mut self, now: i64, focused: bool, woke: bool) {
        if woke {
            self.sleep_since = self.last_ms.or(Some(now));
        }
        let last = self.last_ms.replace(now).unwrap_or(now);
        if !focused {
            self.left_ms.get_or_insert(last);
            return;
        }
        let left = self.left_ms.take();
        let slept = self.sleep_since.take();
        if slept.is_some() || left.is_some_and(|at| now.saturating_sub(at) >= 3_600_000) {
            let since = left.into_iter().chain(slept).min().unwrap_or(last);
            self.window = Some((self.window.map_or(since, |(old, _)| old.min(since)), now));
        }
    }
    pub fn dismiss(&mut self) {
        self.window = None;
    }
}

#[cfg(target_os = "macos")]
fn sleep_ticks() -> (u64, u64) {
    // Apple's continuous clock includes sleep; absolute time excludes it.
    // https://developer.apple.com/documentation/kernel/1646199-mach_continuous_time
    #[repr(C)]
    struct Timebase {
        numer: u32,
        denom: u32,
    }
    unsafe extern "C" {
        fn mach_continuous_time() -> u64;
        fn mach_absolute_time() -> u64;
        fn mach_timebase_info(info: *mut Timebase) -> i32;
    }
    // SAFETY: the clock calls take no pointers; timebase receives a valid writable struct.
    unsafe {
        let mut base = Timebase { numer: 0, denom: 0 };
        if mach_timebase_info(&mut base) != 0 || base.denom == 0 {
            return (0, 0);
        }
        // Bound the offset so thread preemption between clock reads cannot look like sleep.
        let before = mach_absolute_time();
        let continuous = mach_continuous_time();
        let after = mach_absolute_time();
        let ns =
            |ticks| (u128::from(ticks) * u128::from(base.numer) / u128::from(base.denom)) as u64;
        (
            ns(continuous.saturating_sub(after)),
            ns(continuous.saturating_sub(before)),
        )
    }
}
#[cfg(not(target_os = "macos"))]
fn sleep_ticks() -> (u64, u64) {
    (0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_sample_jitter_is_not_a_wake() {
        let mut away = Away::default();
        assert!(!away.sleep_sample(0, 10_000_000));
        assert!(!away.sleep_sample(9_000_000, 10_000_000));
        assert!(!away.sleep_sample(2_000_000, 10_000_000));
        assert!(!away.sleep_sample(9_000_000, 10_000_000));
        assert!(away.sleep_sample(2_009_000_000, 2_010_000_000));
    }
    #[test]
    fn hour_away_short_sleep_and_dismissal() {
        let mut away = Away::default();
        away.observe(0, true, false);
        away.observe(10, false, false);
        away.observe(100, true, false);
        assert_eq!(away.window, None);
        away.observe(200, false, false);
        away.observe(3_600_200, true, false);
        assert_eq!(away.window, Some((100, 3_600_200)));
        away.dismiss();
        away.observe(3_610_000, true, true);
        assert_eq!(away.window, Some((3_600_200, 3_610_000)));
        away.dismiss();
        away.observe(7_500_000, true, false); // Wall-clock jump alone isn't sleep.
        assert_eq!(away.window, None);
    }
    #[test]
    fn wake_in_background_waits_for_focus() {
        let mut away = Away::default();
        away.observe(0, true, false);
        away.observe(10, false, false);
        away.observe(20, false, true);
        assert_eq!(away.window, None);
        away.observe(30, true, false);
        assert_eq!(away.window, Some((0, 30)));
    }
}
