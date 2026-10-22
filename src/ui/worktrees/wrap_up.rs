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
        let plan = selected(&self.wrap_queue, plan);
        if plan.entries.is_empty() {
            return;
        }
        let chosen = plan.entries.iter().map(|e| e.id.clone()).collect();
        // Automatic policy rechecks merged proof, dirty work, terminals, processes and PRs.
        // It cannot enter the archive path, even if the facts changed after confirmation.
        self.start_removal_with_branch_policy(&plan, &chosen, false, true, true);
    }
}

fn selected(paths: &BTreeSet<String>, plan: &Plan) -> Plan {
    let mut plan = plan.clone();
    plan.entries
        .retain(|e| paths.contains(&e.path) && e.verdict.auto_remove);
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktrees::{PlanEntry, Verdict};
    #[test]
    fn queued_cleanup_only_selects_confirmed_paths_with_merged_removal_proof() {
        let plan = Plan {
            entries: [
                ("/merged", true, false, true),
                ("/other", true, false, true),
                ("/live", false, false, false),
                ("/archive", true, true, false),
                ("/pushed", true, false, false),
            ]
            .into_iter()
            .map(|(path, remove, archive_required, auto_remove)| PlanEntry {
                path: path.into(),
                verdict: Verdict {
                    remove,
                    archive_required,
                    auto_remove,
                    ..Default::default()
                },
                ..Default::default()
            })
            .collect(),
            ..Default::default()
        };
        let paths = ["/merged", "/live", "/archive", "/pushed"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let result = selected(&paths, &plan);
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].path, "/merged");
    }
}
