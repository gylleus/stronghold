//! The King pane's header: avatar, title and model, the session state, then Auto, New chat and
//! an overflow menu with the rarely used actions.

use eframe::egui::{self, Align, Layout, Rect, Response, Sense, Ui, UiBuilder, pos2, vec2};

use super::{ChatAction, ChatView, can_compact};
use crate::chat::SessionState;
use crate::ui::icons;
use crate::ui::kit::{self, Face, Kind};
use crate::ui::tokens::{self, Tone, Weight, height, space, ty};

const HEIGHT: f32 = 52.0;

const AUTO_TOOLTIP: &str = "Auto mode: every tool call of the King's (Stronghold sends, keys, \
                            closes, spawns and whip changes, file reads, web fetches, other MCP \
                            servers) runs without asking. close_agents still dry-runs unless \
                            told otherwise.";

pub(super) fn header(ui: &mut Ui, view: &ChatView<'_>, actions: &mut Vec<ChatAction>) {
    let t = tokens::of(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    // The actions first, right to left, so the identity gets the width that is left.
    let mut right = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    right.spacing_mut().item_spacing.x = space::SM;
    overflow_menu(&mut right, view, actions);
    if right
        .add(
            kit::button(Kind::Secondary, "New chat")
                .icon(icons::PLUS)
                .small(),
        )
        .on_hover_text("Start a fresh conversation")
        .clicked()
    {
        actions.push(ChatAction::NewChat);
    }
    right.add_space(space::XS);
    auto_switch(&mut right, view.auto_mode, actions);
    let used = right.min_rect().width() + space::LG;
    let mut left = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                rect.min,
                pos2(rect.right() - used, rect.bottom()),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    left.spacing_mut().item_spacing.x = space::MD + 2.0;
    kit::avatar(&mut left, Face::Icon(icons::CROWN), Tone::Warning, 30.0);
    let (state, tone) = state_look(view.state, view.transcript.running);
    // Room for the pill: its label, dot and padding, as `kit::pill` sizes it.
    let pill = kit::galley(&left, &state, ty::SMALL.weight(Weight::Medium), t.p.text)
        .size()
        .x
        + 6.0
        + space::SM
        + 16.0;
    let title_width = (left.available_width() - pill - space::MD - 2.0).max(40.0);
    left.vertical(|ui| {
        ui.set_max_width(title_width);
        ui.spacing_mut().item_spacing.y = 0.0;
        kit::text_line(ui, "King", ty::TITLE, t.p.text);
        let subtitle = match view.transcript.model.as_deref().map(str::trim) {
            Some(model) if !model.is_empty() => format!("{model} · speaks for the clan"),
            _ => "speaks for the clan".to_owned(),
        };
        kit::text_line(ui, &subtitle, ty::SMALL, t.p.text_tertiary);
    });
    kit::pill(&mut left, tone, true, &state).on_hover_text(match view.state {
        SessionState::Crashed { reason, .. } => reason.as_str(),
        _ => "The King's Claude Code session",
    });
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, t.hairline());
    if let SessionState::Unavailable(hint) = view.state {
        ui.add_space(space::MD);
        kit::callout(ui, Tone::Danger, icons::WARNING_CIRCLE, |ui| {
            kit::text(ui, hint, ty::UI, t.p.text);
            if ui
                .add(kit::button(Kind::Secondary, "Retry").small())
                .clicked()
            {
                actions.push(ChatAction::Retry);
            }
        });
    }
}

/// The session state's label and tone.
pub(super) fn state_look(state: &SessionState, running: bool) -> (String, Tone) {
    match state {
        SessionState::Ready if running => ("running".into(), Tone::Info),
        SessionState::Ready => ("ready".into(), Tone::Success),
        SessionState::Starting => ("starting…".into(), Tone::Neutral),
        SessionState::Crashed { retry_in, .. } => (
            format!("crashed · restarting in {}s", retry_in.as_secs().max(1)),
            Tone::Danger,
        ),
        SessionState::Unavailable(_) => ("unavailable".into(), Tone::Danger),
        SessionState::Stopped => ("stopped".into(), Tone::Neutral),
    }
}

/// "Auto" and its switch, drawn right to left; either flips auto mode.
fn auto_switch(ui: &mut Ui, on: bool, actions: &mut Vec<ChatAction>) {
    let t = tokens::of(ui);
    let toggle = kit::toggle(ui, on).on_hover_text(AUTO_TOOLTIP);
    let label = ui
        .add(
            egui::Label::new(kit::job(
                ui.ctx(),
                "Auto",
                ty::SMALL.weight(Weight::Medium),
                t.p.text_secondary,
                f32::INFINITY,
            ))
            .selectable(false)
            .sense(Sense::click()),
        )
        .on_hover_text(AUTO_TOOLTIP);
    if toggle.clicked() || label.clicked() {
        actions.push(ChatAction::SetAutoMode(!on));
    }
}

fn overflow_menu(ui: &mut Ui, view: &ChatView<'_>, actions: &mut Vec<ChatAction>) {
    let button = ui
        .add(kit::icon_button(icons::DOTS))
        .on_hover_text("More actions");
    egui::Popup::menu(&button)
        .frame(kit::popover_frame(ui.ctx()))
        .width(200.0)
        .show(|ui| {
            if menu_item(ui, icons::SCROLL, "Compact conversation", can_compact(view))
                .on_hover_text("Send /compact: the King summarizes the conversation so far")
                .clicked()
            {
                actions.push(ChatAction::Compact);
            }
            if view.transcript.running
                && menu_item(ui, icons::STOP, "Stop this turn", true).clicked()
            {
                actions.push(ChatAction::Interrupt);
            }
        });
}

fn menu_item(ui: &mut Ui, glyph: char, label: &str, enabled: bool) -> Response {
    let t = tokens::of(ui);
    ui.add_enabled_ui(enabled, |ui| {
        kit::row(
            ui,
            kit::Row {
                title: label,
                subtitle: None,
                selected: false,
                hovered: false,
                height: height::MD,
            },
            |ui| {
                kit::icon_text(ui, glyph, 16.0, t.p.text_secondary);
            },
            |_| {},
        )
    })
    .inner
}
