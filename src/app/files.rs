//! Hold/Files/Board navigation is independent of clan polling and works from native child windows.
use super::StrongholdApp;
use crate::ui::{
    board::BoardView,
    dock::{Pane, PaneLayout},
    file_viewer::FileViewer,
    keys::KeyCommand,
};
use eframe::egui;

impl StrongholdApp {
    /// Whether the main window shows the panes, rather than Files or the Board.
    pub(super) fn panes_shown(&self) -> bool {
        !self.files.focused && !self.board.view.focused
    }

    pub(super) fn switch_main_view(&mut self, ctx: &egui::Context, command: KeyCommand) -> bool {
        if switch_view(
            ctx,
            &mut self.files,
            &mut self.board.view,
            &mut self.panes,
            command,
        ) {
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
    board: &mut BoardView,
    panes: &mut PaneLayout,
    command: KeyCommand,
) -> bool {
    // A popped view is raised and leaves the main window as it is.
    let pane = match command {
        KeyCommand::ShowHold => {
            files.focused = false;
            board.focused = false;
            Pane::Farm
        }
        KeyCommand::ShowFiles => {
            files.focused = !panes.is_popped(Pane::Files);
            board.focused &= !files.focused;
            Pane::Files
        }
        KeyCommand::ShowBoard => {
            board.focused = !panes.is_popped(Pane::Board);
            files.focused &= !board.focused;
            Pane::Board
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
        let mut board = BoardView::default();
        let mut panes = PaneLayout::default();
        files.restore_recent(vec![crate::file_paths::Location {
            path: "/tmp/report.png".into(),
            line: None,
        }]);
        for (key, files_shown, board_shown) in [
            (egui::Key::F, true, false),
            (egui::Key::H, false, false),
            (egui::Key::F, true, false),
            (egui::Key::B, false, true),
            (egui::Key::F, true, false),
            (egui::Key::B, false, true),
            (egui::Key::H, false, false),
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
            assert!(switch_view(
                &ctx, &mut files, &mut board, &mut panes, command
            ));
            assert_eq!(files.focused, files_shown);
            assert_eq!(board.focused, board_shown);
            assert_eq!(files.recent().len(), 1);
        }
    }

    #[test]
    fn popped_views_are_raised_without_duplicate_readers() {
        let ctx = egui::Context::default();
        let mut files = FileViewer::default();
        let mut board = BoardView::default();
        let mut panes = PaneLayout::default();
        panes.open_files();
        assert!(panes.pop_out(Pane::Files));
        panes.take_window_focus();
        switch_view(
            &ctx,
            &mut files,
            &mut board,
            &mut panes,
            KeyCommand::ShowFiles,
        );
        assert!(!files.focused);
        assert_eq!(panes.take_window_focus(), vec![Pane::Files]);
        switch_view(
            &ctx,
            &mut files,
            &mut board,
            &mut panes,
            KeyCommand::ShowHold,
        );
        assert!(panes.is_visible(Pane::Farm));
        assert!(panes.is_popped(Pane::Files));
        assert!(panes.pop_out(Pane::Farm));
        panes.take_window_focus();
        switch_view(
            &ctx,
            &mut files,
            &mut board,
            &mut panes,
            KeyCommand::ShowHold,
        );
        assert_eq!(panes.take_window_focus(), vec![Pane::Farm]);
    }

    #[test]
    fn a_popped_board_is_raised_and_leaves_the_main_view_alone() {
        let ctx = egui::Context::default();
        let mut files = FileViewer::default();
        let mut board = BoardView::default();
        let mut panes = PaneLayout::default();
        panes.open_board();
        assert!(panes.pop_out(Pane::Board));
        panes.take_window_focus();
        files.focused = true;
        switch_view(
            &ctx,
            &mut files,
            &mut board,
            &mut panes,
            KeyCommand::ShowBoard,
        );
        assert!(files.focused && !board.focused);
        assert_eq!(panes.take_window_focus(), vec![Pane::Board]);
    }
}
