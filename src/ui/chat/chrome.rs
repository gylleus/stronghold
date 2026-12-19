//! Identity and controls at the foot of the King chat, shared with its dock menu.

use super::{ChatAction, ChatView, can_compact};
use crate::chat::SessionState;
use crate::ui::{
    icons,
    kit::{self, Kind},
    tokens::{self, Tone, space, ty},
};
use eframe::egui::{self, Ui};

const NEW_CHAT_TOOLTIP: &str = "Clear the conversation and start a fresh King session. \
                               Stops the current turn if one is running.";

const AUTO_TOOLTIP: &str = "Auto mode: every tool call of the King's (Stronghold sends, keys, \
                            closes, spawns and whip changes, file reads, web fetches, other MCP \
                            servers) runs without asking. close_agents still dry-runs unless \
                            told otherwise.";

pub(super) fn unavailable(ui: &mut Ui, view: &ChatView<'_>, actions: &mut Vec<ChatAction>) {
    if let SessionState::Unavailable(hint) = view.state {
        let t = tokens::of(ui);
        kit::callout(ui, Tone::Danger, icons::WARNING_CIRCLE, |ui| {
            kit::text(ui, hint, ty::UI, t.p.text);
            if ui
                .add(kit::button(Kind::Secondary, "Retry").small())
                .clicked()
            {
                actions.push(ChatAction::Retry);
            }
        });
        ui.add_space(space::MD);
    }
}

pub(super) fn identity(ui: &mut Ui, view: &ChatView<'_>) {
    let t = tokens::of(ui);
    kit::text_line(ui, "King", ty::SMALL, t.p.text);
    let (state, tone) = state_look(view.state, view.transcript.running);
    kit::dot(ui, tone);
    kit::text_line(ui, &state, ty::SMALL, t.tone(tone))
        .on_hover_text(state_hover(view.state, view.transcript.model.as_deref()));
}

pub(super) fn actions(ui: &mut Ui, view: &ChatView<'_>, actions: &mut Vec<ChatAction>) {
    if ui
        .add(kit::button(Kind::Ghost, "New chat").small())
        .on_hover_text(NEW_CHAT_TOOLTIP)
        .clicked()
    {
        actions.push(ChatAction::NewChat);
    }
    let button = ui
        .add(kit::icon_button(icons::DOTS))
        .on_hover_text("Chat actions and session details");
    egui::Popup::menu(&button).show(|ui| {
        if let Some(model) = view.transcript.model.as_deref() {
            ui.label(model);
        }
        if let Some(gauge) = view.transcript.context_gauge() {
            ui.label(gauge.tooltip());
        }
        if view.transcript.cost_usd > 0.0 {
            ui.label(format!("${:.2} this chat", view.transcript.cost_usd));
        }
        ui.separator();
        actions.extend(king_menu(
            ui,
            view.state,
            view.transcript.running,
            view.auto_mode,
        ));
    });
}

/// The King's actions, also available from the dock's pane menu.
pub fn king_menu(
    ui: &mut Ui,
    state: &SessionState,
    running: bool,
    auto_mode: bool,
) -> Option<ChatAction> {
    let mut pick = None;
    if ui
        .button("New chat")
        .on_hover_text(NEW_CHAT_TOOLTIP)
        .clicked()
    {
        pick = Some(ChatAction::NewChat);
    }
    if ui
        .add_enabled(
            can_compact(state, running),
            egui::Button::new("Compact conversation"),
        )
        .on_hover_text("Send /compact: the King summarizes the conversation so far")
        .on_disabled_hover_text("Wait for the King to finish this turn")
        .clicked()
    {
        pick = Some(ChatAction::Compact);
    }
    if running && ui.button("Stop this turn").clicked() {
        pick = Some(ChatAction::Interrupt);
    }
    let mut on = auto_mode;
    if ui
        .checkbox(&mut on, "Auto mode")
        .on_hover_text(AUTO_TOOLTIP)
        .changed()
    {
        pick = Some(ChatAction::SetAutoMode(on));
    }
    pick
}

/// The pill's hover: why the session crashed, else what it is.
fn state_hover(state: &SessionState, model: Option<&str>) -> String {
    match (state, model.map(str::trim).filter(|m| !m.is_empty())) {
        (SessionState::Crashed { reason, retry_in }, _) => {
            format!("{reason}\nRestarting in {}s", retry_in.as_secs().max(1))
        }
        (_, Some(model)) => format!("The King's Claude Code session · {model}"),
        _ => "The King's Claude Code session".to_owned(),
    }
}

/// The session state's label and tone.
fn state_look(state: &SessionState, running: bool) -> (String, Tone) {
    match state {
        SessionState::Ready if running => ("running".into(), Tone::Info),
        SessionState::Ready => ("ready".into(), Tone::Success),
        SessionState::Starting => ("starting…".into(), Tone::Neutral),
        SessionState::Crashed { .. } => ("crashed".into(), Tone::Danger),
        SessionState::Unavailable(_) => ("unavailable".into(), Tone::Danger),
        SessionState::Stopped => ("stopped".into(), Tone::Neutral),
    }
}
