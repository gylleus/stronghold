//! Cheap, durable progress summaries. Model output is display-only untrusted evidence.

pub mod mcp;
#[cfg(test)]
mod tests;
mod worker;

pub(crate) use worker::{sandboxed_claude, scrub_env};

use crate::model::{Node, NodeState};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

pub const OVERRIDE_MS: i64 = 15 * 60_000;
pub const INTERVAL_MS: i64 = 5 * 60_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub text: String,
    pub updated_at_ms: i64,
    pub source: String,
}

impl Summary {
    pub fn stamp(&self, now: i64) -> String {
        if self.updated_at_ms == 0 {
            return "awaiting first update".into();
        }
        format!(
            "updated {} min ago · {}",
            (now - self.updated_at_ms).max(0) / 60_000,
            self.source
        )
    }
}

pub fn bounded(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(480)
        .collect()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Cached {
    pub automatic: Option<Summary>,
    pub explicit: Option<Summary>,
    pub attempted_at_ms: i64,
    pub fingerprint: String,
}

impl Cached {
    pub fn summary(&self, now: i64) -> Option<&Summary> {
        self.explicit
            .as_ref()
            .filter(|s| now - s.updated_at_ms < OVERRIDE_MS)
            .or(self.automatic.as_ref())
    }
    fn due(&self, now: i64) -> bool {
        now - self.attempted_at_ms >= INTERVAL_MS
            && self
                .explicit
                .as_ref()
                .is_none_or(|s| now - s.updated_at_ms >= OVERRIDE_MS)
    }
}

pub fn file(root: &Path, handle: &str) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        !handle.is_empty()
            && handle
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
        "Invalid terminal handle"
    );
    Ok(root.join(format!("{handle}.json")))
}
pub fn load(root: &Path, handle: &str) -> anyhow::Result<Cached> {
    match std::fs::read(file(root, handle)?) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Cached::default()),
        Err(e) => Err(e.into()),
    }
}

/// Serializes the app worker and MCP writers so a late model result cannot erase an override.
pub fn update(root: &Path, handle: &str, edit: impl FnOnce(&mut Cached)) -> anyhow::Result<()> {
    std::fs::create_dir_all(root)?;
    let path = file(root, handle)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    let mut cached = load(root, handle)?;
    edit(&mut cached);
    crate::lorekeeper::write_json(&path, &cached)
}

pub fn eligible(node: &Node) -> bool {
    node.live
        && !node.is_parked()
        && node.state == NodeState::Working
        && node.terminal_handle.is_some()
        && node.agent.is_some()
}

#[derive(Clone)]
pub struct Input {
    pub active: bool,
    pub handle: String,
    pub label: String,
    pub transcript: Option<PathBuf>,
    pub report: Option<crate::agent_reports::Report>,
}

pub struct Service {
    root: PathBuf,
    pub cache: BTreeMap<String, Cached>,
    last_scan: Instant,
    last_launch: Instant,
    running: Option<mpsc::Receiver<()>>,
}

impl Service {
    pub fn new(data: &Path) -> Self {
        Self {
            root: data.join("status-summaries"),
            cache: BTreeMap::new(),
            last_scan: Instant::now() - Duration::from_secs(10),
            last_launch: Instant::now() - Duration::from_secs(60),
            running: None,
        }
    }

    pub fn tick(
        &mut self,
        nodes: &[Node],
        inputs: Vec<Input>,
        now: i64,
        wake: impl FnOnce() + Send + 'static,
    ) -> bool {
        if self
            .running
            .as_ref()
            .is_some_and(|r| !matches!(r.try_recv(), Err(mpsc::TryRecvError::Empty)))
        {
            self.running = None;
            self.last_scan = Instant::now() - Duration::from_secs(10);
        }
        if self.last_scan.elapsed() < Duration::from_secs(10) {
            return false;
        }
        self.last_scan = Instant::now();
        let mut changed = false;
        for node in nodes {
            let Some(handle) = node.terminal_handle.as_deref() else {
                continue;
            };
            match load(&self.root, handle) {
                Ok(cached) => {
                    changed |=
                        self.cache.get(handle).and_then(|c| c.summary(now)) != cached.summary(now);
                    self.cache.insert(handle.into(), cached);
                }
                Err(e) => log::warn!("status summary cache: {e}"),
            }
        }
        if self.running.is_none() && self.last_launch.elapsed() >= Duration::from_secs(60) {
            let mut candidates: Vec<_> = inputs
                .into_iter()
                .filter(|i| {
                    self.cache
                        .get(&i.handle)
                        .is_none_or(|c| c.due(now) && (i.active || c.automatic.is_none()))
                })
                .collect();
            candidates.sort_by_key(|i| {
                (
                    !i.active,
                    self.cache.get(&i.handle).map_or(0, |c| c.attempted_at_ms),
                )
            });
            candidates.truncate(4);
            if !candidates.is_empty() {
                self.last_launch = Instant::now();
                let root = self.root.clone();
                let (tx, rx) = mpsc::channel();
                self.running = Some(rx);
                std::thread::spawn(move || {
                    for input in candidates {
                        if let Err(e) = worker::refresh(&root, &input, now) {
                            log::warn!("status summary {}: {e}", input.handle);
                        }
                    }
                    let _ = tx.send(());
                    wake();
                });
            }
        }
        changed
    }

    pub fn apply(&self, nodes: &mut [Node], now: i64) {
        for node in nodes {
            node.status_summary = node
                .terminal_handle
                .as_ref()
                .and_then(|h| self.cache.get(h))
                .and_then(|c| c.summary(now))
                .cloned();
        }
    }
}

/// Honest zero-cost status when neither a report nor a mapped conversation exists.
pub fn activity(node: &Node) -> Option<Summary> {
    (node.live && node.agent.is_some()).then(|| Summary {
        text: format!(
            "{} · {}. No progress update available yet.",
            node.label,
            crate::ui::clan_view::state_label(node.state)
        ),
        updated_at_ms: node.last_output_ms.unwrap_or(0),
        source: "activity".into(),
    })
}

pub fn show(ui: &mut eframe::egui::Ui, node: &Node, now: i64) {
    if let Some(s) = &node.status_summary {
        ui.add(eframe::egui::Label::new(&s.text).wrap());
        ui.label(eframe::egui::RichText::new(s.stamp(now)).small().weak());
    }
}

/// Chat keeps the age visible even when the global disclosure is collapsed.
pub fn show_chat(ui: &mut eframe::egui::Ui, node: &Node, now: i64, collapsed: &mut bool) {
    use eframe::egui::{Label, RichText};

    let Some(summary) = &node.status_summary else {
        return;
    };
    ui.horizontal(|ui| {
        let toggle = if *collapsed { "▸" } else { "▾" };
        if ui
            .small_button(toggle)
            .on_hover_text(if *collapsed {
                "Expand status summary"
            } else {
                "Collapse status summary"
            })
            .clicked()
        {
            *collapsed = !*collapsed;
        }
        ui.label(RichText::new("Status").small().strong());
        ui.add(Label::new(RichText::new(summary.stamp(now)).small().weak()).truncate());
    });
    if !*collapsed {
        ui.add(Label::new(&summary.text).wrap());
    }
}
