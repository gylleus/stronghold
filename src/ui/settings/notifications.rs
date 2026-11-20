//! The Notifications section: macOS and in-app pop-ups, a sound per severity with a volume and
//! "Test" buttons, the severity thresholds, quiet mode, and a test notification.

use std::path::PathBuf;

use eframe::egui;

use super::{PaneOutput, SettingsPane, form};
use crate::notify::{NotifySettings, Severity, Sound};
use crate::ui::tokens::{Tone, space};
use crate::ui::{icons, kit};

/// What the section shows besides the settings.
#[derive(Debug, Clone, Copy, Default)]
pub struct NotifyStatus<'a> {
    /// Notifications go through `UNUserNotificationCenter` (running from `Stronghold.app`).
    pub native: bool,
    /// The last error posting a notification or playing a sound.
    pub last_failure: Option<&'a str>,
    /// macOS alert sound names.
    pub system_sounds: &'a [String],
}

const CUSTOM: &str = "Custom file…";
const SELECT_WIDTH: f32 = 220.0;
const SLIDER_WIDTH: f32 = 140.0;

pub(super) fn section(
    pane: &mut SettingsPane,
    ui: &mut egui::Ui,
    status: &NotifyStatus<'_>,
    out: &mut PaneOutput,
) {
    let d = &mut pane.notify_draft;
    form::card(ui, "notify_quiet", |ui| {
        form::toggle_row(
            ui,
            "Quiet mode",
            Some("Only urgent notifications pop up or play a sound; the rest wait in the inbox."),
            &mut d.quiet,
        )
        .on_hover_text("Do not disturb");
    });
    form::group(ui, "Pop-ups");
    form::card(ui, "notify_popups", |ui| {
        let native_help = (!status.native).then_some(
            "Stronghold isn't running from Stronghold.app: macOS shows these under Script Editor \
             and clicking them can't reach Stronghold.",
        );
        form::toggle_row(ui, "macOS notifications", native_help, &mut d.native_popups);
        form::toggle_row(
            ui,
            "Pop-ups in the Stronghold window",
            None,
            &mut d.in_app_popups,
        );
        form::row(ui, "Pop up from", None, |ui| {
            severity_picker(ui, &mut d.popup_min)
        });
    });
    form::group(ui, "Sounds");
    let volume = d.volume_percent;
    form::card(ui, "notify_sounds", |ui| {
        form::row(ui, "Play sounds from", None, |ui| {
            severity_picker(ui, &mut d.sound_min)
        });
        for severity in Severity::ALL {
            let sound = d.sounds.get_mut(severity);
            form::row(ui, severity.title(), None, |ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                sound_picker(ui, severity, sound, status.system_sounds);
                if ui
                    .add_enabled(!sound.is_none(), form::action("Test").icon(icons::PLAY))
                    .clicked()
                {
                    out.test_sound = Some((sound.clone(), volume));
                }
            });
        }
        form::row(ui, "Volume", None, |ui| {
            kit::slider(ui, &mut d.volume_percent, 0..=100, SLIDER_WIDTH, |v| {
                format!("{v} %")
            })
        });
        form::toggle_row(
            ui,
            "Soft sound when an agent is done or needs input",
            None,
            &mut d.pop_sounds,
        )
        .on_hover_text("Plays with its pop in the hold; not in quiet mode");
    });
    form::group(ui, "Test");
    form::card(ui, "notify_test", |ui| {
        form::row(
            ui,
            "Send a test notification",
            Some("Goes through the whole flow with the settings above, saved or not."),
            |ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                for severity in Severity::ALL {
                    let label = format!("Test {}", severity.name());
                    if form::action(&label).show(ui).clicked() {
                        out.test_notification = Some((severity, d.clone()));
                    }
                }
            },
        );
    });
    if let Some(failure) = status.last_failure {
        form::callout(
            ui,
            Tone::Danger,
            &format!("Last delivery problem: {failure}"),
        );
    }
    form::note(
        ui,
        "Agents raise notifications with the stronghold MCP tool notify; clicking one selects \
         its agent and opens its link. The inbox is the bell in the top bar.",
    );
}

fn severity_picker(ui: &mut egui::Ui, value: &mut Severity) -> bool {
    let items = Severity::ALL.map(|s| (s, s.title()));
    form::segmented(ui, value, &items)
}

/// A sound choice in the picker; a custom file is one choice whatever its path.
#[derive(Clone, PartialEq)]
enum Pick {
    None,
    System(String),
    File,
}

fn sound_picker(ui: &mut egui::Ui, severity: Severity, sound: &mut Sound, system: &[String]) {
    ui.vertical(|ui| {
        let mut pick = match sound {
            Sound::None => Pick::None,
            Sound::System(name) => Pick::System(name.clone()),
            Sound::File(_) => Pick::File,
        };
        let mut options = vec![(Pick::None, "None")];
        options.extend(system.iter().map(|n| (Pick::System(n.clone()), n.as_str())));
        // A saved sound the system list lacks stays shown.
        if let Sound::System(name) = &*sound
            && !system.contains(name)
        {
            options.push((pick.clone(), name.as_str()));
        }
        options.push((Pick::File, CUSTOM));
        let id = ("notify_sound", severity.name());
        if kit::select(ui, id, SELECT_WIDTH, &mut pick, &options) {
            *sound = match pick {
                Pick::None => Sound::None,
                Pick::System(name) => Sound::System(name),
                Pick::File => Sound::File(PathBuf::new()),
            };
        }
        if let Sound::File(path) = sound {
            let mut text = path.display().to_string();
            let hint = "/path/to/sound.aiff (aiff, wav, mp3, m4a)";
            if kit::field(&mut text, hint)
                .width(SELECT_WIDTH)
                .show(ui)
                .changed()
            {
                *path = PathBuf::from(text.trim());
            }
        }
    });
}

impl SettingsPane {
    /// The notification settings in effect.
    pub fn notifications(&self) -> &NotifySettings {
        &self.applied.notifications
    }

    /// Saves quiet mode at once (the inbox menu and the palette), keeping the rest of the draft.
    pub fn set_quiet(&mut self, on: bool) -> NotifySettings {
        let mut next = self.applied.clone();
        next.notifications.quiet = on;
        self.commit(next);
        self.notify_draft.quiet = on;
        self.applied.notifications.clone()
    }

    pub(super) fn save_notifications(&mut self) -> Option<NotifySettings> {
        if let Err(e) = self.notify_draft.validate() {
            self.message = Some((true, e));
            return None;
        }
        let mut next = self.applied.clone();
        next.notifications = self.notify_draft.clone();
        self.commit(next);
        Some(self.applied.notifications.clone())
    }
}
