//! Talk-to-the-King UI: the pill inside the window (with buttons) and the small always-on-top
//! overlay window shown while Stronghold is in the background ("● Listening…" with a level
//! meter, then transcribing, thinking and speaking). The overlay never takes focus or clicks.
//! During a voice call with a dwarf both show the call instead ("📞 Sir Quill is working…"),
//! and the pill has a hang-up button and, hands-free, a mute button.

use std::time::Duration;

use eframe::egui::{self, Color32, RichText};

use super::dictation::level_meter;
use super::settings::voice::{speech_download_label, voice_download_label};
use crate::voice::call::CallPhase;
use crate::voice::models::ORCA_SWITCHED_NOTE;
use crate::voice::talk::TalkPhase;

/// Size of the overlay window, in points.
pub const OVERLAY_SIZE: egui::Vec2 = egui::vec2(340.0, 40.0);
/// Gap between the top of the screen and the overlay (clears the menu bar).
const OVERLAY_TOP: f32 = 38.0;

/// A message the pill shows between turns.
#[derive(Debug, Clone, PartialEq)]
pub enum TalkNotice<'a> {
    Info(&'a str),
    Error(&'a str),
    /// Parakeet is not on disk: offer its download. `orca_switched`: Orca's copy was there before
    /// Orca moved to a model Stronghold can't read.
    SpeechModelMissing {
        orca_switched: bool,
    },
    /// Kokoro is not on disk: offer its download.
    VoiceMissing,
    Downloading {
        voice: bool,
        progress: Option<f32>,
    },
    DownloadFailed {
        voice: bool,
        error: &'a str,
    },
}

/// What the pill and overlay show.
#[derive(Debug, Clone, PartialEq)]
pub struct TalkView<'a> {
    pub phase: TalkPhase,
    /// Input level in 0..=1 while listening.
    pub level: f32,
    pub elapsed: Duration,
    /// The talk hotkey's label, e.g. `⌘⇧E`.
    pub hotkey: &'a str,
    pub notice: Option<TalkNotice<'a>>,
    /// The open voice call, if any.
    pub call: Option<CallView<'a>>,
}

/// How the call hears the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallEars {
    /// Only while the talk hotkey is held.
    PushToTalk,
    /// Hands-free, waiting for speech.
    Listening,
    /// Hands-free, and the user is talking.
    Hearing,
    /// Hands-free, muted from the pill.
    Muted,
}

/// The open call as the pill shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallView<'a> {
    /// The dwarf's name.
    pub name: &'a str,
    pub phase: CallPhase,
    pub ears: CallEars,
    /// What hands-free just heard and did not send ("yeah").
    pub dropped: Option<&'a str>,
}

impl CallView<'_> {
    /// The user is talking (not shown while the dwarf speaks: on speakers, the microphone
    /// hears the dwarf too).
    fn hearing(&self) -> bool {
        self.ears == CallEars::Hearing
            && !matches!(self.phase, CallPhase::Speaking | CallPhase::Sending)
    }

    fn hands_free(&self) -> bool {
        matches!(self.ears, CallEars::Listening | CallEars::Hearing)
    }
}

impl TalkView<'_> {
    /// Whether there is anything to show.
    pub fn visible(&self) -> bool {
        self.phase != TalkPhase::Idle || self.notice.is_some() || self.call.is_some()
    }

    /// The call's state is shown (the talk machine is not recording or transcribing).
    fn call_shown(&self) -> Option<CallView<'_>> {
        self.call.filter(|_| {
            !matches!(
                self.phase,
                TalkPhase::Listening { .. } | TalkPhase::Transcribing
            )
        })
    }
}

/// A pill button the user clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TalkAction {
    /// Finish a latched recording.
    Send,
    Cancel,
    StopSpeaking,
    DownloadSpeechModel,
    DownloadVoice,
    Dismiss,
    /// End the voice call.
    HangUp,
    /// Mute or unmute hands-free on the call.
    ToggleMic,
}

