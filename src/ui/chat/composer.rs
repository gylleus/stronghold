//! The King's composer: the context offer, the input box and its footer.

use eframe::egui::{self, Align, Layout, Margin, Stroke, Ui, UiBuilder, vec2};

use super::{AUTO_HINT, ChatAction, ChatPanelState, ChatView, can_compact, input_id};
use crate::chat::SessionState;
use crate::chat::context::{ContextGauge, Level};
use crate::ui::icons;
use crate::ui::kit::{self, Kind};
use crate::ui::tokens::{self, Tone, radius, space, ty};

pub(super) fn bottom(
    ui: &mut Ui,
    state: &mut ChatPanelState,
    view: &ChatView<'_>,
    actions: &mut Vec<ChatAction>,
) {
    ui.add_space(space::MD);
    if let Some(gauge) = view
        .transcript
        .context_gauge()
        .filter(ContextGauge::offers_actions)
    {
        let can_compact = can_compact(view.state, view.transcript.running);
        context_offer(ui, &gauge, can_compact, actions);
        ui.add_space(space::MD);
    }
    super::chrome::unavailable(ui, view, actions);
    let ready = *view.state == SessionState::Ready;
    composer(ui, state, view, ready, view.transcript.running, actions);
    ui.add_space(space::SM);
    footer(ui, view, actions);
    ui.add_space(space::XS);
}

fn composer(
    ui: &mut Ui,
    state: &mut ChatPanelState,
    view: &ChatView<'_>,
    ready: bool,
    running: bool,
    actions: &mut Vec<ChatAction>,
) {
    let t = tokens::of(ui);
    let id = input_id();
    let focused = ui.memory(|m| m.has_focus(id));
    let can_send = ready && !running && !state.draft.trim().is_empty();
    // Enter sends; take it before the text box sees it (Shift+Enter still adds a line).
    let enter =
        ready && focused && ui.input_mut(|i| crate::ui::terminal::take_submit_enter(&mut i.events));
    let frame = kit::card_frame(ui.ctx())
        .stroke(Stroke::new(
            1.0,
            if focused { t.p.accent } else { t.p.border },
        ))
        .inner_margin(Margin {
            left: 14,
            right: 8,
            top: 10,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::XS;
            let response = ui.add_enabled(
                ready,
                kit::text_area(&mut state.draft, "Ask the King…", 2..=8)
                    .id(id)
                    .bare()
                    .body(),
            );
            if state.focus_input && ready {
                response.request_focus();
                state.focus_input = false;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::XXS;
                if ui
                    .add(kit::icon_button(icons::MIC))
                    .on_hover_text("Dictate into this message")
                    .clicked()
                {
                    actions.push(ChatAction::Dictate);
                }
                if ui
                    .add(kit::icon_button(icons::COMMAND))
                    .on_hover_text("Command palette")
                    .clicked()
                {
                    actions.push(ChatAction::OpenPalette);
                }
                super::chrome::actions(ui, view, actions);
                let show_hint = ui.available_width() >= 220.0;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = space::MD;
                    let send = if running {
                        if ui
                            .add(kit::button(Kind::Secondary, "").icon(icons::STOP))
                            .on_hover_text("Stop: interrupt this turn")
                            .clicked()
                        {
                            actions.push(ChatAction::Interrupt);
                        }
                        false
                    } else {
                        ui.add_enabled(
                            can_send,
                            kit::button(Kind::Primary, "").icon(icons::ARROW_UP),
                        )
                        .on_hover_text("Send")
                        .clicked()
                    };
                    let hint = if !ready {
                        "Waiting for the session…"
                    } else if running {
                        "The King is answering…"
                    } else {
                        "⏎ send  ·  ⇧⏎ new line"
                    };
                    if show_hint {
                        kit::text_line(ui, hint, ty::SMALL, t.p.text_tertiary);
                    }
                    send
                })
                .inner
            })
            .inner
        });
    if focused {
        kit::focus_ring(ui, frame.response.rect, radius::LG);
    }
    if (enter || frame.inner) && can_send {
        actions.push(ChatAction::Send(std::mem::take(&mut state.draft)));
    }
}

