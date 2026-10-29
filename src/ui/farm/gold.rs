//! One compact weekly-shipment pile. Daily token spend remains in its hover and dashboard.
use super::layout::Scene;
use crate::spend::{Snapshot, today};
use crate::ui::token_spend::{compact, exact, token_kinds};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, Ui, pos2, vec2};

/// A reserved display in the middle of the Treasury, between its review slots.
pub(super) fn alcove(scene: &Scene) -> Rect {
    let a = scene.court_cell();
    Rect::from_min_max(
        pos2(
            scene.storage.center().x - 1.5 * a,
            scene.storage.top() + 0.65 * a,
        ),
        pos2(
            scene.storage.center().x + 1.5 * a,
            scene.storage.bottom() - 0.2 * a,
        ),
    )
}

pub(super) fn area(scene: &Scene) -> Rect {
    let a = scene.court_cell();
    Rect::from_center_size(
        pos2(scene.storage.center().x, scene.storage.top() + 2.15 * a),
        vec2(2.6, 1.2) * a,
    )
}

pub(super) fn hit(scene: &Scene, p: Pos2) -> bool {
    alcove(scene).contains(p)
}

fn pile_scale(shipped: usize) -> f32 {
    (0.55 + (shipped as f32 + 1.0).log2() * 0.09).min(1.0)
}

fn gem(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
    let top = center - vec2(0.0, radius);
    let right = center + vec2(radius * 0.85, -radius * 0.15);
    let bottom = center + vec2(0.0, radius * 0.8);
    let left = center + vec2(-radius * 0.85, -radius * 0.15);
    let stroke = Stroke::new((radius * 0.09).max(0.35), Color32::from_rgb(28, 47, 67));
    painter.add(egui::Shape::convex_polygon(
        vec![top, right, bottom, left],
        color,
        stroke,
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![top, center, left],
        color.lerp_to_gamma(Color32::WHITE, 0.45),
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![right, bottom, center],
        color.gamma_multiply(0.65),
        Stroke::NONE,
    ));
    painter.line_segment(
        [top.lerp(left, 0.3), top.lerp(center, 0.4)],
        Stroke::new((radius * 0.1).max(0.35), Color32::from_rgb(223, 249, 255)),
    );
}

pub(super) fn paint(painter: &egui::Painter, scene: &Scene, shipped: usize) {
    let a = scene.court_cell();
    let pile = area(scene);
    let scale = pile_scale(shipped);
    let center = pile.center() + vec2(0.0, 0.12 * a);
    painter.rect_filled(
        Rect::from_center_size(center + vec2(0.0, 0.27 * a), vec2(2.0, 0.12) * a * scale),
        a * 0.06,
        Color32::from_rgb(43, 44, 50),
    );
    // Stable facets make a single low mound, rather than a row of separate counters.
    for (x, y, r, color) in [
        (-0.67, 0.10, 0.30, Color32::from_rgb(74, 157, 221)),
        (0.65, 0.09, 0.31, Color32::from_rgb(64, 191, 163)),
        (-0.28, 0.08, 0.36, Color32::from_rgb(94, 193, 231)),
        (0.28, 0.06, 0.35, Color32::from_rgb(139, 120, 211)),
        (0.00, -0.18, 0.38, Color32::from_rgb(81, 188, 234)),
    ] {
        gem(
            painter,
            center + vec2(x, y) * a * scale,
            r * a * scale,
            color,
        );
    }
    // Leave room for rasterized glyph bearings at the smallest scales.
    let bounds = Rect::from_min_max(alcove(scene).min, pos2(alcove(scene).right(), pile.top()))
        .shrink((a * 0.25).min(2.0));
    let color = Color32::from_rgb(207, 237, 251);
    let text = shipped.to_string();
    let mut galley = painter.layout_no_wrap(text.clone(), FontId::proportional(0.65 * a), color);
    let fit = (bounds.width() / galley.size().x)
        .min(bounds.height() / galley.size().y)
        .min(1.0);
    if fit < 1.0 {
        galley = painter.layout_no_wrap(text, FontId::proportional(0.65 * a * fit), color);
    }
    painter.galley(
        Align2::CENTER_CENTER
            .anchor_size(bounds.center(), galley.size())
            .min,
        galley,
        color,
    );
}

pub(super) fn details(ui: &mut Ui, spend: &Snapshot, shipped: usize, reviews: usize) {
    ui.set_width(380.0);
    ui.heading(format!("{shipped} shipped this week"));
    ui.weak("Merged PR receipts · local calendar week, starting Monday");
    ui.label(format!(
        "{reviews} ready for review · click the Treasury to open Reviews"
    ));
    ui.separator();
    let date = today();
    ui.heading(format!("Today's gold · {date}"));
    let empty = crate::spend::Day::default();
    let day = spend.days.get(&date).unwrap_or(&empty);
    ui.label(format!(
        "{} output tokens · {} all tokens",
        compact(day.tokens.output),
        compact(day.tokens.total())
    ))
    .on_hover_text(exact(&day.tokens));
    token_kinds(ui, &day.tokens);
    for (provider, counts) in &day.providers {
        ui.label(format!(
            "{provider}: {} output · {} total",
            compact(counts.output),
            compact(counts.total())
        ))
        .on_hover_text(exact(counts));
    }
    if spend.scanning {
        ui.weak("Counting history…");
    }
    if let Some(error) = &spend.error {
        ui.colored_label(Color32::LIGHT_RED, error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pile_grows_with_shipments_but_stays_bounded() {
        assert!(pile_scale(0) < pile_scale(5));
        assert!(pile_scale(5) < pile_scale(20));
        assert_eq!(pile_scale(usize::MAX), 1.0);
    }
    #[test]
    fn number_and_facets_stay_inside_the_reserved_display() {
        let mut scene =
            crate::ui::farm::layout_tests::scene(&crate::ui::farm::layout_tests::snapshot());
        for a in [4.0, 8.0, 16.0, 48.0] {
            scene.throne_hall = Rect::from_min_size(pos2(0.0, 0.0), vec2(4.0, 3.2) * a);
            scene.storage = Rect::from_min_size(pos2(4.0 * a, 0.0), vec2(8.0, 3.2) * a);
            for count in [0, 1, 5, 100, usize::MAX] {
                let ctx = egui::Context::default();
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    paint(ui.painter(), &scene, count)
                });
                output.textures_delta.clear();
                for shape in &output.shapes {
                    let bounds = shape.shape.visual_bounding_rect();
                    if bounds.is_positive() {
                        assert!(
                            alcove(&scene).expand(0.01).contains_rect(bounds),
                            "{a} {count}: {bounds:?}"
                        );
                    }
                }
            }
        }
    }
}
