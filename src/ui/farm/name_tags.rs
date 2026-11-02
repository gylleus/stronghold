//! Name tags use screen-space text, independent of the camera's sprite scale.
use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, emath::TSTransform, vec2};

use super::layout::Scene;
use crate::model::NodeId;

const GAP: f32 = 4.0;
const WIDTH_STEP: f32 = 4.0;

pub(super) struct Caption {
    pub id: NodeId,
    pub object: bool,
    pub name: String,
    pub top: Pos2,
    pub bounds: Rect,
    pub font_size: f32,
    pub padding: f32,
    pub color: Color32,
    pub fill: Option<Color32>,
}

pub(super) struct Tag {
    pub id: NodeId,
    pub object: bool,
    pub rect: Rect,
    galley: Arc<egui::Galley>,
    color: Color32,
    fill: Option<Color32>,
    padding: f32,
}

impl Tag {
    pub fn paint(&self, painter: &egui::Painter) {
        if let Some(fill) = self.fill {
            painter.rect_filled(self.rect, 0.0, fill);
        }
        painter.galley(
            self.rect.min + vec2(self.padding, 0.0),
            self.galley.clone(),
            self.color,
        );
    }

    pub fn name(&self) -> &str {
        self.galley.text()
    }
}

/// Use the room currently occupied, including during walks and room glides.
pub(super) fn room_bounds(scene: &Scene, at: Pos2) -> Rect {
    scene
        .tunnels
        .iter()
        .map(|t| t.chamber)
        .chain(scene.audience)
        .chain(scene.ledger)
        .chain(scene.comms.map(|r| r.chamber))
        .chain([scene.storage, scene.landing, scene.throne_hall])
        .find(|room| room.contains(at))
        .unwrap_or(scene.rect)
}

/// Center each chip within its room and split horizontal space at neighbouring tag
/// midpoints. A vertical sweep only compares captions whose text bands overlap.
fn widths(tops: &[Pos2], bounds: &[Rect], heights: &[f32]) -> Vec<f32> {
    let mut widths: Vec<_> = tops
        .iter()
        .zip(bounds)
        .map(|(top, room)| (2.0 * (top.x - room.left()).min(room.right() - top.x) - GAP).max(0.0))
        .collect();
    let mut order: Vec<_> = (0..tops.len()).collect();
    order.sort_unstable_by(|&a, &b| tops[a].y.total_cmp(&tops[b].y));
    let mut active: Vec<usize> = Vec::new();
    for i in order {
        active.retain(|&j| tops[j].y + heights[j] > tops[i].y);
        for &j in &active {
            let width = ((tops[i].x - tops[j].x).abs() - GAP).max(0.0);
            widths[i] = widths[i].min(width);
            widths[j] = widths[j].min(width);
        }
        active.push(i);
    }
    widths
}

