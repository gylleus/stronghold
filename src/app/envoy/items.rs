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
}

#[cfg(test)]
mod tests;
