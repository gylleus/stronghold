//! Saved shortcut overrides, compiled once when settings load or are saved.

use std::collections::BTreeMap;

use eframe::egui::{Event, Key, Modifiers, PointerButton};
use serde::{Deserialize, Serialize};

use super::KeyCommand;

pub struct Definition {
    pub id: &'static str,
    pub title: &'static str,
    pub command: KeyCommand,
    pub defaults: &'static str,
}

macro_rules! definitions {
    ($(($id:literal, $title:literal, $command:expr, $defaults:literal)),* $(,)?) => {
        pub const DEFINITIONS: &[Definition] = &[$(Definition {
            id: $id, title: $title, command: $command, defaults: $defaults,
        }),*];
    };
}

use KeyCommand::*;
definitions![
    ("next_node", "Next dwarf", NextNode, "Cmd+]; j"),
    ("prev_node", "Previous dwarf", PrevNode, "Cmd+[; k"),
    (
        "history_back",
        "Selection history: back",
        HistoryBack,
        "Cmd+Backspace"
    ),
    (
        "history_forward",
        "Selection history: forward",
        HistoryForward,
        "Cmd+Shift+Backspace"
    ),
    ("next_run", "Next run", NextRun, "J"),
    ("prev_run", "Previous run", PrevRun, "K"),
    ("next_repo", "Next repo", NextRepo, "]"),
    ("prev_repo", "Previous repo", PrevRepo, "["),
    ("focus_input", "Focus terminal input", FocusInput, "i"),
    ("open_in_orca", "Open terminal in Orca", OpenInOrca, "o"),
    ("fit", "Fit hold to screen", Fit, "f"),
    (
        "resting_area",
        "Collapse / expand resting area",
        ToggleRestingArea,
        "z"
    ),
    ("help", "Keyboard shortcut help", ToggleHelp, "?"),
    (
        "close",
        "Close selected dwarves / whole tabs…",
        CloseSession,
        "Cmd+Delete; Backspace; Delete; x"
    ),
    ("chat", "Open / close King chat", ToggleChat, "Cmd+J"),
    ("reviews", "Open / close Reviews", ToggleReviews, "Cmd+R"),
    ("show_hold", "Switch to Hold", ShowHold, "Cmd+Shift+H"),
    ("show_files", "Switch to Files", ShowFiles, "Cmd+Shift+F"),
    ("show_board", "Switch to Board", ShowBoard, "Cmd+Shift+B"),
    ("whip", "Whip selected dwarves", Whip, "w"),
    ("settings", "Open Settings", OpenSettings, "Cmd+Comma"),
    ("reports", "Open Reports", OpenReports, "Cmd+Shift+R"),
    (
        "audience_1",
        "Audience slot 1: jump, or add/remove selected",
        QueueSlot(1),
        "Cmd+1"
    ),
    (
        "audience_2",
        "Audience slot 2: jump, or add/remove selected",
        QueueSlot(2),
        "Cmd+2"
    ),
    (
        "audience_3",
        "Audience slot 3: jump, or add/remove selected",
        QueueSlot(3),
        "Cmd+3"
    ),
    (
        "audience_4",
        "Audience slot 4: jump, or add/remove selected",
        QueueSlot(4),
        "Cmd+4"
    ),
    (
        "audience_5",
        "Audience slot 5: jump, or add/remove selected",
        QueueSlot(5),
        "Cmd+5"
    ),
    (
        "audience_6",
        "Audience slot 6: jump, or add/remove selected",
        QueueSlot(6),
        "Cmd+6"
    ),
    (
        "audience_7",
        "Audience slot 7: jump, or add/remove selected",
        QueueSlot(7),
        "Cmd+7"
    ),
    (
        "audience_8",
        "Audience slot 8: jump, or add/remove selected",
        QueueSlot(8),
        "Cmd+8"
    ),
    (
        "audience_9",
        "Audience slot 9: jump, or add/remove selected",
        QueueSlot(9),
        "Cmd+9"
    ),
    (
        "audience_leave",
        "Leave Audience",
        QueueSlot(0),
        "§; °; `; ~; Backtick"
    ),
];

/// Missing entries inherit defaults; an empty entry disables that action's shortcuts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub overrides: BTreeMap<String, String>,
}

