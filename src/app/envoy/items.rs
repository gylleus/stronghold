use super::*;
use crate::agent_reports::{Store, envoy::items::DerivedItems};

impl AppEnvoy {
    pub(in crate::app) fn reconcile_attention(
        &mut self,
        attention: &mut crate::attention::AttentionQueue,
        now: i64,
    ) -> std::io::Result<bool> {
        if now < self.items_retry_ms {
            return Ok(false);
        }
        let desired = DerivedItems::new(
            self.drafts.as_ref().map(|queue| queue.drafts()),
            self.diagnose_stuck(now).as_ref(),
            now,
        );
        if desired.matches(
            attention
                .ordered_entries()
                .iter()
                .filter_map(|e| e.report.as_ref()),
        ) {
            return Ok(false);
        }
        let result = Store::open(&self.answers.path)
            .and_then(|mut store| store.reconcile_envoy_items(&desired))
            .and_then(|_| attention.reload_reports());
        if result.is_err() {
            self.items_retry_ms = now + 60_000;
        }
        result.map(|()| true)
    }

    /// At most once a minute (first on startup): applies inbox activity to open asks,
    /// collapses duplicates and expires stale asks. `Some` with the alerts to retire when the
    /// store changed.
    pub(in crate::app) fn sweep_asks(
        &mut self,
        attention: &mut crate::attention::AttentionQueue,
        idle_days: u32,
        now: i64,
    ) -> std::io::Result<Option<Vec<u64>>> {
        if now < self.asks_due_ms {
            return Ok(None);
        }
        self.asks_due_ms = now + 60_000;
        let activity = std::mem::take(&mut self.ask_activity);
        let open = attention
            .ordered_entries()
            .iter()
            .filter_map(|e| e.report.as_ref())
            .any(crate::agent_reports::envoy::asks::is_open_ask);
        if !open && attention.expired().is_empty() {
            return Ok(None);
        }
        let idle_from = *self.ask_idle_from_ms.get_or_insert(now + 10 * 60_000);
        let idle_days = if now >= idle_from { idle_days } else { 0 };
        let roots = crate::agent_reports::envoy::asks::inbox_roots(&self.inbox);
        let mut store = Store::open(&self.answers.path)?;
        let changed = store.sweep(now, idle_days, &roots, &activity)?;
        if changed.is_some() {
            attention.set_store(store);
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests;
