//! Manual presence controls. Only Karl's UI writes the shared state.
use crate::presence::{self, Presence, State};
use eframe::egui;
use std::path::PathBuf;

pub struct Panel {
    path: PathBuf,
    saved: Presence,
    error: Option<String>,
    editing: bool,
    note: String,
    back: String,
}
impl Panel {
    pub fn new(path: PathBuf) -> Self {
        let (saved, error) = match presence::load(&path) {
            Ok(value) => (value, None),
            Err(e) => (Presence::default(), Some(e)),
        };
        Self {
            path,
            saved,
            error,
            editing: false,
            note: String::new(),
            back: String::new(),
        }
    }
    pub fn show(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!(
                "{} · {}",
                crate::user::name(),
                self.saved.state.label()
            ));
            for state in [State::AtDesk, State::Away, State::Focus] {
                if ui
                    .selectable_label(self.saved.state == state, state.label())
                    .clicked()
                    && self.saved.state != state
                {
                    // A fresh state starts a fresh note/estimate; old away details must not follow Karl home.
                    self.commit(state, "", None);
                    self.editing = false;
                }
            }
            if ui.button("Details…").clicked() {
                self.note = self.saved.note.clone().unwrap_or_default();
                self.back = self
                    .saved
                    .back_at
                    .as_deref()
                    .and_then(|s| s.parse::<jiff::Timestamp>().ok())
                    .map(|t| {
                        t.to_zoned(jiff::tz::TimeZone::system())
                            .strftime("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default();
                self.editing = !self.editing;
            }
            if let Some(note) = &self.saved.note {
                ui.label(note);
            }
            if let Some(back) = &self.saved.back_at {
                let local = back
                    .parse::<jiff::Timestamp>()
                    .unwrap()
                    .to_zoned(jiff::tz::TimeZone::system());
                ui.weak(format!(
                    "Back around {} (estimate)",
                    local.strftime("%b %d %H:%M")
                ));
            }
        });
        if self.editing {
            ui.label("Note (optional, shared with agents)");
            ui.add(
                egui::TextEdit::singleline(&mut self.note)
                    .desired_width(360.0)
                    .char_limit(500),
            );
            ui.label("Back around (optional, local time: YYYY-MM-DD HH:MM)");
            ui.add(
                egui::TextEdit::singleline(&mut self.back)
                    .desired_width(240.0)
                    .hint_text("2026-12-07 17:30"),
            );
            ui.weak("Return time is an estimate. Only you change your status. Focus follows the away guidance; notification settings stay separate.");
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        self.saved.state != State::Unknown,
                        egui::Button::new("Save details"),
                    )
                    .clicked()
                {
                    match parse_back(&self.back) {
                        Ok(back) => {
                            let note = self.note.clone();
                            if self.commit(self.saved.state, &note, back) {
                                self.editing = false;
                            }
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
                if ui.button("Cancel").clicked() {
                    self.editing = false;
                }
            });
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
    }
    fn commit(&mut self, state: State, note: &str, back: Option<String>) -> bool {
        let result = self
            .saved
            .change(state, note, back, &jiff::Timestamp::now().to_string())
            .and_then(|next| {
                presence::save(&self.path, &next)?;
                Ok(next)
            });
        match result {
            Ok(next) => {
                self.saved = next;
                self.error = None;
                true
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }
}

fn parse_back(input: &str) -> Result<Option<String>, String> {
    if input.trim().is_empty() {
        return Ok(None);
    }
    let civil = jiff::civil::DateTime::strptime("%Y-%m-%d %H:%M", input.trim()).map_err(|_| {
        "Use YYYY-MM-DD HH:MM in your local timezone, or leave it empty.".to_owned()
    })?;
    let zoned = jiff::tz::TimeZone::system()
        .to_ambiguous_zoned(civil)
        .unambiguous()
        .map_err(|_| {
            "That local time is ambiguous or skipped by a clock change. Choose another time."
                .to_owned()
        })?;
    Ok(Some(zoned.timestamp().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_util::click_label;
    #[test]
    fn a_single_click_persists_presence_and_a_failed_write_leaves_the_ui_honest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(presence::FILE);
        let mut panel = Panel::new(path.clone());
        click_label("Away", |ui| panel.show(ui));
        assert_eq!(presence::load(&path).unwrap().state, State::Away);
        let mut restarted = Panel::new(path);
        click_label("At desk", |ui| restarted.show(ui));
        assert_eq!(restarted.saved.state, State::AtDesk);
        restarted.path = dir.path().into();
        click_label("Focus", |ui| restarted.show(ui));
        assert_eq!(restarted.saved.state, State::AtDesk);
        assert!(restarted.error.is_some());
    }
    #[test]
    fn details_save_cancel_and_invalid_time_preserve_the_chosen_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(presence::FILE);
        let mut panel = Panel::new(path.clone());
        click_label("Away", |ui| panel.show(ui));
        let since = panel.saved.since.clone();
        click_label("Details…", |ui| panel.show(ui));
        panel.note = "Lunch".into();
        panel.back = "later".into();
        click_label("Save details", |ui| panel.show(ui));
        assert!(panel.editing);
        assert!(panel.error.is_some());
        assert_eq!(presence::load(&path).unwrap().note, None);
        panel.back = "2026-12-07 17:30".into();
        click_label("Save details", |ui| panel.show(ui));
        assert!(!panel.editing);
        let stored = presence::load(&path).unwrap();
        assert_eq!(stored.note.as_deref(), Some("Lunch"));
        assert_eq!(stored.since, since);
        assert!(stored.back_at.is_some());
        click_label("Details…", |ui| panel.show(ui));
        panel.note = "Discard this".into();
        click_label("Cancel", |ui| panel.show(ui));
        assert_eq!(presence::load(&path).unwrap(), stored);
        click_label("At desk", |ui| panel.show(ui));
        let desk = presence::load(&path).unwrap();
        assert_eq!(desk.note, None);
        assert_eq!(desk.back_at, None);
    }

    #[test]
    fn return_time_is_optional_and_validated() {
        assert_eq!(parse_back(" ").unwrap(), None);
        assert!(
            parse_back("2026-12-07 17:30")
                .unwrap()
                .unwrap()
                .parse::<jiff::Timestamp>()
                .is_ok()
        );
        assert!(parse_back("later").is_err());
        assert!(parse_back("2026-02-30 12:00").is_err());
    }
}