impl Settings {
    pub fn text(&self, definition: &Definition) -> &str {
        self.overrides
            .get(definition.id)
            .map_or(definition.defaults, String::as_str)
    }

    pub fn compile(&self, talk_hotkey: &str) -> Result<Bindings, String> {
        for id in self.overrides.keys() {
            if !DEFINITIONS.iter().any(|d| d.id == id) {
                return Err(format!("Unknown keyboard action: {id}"));
            }
        }
        let mut entries: Vec<(KeyCommand, Shortcut)> = Vec::new();
        for definition in DEFINITIONS {
            let shortcuts = parse_list(self.text(definition))
                .map_err(|e| format!("{}: {e}", definition.title))?;
            for shortcut in shortcuts {
                if let Some(reason) = shortcut.reserved(talk_hotkey) {
                    return Err(format!(
                        "{}: {} is reserved for {reason}",
                        definition.title,
                        shortcut.label()
                    ));
                }
                if let Some((other, _)) = entries.iter().find(|(command, binding)| {
                    *command != definition.command && binding.overlaps(&shortcut)
                }) {
                    let other = DEFINITIONS.iter().find(|d| d.command == *other).unwrap();
                    return Err(format!(
                        "{} and {} both use {}",
                        other.title,
                        definition.title,
                        shortcut.label()
                    ));
                }
                entries.push((definition.command, shortcut));
            }
        }
        Ok(Bindings { entries })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Shortcut {
    Text(String),
    Key(Key, Modifiers),
}

fn parse_list(text: &str) -> Result<Vec<Shortcut>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    text.split(';')
        .map(|text| Shortcut::parse(text.trim()))
        .collect()
}

impl Shortcut {
    fn parse(text: &str) -> Result<Self, String> {
        if text.chars().count() == 1 {
            return Ok(Self::Text(text.to_owned()));
        }
        let mut parts: Vec<_> = text.split('+').map(str::trim).collect();
        let name = parts.pop().filter(|s| !s.is_empty()).ok_or("Missing key")?;
        let mut modifiers = Modifiers::NONE;
        for modifier in parts {
            match modifier.to_ascii_lowercase().as_str() {
                "cmd" | "command" | "super" => modifiers.command = true,
                "ctrl" | "control" => modifiers.ctrl = true,
                "alt" | "option" => modifiers.alt = true,
                "shift" => modifiers.shift = true,
                _ => {
                    return Err(format!(
                        "Unknown modifier {modifier:?}; use Cmd, Ctrl, Option or Shift"
                    ));
                }
            }
        }
        let name = name
            .strip_prefix("Key")
            .or_else(|| name.strip_prefix("Digit"))
            .unwrap_or(name);
        let name = match name {
            "Backquote" => "Backtick",
            "BracketLeft" => "OpenBracket",
            "BracketRight" => "CloseBracket",
            _ => name,
        };
        let key = Key::from_name(name)
            .or_else(|| Key::from_name(&name.to_uppercase()))
            .or_else(|| {
                Key::ALL
                    .iter()
                    .copied()
                    .find(|key| key.name().eq_ignore_ascii_case(name))
            })
            .ok_or_else(|| format!("Unknown key {name:?}; try Cmd+], Option+Down or F6"))?;
        if matches!(
            key,
            Key::ShiftLeft
                | Key::ShiftRight
                | Key::ControlLeft
                | Key::ControlRight
                | Key::AltLeft
                | Key::AltRight
                | Key::SuperLeft
                | Key::SuperRight
        ) {
            return Err("A shortcut needs a key as well as modifiers".into());
        }
        // Shift+J and J mean the same text shortcut; it follows the keyboard layout.
        if modifiers == Modifiers::SHIFT
            && name.len() == 1
            && name.chars().all(|c| c.is_ascii_alphabetic())
        {
            return Ok(Self::Text(name.to_ascii_uppercase()));
        }
        Ok(Self::Key(key, modifiers))
    }

