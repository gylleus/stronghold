//! Preferences for future inspection passes.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    DryRun,
    Live,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub mode: Mode,
    pub model: String,
    pub interval_min: u32,
    pub max_per_pass: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: Mode::DryRun,
            model: "haiku".into(),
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