fn call_status(call: CallView<'_>) -> String {
    let name = call.name;
    if call.hearing() {
        return "Listening to you…".into();
    }
    match call.phase {
        CallPhase::Ready => format!("On the line with {name}"),
        CallPhase::Sending => format!("Telling {name}…"),
        CallPhase::Working => format!("{name} is working…"),
        CallPhase::Narrating => format!("{name} is about to answer…"),
        CallPhase::Speaking => format!("{name} is speaking"),
        CallPhase::NeedsOk => format!("{name} needs your OK on screen"),
    }
}

/// The main line of text for `view`, as both the pill and the overlay say it.
pub fn status_text(view: &TalkView<'_>) -> String {
    if let Some(call) = view.call_shown() {
        return call_status(call);
    }
    match view.phase {
        TalkPhase::Listening { .. } => "Listening…".into(),
        TalkPhase::Transcribing => "Transcribing…".into(),
        TalkPhase::Waiting => "Waiting for the King…".into(),
        TalkPhase::Thinking => "The King is thinking…".into(),
        TalkPhase::Speaking => "The King is speaking".into(),
        TalkPhase::Idle => match &view.notice {
            Some(TalkNotice::Info(t) | TalkNotice::Error(t)) => (*t).to_owned(),
            Some(TalkNotice::SpeechModelMissing {
                orca_switched: true,
            }) => ORCA_SWITCHED_NOTE.into(),
            Some(TalkNotice::SpeechModelMissing {
                orca_switched: false,
            }) => "Talking to the King needs the Parakeet speech model.".into(),
            Some(TalkNotice::VoiceMissing) => {
                "The King's voice is not downloaded, so his reply is text only.".into()
            }
            Some(TalkNotice::Downloading { voice: true, .. }) => {
                "Downloading the King's voice…".into()
            }
            Some(TalkNotice::Downloading { voice: false, .. }) => {
                "Downloading the speech model…".into()
            }
            Some(TalkNotice::DownloadFailed { voice, error }) => format!(
                "{} download failed: {error}",
                if *voice { "King voice" } else { "Speech model" }
            ),
            None => String::new(),
        },
    }
}

/// The hint after the status, e.g. how to send or stop.
pub fn hint_text(view: &TalkView<'_>) -> Option<String> {
    let key = view.hotkey;
    if let Some(call) = view.call_shown() {
        if let Some(hint) = call_model_hint(view.notice.as_ref()) {
            return Some(hint);
        }
        if let Some(dropped) = call.dropped {
            return Some(format!("“{}” not sent", dropped.trim_end_matches('.')));
        }
        return match (call.phase, call.ears) {
            (_, _) if call.hearing() => None,
            (CallPhase::Ready, CallEars::Listening) => {
                Some("just talk · \"that's all\" hangs up".into())
            }
            (CallPhase::Ready, CallEars::Muted) => Some(format!("muted · hold {key} to talk")),
            (CallPhase::Ready, _) => Some(format!("hold {key} to talk · \"that's all\" hangs up")),
            (CallPhase::Speaking, CallEars::Listening | CallEars::Hearing) => {
                Some("talk over it or press Esc to stop".into())
            }
            (CallPhase::Speaking, _) => Some(format!("{key} or Esc stops")),
            _ => None,
        };
    }
    match view.phase {
        TalkPhase::Listening { latched: false } => Some(format!("release {key} to send")),
        TalkPhase::Listening { latched: true } => Some(format!("{key} sends · Esc cancels")),
        TalkPhase::Speaking => Some(format!("{key} or Esc stops")),
        _ => None,
    }
}

/// On a call, why the dwarf can't hear the user: the speech model is missing or downloading.
fn call_model_hint(notice: Option<&TalkNotice<'_>>) -> Option<String> {
    Some(match notice? {
        TalkNotice::SpeechModelMissing {
            orca_switched: true,
        } => "can't hear you: Orca's new speech model doesn't work in Stronghold".into(),
        TalkNotice::SpeechModelMissing {
            orca_switched: false,
        } => "can't hear you: the speech model is missing".into(),
        TalkNotice::Downloading {
            voice: false,
            progress,
        } => match progress {
            Some(p) => format!("downloading the speech model… {:.0}%", p * 100.0),
            None => "downloading the speech model…".into(),
        },
        TalkNotice::DownloadFailed {
            voice: false,
            error,
        } => format!("speech model download failed: {error}"),
        _ => return None,
    })
}

