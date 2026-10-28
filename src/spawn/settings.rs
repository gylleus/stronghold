//! Spawn settings: the `spawn` section of `settings.json` (edited in the Settings pane's
//! General section) and the `dwarves` section (the King section): the default model and effort
//! of new dwarves.
//!
//! Give every new field a serde default (the struct is `#[serde(default)]`) so older settings
//! files keep loading.

use serde::{Deserialize, Serialize};

use super::Agent;
use super::pending::PendingSelect;
use crate::chat::settings::KingSettings;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpawnSettings {
    /// Select and pan to a new dwarf's node at the current zoom once it appears. Off: a spawn
    /// leaves the selection and the view alone.
    pub focus_new: bool,
    pub default_agent: Agent,
    /// None disables quota-aware defaults; otherwise the Claude weekly percentage.
    pub claude_weekly_threshold: Option<u8>,
}

impl Default for SpawnSettings {
    fn default() -> Self {
        Self {
            focus_new: false,
            default_agent: Agent::Claude,
            claude_weekly_threshold: Some(80),
        }
    }
}

/// Resolved defaults shared by the dialog and control API. Explicit choices always win.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnDefaults {
    pub agent: Agent,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub quota_note: Option<String>,
}

impl SpawnSettings {
    pub fn quota_active(&self, quotas: &crate::quota::Quotas) -> bool {
        self.claude_weekly_threshold.is_some_and(|threshold| {
            quotas
                .claude_weekly()
                .is_some_and(|w| w.used_percent >= f64::from(threshold.min(100)))
        })
    }

    pub fn defaults(
        &self,
        quotas: &crate::quota::Quotas,
        dwarves: &DwarfSettings,
        agent: Option<Agent>,
        model: Option<String>,
        effort: Option<String>,
        coordinator: bool,
    ) -> SpawnDefaults {
        let active = self.quota_active(quotas);
        // A model without an agent belongs to the saved provider; never move it to another CLI.
        let explicit = agent.is_some() || model.is_some() || effort.is_some();
        let chosen = agent.unwrap_or({
            if active && !coordinator && !explicit {
                Agent::Codex
            } else {
                self.default_agent
            }
        });
        let cheaper_model = active && coordinator && chosen == Agent::Claude && model.is_none();
        let switched = active && !coordinator && !explicit && self.default_agent != Agent::Codex;
        let mut model = model;
        let mut effort = effort;
        if cheaper_model {
            model = Some("sonnet".into());
            if effort.is_none() {
                effort = Some("medium".into());
            }
        } else {
            dwarves.fill(chosen, &mut model, &mut effort);
        }
        SpawnDefaults {
            agent: chosen,
            model,
            effort,
            quota_note: (switched || cheaper_model).then(|| {
                format!(
                    "Quota rule: Claude weekly {:.0}% (threshold {}%); defaulted to {}{}.",
                    quotas.claude_weekly().unwrap().used_percent,
                    self.claude_weekly_threshold.unwrap().min(100),
                    chosen.label(),
                    if cheaper_model { " Sonnet" } else { "" },
                )
            }),
        }
    }

    pub fn quota_guidance(&self, quotas: &crate::quota::Quotas) -> String {
        if self.default_agent == Agent::Codex {
            return "New dwarf default: Codex for workers and coordinators (saved Codex model and reasoning defaults). The quota rule does not switch Codex defaults to Claude. Explicit agent/model choices win; a model without an agent uses Codex. Set coordinator=true for coordinators.".into();
        }
        match self.claude_weekly_threshold {
            Some(threshold) => format!(
                "New dwarf default: {} for workers and coordinators. At Claude weekly {}% or above: Codex workers, Claude Sonnet coordinators (medium effort). Quota rule {}. Explicit choices win; a model without an agent uses the saved provider. Omit agent/model to use defaults and set coordinator=true for coordinators.",
                self.default_agent.label(),
                threshold.min(100),
                if self.quota_active(quotas) {
                    "active"
                } else {
                    "inactive"
                },
            ),
            None => format!(
                "New dwarf default: {}. Quota rule disabled.",
                self.default_agent.label()
            ),
        }
    }