    fn matches(&self, event: &Event) -> bool {
        match (self, event) {
            (Self::Text(expected), Event::Text(text)) => expected == text,
            (
                Self::Key(expected, want),
                Event::Key {
                    key,
                    physical_key,
                    modifiers,
                    pressed: true,
                    ..
                },
            ) => {
                let bracket =
                    want.command && matches!(expected, Key::OpenBracket | Key::CloseBracket);
                (*expected == *key
                    || ((bracket || *expected == Key::Backtick)
                        && *physical_key == Some(*expected)))
                    && want.command == modifiers.command
                    && want.ctrl == modifiers.ctrl
                    && want.shift == modifiers.shift
                    && (bracket || want.alt == modifiers.alt)
            }
            _ => false,
        }
    }

    fn works_in_input(&self) -> bool {
        // Backspace belongs to the editor, including delete-to-line-start on macOS.
        matches!(self, Self::Key(key, modifiers) if modifiers.command && *key != Key::Backspace)
    }

    fn overlaps(&self, other: &Self) -> bool {
        match other {
            Self::Text(text) => {
                self.matches(&Event::Text(text.clone()))
                    || match self {
                        Self::Key(key, modifiers) if modifiers.is_none() => {
                            Key::from_name(text) == Some(*key)
                        }
                        _ => false,
                    }
            }
            Self::Key(key, modifiers) => {
                self.matches(&Event::Key {
                    key: *key,
                    physical_key: None,
                    modifiers: *modifiers,
                    pressed: true,
                    repeat: false,
                }) || other.overlaps_text(self)
            }
        }
    }

    fn overlaps_text(&self, other: &Self) -> bool {
        matches!((self, other), (Self::Key(key, m), Self::Text(text)) if m.is_none() && Key::from_name(text) == Some(*key))
    }

    fn label(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Key(key, m) => format!(
                "{}{}{}{}{}",
                if m.ctrl { "⌃" } else { "" },
                if m.alt { "⌥" } else { "" },
                if m.command { "⌘" } else { "" },
                if m.shift { "⇧" } else { "" },
                match key {
                    Key::Backspace => "⌫",
                    Key::Delete => "⌦",
                    Key::ArrowDown => "↓",
                    Key::ArrowUp => "↑",
                    Key::ArrowLeft => "←",
                    Key::ArrowRight => "→",
                    _ => key.symbol_or_name(),
                }
            ),
        }
    }

