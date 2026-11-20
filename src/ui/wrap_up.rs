//! Reviewable done-report plan, also used by the scratch screenshot fixture.
use crate::wrap_up::{PROTOCOL, Plan, Step};
use eframe::egui;

use crate::ui::tokens::{self, Tone, space, ty};
use crate::ui::{kit, widgets};

#[derive(Default, PartialEq)]
pub enum Response {
    #[default]
    None,
    Confirm,
    Cancel,
}

/// The plan: one card per done dwarf, then Cancel and Confirm.
pub fn plan(ui: &mut egui::Ui, plan: &Plan) -> Response {
    kit::dialog_body(ui, |ui| {
        let t = tokens::of(ui);
        let count = plan.rows.len().to_string();
        kit::section_header(ui, "Done dwarves", Some(&count), |_| {});
        kit::text(
            ui,
            "Live dwarves receive permission to leave through finish_session. Its guards still \
             apply.",
            ty::UI,
            t.p.text_secondary,
        );
        kit::text(
            ui,
            "Only merged worktrees approved by the cleanup planner are removed. Branches are kept.",
            ty::SMALL,
            t.p.text_tertiary,
        );
        ui.add_space(space::MD);
        egui::ScrollArea::vertical()
            .max_height(480.0)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = space::SM;
                for row in &plan.rows {
                    kit::card_frame(ui.ctx()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = space::XS;
                        ui.horizontal(|ui| {
                            kit::text_line(ui, &row.label, ty::LABEL, t.p.text);
                            if row.refused.is_some() {
                                kit::pill(ui, Tone::Neutral, false, "Skip");
                            }
                        });
                        let step = match (&row.refused, &row.step) {
                            (Some(reason), _) => format!("Skip: {reason}"),
                            (None, Step::Tell(_)) => format!("Tell dwarf: {PROTOCOL}"),
                            (None, Step::Close(_)) => "Close dead terminal".into(),
                            (None, Step::None) => "Terminal already gone".into(),
                        };
                        kit::text(ui, &step, ty::UI, t.p.text_secondary);
                        for warning in &row.warnings {
                            widgets::callout_text(ui, Tone::Warning, warning);
                        }
                        if let Some(path) = &row.cleanup {
                            kit::text_line(ui, path, ty::MONO_SMALL, t.p.text_secondary);
                        }
                        kit::text(ui, &row.cleanup_note, ty::SMALL, t.p.text_tertiary);
                    });
                }
            });
    });
    let mut response = Response::None;
    kit::action_bar(
        ui,
        |_| {},
        // Confirm first, so Tab reaches it before Cancel.
        |ui| {
            if ui
                .add_enabled(
                    plan.can_run(),
                    kit::button(kit::Kind::Primary, "Confirm wrap up"),
                )
                .clicked()
            {
                response = Response::Confirm;
            }
            if kit::button(kit::Kind::Ghost, "Cancel").show(ui).clicked() {
                response = Response::Cancel;
            }
        },
    );
    response
}

/// While the plan is read (or re-read after a confirm): a spinner and Cancel.
pub fn reading(ui: &mut egui::Ui, rechecking: bool) -> Response {
    kit::dialog_body(ui, |ui| {
        let t = tokens::of(ui);
        ui.horizontal(|ui| {
            ui.spinner();
            kit::text(
                ui,
                if rechecking {
                    "Rechecking the plan… If anything changed, confirm the new plan."
                } else {
                    "Checking terminals and worktrees…"
                },
                ty::UI,
                t.p.text_secondary,
            );
        });
    });
    close_bar(ui, "Cancel")
}

/// A message that ends the wrap-up, and Close.
pub fn message(ui: &mut egui::Ui, message: &str) -> Response {
    kit::dialog_body(ui, |ui| {
        let t = tokens::of(ui);
        kit::text(ui, message, ty::UI, t.p.text);
    });
    close_bar(ui, "Close")
}

fn close_bar(ui: &mut egui::Ui, label: &str) -> Response {
    let clicked = kit::action_bar(
        ui,
        |_| {},
        |ui| kit::button(kit::Kind::Secondary, label).show(ui).clicked(),
    );
    if clicked {
        Response::Cancel
    } else {
        Response::None
    }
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
