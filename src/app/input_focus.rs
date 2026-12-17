//! Selection and editing have separate focus: selecting a dwarf returns to the hold.

use eframe::egui;

use super::StrongholdApp;
use crate::model::{Node, NodeId};
use crate::orca::Terminal;
use crate::poller::ScreenUpdate;
use crate::ui;

#[cfg(test)]
mod tests;

/// A selection gesture returns keyboard focus to the hold after all panes draw.
pub(super) struct Request {
    node: Option<NodeId>,
}

impl Request {
    pub(super) fn new(node: Option<NodeId>) -> Self {
        Self { node }
    }

    pub(super) fn apply(&self, ctx: &egui::Context, selected: Option<&NodeId>) {
        if selected == self.node.as_ref() {
            ui::keys::focus_hold(ctx);
        }
    }
}

fn terminal_input(
    node: &Node,
    terminal: Option<&Terminal>,
    screen: Option<&ScreenUpdate>,
) -> Option<egui::Id> {
    if node.parked_at_ms.is_some() {
        return None;
    }
    let handle = ui::terminal::watch_handle(node)?;
    let terminal = terminal.filter(|t| t.handle == handle);
    let screen = screen.filter(|s| s.handle == handle);
    ui::terminal::input_block_reason(terminal, screen)
        .is_none()
        .then(|| ui::terminal::input_id(handle))
}

/// Route only to an eligible selection; dwarf terminal behavior stays in its handler.
fn focus_shortcut(
    ctx: &egui::Context,
    selected_input: Option<egui::Id>,
    handle: Option<&str>,
    input: &ui::terminal::InputPanelState,
    king_draft: &str,
) -> bool {
    if selected_input == Some(ui::chat::input_id()) {
        ui::terminal::focus_text_input_shortcut(ctx, ui::chat::input_id(), king_draft, false)
    } else {
        if let Some(handle) = handle
            && let Some(panel) = input.messages.as_ref().filter(|p| p.active)
        {
            let dwarf = format!("term:{handle}");
            let key = panel.draft_key(&dwarf);
            let id = panel.input_id(&dwarf);
            if selected_input == Some(id) {
                return ui::terminal::focus_text_input_shortcut(
                    ctx,
                    id,
                    panel.drafts.get(&key).map_or("", |d| d.text.as_str()),
                    false,
                );
            }
        }
        let handle = handle.filter(|h| selected_input == Some(ui::terminal::input_id(h)));
        ui::terminal::focus_input_shortcut(ctx, handle, input)
    }
}

pub(super) fn escape(
    ctx: &egui::Context,
    help_open: &mut bool,
    selected: &mut Option<NodeId>,
    clan: &mut ui::clan_view::ClanView,
) {
    if ctx.memory(|m| {
        m.focused()
            .is_some_and(|id| id != ui::keys::hold_focus_id())
    }) {
        ui::keys::focus_hold(ctx);
    } else if *help_open {
        *help_open = false;
    } else if let Some(keep) = ui::selection::after_escape(selected.as_ref(), &clan.selection()) {
        clan.set_selected(keep.as_ref());
        *selected = keep;
    }
}

impl StrongholdApp {
    /// A workspace modal is open: hold focus and shortcuts wait.
    pub(super) fn modal_open(&self) -> bool {
        self.ledger_panel.is_open()
            || self.graveyard_panel.is_open()
            || self.recovery_panel.is_open()
    }

    pub(super) fn focus_selected_input_shortcut(&mut self, ctx: &egui::Context) {
        if self.search.is_open() || self.close.is_open() || self.modal_open() {
            return;
        }
        let handle = self.selected_node().and_then(ui::terminal::watch_handle);
        if focus_shortcut(
            ctx,
            self.selected_input(),
            handle,
            &self.input,
            self.chat.draft(),
        ) {
            self.conversation_focus_requested = true;
            self.hold_focus_request = None;
            self.bring_forward = Some(ui::dock::Pane::Conversation);
        }
    }

    pub(super) fn selected_input(&self) -> Option<egui::Id> {
        if self.clan.selection().len() > 1 {
            return None;
        }
        if self.king_selected() {
            return (*self.chat.state() == crate::chat::SessionState::Ready)
                .then(ui::chat::input_id);
        }
        let node = self.selected_node()?;
        if !matches!(
            node.kind,
            crate::model::NodeKind::Envoy | crate::model::NodeKind::Subagent
        ) && let Some(panel) = self.input.messages.as_ref().filter(|p| p.active)
        {
            return node.live.then(|| panel.input_id(node.id.as_str()));
        }
        let terminal = node.terminal_handle.as_deref().and_then(|handle| {
            self.data
                .as_ref()?
                .terminals
                .iter()
                .find(|t| t.handle == handle)
        });
        terminal_input(node, terminal, self.screen.as_ref())
    }

    pub(super) fn request_hold_focus(&mut self) {
        self.hold_focus_request = Some(Request::new(self.selected.clone()));
    }

    pub(super) fn prepare_hold_focus(&self, ctx: &egui::Context) {
        if let Some(request) = &self.hold_focus_request {
            request.apply(ctx, self.selected.as_ref());
        }
    }

    pub(super) fn focus_hold(&mut self, ctx: &egui::Context) {
        if let Some(request) = self.hold_focus_request.take() {
            request.apply(ctx, self.selected.as_ref());
        }
    }
}
