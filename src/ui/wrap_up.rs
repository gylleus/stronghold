//! Reviewable done-report plan, also used by the scratch screenshot fixture.
use crate::wrap_up::{PROTOCOL, Plan, Step};
use eframe::egui::{self, RichText};

#[derive(Default, PartialEq)]
pub enum Response {
    #[default]
    None,
    Confirm,
    Cancel,
}

pub fn plan(ui: &mut egui::Ui, plan: &Plan) -> Response {
    ui.heading(format!("Wrap up done dwarves ({})", plan.rows.len()));
    ui.label(
        "Live dwarves receive permission to leave through finish_session. Its guards still apply.",
    );
    ui.weak(
        "Only merged worktrees approved by the cleanup planner are removed. Branches are kept.",
    );
    egui::ScrollArea::vertical()
        .max_height(480.0)
        .show(ui, |ui| {
            for row in &plan.rows {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.strong(&row.label);
                    if let Some(reason) = &row.refused {
                        ui.label(format!("Skip: {reason}"));
                    } else {
                        ui.label(match &row.step {
                            Step::Tell(_) => format!("Tell dwarf: {PROTOCOL}"),
                            Step::Close(_) => "Close dead terminal".into(),
                            Step::None => "Terminal already gone".into(),
                        });
                    }
                    for warning in &row.warnings {
                        ui.label(RichText::new(warning).color(ui.visuals().warn_fg_color));
                    }
                    if let Some(path) = &row.cleanup {
                        ui.label(path);
                    }
                    ui.weak(&row.cleanup_note);
                });
            }
        });
    let mut response = Response::None;
    ui.horizontal(|ui| {
        if ui
            .add_enabled(plan.can_run(), egui::Button::new("Confirm wrap up"))
            .clicked()
        {
            response = Response::Confirm;
        }
        if ui.button("Cancel").clicked() {
            response = Response::Cancel;
        }
    });
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::NodeId, ui::test_util::text_center, wrap_up::Row};
    struct Harness {
        ctx: egui::Context,
        plan: Plan,
        time: f64,
        response: Response,
    }
    impl Harness {
        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            self.time += 0.1;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 700.0),
                    )),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        self.response = plan(ui, &self.plan);
                    });
                },
            );
            output.textures_delta.clear();
            output
        }
        fn click(&mut self, text: &str) {
            self.frame(vec![]);
            let pos = text_center(&self.frame(vec![]), text).unwrap();
            for pressed in [true, false] {
                self.frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
        }
    }
    fn harness(refused: bool) -> Harness {
        Harness {
            ctx: egui::Context::default(),
            time: 0.0,
            response: Response::None,
            plan: Plan {
                rows: vec![Row {
                    node_id: NodeId::terminal("fixture"),
                    report_id: "report".into(),
                    label: "Fixture".into(),
                    step: if refused {
                        Step::None
                    } else {
                        Step::Close("fixture".into())
                    },
                    warnings: vec![
                        "Uncommitted work: M file.rs".into(),
                        "Unpushed work: 2 commits".into(),
                    ],
                    refused: refused.then(|| "Protected clan role".into()),
                    cleanup: None,
                    cleanup_note: "Keep worktree".into(),
                }],
            },
        }
    }
    #[test]
    fn preview_and_cancel_do_not_confirm_and_warnings_are_shown() {
        let mut h = harness(false);
        h.frame(vec![]);
        let frame = h.frame(vec![]);
        assert!(matches!(h.response, Response::None));
        assert!(text_center(&frame, "Uncommitted work: M file.rs").is_some());
        assert!(text_center(&frame, "Unpushed work: 2 commits").is_some());
        h.click("Cancel");
        assert!(matches!(h.response, Response::Cancel));
    }
    #[test]
    fn confirmation_requires_a_click_and_a_runnable_plan() {
        let mut h = harness(false);
        h.click("Confirm wrap up");
        assert!(matches!(h.response, Response::Confirm));
        let mut h = harness(true);
        h.click("Confirm wrap up");
        assert!(matches!(h.response, Response::None));
    }
}
