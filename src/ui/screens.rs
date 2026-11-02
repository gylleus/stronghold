//! Child-window geometry in egui points, with a reachable title bar after display changes.

use eframe::egui::{self, Pos2, Rect, Vec2};
use serde::{Deserialize, Serialize};

pub const MIN_SIZE: Vec2 = egui::vec2(320.0, 240.0);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowGeometry {
    pub outer_position: Option<Pos2>,
    pub inner_size: Vec2,
    /// Frame inset for size clamping, never added to the builder position.
    pub inner_offset: Vec2,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            outer_position: None,
            inner_size: egui::vec2(480.0, 640.0),
            inner_offset: egui::vec2(0.0, 32.0),
        }
    }
}

impl WindowGeometry {
    pub fn capture(&mut self, info: &egui::ViewportInfo) {
        if let (Some(outer), Some(inner)) = (info.outer_rect, info.inner_rect) {
            self.outer_position = Some(outer.min);
            self.inner_size = inner.size();
            self.inner_offset = inner.min - outer.min;
        }
    }
}

fn overlap_area(a: Rect, b: Rect) -> f32 {
    let overlap = a.intersect(b);
    overlap.width().max(0.0) * overlap.height().max(0.0)
}

/// Returns outer geometry, keeping 100x32 pt of the 40 pt title strip reachable.
/// That exposes a native title bar to grab; otherwise the window falls back near the root.
pub fn placement(saved: WindowGeometry, displays: &[Rect], root: Rect) -> WindowGeometry {
    let size = if saved.inner_size.is_finite() {
        saved.inner_size.max(MIN_SIZE)
    } else {
        WindowGeometry::default().inner_size
    };
    let offset = if saved.inner_offset.is_finite() {
        saved.inner_offset.max(Vec2::ZERO)
    } else {
        WindowGeometry::default().inner_offset
    };
    let reachable = saved
        .outer_position
        .filter(|pos| pos.is_finite())
        .and_then(|pos| {
            let title = Rect::from_min_size(pos, egui::vec2(size.x, 40.0));
            displays.iter().find(|display| {
                let overlap = display.intersect(title);
                overlap.width() >= 100.0 && overlap.height() >= 32.0
            })
        });
    let display = reachable.copied().unwrap_or_else(|| {
        displays
            .iter()
            .copied()
            .max_by(|a, b| overlap_area(*a, root).total_cmp(&overlap_area(*b, root)))
            .unwrap_or(root)
    });
    let size = size.min((display.size() - offset).max(MIN_SIZE));
    let position = if reachable.is_some() {
        saved.outer_position.unwrap()
    } else {
        let max = (display.max - size - offset).max(display.min);
        (root.min + egui::vec2(40.0, 40.0)).clamp(display.min, max)
    };
    WindowGeometry {
        outer_position: Some(position),
        inner_size: size,
        inner_offset: offset,
    }
}

pub fn connected_displays(zoom: f32) -> Vec<Rect> {
    #[cfg(target_os = "macos")]
    {
        native::displays(zoom)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = zoom;
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    pub fn displays(zoom: f32) -> Vec<Rect> {
        let screens = NSScreen::screens(MainThreadMarker::new().expect("UI thread"));
        let Some(primary) = screens.firstObject() else {
            return Vec::new();
        };
        let top = primary.frame().size.height;
        screens
            .iter()
            .map(|screen| {
                let frame = screen.visibleFrame();
                // AppKit starts at the primary display's bottom; winit starts at its top.
                Rect::from_min_size(
                    egui::pos2(
                        frame.origin.x as f32,
                        (top - frame.origin.y - frame.size.height) as f32,
                    ),
                    egui::vec2(frame.size.width as f32, frame.size.height as f32),
                ) / zoom
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_reachable_positions_including_negative_monitor_origins() {
        let displays = [
            Rect::from_min_size(egui::pos2(-1440.0, 0.0), egui::vec2(1440.0, 2560.0)),
            Rect::from_min_size(Pos2::ZERO, egui::vec2(2560.0, 1440.0)),
        ];
        let saved = WindowGeometry {
            outer_position: Some(egui::pos2(-1200.0, 60.0)),
            ..Default::default()
        };
        assert_eq!(placement(saved, &displays, displays[1]), saved);
    }

    #[test]
    fn missing_monitor_or_unreachable_title_bar_falls_back_and_clamps() {
        let display = Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let root = Rect::from_min_size(egui::pos2(50.0, 50.0), egui::vec2(900.0, 600.0));
        for pos in [
            egui::pos2(-2000.0, 40.0),
            egui::pos2(0.0, -500.0),
            egui::pos2(1250.0, 100.0),
        ] {
            let saved = WindowGeometry {
                outer_position: Some(pos),
                inner_size: egui::vec2(1800.0, 1200.0),
                ..Default::default()
            };
            let placed = placement(saved, &[display], root);
            assert_eq!(placed.outer_position, Some(Pos2::ZERO));
            assert_eq!(placed.inner_size, egui::vec2(1280.0, 768.0));
        }
    }

    #[test]
    fn fallback_follows_root_display_and_zoomed_coordinates() {
        let displays = [
            Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0)),
            Rect::from_min_size(egui::pos2(0.0, 720.0), egui::vec2(864.0, 558.0)),
        ];
        let root = Rect::from_min_size(egui::pos2(50.0, 750.0), egui::vec2(640.0, 400.0));
        let placed = placement(WindowGeometry::default(), &displays, root);
        assert_eq!(placed.outer_position, Some(egui::pos2(90.0, 720.0)));
        assert_eq!(placed.inner_size.y, 526.0);
    }

    #[test]
    fn minimized_windows_keep_their_last_geometry() {
        let mut saved = WindowGeometry {
            outer_position: Some(egui::pos2(10.0, 20.0)),
            ..Default::default()
        };
        let before = saved;
        saved.capture(&egui::ViewportInfo::default());
        assert_eq!(saved, before);
        let info = egui::ViewportInfo {
            outer_rect: Some(Rect::from_min_size(
                egui::pos2(10.0, 20.0),
                egui::vec2(480.0, 672.0),
            )),
            inner_rect: Some(Rect::from_min_size(
                egui::pos2(10.0, 52.0),
                egui::vec2(480.0, 640.0),
            )),
            ..Default::default()
        };
        saved.capture(&info);
        assert_eq!(
            saved.outer_position.unwrap() + saved.inner_offset,
            info.inner_rect.unwrap().min
        );
    }
}