    /// What to select once a spawn started terminal `handle`: nothing unless `focus_new`.
    pub fn pending_select(&self, handle: &str, now_ms: i64) -> Option<PendingSelect> {
        self.focus_new.then(|| PendingSelect::new(handle, now_ms))
    }
}

/// Provider-specific defaults for new dwarves. An explicit model wins; absent settings
/// leave the choice to the CLI. Legacy top-level model and effort belong to Claude.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DwarfSettings {
    /// Independent Codex defaults; legacy model/effort remain Claude settings.
    pub codex: KingSettings,
    /// `--model`: an alias (`fable`) or a full id (`claude-fable-5-1`).
    pub model: Option<String>,
    /// `--effort`: one of [`crate::chat::settings::EFFORT_LEVELS`].
    pub effort: Option<String>,
}

impl DwarfSettings {
    /// Trims the values and drops empty ones.
    pub fn normalized(&self) -> Self {
        let q = self.as_king().normalized();
        Self {
            codex: self.codex.normalized(),
            model: q.model,
            effort: q.effort,
        }
    }

    /// Problems that make these settings unusable (same rules as the King's).
    pub fn validate(&self) -> Result<(), String> {
        self.as_king().validate()
    }

    /// The same values as a [`KingSettings`], which owns the normalization and validation.
    pub fn as_king(&self) -> KingSettings {
        KingSettings {
            model: self.model.clone(),
            effort: self.effort.clone(),
        }
    }

    /// Fills a request's missing model and effort for its provider. A request with its own
    /// model keeps it and its own effort (the saved effort belongs to the saved model).
    pub fn fill(&self, agent: Agent, model: &mut Option<String>, effort: &mut Option<String>) {
        if model.is_some() {
            return;
        }
        let saved = if agent == Agent::Codex {
            self.codex.normalized()
        } else {
            self.as_king().normalized()
        };
        *model = saved.model;
        if effort.is_none() {
            *effort = saved.effort;
        }
    }

