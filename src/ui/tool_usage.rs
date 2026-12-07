//! Tool counts in the Ledger, loaded off the UI thread.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::tool_usage::{Journal, Tool};
use crate::ui::kit::{self, Kind};
use eframe::egui::{self, Ui};

pub struct Panel {
    pub days: i64,
    pub dwarves: BTreeMap<String, String>,
    filter: String,
    unused_only: bool,
    journal: Option<Journal>,
    tools: Vec<Tool>,
    observed: BTreeMap<String, String>,
    evaluated_days: Option<i64>,
    error: Option<String>,
    root: Option<PathBuf>,
    pending: Option<Receiver<Result<Journal, String>>>,
    refreshed: Option<Instant>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            days: 7,
            dwarves: BTreeMap::new(),
            filter: String::new(),
            unused_only: false,
            journal: None,
            tools: Vec::new(),
            observed: BTreeMap::new(),
            evaluated_days: None,
            error: None,
            root: (!cfg!(test)).then(crate::tool_usage::default_dir),
            pending: None,
            refreshed: None,
        }
    }
}

impl Panel {
    /// An isolated snapshot for offscreen QA; never touches the user's journal.
    pub fn preview(journal: Journal, dwarves: BTreeMap<String, String>) -> Self {
        Self {
            journal: Some(journal),
            dwarves,
            root: None,
            ..Self::default()
        }
    }

    pub fn set_clan(&mut self, snapshot: &crate::model::ClanSnapshot) {
        self.dwarves = snapshot
            .nodes
            .iter()
            .filter_map(|node| {
                node.terminal_handle
                    .as_ref()
                    .map(|handle| (format!("term:{handle}"), node.label.clone()))
            })
            .collect();
    }

    fn refresh(&mut self, ui: &Ui, now: i64) {
        if let Some(pending) = &self.pending {
            match pending.try_recv() {
                Ok(result) => {
                    match result {
                        Ok(journal) => {
                            self.journal = Some(journal);
                            self.evaluated_days = None;
                            self.error = None;
                        }
                        Err(error) => {
                            self.error = Some(error);
                            self.journal = None;
                        }
                    }
                    self.pending = None;
                    self.refreshed = Some(Instant::now());
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("Tool usage reader stopped".into());
                    self.journal = None;
                    self.pending = None;
                    self.refreshed = Some(Instant::now());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.pending.is_none()
            && self
                .refreshed
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
            && let Some(root) = self.root.clone()
        {
            let (send, receive) = mpsc::channel();
            let ctx = ui.ctx().clone();
            match std::thread::Builder::new()
                .name("tool-usage-reader".into())
                .spawn(move || {
                    let result = crate::tool_usage::read(&root, now).map_err(|e| e.to_string());
                    let _ = send.send(result);
                    ctx.request_repaint();
                }) {
                Ok(_) => self.pending = Some(receive),
                Err(error) => {
                    self.error = Some(error.to_string());
                    self.refreshed = Some(Instant::now());
                }
            }
        }
        ui.ctx().request_repaint_after(Duration::from_secs(10));
    }

    pub fn show(&mut self, ui: &mut Ui, now: i64) {
        self.refresh(ui, now);
        ui.horizontal_wrapped(|ui| {
            let selected = [1, 7, 30]
                .iter()
                .position(|days| *days == self.days)
                .unwrap_or(1);
            if let Some(index) = kit::segmented(ui, &["24h", "7d", "30d"], selected) {
                self.days = [1, 7, 30][index];
            }
            if kit::button(Kind::Secondary, "Refresh counts")
                .small()
                .show(ui)
                .clicked()
            {
                self.refreshed = None;
            }
            if self.pending.is_some() {
                ui.spinner();
            }
        });
        ui.label("Stronghold MCP calls • all repositories");
        ui.weak("Ledger MCP, slackmsg, slack-sub and skills are not tracked.");
        if let Some(error) = &self.error {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("Counts unavailable: {error}"),
            );
            return;
        }
        let Some(journal) = &self.journal else {
            ui.weak("Loading tool counts…");
            return;
        };
        if let Some(started) = journal.started_ms {
            let date = jiff::Timestamp::from_millisecond(started)
                .map(|t| t.strftime("%Y-%m-%d %H:%M UTC").to_string())
                .unwrap_or_default();
            ui.weak(format!("Recording began {date}. Updated every 10 seconds."));
        } else {
            ui.label("No calls recorded yet. Install this build and restart dwarf MCP sessions to begin.");
        }
        if journal.incomplete(now, self.days) {
            ui.colored_label(ui.visuals().warn_fg_color, "Partial coverage: recording started within this window or the storage cap trimmed history.");
        }
        ui.weak(
            "Zero means no recorded calls in this window. Older MCP processes are not covered.",
        );
        if self.evaluated_days != Some(self.days) {
            self.tools = journal.tools(now, self.days);
            self.observed = journal
                .events
                .iter()
                .filter(|event| event.dwarf != "(unattributed)")
                .map(|event| (event.dwarf.clone(), event.dwarf.clone()))
                .collect();
            self.evaluated_days = Some(self.days);
        }
        let tools = &self.tools;
        let calls: u64 = tools.iter().map(|tool| tool.counts.calls).sum();
        let errors: u64 = tools.iter().map(|tool| tool.counts.errors).sum();
        let unused = tools.iter().filter(|tool| tool.counts.calls == 0).count();
        ui.label(format!(
            "{calls} calls · {errors} errors · {unused} tools with no calls"
        ));
        ui.horizontal_wrapped(|ui| {
            kit::field(&mut self.filter, "Find a tool")
                .width(200.0)
                .show(ui);
            if kit::checkbox(ui, self.unused_only, "No calls only").clicked() {
                self.unused_only = !self.unused_only;
            }
        });
        let mut dwarves = self.observed.clone();
        dwarves.extend(self.dwarves.clone());
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("tool-usage-results")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut shown = 0;
                for tool in tools {
                    if !tool
                        .name
                        .to_lowercase()
                        .contains(&self.filter.to_lowercase())
                        || (self.unused_only && tool.counts.calls != 0)
                    {
                        continue;
                    }
                    shown += 1;
                    let label = format!(
                        "{} — {} calls · {} errors",
                        tool.name, tool.counts.calls, tool.counts.errors
                    );
                    let mut label = egui::RichText::new(label);
                    if tool.counts.calls == 0 {
                        label = label.color(ui.visuals().warn_fg_color);
                    }
                    egui::CollapsingHeader::new(label)
                        .id_salt(("tool", &tool.name))
                        .show(ui, |ui| {
                            breakdown(ui, tool, &dwarves);
                        });
                }
                if shown == 0 {
                    ui.weak("No tools match this filter.");
                }
            });
    }
}

