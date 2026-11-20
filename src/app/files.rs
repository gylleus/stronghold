//! Hold/Files navigation is independent of clan polling and works from native child windows.
use super::StrongholdApp;
use crate::ui::{
    dock::{Pane, PaneLayout},
    file_viewer::FileViewer,
    keys::KeyCommand,
};
use eframe::egui;

impl StrongholdApp {
    pub(super) fn switch_file_view(&mut self, ctx: &egui::Context, command: KeyCommand) -> bool {
        if switch_view(ctx, &mut self.files, &mut self.panes, command) {
            self.hold_focus_request = None;
            self.farm.three_d.release_mouse();
            true
        } else {
            false
        }
    }
}

fn switch_view(
    ctx: &egui::Context,
    files: &mut FileViewer,
    panes: &mut PaneLayout,
    command: KeyCommand,
) -> bool {
    let pane = match command {
        KeyCommand::ShowHold => {
            files.focused = false;
            Pane::Farm
        }
        KeyCommand::ShowFiles => {
            files.focused = !panes.is_popped(Pane::Files);
            Pane::Files
        }
        _ => return false,
    };
    panes.activate(pane);
    if !panes.is_popped(pane) {
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        }
        if pane == Pane::Farm {
            crate::ui::keys::focus_hold(ctx);
        }
    }
    ctx.request_repaint_of(egui::ViewportId::ROOT);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_switch_views_without_clan_data_or_losing_recent_files() {
        let ctx = egui::Context::default();
        let mut files = FileViewer::default();
        let mut panes = PaneLayout::default();
        files.restore_recent(vec![crate::file_paths::Location {
            path: "/tmp/report.png".into(),
            line: None,
        }]);
        for (key, visible) in [
            (egui::Key::F, true),
            (egui::Key::H, false),
            (egui::Key::F, true),
        ] {
            let command = crate::ui::keys::command_for_event(
                &egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                },
                true,
            )
            .unwrap();
            assert!(switch_view(&ctx, &mut files, &mut panes, command));
            assert_eq!(files.focused, visible);
            assert_eq!(files.recent().len(), 1);
        }
    }

    #[test]
    fn popped_views_are_raised_without_duplicate_readers() {
        let ctx = egui::Context::default();
        let mut files = FileViewer::default();
        let mut panes = PaneLayout::default();
        panes.open_files();
        assert!(panes.pop_out(Pane::Files));
        panes.take_window_focus();
        switch_view(&ctx, &mut files, &mut panes, KeyCommand::ShowFiles);
        assert!(!files.focused);
        assert_eq!(panes.take_window_focus(), vec![Pane::Files]);
        switch_view(&ctx, &mut files, &mut panes, KeyCommand::ShowHold);
        assert!(panes.is_visible(Pane::Farm));
        assert!(panes.is_popped(Pane::Files));
        assert!(panes.pop_out(Pane::Farm));
        panes.take_window_focus();
        switch_view(&ctx, &mut files, &mut panes, KeyCommand::ShowHold);
        assert_eq!(panes.take_window_focus(), vec![Pane::Farm]);
    }
}
