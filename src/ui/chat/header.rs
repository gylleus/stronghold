//! The King pane's header; rarely used actions sit in its overflow menu. In a dock, the tab
//! strip carries the state and menu; New chat stays in the pane where it always fits.

use eframe::egui::{self, Align, Layout, Rect, Response, Sense, Ui, UiBuilder, pos2, vec2};

use super::{ChatAction, ChatView, can_compact};
use crate::chat::SessionState;
use crate::ui::icons;
use crate::ui::kit::{self, Face, Kind};
use crate::ui::tokens::{self, Tone, Weight, height, space, ty};

const HEIGHT: f32 = 52.0;
const NEW_CHAT_TOOLTIP: &str = "Clear the conversation and start a fresh King session. \
                               Stops the current turn if one is running.";

const AUTO_TOOLTIP: &str = "Auto mode: every tool call of the King's (Stronghold sends, keys, \
                            closes, spawns and whip changes, file reads, web fetches, other MCP \
                            servers) runs without asking. close_agents still dry-runs unless \
                            told otherwise.";

pub(super) fn header(
    ui: &mut Ui,
    view: &ChatView<'_>,
    docked: bool,
    actions: &mut Vec<ChatAction>,
) {
    if docked {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                new_chat_button(ui, actions);
            });
        });
        ui.add_space(space::SM);
    } else {
        header_row(ui, view, actions);
    }
    if let SessionState::Unavailable(hint) = view.state {
        let t = tokens::of(ui);
        if !docked {
            ui.add_space(space::MD);
        }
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

fn header_row(ui: &mut Ui, view: &ChatView<'_>, actions: &mut Vec<ChatAction>) {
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
    new_chat_button(&mut right, actions);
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
    let pill = kit::pill(
        &mut left.new_child(UiBuilder::new().sizing_pass().invisible()),
        tone,
        true,
        &state,
    )
    .rect
    .width();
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
    kit::pill(&mut left, tone, true, &state).on_hover_text(state_hover(view.state, None));
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, t.hairline());
}

fn new_chat_button(ui: &mut Ui, actions: &mut Vec<ChatAction>) {
    if ui
        .add(
            kit::button(Kind::Secondary, "New chat")
                .icon(icons::PLUS)
                .small(),
        )
        .on_hover_text(NEW_CHAT_TOOLTIP)
        .clicked()
    {
        actions.push(ChatAction::NewChat);
    }
}

/// The pill's hover: why the session crashed, else what it is.
fn state_hover(state: &SessionState, model: Option<&str>) -> String {
    match (state, model.map(str::trim).filter(|m| !m.is_empty())) {
        (SessionState::Crashed { reason, .. }, _) => reason.clone(),
        (_, Some(model)) => format!("The King's Claude Code session · {model}"),
        _ => "The King's Claude Code session".to_owned(),
    }
}

/// The King's state pill for a dock's tab strip, right-aligned in `area`;
/// nothing when it doesn't fit. New chat lives in the pane independently of tab-strip space.
pub fn king_strip(
    ui: &mut Ui,
    area: Rect,
    state: &SessionState,
    running: bool,
    model: Option<&str>,
) {
    let draw = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        let (text, tone) = state_look(state, running);
        kit::pill(ui, tone, true, &text).on_hover_text(state_hover(state, model));
    };
    let ltr = Layout::left_to_right(Align::Center);
    let width = {
        let mut probe = ui.new_child(
            UiBuilder::new()
                .max_rect(area)
                .layout(ltr)
                .sizing_pass()
                .invisible(),
        );
        draw(&mut probe);
        probe.min_rect().width()
    };
    if width > area.width() {
        return;
    }
    let placed = Rect::from_min_max(pos2(area.right() - width, area.top()), area.max);
    let mut strip = ui.new_child(UiBuilder::new().max_rect(placed).layout(ltr));
    draw(&mut strip);
}

/// The King's actions as `···` menu items, and the one picked. Docked, the menu also
/// keeps New chat and Auto, styled as the dock's pane menu.
pub fn king_menu(
    ui: &mut Ui,
    state: &SessionState,
    running: bool,
    auto_mode: bool,
    docked: bool,
) -> Option<ChatAction> {
    let mut pick = None;
    if docked
        && ui
            .button("New chat")
            .on_hover_text(NEW_CHAT_TOOLTIP)
            .clicked()
    {
        pick = Some(ChatAction::NewChat);
    }
    let compact = can_compact(state, running);
    if menu_item(ui, docked, icons::SCROLL, "Compact conversation", compact)
        .on_hover_text("Send /compact: the King summarizes the conversation so far")
        .on_disabled_hover_text("Wait for the King to finish this turn")
        .clicked()
    {
        pick = Some(ChatAction::Compact);
    }
    if running && menu_item(ui, docked, icons::STOP, "Stop this turn", true).clicked() {
        pick = Some(ChatAction::Interrupt);
    }
    if docked {
        let item = ui.button("Auto mode").on_hover_text(AUTO_TOOLTIP);
        let switch = Rect::from_center_size(
            pos2(item.rect.right() - space::SM - 16.0, item.rect.center().y),
            vec2(32.0, 18.0),
        );
        // A child, so the switch doesn't move the menu's cursor.
        let mut child = ui.new_child(UiBuilder::new().max_rect(switch));
        if kit::toggle(&mut child, auto_mode).clicked() || item.clicked() {
            pick = Some(ChatAction::SetAutoMode(!auto_mode));
        }
    }
    pick
}

/// A menu item: a plain button among the dock's pane-menu items, else a kit row with its icon.
fn menu_item(ui: &mut Ui, docked: bool, glyph: char, label: &str, enabled: bool) -> Response {
    if docked {
        return ui.add_enabled(enabled, egui::Button::new(label));
    }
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

/// The session state's label and tone.
fn state_look(state: &SessionState, running: bool) -> (String, Tone) {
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
            let running = view.transcript.running;
            actions.extend(king_menu(ui, view.state, running, view.auto_mode, false));
        });
}
