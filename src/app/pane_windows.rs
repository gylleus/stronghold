//! Immediate child viewports share the app's state and root update pass.

use eframe::egui;

use super::StrongholdApp;
use crate::ui::{dock::Pane, screens};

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
        let mut hold_focus = false;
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
                .with_decorations(true)
                .with_resizable(true)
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
                if pane == Pane::Farm {
                    self.prepare_hold_focus(ui.ctx());
                }
                egui::Frame::central_panel(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        dock_back |= ui.small_button("Dock back").clicked();
                    });
                    ui.separator();
                    self.pane_contents(ui, pane, now_ms);
                });
                if pane == Pane::Farm {
                    hold_focus |= self.hold_focus_request.is_some();
                    self.focus_hold(ui.ctx());
                    self.farm.three_d.finish_frame(ui.ctx());
                }
                if dock_back {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    if pane == Pane::Farm {
                        self.farm.three_d.release_mouse();
                    }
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
        for pane in self.panes.take_window_focus() {
            if self.panes.is_popped(pane) {
                ctx.send_viewport_cmd_to(
                    pane.viewport_id(),
                    egui::ViewportCommand::Minimized(false),
                );
                ctx.send_viewport_cmd_to(pane.viewport_id(), egui::ViewportCommand::Focus);
            }
        }
        if self.panes.is_popped(Pane::Farm) && (hold_focus || self.hold_focus_request.is_some()) {
            if self.hold_focus_request.is_some() {
                ctx.request_repaint();
            }
            ctx.send_viewport_cmd_to(
                Pane::Farm.viewport_id(),
                egui::ViewportCommand::Minimized(false),
            );
            ctx.send_viewport_cmd_to(Pane::Farm.viewport_id(), egui::ViewportCommand::Focus);
        }
    }
}
