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
