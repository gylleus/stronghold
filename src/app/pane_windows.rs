//! Immediate child viewports share the app's state and root update pass.

use eframe::egui;

use super::StrongholdApp;
use crate::ui::{
    dock::{Pane, PaneLayout},
    screens,
};

impl StrongholdApp {
    pub(super) fn pane_windows(&mut self, ctx: &egui::Context, now_ms: i64) {
        let root = ctx
            .input(|input| input.viewport().outer_rect)
            .unwrap_or_else(|| ctx.content_rect());
        let panes: Vec<_> = self
            .panes
            .windows()
            .iter()
            .map(|window| window.pane)
            .collect();
        let mut selection_pending = self.hold_focus_request.is_some();
        let mut child_selection = false;
        for pane in panes {
            let title = format!("Stronghold – {}", self.pane_title(pane));
            let window = self.panes.window_mut(pane).unwrap();
            let initial = *window.initial_geometry.get_or_insert_with(|| {
                screens::placement(
                    window.geometry,
                    &screens::connected_displays(ctx.zoom_factor()),
                    root,
                )
            });
            let builder = egui::ViewportBuilder::default()
                .with_title(title)
                .with_active(false)
                .with_min_inner_size(screens::MIN_SIZE)
                .with_inner_size(initial.inner_size)
                // The backend reapplies this as an outer position after native creation.
                .with_position(initial.outer_position.unwrap());
            let mut dock_back = false;
            ctx.show_viewport_immediate(pane.viewport_id(), builder, |ui, _class| {
                let quit = ui
                    .ctx()
                    .options(|options| options.quit_shortcuts.clone())
                    .iter()
                    .any(|shortcut| ui.input_mut(|input| input.consume_shortcut(shortcut)));
                if quit {
                    ui.ctx()
                        .send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                }
                dock_back |= ui.input(|input| input.viewport().close_requested());
                let geometry = ui.input(|input| input.viewport().clone());
                self.panes
                    .window_mut(pane)
                    .unwrap()
                    .geometry
                    .capture(&geometry);
                if pane == Pane::Farm && !self.modal_open() {
                    self.prepare_hold_focus(ui.ctx());
                }
                for command in
                    crate::ui::keys::take_view_commands(ui.ctx(), self.whip_window.bindings())
                {
                    self.switch_file_view(ui.ctx(), command);
                }
                if pane == Pane::Files && !self.modal_open() {
                    self.files.keyboard(ui.ctx());
                }
                self.focus_selected_input_shortcut(ui.ctx());
                let pending_before = self.hold_focus_request.is_some();
                egui::Frame::central_panel(ui.style()).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.horizontal(|ui| {
                        dock_back |= ui.small_button("Dock back").clicked();
                    });
                    ui.separator();
                    self.pane_contents(ui, pane, now_ms);
                });
                selection_pending |= self.hold_focus_request.is_some();
                child_selection |= !pending_before && self.hold_focus_request.is_some();
                if pane == Pane::Farm {
                    self.focus_hold(ui.ctx());
                    self.farm.three_d.finish_frame(ui.ctx());
                }
                if dock_back && pane == Pane::Farm {
                    self.farm.three_d.release_mouse();
                }
            });
            if dock_back {
                self.panes.dock_back(pane);
            }
        }
        self.apply_panel_layout();
        if let Some(pane) = self.bring_forward.take() {
            self.panes.activate(pane);
        }
        focus_windows(ctx, &mut self.panes, selection_pending, child_selection);
        if self.panes.is_popped(Pane::Farm) && self.hold_focus_request.is_some() {
            ctx.request_repaint();
        }
    }
}

fn focus_windows(
    ctx: &egui::Context,
    panes: &mut PaneLayout,
    selection_pending: bool,
    child_selection: bool,
) {
    for pane in panes.take_window_focus() {
        if panes.is_popped(pane) && !(pane == Pane::Conversation && selection_pending) {
            raise_window(ctx, pane.viewport_id());
        }
    }
    if child_selection {
        let target = if panes.is_popped(Pane::Farm) {
            Pane::Farm.viewport_id()
        } else {
            egui::ViewportId::ROOT
        };
        raise_window(ctx, target);
    }
}

fn raise_window(ctx: &egui::Context, viewport: egui::ViewportId) {
    ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn focus_commands(
        hold_popped: bool,
        selection: bool,
        child_selection: bool,
        explicit_open: bool,
    ) -> egui::FullOutput {
        let mut panes = PaneLayout::default();
        panes.pop_out(Pane::Conversation);
        if hold_popped {
            panes.pop_out(Pane::Farm);
        }
        panes.take_window_focus();
        if explicit_open || selection {
            panes.activate(Pane::Conversation);
        }
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            for pane in [Pane::Farm, Pane::Conversation] {
                ui.ctx()
                    .show_viewport_deferred(pane.viewport_id(), Default::default(), |_, _| {});
            }
            focus_windows(ui.ctx(), &mut panes, selection, child_selection);
        });
        output.textures_delta.clear();
        output
    }

    #[test]
    fn background_selection_and_main_navigation_do_not_raise_any_window() {
        for hold_popped in [false, true] {
            let output = focus_commands(hold_popped, true, false, false);
            assert!(
                output
                    .viewport_output
                    .values()
                    .all(|output| !output.commands.contains(&egui::ViewportCommand::Focus))
            );
        }
    }

    #[test]
    fn explicit_open_restores_and_focuses_conversation() {
        let output = focus_commands(false, false, false, true);
        let commands = &output.viewport_output[&Pane::Conversation.viewport_id()].commands;
        assert!(commands.contains(&egui::ViewportCommand::Minimized(false)));
        assert!(commands.contains(&egui::ViewportCommand::Focus));
    }

    #[test]
    fn selection_from_child_raises_only_the_window_containing_hold() {
        for hold_popped in [false, true] {
            let output = focus_commands(hold_popped, true, true, false);
            let focused: Vec<_> = output
                .viewport_output
                .iter()
                .filter(|(_, output)| output.commands.contains(&egui::ViewportCommand::Focus))
                .map(|(id, _)| *id)
                .collect();
            assert_eq!(
                focused,
                vec![if hold_popped {
                    Pane::Farm.viewport_id()
                } else {
                    egui::ViewportId::ROOT
                }]
            );
        }
    }
}
