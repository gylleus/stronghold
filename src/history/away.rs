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
        let slept = sleep_ticks();
        let woke = self
            .sleep_ticks
            .replace(slept)
            .is_some_and(|old| slept.saturating_sub(old) > 1_000_000);
        self.observe(now, focused, woke);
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
fn sleep_ticks() -> u64 {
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
            return 0;
        }
        let continuous = mach_continuous_time();
        let absolute = mach_absolute_time();
        (u128::from(continuous.saturating_sub(absolute)) * u128::from(base.numer)
            / u128::from(base.denom)) as u64
    }
}
#[cfg(not(target_os = "macos"))]
fn sleep_ticks() -> u64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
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
