//! Preferences for future inspection passes.

use serde::{Deserialize, Serialize};

pub use super::corrections::Mode;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub agent: String,
    pub enabled: bool,
    pub mode: Mode,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub interval_min: u32,
    pub max_per_pass: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            agent: "claude".into(),
            enabled: false,
            mode: Mode::DryRun,
            model: "haiku".into(),
            effort: None,
            interval_min: 20,
            max_per_pass: 8,
        }
    }
}

impl Settings {
    pub fn period_ms(&self) -> Option<i64> {
        self.enabled
            .then_some(i64::from(self.interval_min.max(1)) * 60_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_and_codex_settings_round_trip() {
        let legacy = serde_json::json!({"model":"haiku","mode":"live","enabled":true,"interval_min":7,"max_per_pass":3});
        let settings: Settings = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(settings.agent, "claude");
        let mut saved = serde_json::to_value(&settings).unwrap();
        saved.as_object_mut().unwrap().remove("agent");
        assert_eq!(saved, legacy);
        for model in ["", "gpt-6-astra", "custom/id:v2"] {
            let codex = Settings {
                agent: "codex".into(),
                model: model.into(),
                effort: Some("ultra".into()),
                ..settings.clone()
            };
            assert_eq!(
                serde_json::from_str::<Settings>(&serde_json::to_string(&codex).unwrap()).unwrap(),
                codex
            );
        }
        assert_eq!(
            serde_json::from_str::<Settings>("{}").unwrap(),
            Settings::default()
        );
    }
}
