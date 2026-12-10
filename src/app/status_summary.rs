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
                let task = (node.kind == crate::model::NodeKind::Worker)
                    .then(|| {
                        self.data
                            .as_ref()?
                            .tasks
                            .values()
                            .flatten()
                            .find(|t| Some(&t.id) == node.task_id.as_ref())
                    })
                    .flatten();
                Input {
                    mission: crate::status_summary::mission::eligible(node).then(|| {
                        crate::status_summary::mission::Evidence {
                            transcript: self
                                .claude_data
                                .as_ref()
                                .and_then(|c| c.prompt_conversation_path(handle))
                                .map(std::path::Path::to_owned),
                            agent: match node.agent {
                                Some(crate::orca::AgentIdentity::Codex) => {
                                    crate::graveyard::manifest::Agent::Codex
                                }
                                _ => crate::graveyard::manifest::Agent::Claude,
                            },
                            kind: node.kind,
                            repo: crate::ui::sidebar::node_repo(node, snapshot),
                            branch: node.branch.clone().unwrap_or_default(),
                            objective: snapshot
                                .runs
                                .iter()
                                .find(|r| Some(&r.id) == node.run_id.as_ref())
                                .and_then(|r| r.objective.clone()),
                            task_started_ms: task
                                .and_then(|t| t.created_at.as_ref())
                                .and_then(|t| t.epoch_ms()),
                            task: task.map(|t| {
                                (
                                    t.id.clone(),
                                    format!(
                                        "{}\n{}",
                                        t.task_title.as_deref().unwrap_or_default(),
                                        t.spec.as_deref().unwrap_or_default()
                                    ),
                                )
                            }),
                            risen: self.risen.get(&node.id).cloned(),
                        }
                    }),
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
        let any_live = snapshot.agent_nodes().any(|n| n.live);
        for node in &mut snapshot.nodes {
            let reporter = crate::attention::needs::Reporter::new(
                any_live,
                node.live,
                node.kind == crate::model::NodeKind::Envoy,
            );
            let needs = |r: &crate::agent_reports::Report| {
                crate::attention::needs::report_needs_karl(r, reporter, now)
            };
            if let Some(report) = self
                .attention
                .ordered_entries()
                .iter()
                .filter_map(|e| e.report.as_ref())
                .filter(|r| {
                    r.node_id == node.id.as_str()
                        || (r.origin.terminal_handle.is_some()
                            && r.origin.terminal_handle == node.terminal_handle)
                })
                .max_by_key(|r| (needs(r), r.at_ms))
                && crate::status_summary::report_wins(
                    report,
                    needs(report),
                    node.status_summary.as_ref(),
                )
            {
                node.status_summary = Some(crate::status_summary::Summary {
                    text: crate::status_summary::report_line(report, needs(report)),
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
