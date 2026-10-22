//! Confirmed done-report cleanup waits for the existing planner's activity guards.
use super::*;

fn queue_path() -> PathBuf {
    crate::claude::hook::data_dir().join("wrap-up-worktrees.json")
}

pub(super) fn load_queue() -> BTreeSet<String> {
    if cfg!(test) {
        return BTreeSet::new();
    }
    std::fs::read(queue_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

impl WorktreePanel {
    pub fn queue_wrap_cleanup(&mut self, paths: Vec<String>) {
        self.wrap_queue.extend(paths);
        self.save_wrap_queue();
        self.next_stale_ms = 0;
    }

    fn save_wrap_queue(&self) {
        if let Err(error) = crate::envoy::inbox::save(&queue_path(), &self.wrap_queue) {
            log::warn!("saving wrap-up cleanup queue: {error}");
        }
    }

    pub(super) fn tick_wrap_cleanup(&mut self, now: i64) {
        if self.wrap_queue.is_empty()
            || self.auto_busy()
            || matches!(self.stage, Some(Stage::ArchiveConfirm { .. }))
        {
            return;
        }
        let Some(plan) = &self.stale_plan else {
            return;
        };
        if now.saturating_sub(plan.evaluated_at_ms) > 120_000 {
            return;
        }
        let previous = self.wrap_queue.len();
        self.wrap_queue
            .retain(|path| plan.entries.iter().any(|e| &e.path == path));
        if previous != self.wrap_queue.len() {
            self.save_wrap_queue();
        }
        let mut plan = plan.clone();
        plan.entries
            .retain(|e| self.wrap_queue.contains(&e.path) && e.verdict.auto_remove);
        if plan.entries.is_empty() {
            return;
        }
        let chosen = plan.entries.iter().map(|e| e.id.clone()).collect();
        // Automatic policy rechecks merged proof, dirty work, terminals, processes and PRs.
        // It cannot enter the archive path, even if the facts changed after confirmation.
        self.start_removal(&plan, &chosen, false, true);
    }
}
