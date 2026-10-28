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

impl StrongholdApp {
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
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }
}