    fn reserved(&self, talk_hotkey: &str) -> Option<&'static str> {
        let fixed = [
            ("Escape", "leaving inputs and closing dialogs"),
            ("Enter", "confirming or sending input"),
            ("Tab", "moving keyboard focus"),
            ("Shift+Tab", "moving keyboard focus"),
            ("Cmd+Enter", "sending input"),
            ("Up", "panning the hold"),
            ("Down", "panning the hold"),
            ("Left", "panning the hold"),
            ("Right", "panning the hold"),
            ("Cmd+K", "the command palette"),
            ("/", "the command palette"),
            ("Cmd+E", "dictation"),
            ("Cmd+O", "opening the terminal in Orca"),
            ("Cmd+L", "focusing the selected dwarf's input"),
            ("Cmd+Shift+M", "showing Stronghold"),
            ("Cmd+A", "select all"),
            ("Cmd+C", "copy"),
            ("Cmd+V", "paste"),
            ("Cmd+X", "cut"),
            ("Cmd+Z", "undo"),
            ("Cmd+Shift+Z", "redo"),
            ("Cmd+Q", "quitting the app"),
            ("Cmd+W", "closing a window"),
            ("Cmd+H", "hiding the app"),
            ("Cmd+M", "minimizing the window"),
            ("Cmd+Backtick", "switching windows"),
            (talk_hotkey, "Talk to the King (Voice settings)"),
        ];
        fixed.into_iter().find_map(|(text, reason)| {
            Self::parse(text)
                .ok()
                .filter(|binding| self.overlaps(binding))
                .map(|_| reason)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bindings {
    entries: Vec<(KeyCommand, Shortcut)>,
}

impl Default for Bindings {
    fn default() -> Self {
        static DEFAULT: std::sync::LazyLock<Bindings> = std::sync::LazyLock::new(|| {
            Settings::default()
                .compile(crate::voice::settings::DEFAULT_TALK_HOTKEY)
                .expect("default keyboard bindings are valid")
        });
        DEFAULT.clone()
    }
}

impl Bindings {
    pub fn command_for_event(&self, event: &Event, text_focused: bool) -> Option<KeyCommand> {
        match event {
            Event::Key {
                key: Key::Escape,
                modifiers,
                pressed: true,
                ..
            } if modifiers.is_none() => return Some(Escape),
            Event::Key {
                key: Key::Enter,
                modifiers,
                pressed: true,
                ..
            } if modifiers.is_none() && !text_focused => return Some(OpenPanel),
            Event::PointerButton {
                button: PointerButton::Extra1,
                pressed: true,
                ..
            } => return Some(HistoryBack),
            Event::PointerButton {
                button: PointerButton::Extra2,
                pressed: true,
                ..
            } => return Some(HistoryForward),
            _ => {}
        }
        self.entries.iter().find_map(|(command, binding)| {
            (binding.matches(event)
                && (!text_focused || (binding.works_in_input() && *command != CloseSession)))
                .then_some(*command)
        })
    }

    pub fn label(&self, command: KeyCommand) -> String {
        let labels: Vec<_> = self
            .entries
            .iter()
            .filter(|(c, _)| *c == command)
            .map(|(_, b)| b.label())
            .collect();
        if labels.is_empty() {
            "Unbound".into()
        } else {
            labels.join(" / ")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::keys::take_commands_with;
    use eframe::egui;

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            modifiers,
            pressed: true,
            repeat: false,
        }
    }

    fn settings(overrides: &[(&str, &str)]) -> Settings {
        Settings {
            overrides: overrides
                .iter()
                .map(|(id, text)| (id.to_string(), text.to_string()))
                .collect(),
        }
    }

    fn compile(settings: &Settings) -> Result<Bindings, String> {
        settings.compile(crate::voice::settings::DEFAULT_TALK_HOTKEY)
    }

    #[test]
    fn view_shortcuts_work_in_inputs_and_can_be_remapped() {
        for (key_code, command) in [(Key::H, ShowHold), (Key::F, ShowFiles), (Key::B, ShowBoard)] {
            for typing in [false, true] {
                assert_eq!(
                    Bindings::default().command_for_event(
                        &key(key_code, Modifiers::COMMAND | Modifiers::SHIFT),
                        typing
                    ),
                    Some(command)
                );
            }
        }
        let bindings = compile(&settings(&[
            ("show_hold", "Cmd+Shift+Y"),
            ("show_files", "Cmd+Shift+G"),
        ]))
        .unwrap();
        assert_eq!(
            bindings.command_for_event(&key(Key::G, Modifiers::COMMAND | Modifiers::SHIFT), true),
            Some(ShowFiles)
        );
        assert_eq!(
            bindings.command_for_event(&key(Key::F, Modifiers::COMMAND | Modifiers::SHIFT), false),
            None
        );
    }

    #[test]
    fn remapping_replaces_all_aliases_and_empty_disables() {
        let bindings = compile(&settings(&[
            ("next_node", "Option+Down"),
            ("prev_node", ""),
            ("history_back", ""),
            ("history_forward", ""),
        ]))
        .unwrap();
        assert_eq!(
            bindings.command_for_event(&key(Key::ArrowDown, Modifiers::ALT), false),
            Some(NextNode)
        );
        assert_eq!(
            bindings.command_for_event(&key(Key::ArrowDown, Modifiers::ALT), true),
            None
        );
        for event in [
            key(Key::CloseBracket, Modifiers::COMMAND),
            Event::Text("j".into()),
            key(Key::OpenBracket, Modifiers::COMMAND),
            Event::Text("k".into()),
        ] {
            assert_eq!(bindings.command_for_event(&event, false), None);
        }
        assert_eq!(bindings.label(NextNode), "⌥↓");
        assert_eq!(bindings.label(PrevNode), "Unbound");
        assert_eq!(
            Bindings::default()
                .command_for_event(&key(Key::CloseBracket, Modifiers::COMMAND), true),
            Some(NextNode)
        );
    }

    #[test]
    fn swaps_are_valid_but_conflicts_aliases_and_reserved_keys_are_rejected() {
        assert!(compile(&settings(&[("next_node", "k"), ("prev_node", "j")])).is_ok());
        for shortcut in [
            "Cmd+[",
            "Cmd+Option+[",
            "Shift+j",
            "Cmd+K",
            "Cmd+L",
            "/",
            "Cmd+E",
            "Cmd+C",
            "Cmd+Shift+E",
            "Cmd+Shift+M",
            "Tab",
            "Enter",
            "Down",
            "Cmd+Enter",
        ] {
            assert!(
                compile(&settings(&[("next_node", shortcut)])).is_err(),
                "{shortcut}"
            );
        }
        for shortcut in ["Hyper+N", "Cmd+", "Cmd+NotAKey", "F6;"] {
            assert!(
                compile(&settings(&[("next_node", shortcut)])).is_err(),
                "{shortcut}"
            );
        }
        let custom = settings(&[("next_node", "Option+Backtick")]);
        assert!(custom.compile("alt+Backquote").is_err());
        assert!(custom.compile("control+alt+Space").is_ok());
        assert!(compile(&settings(&[("typo", "F6")])).is_err());
    }

    #[test]
    fn defaults_cover_every_configurable_command_and_old_files_keep_them() {
        for command in KeyCommand::ALL {
            if !matches!(command, Escape | OpenPanel) {
                assert!(
                    DEFINITIONS.iter().any(|d| d.command == command),
                    "{command:?}"
                );
            }
        }
        let old: crate::whip::Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(compile(&old.keyboard).unwrap(), Bindings::default());
        let custom = settings(&[("next_node", "Cmd+F6; n")]);
        let saved = serde_json::to_string(&custom).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&saved).unwrap(), custom);
    }

    #[test]
    fn custom_keys_respect_input_focus_and_consume_paired_text_once() {
        let bindings = compile(&settings(&[
            ("next_node", "Cmd+F6; n"),
            ("close", "Cmd+F7"),
        ]))
        .unwrap();
        let ctx = egui::Context::default();
        let mut draft = "unfinished".to_owned();
        let id = egui::Id::new("custom-shortcut-input");
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.add(egui::TextEdit::multiline(&mut draft).id(id))
                .request_focus();
        });
        output.textures_delta.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    key(Key::F6, Modifiers::COMMAND),
                    Event::Text("n".into()),
                    key(Key::F7, Modifiers::COMMAND),
                    Event::Text("n".into()),
                ],
                ..Default::default()
            },
            |ui| {
                assert!(ui.ctx().text_edit_focused());
                assert_eq!(take_commands_with(ui.ctx(), &bindings), [NextNode]);
                // The key that could close sessions is not consumed from a text input.
                assert_eq!(
                    ui.input(|i| i.events.clone()),
                    [key(Key::F7, Modifiers::COMMAND), Event::Text("n".into())]
                );
                ui.add(egui::TextEdit::multiline(&mut draft).id(id));
            },
        );
        output.textures_delta.clear();
        assert_eq!(draft, "unfinishedn");
        assert_eq!(
            bindings.command_for_event(&key(Key::F7, Modifiers::COMMAND), false),
            Some(CloseSession)
        );
    }

    #[test]
    fn remapped_audience_removal_does_not_require_the_iso_key() {
        let bindings = compile(&settings(&[("audience_leave", "p")])).unwrap();
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![key(Key::P, Modifiers::NONE), Event::Text("p".into())],
                ..Default::default()
            },
            |ui| assert_eq!(take_commands_with(ui.ctx(), &bindings), [QueueSlot(0)]),
        );
        output.textures_delta.clear();
    }

    #[test]
    fn palette_labels_follow_saved_and_disabled_bindings() {
        use crate::ui::commands::{ActionContext, ActionId, shortcut};
        let cx = ActionContext {
            bindings: compile(&settings(&[
                ("next_node", "F6"),
                ("chat", ""),
                ("settings", "F8"),
            ]))
            .unwrap(),
            ..Default::default()
        };
        assert_eq!(shortcut(ActionId::NextNode, &cx).as_deref(), Some("F6"));
        assert_eq!(
            shortcut(ActionId::OpenChat, &cx).as_deref(),
            Some("Unbound")
        );
        assert_eq!(shortcut(ActionId::Settings, &cx).as_deref(), Some("F8"));
    }
}
