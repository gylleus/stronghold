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
        let handle = handle.filter(|h| selected_input == Some(ui::terminal::input_id(h)));
        ui::terminal::focus_input_shortcut(ctx, handle, input)
    }
}

fn prompt_cancel_has_focus(ctx: &egui::Context, help_open: bool) -> bool {
    !help_open && ctx.memory(|m| m.focused().is_none_or(|id| id == ui::keys::hold_focus_id()))
}

impl StrongholdApp {
    pub(super) fn request_prompt_cancel(&mut self, ctx: &egui::Context) -> bool {
        if !prompt_cancel_has_focus(ctx, self.help_open)
            || self.input.show_screen
            || self.input.show_scrollback
            || self.transcript.is_none()
            || self.clan.selection().len() > 1
            || self.shows_chat()
        {
            return false;
        }
        let Some(node) = self.selected_node() else {
            return false;
        };
        let Some(handle) = ui::terminal::watch_handle(node) else {
            return false;
        };
        let live = self
            .screen
            .as_ref()
            .filter(|s| s.handle == handle && s.error.is_none())
            .map(|s| {
                s.pending_prompt.is_some()
                    || crate::detect::detect_prompt(&s.lines, node.agent.as_ref()).is_some()
            })
            .unwrap_or_else(|| {
                self.data.as_ref().is_some_and(|data| {
                    data.pending_prompts
                        .get(handle)
                        .is_some_and(Option::is_some)
                        || data.needs_input.get(handle).is_some_and(Option::is_some)
                })
            });
        if live {
            self.input.cancel_requested = Some(handle.to_owned());
        }
        live
    }

    pub(super) fn focus_selected_input_shortcut(&mut self, ctx: &egui::Context) {
        if self.search.is_open() || self.close.is_open() || self.ledger_panel.is_open() {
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
