//! The warning survives ordinary frames and failed probes; only permission recovery resets it.

#[derive(Default)]
pub struct DeniedWarning {
    denied: bool,
    dismissed: bool,
}

impl DeniedWarning {
    /// `None` means no reliable answer, not permission recovery.
    pub fn observe(&mut self, allowed: Option<bool>) {
        match allowed {
            Some(true) => {
                self.denied = false;
                self.dismissed = false;
            }
            Some(false) => self.denied = true,
            None => {}
        }
    }

    pub fn visible(&self) -> bool {
        self.denied && !self.dismissed
    }

    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }

    pub fn dock_count(&self, native_enabled: bool, entries: &[crate::attention::Entry]) -> usize {
        if native_enabled && !self.denied {
            return 0;
        }
        entries
            .iter()
            .filter_map(|e| e.report.as_ref())
            .filter(|r| !r.acknowledged && r.needs_input())
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denial_stays_until_dismissed_or_allowed_and_can_recur() {
        let mut warning = DeniedWarning::default();
        assert!(!warning.visible());
        warning.observe(Some(false));
        assert!(warning.visible());
        warning.observe(None);
        assert!(warning.visible());
        warning.dismiss();
        warning.observe(Some(false));
        assert!(!warning.visible());
        warning.observe(Some(true));
        assert!(!warning.visible());
        warning.observe(Some(false));
        assert!(warning.visible());
    }

    #[test]
    fn dock_tracks_open_reports_even_after_dismissal_and_clears_on_recovery() {
        use crate::{agent_reports::Report, attention::Entry, review::mark::Origin};
        let entries: Vec<_> = ["question", "blocked", "done", "question"]
            .iter()
            .enumerate()
            .map(|(i, kind)| {
                let mut report = Report::new(
                    &serde_json::json!({"kind": kind, "summary": "Fixture"}),
                    Origin {
                        terminal_handle: Some(format!("fixture-{i}")),
                        ..Default::default()
                    },
                    0,
                )
                .unwrap();
                report.acknowledged = i == 3;
                Entry {
                    node_id: report.node_id.clone(),
                    handle: String::new(),
                    label: String::new(),
                    slot: 0,
                    queued_at_ms: 0,
                    report: Some(report),
                }
            })
            .collect();
        let mut warning = DeniedWarning::default();
        assert_eq!(warning.dock_count(true, &entries), 0);
        assert_eq!(warning.dock_count(false, &entries), 2);
        warning.observe(Some(false));
        assert_eq!(warning.dock_count(true, &entries), 2);
        warning.dismiss();
        assert_eq!(warning.dock_count(true, &entries), 2);
        assert_eq!(warning.dock_count(true, &entries[1..]), 1);
        assert_eq!(warning.dock_count(true, &[]), 0);
        warning.observe(Some(true));
        assert_eq!(warning.dock_count(true, &entries), 0);
    }
}
