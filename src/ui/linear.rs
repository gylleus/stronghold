//! Assigned Linear issues; network work stays in the app's background reader.

use eframe::egui;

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
        let mut action = None;
        ui.horizontal(|ui| {
            ui.heading("Linear issues");
            if ui.button("Refresh").clicked() {
                action = Some(Action::Refresh);
            }
        });
        match cache.fetched_at_ms {
            Some(at) => {
                ui.weak(format!(
                    "Assigned to you · updated {} min ago",
                    now_ms.saturating_sub(at).max(0) / 60_000
                ));
            }
            None if error.is_some() => {
                ui.weak("No cached issues");
            }
            None => {
                ui.weak("Loading assigned issues from Orca…");
            }
        }
        if let Some(error) = error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        if let Some(notice) = &self.notice {
            ui.label(notice);
        }
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text("Filter by key, title or project…")
                .desired_width(f32::INFINITY),
        );
        let query = self.filter.to_lowercase();
        let mut shown = 0;
        egui::ScrollArea::vertical()
            .id_salt("linear-issues")
            .auto_shrink([false, false])
            .show(ui, |ui| {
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
                    let row = ui
                        .push_id(&issue.identifier, |ui| {
                            egui::Frame::new()
                                .inner_margin(8.0)
                                .fill(if selected {
                                    ui.visuals().selection.bg_fill.gamma_multiply(0.4)
                                } else {
                                    ui.visuals().faint_bg_color
                                })
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    let key_clicked = ui.link(&issue.identifier).clicked();
                                    let title_clicked = ui.link(&issue.title).clicked();
                                    if key_clicked || title_clicked {
                                        action = Some(Action::Open(issue.url.clone()));
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        if let Some(color) = issue
                                            .state
                                            .color
                                            .as_deref()
                                            .and_then(|c| egui::Color32::from_hex(c).ok())
                                        {
                                            ui.colored_label(color, "●");
                                        }
                                        ui.label(&issue.state.name);
                                        ui.weak(&issue.priority_label);
                                        if let Some(project) = &issue.project {
                                            ui.weak(&project.name);
                                        }
                                    });
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.button("Send to King").clicked() {
                                            action =
                                                Some(Action::SendToKing(issue.identifier.clone()));
                                        }
                                        if ui.button("Start dwarf").clicked() {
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
                    ui.add_space(6.0);
                }
                if shown == 0 && cache.fetched_at_ms.is_some() {
                    ui.weak(if cache.issues.is_empty() {
                        "No active issues assigned to you"
                    } else {
                        "No matching issues"
                    });
                }
            });
        action
    }
}

#[cfg(test)]
mod tests;
