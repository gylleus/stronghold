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

/// A status line for Karl within set_status's limits, cut at a word.
pub fn bounded(text: &str) -> String {
    // A space, not nothing: words a tab or stray escape separated stay apart.
    let text: String = text
        .chars()
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect();
    let text = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(crate::plain_words::STATUS.lines)
        .collect::<Vec<_>>()
        .join("\n");
    clip_words(&text, crate::plain_words::STATUS.total)
}

/// Whether `report` replaces `current` as the dwarf's status: always while it needs Karl (as
/// the Needs panel decides), otherwise when newer than a summary the dwarf didn't set itself.
pub fn report_wins(
    report: &crate::agent_reports::Report,
    needs_karl: bool,
    current: Option<&Summary>,
) -> bool {
    needs_karl || current.is_none_or(|s| s.source != "agent" && report.at_ms > s.updated_at_ms)
}

/// A report as a status line; one that needs Karl shows its headline as the ask.
pub fn report_line(report: &crate::agent_reports::Report, needs_karl: bool) -> String {
    let text = bounded(&report.summary);
    if !needs_karl {
        return text;
    }
    bounded(&format!(
        "Needs Karl: {}",
        text.lines().next().unwrap_or_default()
    ))
}

/// `text` within `max` characters, cut at the last whitespace, without a dangling separator.
/// Cuts mid-word when a word cut would keep under half, so one long link can't empty it.
pub(crate) fn clip_words(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let head: String = text.chars().take(max + 1).collect();
    let cut = match head.rsplit_once(char::is_whitespace) {
        Some((cut, _)) if cut.chars().count() >= max / 2 => cut.to_owned(),
        _ => text.chars().take(max).collect(),
    };
    cut.trim_end_matches(|c: char| c.is_whitespace() || ",;:-—".contains(c))
        .to_owned()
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
/// Text cached under an older, longer budget comes back [`bounded`].
pub fn load(root: &Path, handle: &str) -> anyhow::Result<Cached> {
    let mut cached: Cached = match std::fs::read(file(root, handle)?) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Cached::default(),
        Err(e) => return Err(e.into()),
    };
    for summary in [&mut cached.automatic, &mut cached.explicit]
        .into_iter()
        .flatten()
    {
        summary.text = bounded(&summary.text);
    }
    Ok(cached)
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
    let before = (cached.explicit.clone(), cached.automatic.clone());
    edit(&mut cached);
    if root.ends_with("status-summaries")
        && let Some(dir) = root.parent()
    {
        for (old, new) in [(before.0, &cached.explicit), (before.1, &cached.automatic)] {
            if &old != new
                && let Some(summary) = new
                && let Err(e) = crate::messages::Store::new(dir).status(handle, summary)
            {
                log::warn!("mirroring dwarf status: {e}");
            }
        }
    }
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

/// The hold's hover tooltip: mission and status in full, no controls.
pub fn show(ui: &mut eframe::egui::Ui, node: &Node, now: i64) {
    use eframe::egui::RichText;
    if let Some(mission) = &node.mission {
        crate::ui::file_links::label(ui, RichText::new(&mission.text).strong(), true);
        ui.label(RichText::new(mission.stamp(now)).small().weak());
    }
    if let Some(s) = &node.status_summary {
        crate::ui::chat::markdown_with_base(
            ui,
            &s.text,
            &|_| false,
            node.worktree_path.as_deref().map(std::path::Path::new),
        );
        ui.label(RichText::new(s.stamp(now)).small().weak());
    }
}

/// The Details column's status box, with its own disclosure per dwarf.
pub fn show_pane(ui: &mut eframe::egui::Ui, node: &Node, now: i64) {
    let id = eframe::egui::Id::new(("status_collapsed", &node.id));
    let mut collapsed = ui.data(|d| d.get_temp(id)).unwrap_or(true);
    status_box(ui, node, now, &mut collapsed);
    ui.data_mut(|d| d.insert_temp(id, collapsed));
}

/// The dwarf pane's status box, under the pane header.
pub fn show_chat(ui: &mut eframe::egui::Ui, node: &Node, now: i64, collapsed: &mut bool) {
    if node.mission.is_some() || node.status_summary.is_some() {
        ui.add_space(crate::ui::tokens::space::XS);
        status_box(ui, node, now, collapsed);
    }
}

/// Collapsed: one row with the status's first sentence (the mission's without a status).
/// Expanded: the row is a title over the mission and the full status, in the same box.
fn status_box(ui: &mut eframe::egui::Ui, node: &Node, now: i64, collapsed: &mut bool) {
    use crate::ui::kit;
    use crate::ui::tokens::{self, radius, space, ty};
    use eframe::egui::{Frame, Margin, RichText};

    let (title, text, at) = match (&node.status_summary, &node.mission) {
        (Some(s), _) => ("Status", s.text.as_str(), s.updated_at_ms),
        (None, Some(m)) => ("Mission", m.text.as_str(), m.updated_at_ms),
        (None, None) => return,
    };
    let t = tokens::of(ui);
    Frame::new()
        .fill(t.p.hover)
        .corner_radius(radius::MD)
        .inner_margin(Margin::symmetric(space::LG as i8, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Minutes at the finest: a seconds count wouldn't tick between repaints.
            let age = (at != 0).then(|| match now - at {
                ..60_000 => "now".to_owned(),
                age => crate::ui::clan_view::format_age(age),
            });
            if header(ui, title, text, age.as_deref(), *collapsed).clicked() {
                *collapsed = !*collapsed;
            }
            if *collapsed {
                return;
            }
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
            }
            if let Some(summary) = &node.status_summary {
                if node.mission.is_some() {
                    ui.add_space(space::SM);
                }
                // Markdown wraps rows at the control height; here a row is one line of text.
                ui.spacing_mut().interact_size.y = ty::UI.line_height.unwrap_or(18.0);
                crate::ui::chat::markdown_with_base(
                    ui,
                    &summary.text,
                    &|_| false,
                    node.worktree_path.as_deref().map(std::path::Path::new),
                );
                kit::text_line(
                    ui,
                    &format!("Status · {}", summary.stamp(now)),
                    ty::SMALL,
                    t.p.text_tertiary,
                );
            }
            ui.add_space(space::MD);
        });
}

