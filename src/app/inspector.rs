//! Inspector scheduling, dossier inputs and quiet pass reporting.

use super::{StrongholdApp, now_ms, repaint_once};
use crate::{
    inspector::{
        candidates::{Candidate, eligible},
        report::Watch,
        session::Session,
    },
    schedule::{Run, Schedule},
};
use eframe::egui;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

pub struct AppInspector {
    pub session: Session,
    reports: Watch,
    schedule: Schedule,
    root: PathBuf,
    last_tick: Instant,
    started: Instant,
    undo: Option<mpsc::Receiver<Result<Value, String>>>,
}
impl AppInspector {
    pub fn new(data: &Path) -> Self {
        let root = data.join("inspector");
        Self {
            session: Session::new(data),
            reports: Watch::new(root.clone()),
            schedule: Schedule::default(),
            root,
            last_tick: Instant::now(),
            started: Instant::now(),
            undo: None,
        }
    }
}

impl StrongholdApp {
    fn inspector_candidates(&self) -> Vec<Candidate> {
        let Some(snapshot) = &self.snapshot else {
            return vec![];
        };

        snapshot
            .nodes
            .iter()
            .filter(|n| eligible(n))
            .map(|node| {
                let handle = node.terminal_handle.as_deref().unwrap();
                let reviews = self
                    .review
                    .entries()
                    .filter(|e| {
                        self.review_agent(&e.origin)
                            .is_some_and(|a| a.id == node.id)
                    })
                    .map(|e| serde_json::to_value(e).expect("review entry"))
                    .collect();
                let reports = self
                    .attention
                    .ordered_entries()
                    .iter()
                    .filter_map(|e| e.report.as_ref())
                    .filter(|r| {
                        r.node_id == node.id.as_str()
                            || r.origin.terminal_handle.as_deref() == Some(handle)
                    })
                    .map(|r| serde_json::to_value(r).expect("report"))
                    .collect();
                let ready = self.clan.pr_ready().contains(&node.id);
                let room = if self
                    .attention
                    .ordered_entries()
                    .iter()
                    .any(|e| e.node_id == node.id.as_str())
                    && node.state != crate::model::NodeState::NeedsInput
                {
                    "Audience".into()
                } else {
                    format!(
                        "{:?}",
                        crate::ui::farm::layout::home(node.kind, node.state, ready)
                    )
                };
                Candidate {
                    id: node.id.to_string(),
                    handle: handle.into(),
                    label: node.label.clone(),
                    state: format!("{:?}", node.state),
                    room,
                    branch: node.branch.clone(),
                    head_sha: None,
                    worktree: node.worktree_path.clone(),
                    reviews,
                    reports,
                    ask: self.asks.get(handle).map(|a| a.question.clone()),
                    screen: vec![],
                    transcript: self
                        .claude_data
                        .as_ref()
                        .and_then(|c| c.conversation_path(handle))
                        .map(Path::to_owned),
                }
            })
            .collect()
    }

    pub(super) fn poll_inspector(&mut self, ctx: &egui::Context) {
        self.inspector.session.poll();
        if let Some(result) = self.inspector.undo.as_ref().and_then(|r| r.try_recv().ok()) {
            self.inspector.undo = None;
            self.inspector.session.error = result.err();
        }
        if let Some(id) = self.whip_window.inspector_undo.take() {
            let (tx, rx) = mpsc::channel();
            let wake = repaint_once(ctx);
            std::thread::spawn(move || {
                use crate::mcp::Control;
                let mut control = crate::mcp::SocketControl::new(crate::control::socket_path());
                let result = control
                    .call("inspector_undo", json!({"correction_id":id}))
                    .map_err(|e| e.to_string());
                let _ = tx.send(result);
                wake();
            });
            self.inspector.undo = Some(rx);
        }
        let manual = std::mem::take(&mut self.whip_window.inspect_now);
        if !manual && self.inspector.last_tick.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.inspector.last_tick = Instant::now();
        self.inspector.session.reload();
        let root = &self.inspector.root;
        let current = std::fs::read(root.join("current.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let target = current
            .filter(|v| {
                self.inspector
                    .session
                    .saved
                    .as_ref()
                    .is_some_and(|s| v["pass_id"] == s.run_id)
            })
            .and_then(|v| v["agent"].as_str().map(|s| crate::model::NodeId(s.into())));
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.inspector_target = target;
        }
        let text = std::fs::read_to_string(root.join("corrections.jsonl")).unwrap_or_default();
        // Undo appends a newer version of a correction; show the latest version once.
        let mut corrections = std::collections::BTreeMap::new();
        for row in text
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        {
            if let Some(id) = row["id"].as_str() {
                corrections.insert(id.to_owned(), row);
            }
        }
        let mut corrections: Vec<_> = corrections.into_values().collect();
        corrections.sort_by_key(|c| std::cmp::Reverse(c["at_ms"].as_i64().unwrap_or(0)));
        corrections.truncate(100);
        self.whip_window.inspector_corrections = corrections;
        self.whip_window.inspector_status =
            self.inspector.session.error.clone().unwrap_or_else(|| {
                if self.inspector.session.busy() {
                    "Inspecting…".into()
                } else {
                    "Ready".into()
                }
            });
        self.whip_window.inspector_busy = self.inspector.session.busy();
        match self.inspector.reports.poll() {
            Ok(reports) => {
                for report in reports {
                    self.raise(crate::notify::Incoming::new(
                        crate::notify::Source::Inspector,
                        crate::notify::Severity::Info,
                        "Inspector pass",
                        &report.summary,
                    ));
                }
            }
            Err(e) => self.inspector.session.error = Some(e.to_string()),
        }
        if !manual && self.inspector.started.elapsed() < Duration::from_secs(120) {
            return;
        }
        let settings = self.whip_window.inspector().clone();
        let last = Run::load_last(&self.inspector.root.join("runs.jsonl")).map(|r| r.at_ms);
        if self.inspector.schedule.claim(
            settings.period_ms(),
            now_ms(),
            last,
            self.inspector.session.busy(),
            manual,
        ) {
            let candidates = self.inspector_candidates();
            if let Err(e) = self
                .inspector
                .session
                .start(&settings, candidates, repaint_once(ctx))
            {
                self.inspector.session.error = Some(e.to_string());
            }
        }
    }
}
