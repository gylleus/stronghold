//! The Voice section: the talk-to-the-King hotkey, speaking replies, the King's voice
//! (voice, speed, volume, a test button) and the two speech models. Edits go to the draft;
//! the pane shows Save / Revert once it differs from the saved settings.

use eframe::egui;

use super::{PaneOutput, form};
use crate::ui::dictation::SHORTCUT as DICTATION_SHORTCUT;
use crate::ui::icons;
use crate::ui::kit;
use crate::ui::tokens::{Tone, space};
use crate::voice::models::{PARAKEET_SIZE_LABEL, kokoro};
use crate::voice::settings::{TALK_HOTKEYS, VoiceSettings, hotkey_label};
use crate::voice::tts::Voice;

const SLIDER_WIDTH: f32 = 140.0;

/// Said by the "Test voice" button.
pub const TEST_SENTENCE: &str = "Hi {user}. This is how I will sound when I answer you.";

/// A speech model's state, for the Models rows.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ModelStatus {
    #[default]
    Missing,
    /// On disk; the text says where or whether it is loaded.
    Installed(String),
    Downloading(Option<f32>),
    Unpacking,
    Failed(String),
}

/// Which model a download button asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceModel {
    /// Parakeet speech-to-text.
    Speech,
    /// Kokoro, the King's voice.
    Voice,
}

/// What the section shows besides the settings.
#[derive(Debug, Clone, Default)]
pub struct VoiceStatus<'a> {
    /// Kokoro voices by id.
    pub voices: &'a [Voice],
    pub speech_model: ModelStatus,
    /// Why the speech model is missing, when Stronghold knows.
    pub speech_note: Option<&'a str>,
    pub voice_model: ModelStatus,
    /// Why the talk hotkey could not be registered.
    pub hotkey_error: Option<&'a str>,
}

/// Label of the Kokoro download button.
pub fn voice_download_label() -> String {
    format!("Download King voice ({})", kokoro::SIZE_LABEL)
}

/// Label of the Parakeet download button.
pub fn speech_download_label() -> String {
    format!("Download speech model ({PARAKEET_SIZE_LABEL})")
}

/// Draws the voice settings form, editing `draft`.
pub fn voice_section(
    ui: &mut egui::Ui,
    draft: &mut VoiceSettings,
    status: &VoiceStatus<'_>,
    out: &mut PaneOutput,
) {
    kit::section_header(ui, "Talk to the King", None, |_| {});
    ui.add_space(space::XS);
    form::card(ui, "voice_talk", |ui| {
        form::row(ui, "Hold to talk", None, |ui| {
            hotkey_picker(ui, &mut draft.talk_hotkey)
        });
        form::toggle_row(
            ui,
            "Speak replies",
            Some("Speak all of the King's replies"),
            &mut draft.speak_replies,
        )
        .on_hover_text("Replies to voice messages are always spoken");
        let dictation =
            format!("Hold {DICTATION_SHORTCUT} in Stronghold to dictate into the focused field");
        form::row(ui, "Dictation", Some(&dictation), |ui| {
            kit::kbd(ui, DICTATION_SHORTCUT)
        });
        form::toggle_row(
            ui,
            "Hands-free calls",
            Some("On a call with a dwarf, just talk; no need to hold the key"),
            &mut draft.hands_free_calls,
        )
        .on_hover_text(
            "Talking over the dwarf stops its voice. A lone \"yeah\" or \"mhm\" is ignored unless \
             it answers the dwarf's question. Mute the call's microphone from the pill.",
        );
    });
    form::note(
        ui,
        &format!(
            "Hold {} anywhere, even with Stronghold in the background, and release to send. His \
             reply to a voice message is spoken; press the hotkey, Esc or any key in Stronghold to \
             stop him.",
            draft.talk_hotkey_label()
        ),
    );
    if let Some(err) = status.hotkey_error {
        form::callout(ui, Tone::Danger, err);
    }

    form::group(ui, "The King's voice");
    let installed = matches!(status.voice_model, ModelStatus::Installed(_));
    form::card(ui, "voice_voice", |ui| {
        form::row(ui, "Voice", None, |ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            voice_picker(ui, &mut draft.voice, status.voices);
            if ui
                .add_enabled(installed, form::action("Test voice").icon(icons::PLAY))
                .on_hover_text(format!(
                    "Says \"{}\" with the settings above",
                    crate::user::fill(TEST_SENTENCE)
                ))
                .on_disabled_hover_text("Download the King's voice first")
                .clicked()
            {
                out.test_voice = Some(draft.clone());
            }
        });
        form::row(ui, "Speed", None, |ui| {
            kit::slider(ui, &mut draft.speed_percent, 50..=200, SLIDER_WIDTH, |v| {
                format!("{v}%")
            })
        });
        form::row(ui, "Volume", None, |ui| {
            kit::slider(ui, &mut draft.volume_percent, 0..=100, SLIDER_WIDTH, |v| {
                format!("{v}%")
            })
        });
    });

    form::group(ui, "Speech models");
    form::card(ui, "voice_models", |ui| {
        form::row(ui, "Speech recognition (Parakeet)", None, |ui| {
            if model_row(ui, &status.speech_model, &speech_download_label()) {
                out.download = Some(VoiceModel::Speech);
            }
        });
        form::row(ui, "King's voice (Kokoro)", None, |ui| {
            if model_row(ui, &status.voice_model, &voice_download_label()) {
                out.download = Some(VoiceModel::Voice);
            }
        });
    });
    if let Some(note) = status.speech_note {
        form::callout(ui, Tone::Warning, note);
    }
    for (model, state) in [
        ("Speech recognition", &status.speech_model),
        ("King's voice", &status.voice_model),
    ] {
        if let ModelStatus::Failed(err) = state {
            form::callout(ui, Tone::Danger, &format!("{model}: failed: {err}"));
        }
    }
    form::note(ui, "Downloaded only when you ask. Both run on this Mac.");
}

