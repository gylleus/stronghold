//! Native relative mouse look. Capture is temporary and never persisted.
use eframe::egui::{self, Pos2, Vec2, ViewportCommand, viewport::CursorGrab};

#[derive(Default)]
pub(super) struct MouseLook {
    context: Option<egui::Context>,
    seen_frame: u64,
}

impl MouseLook {
    pub fn captured(&self) -> bool {
        self.context.is_some()
    }

    pub fn seen(&mut self, ctx: &egui::Context) {
        self.seen_frame = ctx.cumulative_frame_nr();
    }

    pub fn capture(&mut self, ctx: &egui::Context, center: Pos2) {
        if self.captured() {
            return;
        }
        self.context = Some(ctx.clone());
        self.seen(ctx);
        ctx.send_viewport_cmd(ViewportCommand::CursorPosition(center));
        ctx.send_viewport_cmd(ViewportCommand::CursorGrab(CursorGrab::Locked));
        ctx.send_viewport_cmd(ViewportCommand::CursorVisible(false));
    }

    pub fn release(&mut self) {
        if let Some(ctx) = self.context.take() {
            ctx.send_viewport_cmd(ViewportCommand::CursorGrab(CursorGrab::None));
            ctx.send_viewport_cmd(ViewportCommand::CursorVisible(true));
        }
    }

    pub fn finish_frame(&mut self, ctx: &egui::Context, active: bool) {
        if !active || self.seen_frame != ctx.cumulative_frame_nr() {
            self.release();
        }
    }

    pub fn delta(&self, ctx: &egui::Context) -> Vec2 {
        if self.captured() {
            // Raw relative motion keeps turning after the cursor reaches a screen edge.
            ctx.input(|i| i.pointer.motion().unwrap_or_default())
        } else {
            Vec2::ZERO
        }
    }
}

impl Drop for MouseLook {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(
        ctx: &egui::Context,
        input: egui::RawInput,
        ui: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        let mut output = ctx.run_ui(input, ui);
        output.textures_delta.clear();
        output
    }

    #[test]
    fn relative_motion_works_without_dragging_and_release_stops_it() {
        let ctx = egui::Context::default();
        let mut mouse = MouseLook::default();
        let output = frame(&ctx, egui::RawInput::default(), |ui| {
            let ctx = ui.ctx();
            mouse.capture(ctx, Pos2::new(100.0, 100.0));
        });
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::CursorGrab(CursorGrab::Locked))
        );
        let _ = frame(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::MouseMoved(egui::vec2(80.0, -12.0))],
                ..Default::default()
            },
            |ui| {
                let ctx = ui.ctx();
                mouse.seen(ctx);
                assert_eq!(mouse.delta(ctx), egui::vec2(80.0, -12.0));
                mouse.finish_frame(ctx, true);
                assert!(mouse.captured());
                mouse.release();
                assert_eq!(mouse.delta(ctx), Vec2::ZERO);
            },
        );
        assert!(!mouse.captured());
    }

    #[test]
    fn hidden_or_inactive_view_releases_native_cursor() {
        let ctx = egui::Context::default();
        let mut mouse = MouseLook::default();
        let _ = frame(&ctx, Default::default(), |ui| {
            mouse.capture(ui.ctx(), Pos2::ZERO)
        });
        let output = frame(&ctx, Default::default(), |ui| {
            mouse.finish_frame(ui.ctx(), true)
        });
        assert!(!mouse.captured());
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::CursorGrab(CursorGrab::None))
        );
        let _ = frame(&ctx, Default::default(), |ui| {
            let ctx = ui.ctx();
            mouse.capture(ctx, Pos2::ZERO);
            mouse.finish_frame(ctx, false);
        });
        assert!(!mouse.captured());
    }
}
