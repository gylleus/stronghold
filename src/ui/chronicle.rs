//! Day-grouped durable history and the return-to-Stronghold summary.
use crate::history::{Event, Kind, Snapshot};
use crate::ui::icons;
use crate::ui::kit;
use crate::ui::tokens::{self, Tone, Weight, space, ty};
use eframe::egui::{self, Ui, vec2};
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
        let t = tokens::of(ui);
        kit::text_line(ui, "Clan chronicle", ty::TITLE, t.p.text);
        kit::text(
            ui,
            "What the clan finished, reported and merged",
            ty::SMALL,
            t.p.text_tertiary,
        );
        ui.add_space(space::XS);
        // ComboBoxes rather than kit::select: the dwarves list can be long, and only these scroll.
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
            kit::callout(ui, Tone::Warning, icons::WARNING, |ui| {
                kit::text(
                    ui,
                    "Some history records could not be read. Intact records are shown.",
                    ty::UI,
                    t.p.text,
                );
            });
        }
        ui.add_space(space::XS);
        kit::hairline(ui);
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
                        ui.add_space(space::LG);
                        kit::caption(ui, &day);
                        ui.add_space(space::XS);
                        previous = day;
                    }
                    ui.push_id(&event.id, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(0, space::SM as i8))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing = vec2(space::SM, space::XS);
                                ui.horizontal_wrapped(|ui| {
                                    kit::text_line(
                                        ui,
                                        &zoned
                                            .as_ref()
                                            .map(|z| z.strftime("%H:%M").to_string())
                                            .unwrap_or_default(),
                                        ty::SMALL,
                                        t.p.text_tertiary,
                                    );
                                    kit::pill(ui, kind_tone(event.kind), false, event.kind.label())
                                        .on_hover_text(if event.observed {
                                            "Time first observed by Stronghold"
                                        } else {
                                            "Time recorded by the source"
                                        });
                                    kit::text_line(ui, &event.label, ty::LABEL, t.p.text);
                                    kit::text_line(
                                        ui,
                                        event.repo.as_deref().unwrap_or("Unknown repo"),
                                        ty::SMALL,
                                        t.p.text_tertiary,
                                    );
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
                                    && kit::button(kit::Kind::Ghost, "Read report")
                                        .small()
                                        .show(ui)
                                        .clicked()
                                {
                                    self.detail = Some(event.clone());
                                }
                            });
                    });
                    shown += 1;
                }
                if shown == 0 {
                    kit::text(
                        ui,
                        "No history matches these filters yet.",
                        ty::UI,
                        t.p.text_tertiary,
                    );
                }
            });
        if let Some(event) = &self.detail {
            let mut visible = true;
            egui::Window::new("Chronicle entry")
                .id(egui::Id::new("chronicle-detail"))
                .open(&mut visible)
                .default_width(460.0)
                .show(ui.ctx(), |ui| {
                    ui.spacing_mut().item_spacing.y = space::SM;
                    kit::text(
                        ui,
                        &format!("{} · {}", event.kind.label(), event.label),
                        ty::LABEL.weight(Weight::Semibold),
                        t.p.text,
                    );
                    if let Some(report) = &event.report {
                        kit::text_line(ui, &report.kind, ty::SMALL, t.p.text_tertiary);
                    }
                    kit::text(ui, &event.summary, ty::BODY, t.p.text);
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
/// How an event kind reads at a glance.
fn kind_tone(kind: Kind) -> Tone {
    match kind {
        Kind::Merge | Kind::Finish | Kind::WrappedUp => Tone::Success,
        Kind::FailedRun => Tone::Danger,
        Kind::Report => Tone::Info,
        Kind::Summoned | Kind::Raised => Tone::Accent,
        Kind::Acknowledged => Tone::Neutral,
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
    let t = tokens::of(ui);
    let mut open = false;
    let mut dismiss = false;
    kit::card_frame(ui.ctx()).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::MD;
            kit::text_line(
                ui,
                "While you were away",
                ty::LABEL.weight(Weight::Semibold),
                t.p.text,
            );
            kit::text_line(ui, &summary.text(), ty::UI, t.p.text_secondary);
            open = ui.link("View Chronicle").clicked();
            dismiss = kit::button(kit::Kind::Ghost, "Dismiss")
                .small()
                .show(ui)
                .clicked();
        });
    });
    (open, dismiss)
}