    /// The default as shown to people and agents: `fable (effort high)`, or `CLI default`.
    pub fn describe(&self) -> String {
        let s = self.normalized();
        match (s.model, s.effort) {
            (Some(m), Some(e)) => format!("{m} (effort {e})"),
            (Some(m), None) => m,
            (None, _) => "CLI default".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::accounts::parse_account_list;
    use crate::quota::Quotas;

    fn quotas(percent: f64) -> Quotas {
        let bytes = serde_json::to_vec(&serde_json::json!({"ok":true,"result":{"rateLimits":{
            "claude":{"status":"ok","weekly":{"usedPercent":percent,"resetsAt":1000}}
        }}}))
        .unwrap();
        Quotas::from_account_list(&parse_account_list(&bytes).unwrap(), 10)
    }

    fn expensive() -> DwarfSettings {
        DwarfSettings {
            model: Some("opus".into()),
            effort: Some("xhigh".into()),
            ..Default::default()
        }
    }

    #[test]
    fn quota_defaults_for_workers_and_coordinators() {
        let settings = SpawnSettings::default();
        let normal = settings.defaults(&quotas(79.9), &expensive(), None, None, None, false);
        assert_eq!(normal.agent, Agent::Claude);
        assert_eq!(normal.model.as_deref(), Some("opus"));
        assert!(normal.quota_note.is_none());
        let worker = settings.defaults(&quotas(80.0), &expensive(), None, None, None, false);
        assert_eq!(worker.agent, Agent::Codex);
        assert_eq!((worker.model, worker.effort), (None, None));
        assert!(worker.quota_note.unwrap().contains("80%"));
        let coordinator = settings.defaults(&quotas(83.0), &expensive(), None, None, None, true);
        assert_eq!(coordinator.agent, Agent::Claude);
        assert_eq!(coordinator.model.as_deref(), Some("sonnet"));
        assert_eq!(coordinator.effort.as_deref(), Some("medium"));
        assert!(coordinator.quota_note.unwrap().contains("Sonnet"));
        // A new provider reading below threshold restores the ordinary defaults.
        assert_eq!(
            settings
                .defaults(&quotas(2.0), &expensive(), None, None, None, false)
                .agent,
            Agent::Claude
        );
    }

    #[test]
    fn explicit_choices_and_disabled_rule_win() {
        let mut settings = SpawnSettings::default();
        let q = quotas(96.0);
        let explicit = settings.defaults(&q, &expensive(), Some(Agent::Claude), None, None, false);
        assert_eq!(explicit.agent, Agent::Claude);
        assert_eq!(explicit.model.as_deref(), Some("opus"));
        assert!(explicit.quota_note.is_none());
        let model_only =
            settings.defaults(&q, &expensive(), None, Some("opus".into()), None, false);
        assert_eq!(model_only.agent, Agent::Claude);
        assert_eq!(model_only.model.as_deref(), Some("opus"));
        assert!(model_only.quota_note.is_none());
        let model = settings.defaults(
            &q,
            &expensive(),
            None,
            Some("opus".into()),
            Some("high".into()),
            true,
        );
        assert_eq!(model.model.as_deref(), Some("opus"));
        assert_eq!(model.effort.as_deref(), Some("high"));
        assert!(model.quota_note.is_none());
        let codex = settings.defaults(&q, &expensive(), Some(Agent::Codex), None, None, true);
        assert_eq!(codex.agent, Agent::Codex);
        assert_eq!(codex.model, None);
        settings.claude_weekly_threshold = None;
        assert_eq!(
            settings
                .defaults(&q, &expensive(), None, None, None, false)
                .agent,
            Agent::Claude
        );
        settings.default_agent = Agent::Codex;
        assert_eq!(
            settings
                .defaults(&Quotas::default(), &expensive(), None, None, None, false)
                .agent,
            Agent::Codex
        );
    }

    #[test]
    fn codex_default_applies_to_both_roles_regardless_of_quota() {
        for threshold in [Some(80), None] {
            let settings = SpawnSettings {
                default_agent: Agent::Codex,
                claude_weekly_threshold: threshold,
                ..Default::default()
            };
            for q in [Quotas::default(), quotas(79.9), quotas(80.0), quotas(96.0)] {
                for coordinator in [false, true] {
                    let resolved =
                        settings.defaults(&q, &expensive(), None, None, None, coordinator);
                    assert_eq!(resolved.agent, Agent::Codex);
                    assert_eq!((resolved.model, resolved.effort), (None, None));
                    assert!(resolved.quota_note.is_none());

                    let explicit = settings.defaults(
                        &q,
                        &expensive(),
                        Some(Agent::Claude),
                        Some("opus".into()),
                        Some("high".into()),
                        coordinator,
                    );
                    assert_eq!(explicit.agent, Agent::Claude);
                    assert_eq!(explicit.model.as_deref(), Some("opus"));
                    assert_eq!(explicit.effort.as_deref(), Some("high"));
                    assert!(explicit.quota_note.is_none());

                    let model_only = settings.defaults(
                        &q,
                        &expensive(),
                        None,
                        Some("gpt-6-astra".into()),
                        None,
                        coordinator,
                    );
                    assert_eq!(model_only.agent, Agent::Codex);
                    assert_eq!(model_only.model.as_deref(), Some("gpt-6-astra"));
                    assert_eq!(model_only.effort, None);
                    assert!(model_only.quota_note.is_none());
                }
            }
        }
    }

    #[test]
    fn old_settings_load_and_new_settings_round_trip() {
        let old: SpawnSettings = serde_json::from_str(r#"{"focus_new":true}"#).unwrap();
        assert!(old.focus_new);
        assert_eq!(old.default_agent, Agent::Claude);
        assert_eq!(old.claude_weekly_threshold, Some(80));
        let new = SpawnSettings {
            default_agent: Agent::Codex,
            claude_weekly_threshold: Some(90),
            ..old
        };
        let loaded: SpawnSettings =
            serde_json::from_str(&serde_json::to_string(&new).unwrap()).unwrap();
        assert_eq!(new, loaded);
    }
}
