use super::{StrongholdApp, now_ms, repaint_once};
use crate::status_summary::{Input, eligible};

impl StrongholdApp {
    pub(super) fn poll_status_summaries(&mut self, ctx: &eframe::egui::Context) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let inputs = snapshot
            .nodes
            .iter()
            .filter(|n| n.live && n.terminal_handle.is_some() && n.agent.is_some())
            .map(|node| {
                let handle = node.terminal_handle.as_deref().unwrap();
                Input {
                    active: eligible(node),
                    handle: handle.into(),
                    label: node.label.clone(),
                    transcript: self
                        .claude_data
                        .as_ref()
                        .and_then(|c| c.conversation_path(handle))
                        .map(std::path::Path::to_owned),
                    report: self
                        .attention
                        .ordered_entries()
                        .iter()
                        .filter_map(|e| e.report.as_ref())
                        .filter(|r| {
                            r.node_id == node.id.as_str()
                                || r.origin.terminal_handle.as_deref() == Some(handle)
                        })
                        .max_by_key(|r| r.at_ms)
                        .cloned(),
                }
            })
            .collect();
        let now = now_ms();
        let changed = self
            .status_summaries
            .tick(&snapshot.nodes, inputs, now, repaint_once(ctx));
        let snapshot = self.snapshot.as_mut().unwrap();
        let previous: Vec<_> = snapshot
            .nodes
            .iter()
            .map(|n| n.status_summary.clone())
            .collect();
        self.status_summaries.apply(&mut snapshot.nodes, now);
        // Reports are already concise, free evidence for idle dwarves and failed model calls.
        for node in &mut snapshot.nodes {
            if let Some(report) = self
                .attention
                .ordered_entries()
                .iter()
                .filter_map(|e| e.report.as_ref())
                .filter(|r| r.node_id == node.id.as_str())
                .max_by_key(|r| r.at_ms)
                && node
                    .status_summary
                    .as_ref()
                    .is_none_or(|s| s.source != "agent" && report.at_ms > s.updated_at_ms)
            {
                node.status_summary = Some(crate::status_summary::Summary {
                    text: crate::status_summary::bounded(&report.summary),
                    updated_at_ms: report.at_ms,
                    source: "report".into(),
                });
            }
        }
        for node in &mut snapshot.nodes {
            if node.status_summary.is_none() {
                node.status_summary = crate::status_summary::activity(node);
            }
        }
        if changed
            || previous
                != snapshot
                    .nodes
                    .iter()
                    .map(|n| n.status_summary.clone())
                    .collect::<Vec<_>>()
        {
            snapshot.built_at_ms = now;
        }
    }
}
