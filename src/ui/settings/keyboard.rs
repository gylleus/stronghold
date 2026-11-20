//! Keyboard settings edit all shortcuts for an action together, with validation on Save.

use eframe::egui;

use super::{SettingsPane, form};
use crate::ui::keys::bindings::{DEFINITIONS, Settings};
use crate::ui::kit;
use crate::ui::tokens::{Tone, space};

pub(super) fn section(pane: &mut SettingsPane, ui: &mut egui::Ui) {
    form::note(
        ui,
        "Letters are case-sensitive. Cmd shortcuts work in inputs except Backspace, which keeps \
         its editing action; other keys require leaving the input first. Closing sessions always \
         requires leaving the input.",
    );
    if let Err(error) = pane.keyboard_draft.compile(&pane.applied.voice.talk_hotkey) {
        form::callout(ui, Tone::Danger, &error);
    }
    ui.add_space(space::LG);
    let mut restore = false;
    kit::section_header(ui, "Shortcuts", None, |ui| {
        restore = kit::button(kit::Kind::Ghost, "Restore all defaults")
            .small()
            .show(ui)
            .clicked();
    });
    if restore {
        pane.keyboard_draft = Settings::default();
    }
    ui.add_space(space::XS);
    let draft = &mut pane.keyboard_draft;
    form::card(ui, "keyboard_bindings", |ui| {
        for definition in DEFINITIONS {
            form::row(ui, definition.title, None, |ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                let mut text = draft.text(definition).to_owned();
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut text)
                            .id_salt(definition.id)
                            .desired_width(240.0)
                            .hint_text("Unbound"),
                    )
                    .changed()
                {
                    draft.overrides.insert(definition.id.into(), text);
                }
                let overridden = draft.overrides.contains_key(definition.id);
                if ui
                    .add_enabled(overridden, kit::button(kit::Kind::Ghost, "Default").small())
                    .clicked()
                {
                    draft.overrides.remove(definition.id);
                }
            });
        }
    });
    form::group(ui, "Fixed shortcuts");
    form::note(
        ui,
        "⌘K / opens the palette; ⌘E dictates; ⌘O opens the terminal in Orca; ⌘L (Ctrl+L on \
         other platforms) focuses the selected dwarf's input at the end of its draft. Enter, Esc, \
         Tab and standard text-editing shortcuts stay available. Mouse side buttons navigate \
         selection history.",
    );
    form::note(
        ui,
        &format!(
            "Talk to the King: {} (change it in Voice settings).",
            pane.applied.voice.talk_hotkey_label()
        ),
    );
}

impl SettingsPane {
    pub(super) fn save_keyboard(&mut self) -> bool {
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
