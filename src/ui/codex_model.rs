//! Shared Codex model and effort controls, matching Claude's default / preset / custom UX.
use eframe::egui;

use crate::codex::models::{Model, catalog};

fn label(model: Option<&str>, models: &[Model]) -> String {
    match model.filter(|m| !m.trim().is_empty()) {
        None => "Codex default".into(),
        Some(id) => models.iter().find(|m| m.model == id).map_or_else(
            || "Custom…".into(),
            |m| {
                m.display_name
                    .replace("-Sol", " Sol")
                    .replace("-Astra", " Astra")
                    .replace("-Terra", " Terra")
                    .replace("-Luna", " Luna")
            },
        ),
    }
}

pub fn picker(
    ui: &mut egui::Ui,
    id: &str,
    model: &mut Option<String>,
    effort: &mut Option<String>,
) {
    let models = catalog();
    let custom_id = ui.make_persistent_id((id, "codex_custom"));
    let unknown = model
        .as_deref()
        .is_some_and(|id| !id.is_empty() && !models.iter().any(|m| m.model == id));
    let mut custom = unknown
        || ui.data(|d| {
            d.get_temp::<(Option<String>, bool)>(custom_id)
                .is_some_and(|(previous, custom)| previous == *model && custom)
        });
    let before = model.clone();
    ui.vertical(|ui| {
        egui::ComboBox::from_id_salt((id, "codex_model"))
            .width(220.0)
            .selected_text(if custom {
                "Custom…".into()
            } else {
                label(model.as_deref(), &models)
            })
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(!custom && model.is_none(), "Codex default")
                    .clicked()
                {
                    *model = None;
                    *effort = None;
                    custom = false;
                }
                for item in &models {
                    if ui
                        .selectable_label(
                            !custom && model.as_deref() == Some(&item.model),
                            label(Some(&item.model), &models),
                        )
                        .on_hover_text(&item.model)
                        .clicked()
                    {
                        *model = Some(item.model.clone());
                        custom = false;
                    }
                }
                ui.separator();
                if ui.selectable_label(custom, "Custom…").clicked() {
                    custom = true;
                }
            });
        if custom {
            let mut text = model.clone().unwrap_or_default();
            if ui
                .add(
                    egui::TextEdit::singleline(&mut text)
                        .hint_text("Custom model id")
                        .desired_width(220.0),
                )
                .changed()
            {
                *model = (!text.trim().is_empty()).then_some(text);
            }
        }
        if before != *model {
            // Effort belongs to a model; don't carry an unsupported level across choices.
            *effort = None;
        }
        let selected = models
            .iter()
            .find(|m| Some(m.model.as_str()) == model.as_deref());
        if selected.is_some_and(|m| !m.supported_reasoning_efforts.is_empty()) || effort.is_some() {
            ui.horizontal(|ui| {
                ui.label("Reasoning");
                egui::ComboBox::from_id_salt((id, "codex_effort"))
                    .selected_text(effort.as_deref().unwrap_or("Codex default"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(effort, None, "Codex default");
                        if let Some(m) = selected {
                            for level in &m.supported_reasoning_efforts {
                                ui.selectable_value(
                                    effort,
                                    Some(level.reasoning_effort.clone()),
                                    &level.reasoning_effort,
                                )
                                .on_hover_text(&level.description);
                            }
                        }
                    });
            });
        }
    });
    ui.data_mut(|d| d.insert_temp(custom_id, (model.clone(), custom)));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_custom_ids_stay_custom() {
        let models = crate::codex::models::fallback();
        assert_eq!(label(None, &models), "Codex default");
        assert_eq!(label(Some("my/private-model"), &models), "Custom…");
        assert_eq!(label(Some("gpt-6-astra"), &models), "GPT-6 Astra");
    }
}
