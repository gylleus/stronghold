//! Keyboard settings edit all shortcuts for an action together, with validation on Save.

use eframe::egui;

use super::{SettingsPane, save_row};
use crate::ui::keys::bindings::{DEFINITIONS, Settings};

pub(super) fn section(pane: &mut SettingsPane, ui: &mut egui::Ui) {
    ui.label("Type a shortcut, such as Cmd+], Option+Down or F6. Separate alternatives with ;. Leave a field empty to disable it.");
    ui.weak("Letters are case-sensitive. Cmd shortcuts work in inputs except Backspace, which keeps its editing action; other keys require leaving the input first. Closing sessions always requires leaving the input.");
    let changed = pane.keyboard_draft != pane.applied.keyboard;
    let (save, revert) = save_row(ui, pane, changed, "Save keybindings");
    if save {
        pane.save_keyboard();
    }
    if revert {
        pane.keyboard_draft = pane.applied.keyboard.clone();
    }
    if ui.button("Restore all defaults").clicked() {
        pane.keyboard_draft = Settings::default();
    }
    if let Err(error) = pane.keyboard_draft.compile(&pane.applied.voice.talk_hotkey) {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    ui.separator();
    egui::Grid::new("keyboard_settings")
        .num_columns(3)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            for definition in DEFINITIONS {
                ui.label(definition.title);
                let mut text = pane.keyboard_draft.text(definition).to_owned();
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut text)
                            .id_salt(definition.id)
                            .desired_width(240.0)
                            .hint_text("Unbound"),
                    )
                    .changed()
                {
                    pane.keyboard_draft
                        .overrides
                        .insert(definition.id.into(), text);
                }
                if ui
                    .add_enabled(
                        pane.keyboard_draft.overrides.contains_key(definition.id),
                        egui::Button::new("Default"),
                    )
                    .clicked()
                {
                    pane.keyboard_draft.overrides.remove(definition.id);
                }
                ui.end_row();
            }
        });
    ui.separator();
    ui.label("Fixed shortcuts");
    ui.weak("⌘K / opens the palette; ⌘E dictates; ⌘O opens the terminal in Orca; ⌘L (Ctrl+L on other platforms) focuses the selected dwarf's input at the end of its draft. Enter, Esc, Tab and standard text-editing shortcuts stay available. Mouse side buttons navigate selection history.");
    ui.weak(format!(
        "Talk to the King: {} (change it in Voice settings).",
        pane.applied.voice.talk_hotkey_label()
    ));
}

impl SettingsPane {
    fn save_keyboard(&mut self) -> bool {
        let bindings = match self.keyboard_draft.compile(&self.applied.voice.talk_hotkey) {
            Ok(bindings) => bindings,
            Err(error) => {
                self.message = Some((true, error));
                return false;
            }
        };
        let mut next = self.applied.clone();
        next.keyboard = self.keyboard_draft.clone();
        self.commit(next);
        self.bindings = bindings;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::keys::KeyCommand;

    #[test]
    fn save_reload_revert_and_defaults_keep_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut pane = SettingsPane::load(Some(path.clone()));
        pane.set_focus_new(false);
        pane.keyboard_draft
            .overrides
            .insert("next_node".into(), "Option+Down".into());
        pane.keyboard_draft
            .overrides
            .insert("prev_node".into(), String::new());
        assert!(pane.save_keyboard());
        let mut pane = SettingsPane::load(Some(path));
        assert!(!pane.spawn().focus_new);
        assert_eq!(pane.bindings().label(KeyCommand::PrevNode), "Unbound");
        assert_ne!(pane.bindings().label(KeyCommand::NextNode), "⌘] / j");
        pane.keyboard_draft
            .overrides
            .insert("next_node".into(), "F6".into());
        pane.open_section(super::super::Section::Keyboard);
        assert_eq!(pane.keyboard_draft.overrides["next_node"], "Option+Down");
        pane.keyboard_draft = Settings::default();
        assert!(pane.save_keyboard());
        assert_eq!(pane.bindings().label(KeyCommand::NextNode), "⌘] / j");
    }

    #[test]
    fn conflicts_cannot_change_applied_or_saved_bindings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut pane = SettingsPane::load(Some(path.clone()));
        assert!(pane.save_keyboard());
        let saved = std::fs::read(&path).unwrap();
        pane.keyboard_draft
            .overrides
            .insert("next_node".into(), "Cmd+[".into());
        assert!(!pane.save_keyboard());
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        assert_eq!(pane.bindings().label(KeyCommand::NextNode), "⌘] / j");
        assert!(pane.message.as_ref().unwrap().0);
    }
}