/// Once the context is nearly full: say so, with Compact and New chat.
fn context_offer(
    ui: &mut Ui,
    gauge: &ContextGauge,
    can_compact: bool,
    actions: &mut Vec<ChatAction>,
) {
    let t = tokens::of(ui);
    let tone = if gauge.level() == Level::Critical {
        Tone::Danger
    } else {
        Tone::Warning
    };
    kit::callout(ui, tone, icons::WARNING, |ui| {
        kit::text(
            ui,
            &format!(
                "Context {:.0}% full: compact it or start a new chat.",
                gauge.percent()
            ),
            ty::UI,
            t.p.text,
        )
        .on_hover_text(gauge.tooltip());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            if ui
                .add_enabled(can_compact, kit::button(Kind::Secondary, "Compact").small())
                .on_hover_text("Send /compact: the King summarizes the conversation so far")
                .on_disabled_hover_text("Wait for the King to finish this turn")
                .clicked()
            {
                actions.push(ChatAction::Compact);
            }
            if ui
                .add(kit::button(Kind::Ghost, "New chat").small())
                .on_hover_text("Start a fresh conversation")
                .clicked()
            {
                actions.push(ChatAction::NewChat);
            }
        });
    });
}

/// [`notes`] on the left, the Speak replies toggle on the right.
fn footer(ui: &mut Ui, view: &ChatView<'_>, actions: &mut Vec<ChatAction>) {
    let t = tokens::of(ui);
    let speak = kit::job(
        ui.ctx(),
        if view.speak_replies {
            "Speak replies on"
        } else {
            "Speak replies off"
        },
        ty::SMALL,
        t.p.text_tertiary,
        f32::INFINITY,
    );
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), egui::Sense::hover());
    let row = row.shrink2(vec2(space::XS, 0.0));
    // The toggle first, from the right, so the notes get the width that is left.
    let mut right = ui.new_child(
        UiBuilder::new()
            .max_rect(row)
            .layout(Layout::right_to_left(Align::Center)),
    );
    if right
        .add(
            egui::Label::new(speak)
                .selectable(false)
                .sense(egui::Sense::click()),
        )
        .on_hover_text("Speak the King's replies aloud")
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(ChatAction::ToggleSpeakReplies);
    }
    let mut left = ui.new_child(
        UiBuilder::new()
            .max_rect(row.with_max_x(row.max.x - right.min_rect().width() - space::LG))
            .layout(Layout::left_to_right(Align::Center)),
    );
    left.set_clip_rect(left.max_rect().intersect(ui.clip_rect()));
    left.spacing_mut().item_spacing.x = space::SM;
    super::chrome::identity(&mut left, view);
    if left.available_width() > 90.0 {
        notes(&mut left, view);
    }
}

/// Context in use, cost and auto mode, separated by dots; the last is cut first.
fn notes(ui: &mut Ui, view: &ChatView<'_>) {
    let t = tokens::of(ui);
    let mut first = true;
    let mut sep = |ui: &mut Ui| {
        if !std::mem::take(&mut first) {
            kit::text_line(ui, "·", ty::SMALL, t.p.text_tertiary);
        }
    };
    if let Some(gauge) = view.transcript.context_gauge() {
        sep(ui);
        match gauge.level() {
            Level::Normal => {}
            Level::Warn => {
                kit::dot(ui, Tone::Warning);
            }
            Level::Critical => {
                kit::dot(ui, Tone::Danger);
            }
        }
        kit::text_line(
            ui,
            &format!("Context {:.0}%", gauge.percent()),
            ty::SMALL,
            t.p.text_tertiary,
        )
        .on_hover_text(gauge.tooltip());
    }
    if view.transcript.cost_usd > 0.0 {
        sep(ui);
        kit::text_line(
            ui,
            &format!("${:.2} this chat", view.transcript.cost_usd),
            ty::SMALL,
            t.p.text_tertiary,
        );
    }
    if view.auto_mode {
        sep(ui);
        kit::dot(ui, Tone::Warning);
        kit::text_line(ui, AUTO_HINT, ty::SMALL, t.p.text_secondary);
    }
}
