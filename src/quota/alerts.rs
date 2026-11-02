//! Durable threshold receipts, independent of the notification inbox's retention limit.
use std::collections::BTreeMap;
use std::path::Path;

use super::{CRITICAL_PERCENT, Quotas, WARN_PERCENT, is_stale, window_label};
use crate::notify::{Incoming, Severity, Source};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ThresholdAlerts {
    windows: BTreeMap<String, Receipt>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Receipt {
    reset: Option<i64>,
    fired: u8,
}

impl ThresholdAlerts {
    pub fn load(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                log::warn!("quota alerts: {}: {e}", path.display());
                Self::default()
            }),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("quota alerts: {e}");
                }
                Self::default()
            }
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(tmp, path)
    }

    /// A first fresh reading above a threshold counts as a crossing. Never infer a reset
    /// from elapsed wall time, a failed fetch, or a dip within the same provider window.
    pub fn observe(&mut self, quotas: &Quotas, now_ms: i64) -> Vec<Incoming> {
        let mut notices = Vec::new();
        if quotas.error.is_some() {
            return notices;
        }
        for provider in &quotas.providers {
            if provider.limit.error.is_some() {
                continue;
            }
            for window in &provider.limit.windows {
                if is_stale(window, now_ms) {
                    continue;
                }
                let key = format!("{}/{}", provider.limit.key, window.key);
                let receipt = self.windows.entry(key).or_insert(Receipt {
                    reset: window.resets_at_ms,
                    fired: 0,
                });
                match (receipt.reset, window.resets_at_ms) {
                    // An older cached reading cannot reopen a window already accounted for.
                    (Some(old), Some(new)) if new < old => continue,
                    (Some(old), Some(new)) if new > old => {
                        *receipt = Receipt {
                            reset: Some(new),
                            fired: 0,
                        };
                    }
                    // Missing reset metadata is not evidence of a new cycle.
                    (None, Some(new)) => receipt.reset = Some(new),
                    _ => {}
                }
                for (percent, bit, severity) in [
                    (WARN_PERCENT, 1, Severity::Warn),
                    (CRITICAL_PERCENT, 2, Severity::Urgent),
                ] {
                    if window.used_percent >= percent && receipt.fired & bit == 0 {
                        receipt.fired |= bit;
                        notices.push(Incoming::new(
                            Source::Quota,
                            severity,
                            &format!(
                                "{} {} quota crossed {percent:.0}%",
                                provider.name(),
                                window_label(window)
                            ),
                            &provider.hover(now_ms),
                        ));
                    }
                }
            }
        }
        notices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::{ProviderRateLimit, RateWindow};
    use crate::quota::ProviderQuota;

    fn quotas(used: f64, reset: i64) -> Quotas {
        Quotas {
            providers: vec![ProviderQuota {
                limit: ProviderRateLimit {
                    key: "claude".into(),
                    status: Some("ok".into()),
                    error: None,
                    updated_at_ms: Some(1),
                    windows: vec![RateWindow {
                        key: "weekly".into(),
                        used_percent: used,
                        resets_at_ms: Some(reset),
                        window_minutes: Some(10080),
                        reset_description: None,
                    }],
                },
            }],
            fetched_at_ms: 1,
            error: None,
        }
    }

    #[test]
    fn missing_or_regressing_reset_metadata_does_not_repeat_alerts() {
        let mut alerts = ThresholdAlerts::default();
        let mut q = quotas(96.0, 100);
        assert_eq!(alerts.observe(&q, 1).len(), 2);
        q.providers[0].limit.windows[0].resets_at_ms = None;
        assert!(alerts.observe(&q, 2).is_empty());
        assert!(alerts.observe(&quotas(96.0, 100), 3).is_empty());
        assert_eq!(alerts.observe(&quotas(96.0, 200), 4).len(), 2);
        assert!(alerts.observe(&quotas(96.0, 100), 5).is_empty());
        assert!(alerts.observe(&quotas(96.0, 200), 6).is_empty());
    }

    #[test]
    fn crossings_repeat_only_after_provider_reset_even_after_restart() {
        let mut alerts = ThresholdAlerts::default();
        assert!(alerts.observe(&quotas(79.9, 100), 1).is_empty());
        let warn = alerts.observe(&quotas(80.0, 100), 2);
        assert_eq!(warn.len(), 1);
        assert_eq!(warn[0].severity, Severity::Warn);
        assert!(alerts.observe(&quotas(83.0, 100), 3).is_empty());
        let critical = alerts.observe(&quotas(95.0, 100), 4);
        assert_eq!(critical.len(), 1);
        assert_eq!(critical[0].severity, Severity::Urgent);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("quota-alerts.json");
        alerts.save(&path).unwrap();
        let mut alerts = ThresholdAlerts::load(&path);
        assert!(alerts.observe(&quotas(97.0, 100), 5).is_empty());
        assert!(alerts.observe(&quotas(50.0, 100), 6).is_empty());
        assert!(alerts.observe(&quotas(96.0, 100), 7).is_empty());
        assert!(alerts.observe(&quotas(96.0, 100), 101).is_empty());
        assert!(alerts.observe(&quotas(4.0, 200), 102).is_empty());
        assert_eq!(alerts.observe(&quotas(96.0, 200), 103).len(), 2);
    }

    #[test]
    fn each_provider_window_has_its_own_receipts_and_errors_do_not_cross() {
        let mut alerts = ThresholdAlerts::default();
        let mut q = quotas(96.0, 100);
        q.error = Some("offline".into());
        assert!(alerts.observe(&q, 1).is_empty());
        q.error = None;
        q.providers[0].limit.error = Some("unavailable".into());
        assert!(alerts.observe(&q, 2).is_empty());
        q.providers[0].limit.error = None;
        let mut second = q.providers[0].clone();
        second.limit.key = "codex".into();
        q.providers.push(second);
        let mut session = q.providers[0].limit.windows[0].clone();
        session.key = "session".into();
        q.providers[0].limit.windows.push(session);
        assert_eq!(alerts.observe(&q, 3).len(), 6);
        assert!(alerts.observe(&q, 4).is_empty());
        q.providers[0].limit.windows[0].resets_at_ms = Some(200);
        assert_eq!(alerts.observe(&q, 5).len(), 2);
    }
}
