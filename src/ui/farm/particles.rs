//! Deterministic ballistic particles. Callers choose origin, scale and age; no timers or RNG.
use eframe::egui::{self, Color32, Pos2, Stroke, vec2};

pub(super) fn gold(painter: &egui::Painter, origin: Pos2, scale: f32, age: f32) {
    for i in 0..22 {
        let seed = i as f32;
        let life = 0.85 + (i % 5) as f32 * 0.13;
        if !(0.0..life).contains(&age) {
            continue;
        }
        let angle = seed * 2.399_963;
        let speed = 0.65 + (i % 7) as f32 * 0.11;
        let velocity = vec2(angle.cos() * speed, -0.8 - angle.sin().abs() * speed);
        let at = origin + (velocity * age + vec2(0.0, 1.6 * age * age)) * scale;
        let alpha = ((1.0 - age / life) * 255.0) as u8;
        let color = Color32::from_rgba_unmultiplied(255, 202, 62, alpha);
        let radius = (scale * 0.045).clamp(1.5, 3.5);
        if i % 3 == 0 {
            painter.circle_filled(at, radius, color);
            painter.line_segment(
                [at - vec2(0.0, radius * 0.6), at + vec2(0.0, radius * 0.6)],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 250, 190, alpha)),
            );
        } else {
            glint(painter, at, radius, color);
        }
    }
}

pub(super) fn glint(painter: &egui::Painter, at: Pos2, radius: f32, color: Color32) {
    for axis in [vec2(radius, 0.0), vec2(0.0, radius)] {
        painter.line_segment([at - axis, at + axis], Stroke::new(1.5, color));
    }
}