fn hotkey_picker(ui: &mut egui::Ui, hotkey: &mut String) {
    let current = hotkey_label(hotkey);
    let mut options: Vec<(String, &str)> = TALK_HOTKEYS
        .iter()
        .map(|(value, label)| ((*value).to_owned(), *label))
        .collect();
    // One set in the file stays shown.
    if !options.iter().any(|(value, _)| value == hotkey) {
        options.push((hotkey.clone(), &current));
    }
    kit::select(ui, "voice_talk_hotkey", 140.0, hotkey, &options);
}

/// English voices first, then the rest, each list in model order.
pub fn ordered_voices(voices: &[Voice]) -> Vec<&Voice> {
    let (mut english, other): (Vec<&Voice>, Vec<&Voice>) =
        voices.iter().partition(|v| v.is_english());
    english.extend(other);
    english
}

fn voice_picker(ui: &mut egui::Ui, name: &mut String, voices: &[Voice]) {
    let (mut english, mut other) = (Vec::new(), Vec::new());
    for voice in ordered_voices(voices) {
        let option = (voice.name.clone(), voice.label());
        if voice.is_english() {
            english.push(option);
        } else {
            other.push(option);
        }
    }
    // A voice the model doesn't list (set in the file) stays shown.
    if !english.iter().chain(&other).any(|(value, _)| value == name) {
        english.insert(0, (name.clone(), name.clone()));
    }
    let groups = [
        ("", english.as_slice()),
        (
            "Other languages (read English text with an accent)",
            other.as_slice(),
        ),
    ];
    kit::select_groups(ui, "voice_voice", 260.0, name, &groups, "");
}

/// A model's state; returns whether its download was asked for.
pub(super) fn model_row(ui: &mut egui::Ui, status: &ModelStatus, download_label: &str) -> bool {
    let mut download = false;
    ui.spacing_mut().item_spacing.x = space::SM;
    match status {
        ModelStatus::Installed(detail) => {
            kit::dot(ui, Tone::Success);
            form::value(ui, detail);
        }
        ModelStatus::Missing => {
            form::value(ui, "Not downloaded");
            download = form::action(download_label).show(ui).clicked();
        }
        ModelStatus::Downloading(progress) => {
            ui.spinner();
            match progress {
                Some(p) => {
                    ui.add(
                        egui::ProgressBar::new(*p)
                            .desired_width(160.0)
                            .show_percentage(),
                    );
                }
                None => {
                    form::value(ui, "Downloading…");
                }
            }
        }
        ModelStatus::Unpacking => {
            ui.spinner();
            form::value(ui, "Unpacking…");
        }
        ModelStatus::Failed(err) => {
            kit::pill(ui, Tone::Danger, true, "Failed").on_hover_text(err);
            download = form::action("Retry").show(ui).clicked();
        }
    }
    download
}
