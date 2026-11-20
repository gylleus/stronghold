//! Cheap, durable progress summaries. Model output is display-only untrusted evidence.

pub mod mcp;
pub mod mission;
#[cfg(test)]
mod tests;
mod worker;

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
    pub mission: Option<mission::Evidence>,
    pub active: bool,
    pub handle: String,
    pub label: String,
    pub transcript: Option<PathBuf>,
    pub report: Option<crate::agent_reports::Report>,
}

pub struct Service {
    root: PathBuf,
    pub cache: BTreeMap<String, Cached>,
    missions: BTreeMap<String, mission::State>,
    last_scan: Instant,
    last_launch: Instant,
    running: Option<mpsc::Receiver<()>>,
}

impl Service {
    pub fn new(data: &Path) -> Self {
        Self {
            root: data.join("status-summaries"),
            cache: BTreeMap::new(),
            missions: BTreeMap::new(),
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
            match mission::load(&self.root, handle) {
                Ok(state) => {
                    changed |=
                        self.missions.get(handle).and_then(|m| m.current()) != state.current();
                    self.missions.insert(handle.into(), state);
                }
                Err(e) => log::warn!("mission cache: {e}"),
            }
        }
        if self.running.is_none() {
            let launch = self.last_launch.elapsed() >= Duration::from_secs(60);
            if launch {
                self.last_launch = Instant::now();
            }
            let root = self.root.clone();
            let (tx, rx) = mpsc::channel();
            self.running = Some(rx);
            std::thread::spawn(move || {
                let mut missions = Vec::new();
                for input in &inputs {
                    if input.mission.is_some() {
                        match mission::prepare(&root, input) {
                            Ok(state) if state.due(now) => missions.push((input, state)),
                            Ok(_) => {}
                            Err(e) => log::warn!("mission scan {}: {e}", input.handle),
                        }
                    }
                }
                if launch {
                    missions.sort_by_key(|(_, state)| (!state.requested, state.attempted_at_ms));
                    let count = missions.len().min(4);
                    for (input, state) in missions.into_iter().take(4) {
                        if let Err(e) = mission::refresh(&root, input, &state, now) {
                            log::warn!("mission summary {}: {e}", input.handle);
                        }
                    }
                    let mut statuses: Vec<_> = inputs
                        .iter()
                        .filter_map(|i| {
                            let c = load(&root, &i.handle).ok()?;
                            (c.due(now) && (i.active || c.automatic.is_none()))
                                .then_some((i, c.attempted_at_ms))
                        })
                        .collect();
                    statuses.sort_by_key(|(i, attempted)| (!i.active, *attempted));
                    for (input, _) in statuses.into_iter().take(4 - count) {
                        if let Err(e) = worker::refresh(&root, input, now) {
                            log::warn!("status summary {}: {e}", input.handle);
                        }
                    }
                }
                let _ = tx.send(());
                wake();
            });
        }
        changed
    }