fn breakdown(ui: &mut Ui, tool: &Tool, dwarves: &BTreeMap<String, String>) {
    for (id, counts) in &tool.dwarves {
        let name = dwarves.get(id).unwrap_or(id);
        ui.label(format!(
            "{name}: {} calls · {} errors",
            counts.calls, counts.errors
        ))
        .on_hover_text(id);
    }
    let never: Vec<_> = dwarves
        .iter()
        .filter(|(id, _)| !tool.dwarves.contains_key(*id))
        .map(|(_, name)| name.as_str())
        .collect();
    ui.label(format!(
        "No recorded calls: {}",
        if never.is_empty() {
            "none in known roster".into()
        } else {
            never.join(", ")
        }
    ));
    ui.weak("Roster: current dwarves plus callers retained in the journal; no lifetime claim.");
    for (repo, counts) in &tool.repos {
        ui.weak(format!("{repo}: {} calls", counts.calls));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakdown_names_non_callers_and_keeps_unattributed_separate() {
        use crate::ui::test_util::{after_clicks, text_center};
        let journal = Journal {
            events: vec![crate::tool_usage::Event {
                tool: "clan_status".into(),
                dwarf: "term:ragna".into(),
                repo: "myrstack".into(),
                at_ms: 0,
                ok: false,
            }],
            ..Default::default()
        };
        let mut panel = Panel::preview(
            journal,
            BTreeMap::from([
                ("term:ragna".into(), "Ragna Tallyhorn".into()),
                ("term:ulf".into(), "Ulf Lanewright".into()),
            ]),
        );
        let output = after_clicks(&["clan_status — 1 calls · 1 errors"], |ui| {
            panel.show(ui, 0)
        });
        assert!(text_center(&output, "Ragna Tallyhorn: 1 calls · 1 errors").is_some());
        assert!(text_center(&output, "No recorded calls: Ulf Lanewright").is_some());
        let output = after_clicks(&["No calls only"], |ui| panel.show(ui, 0));
        assert!(text_center(&output, "clan_status — 1 calls · 1 errors").is_none());
        assert!(text_center(&output, "attention_queue — 0 calls · 0 errors").is_some());
    }

    #[test]
    fn windows_and_unused_filter_are_interactive() {
        let mut panel = Panel::preview(Journal::default(), BTreeMap::new());
        crate::ui::test_util::click_label("24h", |ui| panel.show(ui, 0));
        assert_eq!(panel.days, 1);
        crate::ui::test_util::click_label("30d", |ui| panel.show(ui, 0));
        assert_eq!(panel.days, 30);
        crate::ui::test_util::click_label("No calls only", |ui| panel.show(ui, 0));
        assert!(panel.unused_only);
    }
}