fn red() -> Color32 {
    Color32::from_rgb(230, 70, 70)
}

/// The leading mark and status line, shared by pill and overlay.
fn status_line(ui: &mut egui::Ui, view: &TalkView<'_>) {
    if let Some(call) = view.call_shown() {
        match call.phase {
            _ if call.hearing() => {
                ui.label(RichText::new("●").color(red()));
            }
            CallPhase::Ready => {
                ui.label("📞");
            }
            CallPhase::Sending | CallPhase::Working | CallPhase::Narrating => {
                ui.spinner();
            }
            CallPhase::Speaking => {
                ui.label("🔊");
            }
            CallPhase::NeedsOk => {
                ui.label(RichText::new("⚠").color(red()));
            }
        }
        ui.label(RichText::new(status_text(view)).strong());
        return;
    }
    match view.phase {
        TalkPhase::Listening { .. } => {
            ui.label(RichText::new("●").color(red()));
            ui.label(RichText::new(status_text(view)).strong());
            level_meter(ui, view.level);
            let secs = view.elapsed.as_secs();
            ui.weak(format!("{}:{:02}", secs / 60, secs % 60));
        }
        TalkPhase::Transcribing | TalkPhase::Waiting | TalkPhase::Thinking => {
            ui.spinner();
            ui.label(status_text(view));
        }
        TalkPhase::Speaking => {
            ui.label("🔊");
            ui.label(RichText::new(status_text(view)).strong());
        }
        TalkPhase::Idle => {
            let error = matches!(
                view.notice,
                Some(TalkNotice::Error(_) | TalkNotice::DownloadFailed { .. })
            );
            if error {
                ui.label(RichText::new("⚠").color(red()));
            }
            if let Some(TalkNotice::Downloading { .. }) = view.notice {
                ui.spinner();
            }
            ui.add(egui::Label::new(status_text(view)).wrap());
        }
    }
}

/// The pill's contents: status plus buttons.
pub fn pill_contents(ui: &mut egui::Ui, view: &TalkView<'_>) -> Option<TalkAction> {
    let mut action = None;
    let mut button = |ui: &mut egui::Ui, label: &str, a: TalkAction| {
        if ui.small_button(label).clicked() {
            action = Some(a);
        }
    };
    let who = match view.call {
        Some(call) => format!("📞 {}", call.name),
        None => "King".into(),
    };
    ui.label(RichText::new(who).small().weak());
    status_line(ui, view);
    if let Some(hint) = hint_text(view) {
        ui.weak(hint);
    }
    if view.call.is_some() {
        if view
            .call_shown()
            .is_some_and(|c| c.phase == CallPhase::Speaking)
        {
            button(ui, "⏹ Stop", TalkAction::StopSpeaking);
        }
        if matches!(view.phase, TalkPhase::Listening { latched: true }) {
            button(ui, "Send", TalkAction::Send);
        }
        match view.call.map(|c| c.ears) {
            Some(CallEars::Listening | CallEars::Hearing) => {
                button(ui, "🎙 Mute", TalkAction::ToggleMic);
            }
            Some(CallEars::Muted) => button(ui, "🎙 Unmute", TalkAction::ToggleMic),
            _ => {}
        }
        match view.notice {
            Some(TalkNotice::SpeechModelMissing { .. }) => button(
                ui,
                &speech_download_label(),
                TalkAction::DownloadSpeechModel,
            ),
            Some(TalkNotice::DownloadFailed { voice: false, .. }) => {
                button(ui, "Retry", TalkAction::DownloadSpeechModel);
            }
            _ => {}
        }
        button(ui, "✕ Hang up", TalkAction::HangUp);
        return action;
    }
    match (view.phase, &view.notice) {
        (TalkPhase::Listening { latched: true }, _) => {
            button(ui, "Send", TalkAction::Send);
            button(ui, "Cancel", TalkAction::Cancel);
        }
        (TalkPhase::Listening { latched: false }, _) => {}
        (TalkPhase::Transcribing | TalkPhase::Waiting, _) => {
            button(ui, "Cancel", TalkAction::Cancel);
        }
        (TalkPhase::Thinking, _) => {}
        (TalkPhase::Speaking, _) => button(ui, "⏹ Stop", TalkAction::StopSpeaking),
        (TalkPhase::Idle, Some(TalkNotice::SpeechModelMissing { .. })) => {
            button(
                ui,
                &speech_download_label(),
                TalkAction::DownloadSpeechModel,
            );
            button(ui, "✕", TalkAction::Dismiss);
        }
        (TalkPhase::Idle, Some(TalkNotice::VoiceMissing)) => {
            button(ui, &voice_download_label(), TalkAction::DownloadVoice);
            button(ui, "✕", TalkAction::Dismiss);
        }
        (TalkPhase::Idle, Some(TalkNotice::Downloading { progress, .. })) => {
            if let Some(p) = progress {
                ui.add(
                    egui::ProgressBar::new(*p)
                        .desired_width(140.0)
                        .show_percentage(),
                );
            }
        }
        (TalkPhase::Idle, Some(TalkNotice::DownloadFailed { voice, .. })) => {
            let retry = if *voice {
                TalkAction::DownloadVoice
            } else {
                TalkAction::DownloadSpeechModel
            };
            button(ui, "Retry", retry);
            button(ui, "✕", TalkAction::Dismiss);
        }
        (TalkPhase::Idle, Some(TalkNotice::Info(_) | TalkNotice::Error(_))) => {
            button(ui, "✕", TalkAction::Dismiss);
        }
        (TalkPhase::Idle, None) => {}
    }
    action
}

