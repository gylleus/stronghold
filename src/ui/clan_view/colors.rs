//! Clan state colours and release opacity.
use crate::model::{NodeState, RELEASED_FADE_MS};
use eframe::egui::Color32;
pub const ALL_STATES: [NodeState; 6] = [
    NodeState::Working,
    NodeState::Idle,
    NodeState::NeedsInput,
    NodeState::Stalled,
    NodeState::Done,
    NodeState::Failed,
];

const FADE_START_ALPHA: f32 = 0.6;
const FADE_END_ALPHA: f32 = 0.1;
pub fn envoy_color(dark: bool) -> Color32 {
    super::super::tokens::StateColors::new(dark).envoy
}

pub fn king_color(dark: bool) -> Color32 {
    super::super::tokens::StateColors::new(dark).king
}

pub fn state_color(state: NodeState, dark: bool) -> Color32 {
    super::super::tokens::StateColors::new(dark).node(state)
}

pub fn pr_color(dark: bool) -> Color32 {
    super::super::tokens::StateColors::new(dark).pr
}

pub fn fade_alpha(released_at_ms: Option<i64>, now_ms: i64) -> f32 {
    let Some(at) = released_at_ms else {
        return 1.0;
    };
    let t = ((now_ms - at) as f32 / RELEASED_FADE_MS as f32).clamp(0.0, 1.0);
    FADE_START_ALPHA + (FADE_END_ALPHA - FADE_START_ALPHA) * t
}
