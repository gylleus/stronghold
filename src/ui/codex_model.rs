//! Shared Codex model and effort controls, matching Claude's default / preset / custom UX.
use eframe::egui;

use crate::codex::models::{Model, catalog};
use crate::ui::kit;
use crate::ui::tokens::{self, space, ty};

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

/// A choice in the model list; the custom id lives in `model`.
#[derive(Clone, PartialEq)]
enum Pick {
    Default,
    Listed(String),
    Custom,
}

const WIDTH: f32 = 220.0;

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
        ui.spacing_mut().item_spacing.y = space::SM;
        let mut pick = match (custom, model.as_deref()) {
            (true, _) => Pick::Custom,
            (false, None) => Pick::Default,
            (false, Some(m)) => Pick::Listed(m.to_owned()),
        };
        let labels: Vec<String> = models
            .iter()
            .map(|m| label(Some(&m.model), &models))
            .collect();
        let listed: Vec<(Pick, &str)> = models
            .iter()
            .zip(&labels)
            .map(|(m, l)| (Pick::Listed(m.model.clone()), l.as_str()))
            .collect();
        let groups: [(&str, &[(Pick, &str)]); 3] = [
            ("", &[(Pick::Default, "Codex default")]),
            ("", &listed),
            ("", &[(Pick::Custom, "Custom…")]),
        ];
        if kit::select_groups(ui, (id, "codex_model"), WIDTH, &mut pick, &groups, "") {
            match pick {
                Pick::Default => {
                    *model = None;
                    *effort = None;
                    custom = false;
                }
                Pick::Listed(m) => {
                    *model = Some(m);
                    custom = false;
                }
                Pick::Custom => custom = true,
            }
        }
        if custom {
            let mut text = model.clone().unwrap_or_default();
            if kit::field(&mut text, "Custom model id")
                .width(WIDTH)
                .show(ui)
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
            let mut options = vec![(None, "Codex default")];
            if let Some(m) = selected {
                options.extend(m.supported_reasoning_efforts.iter().map(|level| {
                    (
                        Some(level.reasoning_effort.clone()),
                        level.reasoning_effort.as_str(),
                    )
                }));
            }
            ui.horizontal(|ui| {
                let t = tokens::of(ui);
                kit::text_line(ui, "Reasoning", ty::UI, t.p.text_secondary);
                kit::select(ui, (id, "codex_effort"), 140.0, effort, &options);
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
