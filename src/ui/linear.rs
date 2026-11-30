//! Assigned Linear issues; network work stays in the app's background reader.

use eframe::egui;

use crate::ui::tokens::{self, Tone, space, ty};
use crate::ui::widgets::{self, hint};
use crate::ui::{icons, kit};

use crate::linear::Cache;

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Refresh,
    Open(String),
    SendToKing(String),
    StartDwarf(String),
}

#[derive(Default)]
pub struct LinearPane {
    filter: String,
    selected: Option<String>,
    scroll_to_selected: bool,
    pub notice: Option<String>,
}

impl LinearPane {
    pub fn select(&mut self, key: String) {
        self.notice = None;
        self.filter.clear();
        self.selected = Some(key);
        self.scroll_to_selected = true;
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        cache: &Cache,
        error: Option<&str>,
        now_ms: i64,
    ) -> Option<Action> {
        let t = tokens::of(ui);
        let mut action = None;
        ui.spacing_mut().item_spacing.y = space::SM;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            kit::text_line(ui, "Linear issues", ty::TITLE, t.p.text);
            if kit::button(kit::Kind::Ghost, "Refresh")
                .small()
                .show(ui)
                .clicked()
            {
                action = Some(Action::Refresh);
            }
        });
        let status = match cache.fetched_at_ms {
            Some(at) => format!(
                "Assigned to you · updated {} min ago",
                now_ms.saturating_sub(at).max(0) / 60_000
            ),
            None if error.is_some() => "No cached issues".to_owned(),
            None => "Loading assigned issues from Orca…".to_owned(),
        };
        hint(ui, &status);
        if let Some(error) = error {
            widgets::callout_text(ui, Tone::Warning, error);
        }
        if let Some(notice) = &self.notice {
            kit::text(ui, notice, ty::UI, t.p.text);
        }
        kit::field(&mut self.filter, "Filter by key, title or project…")
            .icon(icons::SEARCH)
            .show(ui);
        let query = self.filter.to_lowercase();
        let mut shown = 0;
        egui::ScrollArea::vertical()
            .id_salt("linear-issues")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = space::SM;
                for issue in &cache.issues {
                    let fields = format!(
                        "{} {} {}",
                        issue.identifier,
                        issue.title,
                        issue.project.as_ref().map_or("", |p| &p.name)
                    )
                    .to_lowercase();
                    if !query.split_whitespace().all(|word| fields.contains(word)) {
                        continue;
                    }
                    shown += 1;
                    let selected = self.selected.as_ref() == Some(&issue.identifier);
                    let mut frame = kit::card_frame(ui.ctx());
                    if selected {
                        frame = frame.stroke(egui::Stroke::new(1.0, t.p.accent));
                    }
                    let row = ui
                        .push_id(&issue.identifier, |ui| {
                            frame
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = space::XS;
                                    let key = link(
                                        ui,
                                        &issue.identifier,
                                        ty::MONO_SMALL,
                                        t.p.text_tertiary,
                                    );
                                    let title = link(ui, &issue.title, ty::LABEL, t.p.text);
                                    if key.clicked() || title.clicked() {
                                        action = Some(Action::Open(issue.url.clone()));
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = space::SM;
                                        if let Some(color) = issue
                                            .state
                                            .color
                                            .as_deref()
                                            .and_then(|c| egui::Color32::from_hex(c).ok())
                                        {
                                            kit::tint_dot(ui, color);
                                        }
                                        kit::text_line(
                                            ui,
                                            &issue.state.name,
                                            ty::SMALL,
                                            t.p.text_secondary,
                                        );
                                        let dim = |ui: &mut egui::Ui, text: &str| {
                                            kit::text_line(ui, text, ty::SMALL, t.p.text_tertiary);
                                        };
                                        dim(ui, &issue.priority_label);
                                        if let Some(project) = &issue.project {
                                            dim(ui, &project.name);
                                        }
                                    });
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = space::SM;
                                        if kit::button(kit::Kind::Ghost, "Send to King")
                                            .small()
                                            .show(ui)
                                            .clicked()
                                        {
                                            action =
                                                Some(Action::SendToKing(issue.identifier.clone()));
                                        }
                                        if kit::button(kit::Kind::Secondary, "Start dwarf")
                                            .small()
                                            .show(ui)
                                            .clicked()
                                        {
                                            action =
                                                Some(Action::StartDwarf(issue.identifier.clone()));
                                        }
                                    });
                                })
                                .response
                        })
                        .inner;
                    if selected && self.scroll_to_selected {
                        row.scroll_to_me(Some(egui::Align::Center));
                        self.scroll_to_selected = false;
                    }
                }
                if shown == 0 && cache.fetched_at_ms.is_some() {
                    hint(
                        ui,
                        if cache.issues.is_empty() {
                            "No active issues assigned to you"
                        } else {
                            "No matching issues"
                        },
                    );
                }
            });
        action
    }
}

/// Clickable text with a pointing-hand cursor.
fn link(ui: &mut egui::Ui, text: &str, font: tokens::Font, color: egui::Color32) -> egui::Response {
    let job = kit::job(ui.ctx(), text, font, color, ui.available_width());
    ui.add(egui::Label::new(job).sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests;