/// The box's clickable top row, painted so the text truncates and the age sits flush right.
fn header(
    ui: &mut eframe::egui::Ui,
    title: &str,
    text: &str,
    age: Option<&str>,
    collapsed: bool,
) -> eframe::egui::Response {
    use crate::ui::tokens::{self, Weight, height, radius, space, ty};
    use crate::ui::{icons, kit};
    use eframe::egui::{CursorIcon, Sense, WidgetInfo, WidgetType, pos2, text::TextWrapping, vec2};

    const ICON: f32 = 14.0;
    let t = tokens::of(ui);
    let (line, font, color, caret) = if collapsed {
        (headline(text), ty::UI, t.p.text, icons::CARET_RIGHT)
    } else {
        let font = ty::SMALL.weight(Weight::Semibold);
        (
            title.to_owned(),
            font,
            t.p.text_secondary,
            icons::CARET_DOWN,
        )
    };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height::MD), Sense::click());
    let cy = rect.center().y;
    let painter = ui.painter();
    kit::paint_icon(
        painter,
        pos2(rect.left() + ICON / 2.0, cy),
        icons::SPARKLE,
        ICON,
        t.p.accent_text,
    );
    let caret_color = if response.hovered() {
        t.p.text_secondary
    } else {
        t.p.text_tertiary
    };
    kit::paint_icon(
        painter,
        pos2(rect.right() - ICON / 2.0, cy),
        caret,
        ICON,
        caret_color,
    );
    let mut right = rect.right() - ICON - space::SM;
    if let Some(age) = age {
        let g = kit::galley(ui, age, ty::SMALL, t.p.text_tertiary);
        right -= g.size().x;
        painter.galley(pos2(right, cy - g.size().y / 2.0), g, t.p.text_tertiary);
        right -= space::MD;
    }
    let left = rect.left() + ICON + space::MD;
    let mut job = kit::job(ui.ctx(), &line, font, color, 0.0);
    job.wrap = TextWrapping::truncate_at_width((right - left).max(0.0));
    let g = painter.layout_job(job);
    painter.galley(pos2(left, cy - g.size().y / 2.0), g, color);
    if response.has_focus() {
        kit::focus_ring(ui, rect.expand2(vec2(space::LG, 0.0)), radius::MD);
    }
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &line));
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if collapsed { text } else { "Collapse" })
}

/// The first sentence of `text`'s first non-blank line, without the markdown markers a
/// report's summary may carry.
fn headline(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .replace("**", "")
        .replace('`', "");
    crate::voice::tts::split_sentences(&line)
        .into_iter()
        .next()
        .unwrap_or_default()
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