pub(super) fn layout(
    painter: &egui::Painter,
    captions: Vec<Caption>,
    transform: TSTransform,
) -> Vec<Tag> {
    let tops: Vec<_> = captions.iter().map(|c| transform * c.top).collect();
    let bounds: Vec<_> = captions.iter().map(|c| transform * c.bounds).collect();
    let pixels_per_point = painter.ctx().pixels_per_point();
    let heights: Vec<_> = painter.ctx().fonts_mut(|fonts| {
        captions
            .iter()
            .map(|c| {
                // Match the physical-pixel rounding used when egui positions text rows.
                (fonts.row_height(&FontId::proportional(c.font_size)) * pixels_per_point).round()
                    / pixels_per_point
            })
            .collect()
    });
    let widths = widths(&tops, &bounds, &heights);
    captions
        .into_iter()
        .enumerate()
        .filter_map(|(i, caption)| {
            let available_width = widths[i] - 2.0 * caption.padding;
            let width = (available_width / WIDTH_STEP).floor() * WIDTH_STEP;
            let available = Align2::CENTER_TOP.anchor_size(tops[i], vec2(widths[i], heights[i]));
            if width <= 0.0 || !painter.clip_rect().intersects(available) {
                return None;
            }
            // The full-name layout is cached independently of zoom. Once it fits, reuse
            // it at every larger width. Only truncated tags need bucketed-width layouts.
            let mut job = egui::text::LayoutJob::simple_singleline(
                caption.name,
                FontId::proportional(caption.font_size),
                caption.color,
            );
            let full = painter.layout_job(job.clone());
            let galley = if full.size().x <= available_width {
                full
            } else {
                job.wrap = egui::text::TextWrapping::truncate_at_width(width);
                painter.layout_job(job)
            };
            // Even the ellipsis may not fit when walking dwarves cross paths.
            if galley.size().x > available_width {
                return None;
            }
            let rect = Align2::CENTER_TOP
                .anchor_size(tops[i], galley.size())
                .expand2(vec2(caption.padding, 0.0));
            Some(Tag {
                id: caption.id,
                object: caption.object,
                rect,
                galley,
                color: caption.color,
                fill: caption.fill,
                padding: caption.padding,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Vec2, pos2};

    fn caption(name: &str, x: f32) -> Caption {
        Caption {
            id: NodeId(name.into()),
            object: false,
            name: name.into(),
            top: pos2(x, 20.0),
            bounds: Rect::from_min_max(Pos2::ZERO, pos2(200.0, 100.0)),
            font_size: 11.0,
            padding: 2.0,
            color: Color32::WHITE,
            fill: Some(Color32::BLACK),
        }
    }

    fn frame(ctx: &egui::Context, captions: Vec<Caption>, scale: f32, pan: Vec2) -> Vec<Tag> {
        let mut tags = Vec::new();
        let mut captions = Some(captions);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(2000.0, 1000.0))),
                ..Default::default()
            },
            |ui| {
                tags = layout(
                    ui.painter(),
                    captions.take().unwrap(),
                    TSTransform::new(pan, scale),
                );
            },
        );
        output.textures_delta.clear();
        tags
    }

    #[test]
    fn more_name_fits_at_each_zoom_until_the_full_unicode_name_is_visible() {
        let ctx = egui::Context::default();
        let name = "Åsa builds the 🛠 Stronghold";
        let mut previous = 0;
        for zoom in [1.0, 2.0, 4.0, 8.0] {
            let tags = frame(
                &ctx,
                vec![caption(name, 30.0), caption("Neighbour", 90.0)],
                zoom,
                Vec2::ZERO,
            );
            let tag = &tags[0];
            assert_eq!(tag.galley.rows.len(), 1);
            let visible = tag.galley.rows[0].glyphs.len();
            assert!(visible >= previous, "zoom {zoom}");
            if zoom <= 2.0 {
                assert!(visible > previous);
                assert!(tag.galley.elided);
            }
            if zoom >= 4.0 {
                assert!(!tag.galley.elided, "full name fits at {zoom}");
            }
            assert!(tag.rect.left() >= GAP / 2.0);
            assert!(tag.rect.right() + GAP <= tags[1].rect.left());
            previous = visible;
        }
    }

    #[test]
    fn glyph_width_decides_truncation_not_character_count() {
        let ctx = egui::Context::default();
        let narrow = frame(&ctx, vec![caption("iiiiiiiiiiii", 30.0)], 1.0, Vec2::ZERO);
        let wide = frame(&ctx, vec![caption("WWWWWWWWWWWW", 30.0)], 1.0, Vec2::ZERO);
        assert!(!narrow[0].galley.elided);
        assert!(wide[0].galley.elided);
    }

    #[test]
    fn budgets_respect_both_room_edges_and_only_neighbours_on_overlapping_rows() {
        let bounds = Rect::from_min_max(Pos2::ZERO, pos2(100.0, 100.0));
        for zoom in [1.0, 2.0, 4.0, 8.0] {
            let transform = TSTransform::from_scaling(zoom);
            let tops = [pos2(8.0, 10.0), pos2(90.0, 10.0), pos2(8.0, 50.0)].map(|p| transform * p);
            let widths = widths(&tops, &[transform * bounds; 3], &[12.0; 3]);
            assert_eq!(
                widths,
                [16.0 * zoom - GAP, 20.0 * zoom - GAP, 16.0 * zoom - GAP]
            );
        }
        let tops = [pos2(30.0, 10.0), pos2(50.0, 21.0), pos2(30.0, 34.0)];
        assert_eq!(widths(&tops, &[bounds; 3], &[12.0; 3]), [16.0, 16.0, 56.0]);
    }

    #[test]
    fn tiny_zoom_steps_and_panning_reuse_text_layout() {
        let ctx = egui::Context::default();
        let first = frame(
            &ctx,
            vec![caption("A long dwarf name", 30.0)],
            1.0,
            Vec2::ZERO,
        );
        let second = frame(
            &ctx,
            vec![caption("A long dwarf name", 30.0)],
            1.01,
            vec2(5.0, 0.0),
        );
        assert!(Arc::ptr_eq(&first[0].galley, &second[0].galley));
        assert_ne!(first[0].rect, second[0].rect);
    }

    #[test]
    fn full_names_fit_without_waiting_for_a_width_bucket_and_stay_cached() {
        let ctx = egui::Context::default();
        let full = frame(&ctx, vec![caption("Full name", 30.0)], 8.0, Vec2::ZERO);
        let width = full[0].galley.size().x;
        let exact = frame(
            &ctx,
            vec![caption("Full name", (width + 4.0 + GAP + 0.01) / 2.0)],
            1.0,
            Vec2::ZERO,
        );
        assert!(!exact[0].galley.elided);
        assert!(Arc::ptr_eq(&full[0].galley, &exact[0].galley));
    }

    #[test]
    fn offscreen_and_overlapping_tags_do_not_force_overflowing_text() {
        let ctx = egui::Context::default();
        assert!(
            frame(
                &ctx,
                vec![caption("Offscreen", 30.0)],
                1.0,
                vec2(-1000.0, 0.0)
            )
            .is_empty()
        );
        assert!(
            frame(
                &ctx,
                vec![caption("A", 30.0), caption("B", 30.0)],
                1.0,
                Vec2::ZERO
            )
            .is_empty()
        );
        assert!(frame(&ctx, vec![caption("Too narrow", 5.0)], 1.0, Vec2::ZERO).is_empty());
    }
}
