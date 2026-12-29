//! `hold_frame`: one frame of the live Hold, drawn offscreen for a view outside the app (the
//! Orca plugin), with the pointer input that view saw since its last frame.

use eframe::egui;
use serde::Deserialize;
use serde_json::Value;

use crate::control::protocol::ControlError;

/// The largest view the app draws, in points per side.
pub const MAX_POINTS: u32 = 4096;
/// The largest frame the app draws, in pixels per side.
pub const MAX_PIXELS: u32 = 4096;
/// Input events a single request may carry.
pub const MAX_EVENTS: usize = 256;

/// A request for one frame of size `width` × `height` points at `scale` pixels per point.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameRequest {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub events: Vec<HoldEvent>,
}

// Every number is checked finite when parsed, so equality is total.
impl Eq for FrameRequest {}

/// Modifier keys held during a pointer event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Keys {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Cmd on macOS.
    pub cmd: bool,
}

impl Keys {
    fn modifiers(self) -> egui::Modifiers {
        egui::Modifiers {
            alt: self.alt,
            ctrl: self.ctrl,
            shift: self.shift,
            mac_cmd: self.cmd,
            command: self.cmd,
        }
    }
}

/// Pointer input in view points, as a browser reports it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum HoldEvent {
    Move {
        x: f32,
        y: f32,
    },
    Down {
        x: f32,
        y: f32,
        #[serde(default)]
        keys: Keys,
    },
    Up {
        x: f32,
        y: f32,
        #[serde(default)]
        keys: Keys,
    },
    /// Scroll or pinch: `dx`/`dy` move the content, in points; `keys.ctrl` (a pinch in a
    /// browser) or `keys.cmd` zooms.
    Wheel {
        dx: f32,
        dy: f32,
        #[serde(default)]
        keys: Keys,
    },
    /// The pointer left the view.
    Leave,
}

impl HoldEvent {
    fn numbers(&self) -> Vec<f32> {
        match self {
            Self::Move { x, y } | Self::Down { x, y, .. } | Self::Up { x, y, .. } => vec![*x, *y],
            Self::Wheel { dx, dy, .. } => vec![*dx, *dy],
            Self::Leave => vec![],
        }
    }

    /// The egui events this stands for. Only the primary button is forwarded: the context
    /// menu's actions open dialogs in the app window, which the outside view cannot show.
    pub fn to_egui(&self) -> Vec<egui::Event> {
        let button = |x: f32, y: f32, pressed, keys: Keys| egui::Event::PointerButton {
            pos: egui::pos2(x, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: keys.modifiers(),
        };
        match *self {
            Self::Move { x, y } => vec![egui::Event::PointerMoved(egui::pos2(x, y))],
            Self::Down { x, y, keys } => vec![
                egui::Event::PointerMoved(egui::pos2(x, y)),
                button(x, y, true, keys),
            ],
            Self::Up { x, y, keys } => vec![
                egui::Event::PointerMoved(egui::pos2(x, y)),
                button(x, y, false, keys),
            ],
            Self::Wheel { dx, dy, keys } => vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(dx, dy),
                phase: egui::TouchPhase::Move,
                modifiers: keys.modifiers(),
            }],
            Self::Leave => vec![egui::Event::PointerGone],
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    width: u32,
    height: u32,
    #[serde(default = "one")]
    scale: f32,
    #[serde(default)]
    events: Vec<HoldEvent>,
}

fn one() -> f32 {
    1.0
}

impl FrameRequest {
    pub fn from_params(params: &Value) -> Result<Self, ControlError> {
        let raw: Raw = serde_json::from_value(params.clone())
            .map_err(|e| ControlError::invalid_params(format!("hold_frame: {e}")))?;
        let points = 1..=MAX_POINTS;
        if !points.contains(&raw.width) || !points.contains(&raw.height) {
            return Err(ControlError::invalid_params(format!(
                "width and height must be 1 to {MAX_POINTS} points"
            )));
        }
        if !(raw.scale.is_finite() && (0.5..=4.0).contains(&raw.scale)) {
            return Err(ControlError::invalid_params("scale must be 0.5 to 4"));
        }
        let pixels = |points: u32| (points as f32 * raw.scale).round() as u32;
        if pixels(raw.width) > MAX_PIXELS || pixels(raw.height) > MAX_PIXELS {
            return Err(ControlError::invalid_params(format!(
                "the frame must be at most {MAX_PIXELS} pixels per side"
            )));
        }
        if raw.events.len() > MAX_EVENTS {
            return Err(ControlError::invalid_params(format!(
                "at most {MAX_EVENTS} events per frame"
            )));
        }
        if raw
            .events
            .iter()
            .flat_map(HoldEvent::numbers)
            .any(|n| !n.is_finite())
        {
            return Err(ControlError::invalid_params("event numbers must be finite"));
        }
        Ok(Self {
            width: raw.width,
            height: raw.height,
            scale: raw.scale,
            events: raw.events,
        })
    }

    /// The frame's size in pixels.
    pub fn pixels(&self) -> [u32; 2] {
        [self.width, self.height].map(|points| (points as f32 * self.scale).round() as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_a_frame_with_events() {
        let request = FrameRequest::from_params(&json!({
            "width": 400, "height": 300, "scale": 2,
            "events": [
                {"type": "move", "x": 10, "y": 20},
                {"type": "down", "x": 10, "y": 20, "keys": {"shift": true}},
                {"type": "up", "x": 10, "y": 20},
                {"type": "wheel", "dx": 0, "dy": -12.5, "keys": {"ctrl": true}},
                {"type": "leave"}
            ]
        }))
        .unwrap();
        assert_eq!(request.pixels(), [800, 600]);
        assert_eq!(request.events.len(), 5);
        let down = request.events[1].to_egui();
        assert!(matches!(
            down[1],
            egui::Event::PointerButton { pressed: true, modifiers, .. } if modifiers.shift
        ));
        assert!(matches!(
            request.events[3].to_egui()[0],
            egui::Event::MouseWheel { delta, modifiers, .. } if delta.y == -12.5 && modifiers.ctrl
        ));
    }

    #[test]
    fn scale_defaults_to_one() {
        let request = FrameRequest::from_params(&json!({"width": 10, "height": 20})).unwrap();
        assert_eq!(request.pixels(), [10, 20]);
        assert!(request.events.is_empty());
    }

    #[test]
    fn refuses_bad_sizes_and_unknown_fields() {
        for params in [
            json!({"width": 0, "height": 10}),
            json!({"width": 10, "height": 10, "scale": 9}),
            json!({"width": 4000, "height": 10, "scale": 2}),
            json!({"width": 10, "height": 10, "zoom": 1}),
            json!({"width": 10, "height": 10, "events": [{"type": "jump"}]}),
            json!({"height": 10}),
        ] {
            assert!(FrameRequest::from_params(&params).is_err(), "{params}");
        }
    }
}
