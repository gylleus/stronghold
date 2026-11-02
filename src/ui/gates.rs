//! Decisions shared by the King column and coordinator details.
use crate::clan::ClanData;
use eframe::egui::{self, Ui};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct GatePanel {
    drafts: BTreeMap<String, String>,
    pub busy: BTreeSet<String>,
    pub errors: BTreeMap<String, String>,
    feedback: BTreeMap<String, GateFeedback>,
}

struct GateFeedback {
    run_id: String,
    text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub gate_id: String,
    pub resolution: String,
}

impl GatePanel {
    /// Concurrent completions keep separate notices until the user dismisses each one.
    pub fn resolved(&mut self, result: &crate::orca::gates::ResolvedGate) {
        let gate = &result.gate;
        let delivery = match &result.coordinator_message_error {
            Some(error) => format!("coordinator message failed: {error}"),
            None => "sent to the coordinator".into(),
        };
        self.feedback.insert(
            gate.id.clone(),
            GateFeedback {
                run_id: gate.run_id.clone(),
                text: format!(
                    "Decision recorded for gate {} on task {} (run {}); {delivery}.",
                    gate.id, gate.task_id, gate.run_id
                ),
            },
        );
    }

    pub fn show(&mut self, ui: &mut Ui, data: &ClanData, run: Option<&str>) -> Option<Resolution> {
        let gates: Vec<_> = data
            .gates
            .values()
            .flatten()
            .filter(|g| g.pending() && run.is_none_or(|id| id == g.run_id))
            .collect();
        let mut dismissed = Vec::new();
        for (id, feedback) in &self.feedback {
            if run.is_some_and(|run| run != feedback.run_id) {
                continue;
            }
            ui.push_id(("gate_feedback", id), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(&feedback.text);
                    if ui.small_button("Dismiss").clicked() {
                        dismissed.push(id.clone());
                    }
                });
            });
        }
        for id in dismissed {
            self.feedback.remove(&id);
        }
        if gates.is_empty() {
            return None;
        }
        ui.heading("Decisions for you");
        let mut action = None;
        for gate in gates {
            ui.push_id(&gate.id, |ui| {
                ui.group(|ui| {
                    ui.label(egui::RichText::new(&gate.question).strong());
                    let task = data
                        .tasks
                        .get(&gate.run_id)
                        .into_iter()
                        .flatten()
                        .find(|t| t.id == gate.task_id)
                        .map_or(gate.task_id.as_str(), |t| t.label());
                    ui.weak(format!("Task: {task}"));
                    ui.weak(format!("Run: {}", gate.run_id));
                    let live = crate::orca::gates::live_coordinator(
                        &data.runs,
                        &data.terminals,
                        &gate.run_id,
                    )
                    .is_some();
                    if !live {
                        ui.weak(crate::orca::gates::NO_COORDINATOR);
                    }
                    ui.add_enabled_ui(live && !self.busy.contains(&gate.id), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for option in &gate.options {
                                if ui.button(option).clicked() {
                                    action = Some(Resolution {
                                        gate_id: gate.id.clone(),
                                        resolution: option.clone(),
                                    });
                                }
                            }
                        });
                        let draft = self.drafts.entry(gate.id.clone()).or_default();
                        ui.add(
                            egui::TextEdit::multiline(draft)
                                .desired_rows(2)
                                .hint_text("Or enter your decision"),
                        );
                        if ui
                            .add_enabled(!draft.trim().is_empty(), egui::Button::new("Resolve"))
                            .clicked()
                        {
                            action = Some(Resolution {
                                gate_id: gate.id.clone(),
                                resolution: draft.clone(),
                            });
                        }
                    });
                    if self.busy.contains(&gate.id) {
                        ui.label("Resolving…");
                    }
                    if let Some(error) = self.errors.get(&gate.id) {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                });
            });
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::test_util::text_center;

    #[test]
    fn options_free_text_busy_and_run_filter() {
        let gate = crate::orca::gates::parse_gate_list(include_bytes!(
            "../../tests/fixtures/orca/gate_list.json"
        ))
        .unwrap()
        .remove(0);
        let mut data = ClanData::default();
        data.gates.insert(gate.run_id.clone(), vec![gate.clone()]);
        data.runs.push(crate::orca::Run {
            id: gate.run_id.clone(),
            coordinator_handle: Some("coord".into()),
            ..Default::default()
        });
        data.terminals.push(crate::orca::Terminal {
            handle: "coord".into(),
            connected: true,
            ..Default::default()
        });
        let ctx = egui::Context::default();
        let mut panel = GatePanel::default();
        let frame = |panel: &mut GatePanel, events, run| {
            let mut action = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(560.0, 500.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| action = panel.show(ui, &data, run),
            );
            output.textures_delta.clear();
            (output, action)
        };
        let click = |panel: &mut GatePanel, label: &str| {
            frame(panel, vec![], None);
            let output = frame(panel, vec![], None).0;
            let pos = text_center(&output, label).expect(label);
            frame(panel, vec![egui::Event::PointerMoved(pos)], None);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(panel, vec![button(true)], None);
            frame(panel, vec![button(false)], None).1
        };
        assert_eq!(
            click(&mut panel, "Blue"),
            Some(Resolution {
                gate_id: gate.id.clone(),
                resolution: "Blue".into()
            })
        );
        assert_eq!(click(&mut panel, "Resolve"), None);
        panel
            .drafts
            .insert(gate.id.clone(), "Use both colours".into());
        assert_eq!(
            click(&mut panel, "Resolve").unwrap().resolution,
            "Use both colours"
        );
        panel.busy.insert(gate.id.clone());
        assert_eq!(click(&mut panel, "Green"), None);
        panel
            .errors
            .insert(gate.id.clone(), "Coordinator is gone".into());
        assert!(text_center(&frame(&mut panel, vec![], None).0, "Coordinator is gone").is_some());
        assert!(
            text_center(
                &frame(&mut panel, vec![], Some("other_run")).0,
                &gate.question
            )
            .is_none()
        );
    }

    #[test]
    fn missing_coordinator_disables_decisions_with_reason() {
        let gate = crate::orca::gates::parse_gate_list(include_bytes!(
            "../../tests/fixtures/orca/gate_list.json"
        ))
        .unwrap()
        .remove(0);
        let mut data = ClanData::default();
        data.gates.insert(gate.run_id.clone(), vec![gate]);
        let mut panel = GatePanel::default();
        assert_eq!(
            crate::ui::test_util::click_label("Blue", |ui| panel.show(ui, &data, None)),
            None
        );
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            panel.show(ui, &data, None);
        });
        output.textures_delta.clear();
        assert!(text_center(&output, crate::orca::gates::NO_COORDINATOR).is_some());
    }

    #[test]
    fn mixed_completions_keep_delivery_failure_visible() {
        let mut gate = crate::orca::gates::parse_gate_resolve(include_bytes!(
            "../../tests/fixtures/orca/gate_resolve.json"
        ))
        .unwrap();
        let failed_id = gate.id.clone();
        let mut panel = GatePanel::default();
        panel.resolved(&crate::orca::gates::ResolvedGate {
            gate: gate.clone(),
            coordinator_message_error: Some("bus offline".into()),
        });
        gate.id = "another_gate".into();
        panel.resolved(&crate::orca::gates::ResolvedGate {
            gate,
            coordinator_message_error: None,
        });
        assert_eq!(panel.feedback.len(), 2);
        let warning = &panel.feedback[&failed_id].text;
        assert!(warning.contains("bus offline"));
        assert!(warning.contains(&failed_id));
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            panel.show(ui, &ClanData::default(), None);
        });
        output.textures_delta.clear();
        assert!(text_center(&output, &panel.feedback[&failed_id].text).is_some());
    }
}
