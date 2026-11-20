//! The King's input: the context offer once the context is nearly full, a raised multi-line
//! field with the send button inside it, and a quiet footer line.

use eframe::egui::{self, Align, Layout, Margin, RichText, Stroke, Ui, UiBuilder, vec2};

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
        context_offer(ui, &gauge, can_compact(view), actions);
        ui.add_space(space::MD);
    }
    let ready = *view.state == SessionState::Ready;
    composer(ui, state, ready, view.transcript.running, actions);
    ui.add_space(space::SM);
    footer(ui, view, actions);
    ui.add_space(space::XS);
}

fn composer(
    ui: &mut Ui,
    state: &mut ChatPanelState,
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
    let frame = egui::Frame::new()
        .fill(t.p.raised)
        .stroke(Stroke::new(
            1.0,
            if focused { t.p.accent } else { t.p.border },
        ))
        .corner_radius(radius::LG)
        .shadow(t.card_shadow())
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
                egui::TextEdit::multiline(&mut state.draft)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .margin(Margin::ZERO)
                    .font(ty::BODY.resolve(ui.ctx()))
                    .text_color(t.p.text)
                    .hint_text(RichText::new("Ask the King…").color(t.p.text_tertiary))
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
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
                    kit::text_line(ui, hint, ty::SMALL, t.p.text_tertiary);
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

/// Auto mode, the context in use and what this chat cost on the left; the Speak replies
/// switch on the right.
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
    // The switch first, from the right, so the notes get the width that is left.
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
    left.spacing_mut().item_spacing.x = space::SM;
    notes(&mut left, view);
}

/// Auto mode, context in use and cost, separated by dots.
fn notes(ui: &mut Ui, view: &ChatView<'_>) {
    let t = tokens::of(ui);
    let mut first = true;
    let mut sep = |ui: &mut Ui| {
        if !std::mem::take(&mut first) {
            kit::text_line(ui, "·", ty::SMALL, t.p.text_tertiary);
        }
    };
    if view.auto_mode {
        sep(ui);
        kit::dot(ui, Tone::Warning);
        kit::text_line(ui, AUTO_HINT, ty::SMALL, t.p.text_secondary);
    }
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
}