    pub fn apply(&self, nodes: &mut [Node], now: i64) {
        for node in nodes {
            node.mission = node
                .terminal_handle
                .as_ref()
                .and_then(|h| self.missions.get(h))
                .and_then(|c| c.current().cloned());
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
    show_mission(ui, node, now, false);
    show_status(ui, node, now);
}

pub fn show_pane(ui: &mut eframe::egui::Ui, node: &Node, now: i64) {
    show_mission(ui, node, now, true);
    show_status(ui, node, now);
}

fn show_status(ui: &mut eframe::egui::Ui, node: &Node, now: i64) {
    if let Some(s) = &node.status_summary {
        crate::ui::chat::markdown_with_base(
            ui,
            &s.text,
            &|_| false,
            node.worktree_path.as_deref().map(std::path::Path::new),
        );
        ui.label(eframe::egui::RichText::new(s.stamp(now)).small().weak());
    }
}

/// The dwarf pane's status line: mission and status in one quiet box. The age stays visible
/// even when the summary is collapsed.
pub fn show_chat(ui: &mut eframe::egui::Ui, node: &Node, now: i64, collapsed: &mut bool) {
    use crate::ui::icons;
    use crate::ui::kit;
    use crate::ui::tokens::{self, Weight, radius, space, ty};
    use eframe::egui::{Align, CursorIcon, Frame, Layout, Margin, RichText, Sense, UiBuilder};

    if node.mission.is_none() && node.status_summary.is_none() {
        return;
    }
    let t = tokens::of(ui);
    ui.add_space(space::XS);
    Frame::new()
        .fill(t.p.hover)
        .corner_radius(radius::MD)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::XXS;
            if let Some(mission) = &node.mission {
                let text = RichText::new(&mission.text)
                    .font(ty::LABEL.resolve(ui.ctx()))
                    .color(t.p.text);
                crate::ui::file_links::label(ui, text, true);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::XS;
                    kit::text_line(ui, &mission.stamp(now), ty::SMALL, t.p.text_tertiary);
                    if kit::button(kit::Kind::Ghost, "↻")
                        .small()
                        .show(ui)
                        .on_hover_text("Rewrite the mission summary")
                        .clicked()
                    {
                        request_mission_rewrite(node);
                    }
                });
                if node.status_summary.is_some() {
                    ui.add_space(space::SM);
                }
            }
            let Some(summary) = &node.status_summary else {
                return;
            };
            // The whole line toggles the summary; the caret only shows which way.
            let (glyph, hover) = if *collapsed {
                (icons::CARET_RIGHT, "Expand status summary")
            } else {
                (icons::CARET_DOWN, "Collapse status summary")
            };
            let toggle = ui
                .scope_builder(UiBuilder::new().sense(Sense::click()), |ui| {
                    ui.style_mut().interaction.selectable_labels = false;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = space::SM;
                        kit::icon_text(ui, icons::SPARKLE, 13.0, t.p.accent_text);
                        kit::text_line(
                            ui,
                            "Status",
                            ty::SMALL.weight(Weight::Semibold),
                            t.p.text_secondary,
                        );
                        ui.spacing_mut().item_spacing.x = space::XS;
                        kit::text_line(ui, "·", ty::SMALL, t.p.text_tertiary);
                        kit::text_line(ui, &summary.stamp(now), ty::SMALL, t.p.text_tertiary);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            kit::icon_text(ui, glyph, 14.0, t.p.text_tertiary);
                        });
                    });
                })
                .response
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(hover);
            if toggle.clicked() {
                *collapsed = !*collapsed;
            }
            if !*collapsed {
                // Markdown wraps rows at the control height; here a row is one line of text.
                ui.spacing_mut().interact_size.y = ty::UI.line_height.unwrap_or(18.0);
                crate::ui::chat::markdown_with_base(
                    ui,
                    &summary.text,
                    &|_| false,
                    node.worktree_path.as_deref().map(std::path::Path::new),
                );
            }
        });
}

fn show_mission(ui: &mut eframe::egui::Ui, node: &Node, now: i64, rewrite: bool) {
    use eframe::egui::RichText;
    let Some(mission) = &node.mission else {
        return;
    };
    crate::ui::file_links::label(ui, RichText::new(&mission.text).strong(), true);
    ui.horizontal(|ui| {
        ui.label(RichText::new(mission.stamp(now)).small().weak());
        if rewrite
            && ui
                .small_button(RichText::new("↻").weak())
                .on_hover_text("Rewrite the mission summary")
                .clicked()
        {
            request_mission_rewrite(node);
        }
    });
}

fn request_mission_rewrite(node: &Node) {
    let Some(handle) = &node.terminal_handle else {
        return;
    };
    let root = crate::claude::hook::data_dir().join("status-summaries");
    if let Err(e) = mission::update(&root, handle, |c| c.requested = true) {
        log::warn!("mission rewrite request: {e}");
    }
}