/// Draws the pill near the bottom of the window, above the dictation pill.
pub fn pill(ctx: &egui::Context, view: &TalkView<'_>) -> Option<TalkAction> {
    egui::Area::new(egui::Id::new("talk_pill"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -96.0))
        .interactable(true)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .corner_radius(18.0)
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| ui.horizontal(|ui| pill_contents(ui, view)).inner)
                .inner
        })
        .inner
}

/// The overlay's contents: status only, no buttons (it lets clicks through).
pub fn overlay_contents(ui: &mut egui::Ui, view: &TalkView<'_>) {
    ui.horizontal_centered(|ui| {
        ui.add_space(6.0);
        status_line(ui, view);
        if let Some(hint) = hint_text(view) {
            ui.weak(hint);
        }
    });
}

/// Where the overlay goes: top centre of the screen the main window is on.
pub fn overlay_position(monitor: Option<egui::Vec2>) -> egui::Pos2 {
    let width = monitor.map_or(1440.0, |m| m.x);
    egui::pos2(((width - OVERLAY_SIZE.x) / 2.0).max(0.0), OVERLAY_TOP)
}

/// Shows the overlay window for this frame (call from `ui`, not `logic`): undecorated,
/// always on top, not focused on creation and transparent to the mouse.
pub fn overlay(ctx: &egui::Context, view: &TalkView<'_>) {
    let monitor = ctx.input(|i| i.viewport().monitor_size);
    let builder = egui::ViewportBuilder::default()
        .with_title("Stronghold: talking to the King")
        .with_decorations(false)
        .with_always_on_top()
        .with_active(false)
        .with_mouse_passthrough(true)
        .with_resizable(false)
        .with_taskbar(false)
        .with_inner_size(OVERLAY_SIZE)
        .with_position(overlay_position(monitor));
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("king_talk_overlay"),
        builder,
        |ui, _class| {
            egui::Frame::central_panel(ui.style()).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                overlay_contents(ui, view);
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_util::{click_label, text_center};

    fn view(phase: TalkPhase, notice: Option<TalkNotice<'static>>) -> TalkView<'static> {
        TalkView {
            phase,
            level: 0.6,
            elapsed: Duration::from_secs(3),
            hotkey: "⌘⇧E",
            notice,
            call: None,
        }
    }

    fn render(draw: impl Fn(&egui::Context)) -> (egui::Context, egui::FullOutput) {
        let ctx = egui::Context::default();
        let mut last = None;
        for i in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 900.0),
                )),
                time: Some(f64::from(i) / 60.0),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| draw(ui.ctx()));
            out.textures_delta.clear();
            last = Some(out);
        }
        (ctx, last.unwrap())
    }

    #[test]
    fn overlay_and_pill_render_every_phase_headless() {
        let phases = [
            (TalkPhase::Listening { latched: false }, "Listening…"),
            (TalkPhase::Listening { latched: true }, "Listening…"),
            (TalkPhase::Transcribing, "Transcribing…"),
            (TalkPhase::Waiting, "Waiting for the King…"),
            (TalkPhase::Thinking, "The King is thinking…"),
            (TalkPhase::Speaking, "The King is speaking"),
        ];
        for (phase, text) in phases {
            let v = view(phase, None);
            assert!(v.visible());
            // Headless contexts embed viewports, so the overlay draws as a window.
            let (_, out) = render(|ctx| overlay(ctx, &v));
            assert!(text_center(&out, text).is_some(), "overlay {phase:?}");
            let (_, out) = render(|ctx| {
                pill(ctx, &v);
            });
            assert!(text_center(&out, text).is_some(), "pill {phase:?}");
        }
        let (_, out) = render(|ctx| overlay(ctx, &view(TalkPhase::Speaking, None)));
        assert!(text_center(&out, "⌘⇧E or Esc stops").is_some());
        assert!(!view(TalkPhase::Idle, None).visible());
    }

    #[test]
    fn missing_model_prompts_only_report_the_click() {
        let v = view(TalkPhase::Idle, Some(TalkNotice::VoiceMissing));
        let label = voice_download_label();
        let action = click_label(&label, |ui| pill(ui.ctx(), &v));
        assert_eq!(action, Some(TalkAction::DownloadVoice));

        let v = view(
            TalkPhase::Idle,
            Some(TalkNotice::SpeechModelMissing {
                orca_switched: false,
            }),
        );
        let label = speech_download_label();
        let action = click_label(&label, |ui| pill(ui.ctx(), &v));
        assert_eq!(action, Some(TalkAction::DownloadSpeechModel));

        let v = view(TalkPhase::Speaking, None);
        let action = click_label("⏹ Stop", |ui| pill(ui.ctx(), &v));
        assert_eq!(action, Some(TalkAction::StopSpeaking));

        let v = view(TalkPhase::Listening { latched: true }, None);
        let action = click_label("Send", |ui| pill(ui.ctx(), &v));
        assert_eq!(action, Some(TalkAction::Send));
    }

    #[test]
    fn calls_show_the_dwarf_and_hang_up() {
        let mut v = view(TalkPhase::Idle, None);
        v.call = Some(CallView {
            name: "Sir Quill",
            phase: CallPhase::Working,
            ears: CallEars::PushToTalk,
            dropped: None,
        });
        assert!(v.visible());
        assert_eq!(status_text(&v), "Sir Quill is working…");
        let (_, out) = render(|ctx| overlay(ctx, &v));
        assert!(text_center(&out, "Sir Quill is working…").is_some());
        let action = click_label("✕ Hang up", |ui| pill(ui.ctx(), &v));
        assert_eq!(action, Some(TalkAction::HangUp));

        // Recording and transcribing show over the call.
        v.phase = TalkPhase::Listening { latched: false };
        assert_eq!(status_text(&v), "Listening…");
        v.phase = TalkPhase::Idle;
        let ready = CallView {
            name: "Sir Quill",
            phase: CallPhase::Ready,
            ears: CallEars::PushToTalk,
            dropped: None,
        };
        v.call = Some(ready);
        assert_eq!(status_text(&v), "On the line with Sir Quill");
        assert_eq!(
            hint_text(&v).as_deref(),
            Some("hold ⌘⇧E to talk · \"that's all\" hangs up")
        );
    }

    #[test]
    fn hands_free_calls_show_hearing_dropped_words_and_mute() {
        let mut v = view(TalkPhase::Idle, None);
        let call = CallView {
            name: "Sir Quill",
            phase: CallPhase::Ready,
            ears: CallEars::Listening,
            dropped: None,
        };
        v.call = Some(call);
        assert_eq!(
            hint_text(&v).as_deref(),
            Some("just talk · \"that's all\" hangs up")
        );
        let action = click_label("🎙 Mute", |ui| pill(ui.ctx(), &v));
        assert_eq!(action, Some(TalkAction::ToggleMic));

        v.call = Some(CallView {
            ears: CallEars::Hearing,
            phase: CallPhase::Working,
            ..call
        });
        assert_eq!(status_text(&v), "Listening to you…");
        assert_eq!(hint_text(&v), None);
        v.call = Some(CallView {
            ears: CallEars::Hearing,
            phase: CallPhase::Speaking,
            ..call
        });
        assert_eq!(
            status_text(&v),
            "Sir Quill is speaking",
            "on speakers the microphone hears the dwarf too"
        );
        assert_eq!(
            hint_text(&v).as_deref(),
            Some("talk over it or press Esc to stop")
        );

        v.call = Some(CallView {
            dropped: Some("Yeah."),
            ..call
        });
        assert_eq!(hint_text(&v).as_deref(), Some("“Yeah” not sent"));

        v.call = Some(CallView {
            ears: CallEars::Muted,
            ..call
        });
        assert_eq!(hint_text(&v).as_deref(), Some("muted · hold ⌘⇧E to talk"));
        let action = click_label("🎙 Unmute", |ui| pill(ui.ctx(), &v));
        assert_eq!(action, Some(TalkAction::ToggleMic));
        let (_, out) = render(|ctx| overlay(ctx, &v));
        assert!(text_center(&out, "On the line with Sir Quill").is_some());
    }

    /// Without the speech model a call can't hear the user: the pill says so and offers it.
    #[test]
    fn calls_without_the_speech_model_offer_the_download() {
        let mut v = view(
            TalkPhase::Idle,
            Some(TalkNotice::SpeechModelMissing {
                orca_switched: true,
            }),
        );
        v.call = Some(CallView {
            name: "Sir Quill",
            phase: CallPhase::Ready,
            ears: CallEars::PushToTalk,
            dropped: Some("Yeah."),
        });
        assert_eq!(status_text(&v), "On the line with Sir Quill");
        assert_eq!(
            hint_text(&v).as_deref(),
            Some("can't hear you: Orca's new speech model doesn't work in Stronghold")
        );
        let action = click_label(&speech_download_label(), |ui| pill(ui.ctx(), &v));
        assert_eq!(action, Some(TalkAction::DownloadSpeechModel));
        assert_eq!(
            status_text(&view(
                TalkPhase::Idle,
                Some(TalkNotice::SpeechModelMissing {
                    orca_switched: true,
                }),
            )),
            ORCA_SWITCHED_NOTE
        );

        v.notice = Some(TalkNotice::Downloading {
            voice: false,
            progress: Some(0.42),
        });
        assert_eq!(
            hint_text(&v).as_deref(),
            Some("downloading the speech model… 42%")
        );
        v.notice = Some(TalkNotice::DownloadFailed {
            voice: false,
            error: "offline",
        });
        let action = click_label("Retry", |ui| pill(ui.ctx(), &v));
        assert_eq!(action, Some(TalkAction::DownloadSpeechModel));
        v.notice = Some(TalkNotice::Downloading {
            voice: true,
            progress: None,
        });
        assert_eq!(hint_text(&v).as_deref(), Some("“Yeah” not sent"));
    }

    #[test]
    fn texts_and_position() {
        let failed = view(
            TalkPhase::Idle,
            Some(TalkNotice::DownloadFailed {
                voice: true,
                error: "offline",
            }),
        );
        assert_eq!(status_text(&failed), "King voice download failed: offline");
        assert_eq!(
            hint_text(&view(TalkPhase::Listening { latched: false }, None)).as_deref(),
            Some("release ⌘⇧E to send")
        );
        let pos = overlay_position(Some(egui::vec2(1512.0, 982.0)));
        assert_eq!(
            pos,
            egui::pos2((1512.0 - OVERLAY_SIZE.x) / 2.0, OVERLAY_TOP)
        );
    }
}
