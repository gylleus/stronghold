//! Weekly merge receipts outlive review-queue pruning. Dates use the local ISO week,
//! so Monday (including year boundaries) starts a fresh shelf.
use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shipments(BTreeMap<String, i64>);

fn week(at_ms: i64) -> Option<String> {
    Some(
        Timestamp::from_millisecond(at_ms)
            .ok()?
            .to_zoned(TimeZone::system())
            .strftime("%G-%V")
            .to_string(),
    )
}

impl Shipments {
    pub fn record(&mut self, url: String, at_ms: i64) -> bool {
        if self.0.contains_key(&url) {
            return false;
        }
        self.0.insert(url, at_ms);
        true
    }

    pub fn count(&self, now_ms: i64) -> usize {
        let current = week(now_ms);
        self.0.values().filter(|&&at| week(at) == current).count()
    }

    pub fn contains_this_week(&self, url: &str, now_ms: i64) -> bool {
        self.0.get(url).is_some_and(|at| week(*at) == week(now_ms))
    }

    pub fn prune(&mut self, now_ms: i64) {
        let current = week(now_ms);
        self.0.retain(|_, at| week(*at) == current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ms(date: &str) -> i64 {
        date.parse::<jiff::civil::Date>()
            .unwrap()
            .at(12, 0, 0, 0)
            .to_zoned(TimeZone::system())
            .unwrap()
            .timestamp()
            .as_millisecond()
    }
    #[test]
    fn monday_resets_even_across_year_boundary() {
        let mut s = Shipments::default();
        assert!(s.record("pr".into(), ms("2026-12-31")));
        assert!(!s.record("pr".into(), ms("2027-01-01")));
        assert_eq!(s.count(ms("2027-01-03")), 1);
        assert_eq!(s.count(ms("2027-01-04")), 0);
        s.prune(ms("2027-01-04"));
        assert!(s.0.is_empty());
    }
}
