//! Day-grouped durable history and the return-to-Stronghold summary.
use crate::history::{Event, Kind, Snapshot};
use eframe::egui::{self, Ui};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Panel {
    repo: Option<String>,
    dwarf: Option<String>,
    detail: Option<Event>,
}
impl Panel {
    pub fn show(&mut self, ui: &mut Ui, history: &Snapshot) -> Option<String> {
        let mut open = None;
        ui.heading("Clan chronicle");
        ui.weak("What the clan finished, reported and merged");
        ui.horizontal_wrapped(|ui| {
            let repos: BTreeSet<_> = history
                .events
                .iter()
                .filter(|e| e.visible())
                .map(|e| e.repo.as_deref().unwrap_or("Unknown repo").to_owned())
                .collect();
            filter(
                ui,
                "chronicle-repo",
                "All repos",
                &mut self.repo,
                repos.into_iter().map(|r| (r.clone(), r)),
            );
            let dwarves: std::collections::BTreeMap<_, _> = history
                .events
                .iter()
                .filter(|e| e.visible())
                .map(|e| (e.dwarf.clone(), e.label.clone()))
                .collect();
            filter(
                ui,
                "chronicle-dwarf",
                "All dwarves",
                &mut self.dwarf,
                dwarves.into_iter(),
            );
        });
        if history.incomplete {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Some history records could not be read. Intact records are shown.",
            );
        }
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("chronicle-entries")
            .show(ui, |ui| {
                let mut previous = String::new();
                let mut shown = 0;
                for event in history.events.iter().rev().filter(|e| {
                    e.visible()
                        && self
                            .repo
                            .as_deref()
                            .is_none_or(|r| Some(r) == e.repo.as_deref().or(Some("Unknown repo")))
                        && self.dwarf.as_deref().is_none_or(|d| d == e.dwarf)
                }) {
                    let zoned = jiff::Timestamp::from_millisecond(event.at_ms)
                        .ok()
                        .map(|t| t.to_zoned(jiff::tz::TimeZone::system()));
                    let day = zoned
                        .as_ref()
                        .map(|z| z.strftime("%A, %e %B %Y").to_string())
                        .unwrap_or_else(|| "Unknown date".into());
                    if day != previous {
                        ui.add_space(12.0);
                        ui.strong(&day);
                        ui.add_space(6.0);
                        previous = day;
                    }
                    ui.push_id(&event.id, |ui| {
                        egui::Frame::new().inner_margin(8).show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.weak(
                                    zoned
                                        .as_ref()
                                        .map(|z| z.strftime("%H:%M").to_string())
                                        .unwrap_or_default(),
                                );
                                ui.strong(event.kind.label())
                                    .on_hover_text(if event.observed {
                                        "Time first observed by Stronghold"
                                    } else {
                                        "Time recorded by the source"
                                    });
                                ui.label(&event.label);
                                ui.weak(event.repo.as_deref().unwrap_or("Unknown repo"));
                            });
                            if ui.link(&event.summary).clicked() {
                                if let Some(url) = &event.url {
                                    open = Some(url.clone());
                                } else {
                                    self.detail = Some(event.clone());
                                }
                            }
                            if event.url.is_some()
                                && event.report.is_some()
                                && ui.small_button("Read report").clicked()
                            {
                                self.detail = Some(event.clone());
                            }
                        });
                    });
                    shown += 1;
                }
                if shown == 0 {
                    ui.weak("No history matches these filters yet.");
                }
            });
        if let Some(event) = &self.detail {
            let mut visible = true;
            egui::Window::new("Chronicle entry")
                .id(egui::Id::new("chronicle-detail"))
                .open(&mut visible)
                .default_width(460.0)
                .show(ui.ctx(), |ui| {
                    ui.strong(format!("{} · {}", event.kind.label(), event.label));
                    if let Some(report) = &event.report {
                        ui.weak(&report.kind);
                    }
                    ui.label(&event.summary);
                    if let Some(url) = &event.url
                        && ui.link("Open linked PR or report").clicked()
                    {
                        open = Some(url.clone());
                    }
                });
            if !visible {
                self.detail = None;
            }
        }
        open
    }
}
fn filter(
    ui: &mut Ui,
    id: &str,
    all: &str,
    selected: &mut Option<String>,
    choices: impl Iterator<Item = (String, String)>,
) {
    let choices: Vec<_> = choices.collect();
    let label = selected
        .as_ref()
        .and_then(|s| choices.iter().find(|(id, _)| id == s))
        .map(|(_, label)| label.as_str())
        .unwrap_or(all);
    egui::ComboBox::from_id_salt(id)
        .selected_text(label)
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, all);
            for (id, label) in choices {
                ui.selectable_value(selected, Some(id), label);
            }
        });
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub merged: usize,
    pub reports: usize,
    pub questions: usize,
    pub failed: usize,
    pub finishes: usize,
}
impl Summary {
    pub fn since(history: &Snapshot, since: i64, until: i64) -> Self {
        let mut result = Self::default();
        let mut failed = BTreeSet::new();
        for e in history
            .events
            .iter()
            .filter(|e| e.visible() && e.at_ms > since && e.at_ms <= until)
        {
            match e.kind {
                Kind::Merge => result.merged += 1,
                Kind::Finish => result.finishes += 1,
                Kind::Report if e.report.as_ref().is_some_and(|r| r.kind == "question") => {
                    result.questions += 1
                }
                Kind::Report => result.reports += 1,
                Kind::FailedRun => {
                    failed.insert(e.run_id.as_deref().unwrap_or(&e.id));
                }
                _ => {}
            }
        }
        result.failed = failed.len();
        result
    }
    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        for (count, singular, plural) in [
            (self.merged, "merged", "merged"),
            (self.reports, "new report", "new reports"),
            (self.questions, "question", "questions"),
            (self.failed, "run failed", "runs failed"),
            (self.finishes, "finished", "finished"),
        ] {
            if count > 0 {
                parts.push(format!(
                    "{count} {}",
                    if count == 1 { singular } else { plural }
                ));
            }
        }
        if parts.is_empty() {
            "No new activity recorded.".into()
        } else {
            parts.join(" · ")
        }
    }
}
/// Returns (open Chronicle, dismiss).
pub fn away_card(ui: &mut Ui, summary: &Summary) -> (bool, bool) {
    let mut open = false;
    let mut dismiss = false;
    egui::Frame::group(ui.style())
        .inner_margin(12)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("While you were away");
                ui.label(summary.text());
                open = ui.link("View Chronicle").clicked();
                dismiss = ui.small_button("Dismiss").clicked();
            });
        });
    (open, dismiss)
}
