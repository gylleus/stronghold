//! Name tags use screen-space text, independent of the camera's sprite scale.
use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, emath::TSTransform, vec2};

use super::layout::Scene;
use crate::model::{NodeId, label::MAX_LABEL_CHARS};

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
            self.rect.min + vec2(self.padding, 0.0) - self.galley.rect.min.to_vec2(),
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
                let row = (fonts.row_height(&FontId::proportional(c.font_size)) * pixels_per_point)
                    .round()
                    / pixels_per_point;
                row * if c.object { 1.0 } else { 2.0 }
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
            let galley = text_layout(painter, &caption, available_width, width);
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

/// Keep ordinary names whole. Long task/objective captions retain a bounded fallback.
fn text_layout(
    painter: &egui::Painter,
    caption: &Caption,
    available_width: f32,
    bucket_width: f32,
) -> Arc<egui::Galley> {
    let font = FontId::proportional(caption.font_size);
    let mut job =
        egui::text::LayoutJob::simple_singleline(caption.name.clone(), font.clone(), caption.color);
    let full = painter.layout_job(job.clone());
    if full.size().x <= available_width {
        return full;
    }
    if caption.object {
        job.wrap = egui::text::TextWrapping::truncate_at_width(bucket_width);
        return painter.layout_job(job);
    }
    if caption.name.chars().count() > MAX_LABEL_CHARS || caption.name.contains('…') {
        job.wrap = egui::text::TextWrapping {
            max_width: bucket_width,
            max_rows: 2,
            break_anywhere: false,
            overflow_character: Some('…'),
        };
        return painter.layout_job(job);
    }

    // Choose the word boundary with the smallest wider row, using measured glyphs rather
    // than character counts. Two-word names always split between first and last name.
    let words: Vec<_> = caption.name.split_whitespace().collect();
    let mut best = full;
    for split in 1..words.len() {
        let text = format!("{}\n{}", words[..split].join(" "), words[split..].join(" "));
        let mut wrapped =
            egui::text::LayoutJob::simple(text, font.clone(), caption.color, f32::INFINITY);
        wrapped.halign = egui::Align::Center;
        let candidate = painter.layout_job(wrapped);
        if candidate.size().x < best.size().x {
            best = candidate;
        }
    }
    // At very small zooms, a whole surname can exceed its slot. Fit the font to the slot
    // instead of dropping letters or letting the chip cover a neighbouring dwarf.
    if best.size().x > available_width {
        let mut fitted = (*best.job).clone();
        let scale = (bucket_width - 1.0).max(0.5) / best.size().x;
        for section in &mut fitted.sections {
            section.format.font_id.size *= scale;
        }
        best = painter.layout_job(fitted);
    }
    best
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
    fn short_names_stay_complete_at_every_zoom_without_overlapping_neighbours() {
        let ctx = egui::Context::default();
        for name in [
            "Brokk Freshtally",
            "Master Nameplate",
            "Captain Undertow",
            "Sir Brokk Stonehelm",
            "Åsa Stenhäll",
        ] {
            for zoom in [0.5, 1.0, 2.0, 4.0, 8.0] {
                let tags = frame(
                    &ctx,
                    vec![caption(name, 30.0), caption("Neighbour", 90.0)],
                    zoom,
                    Vec2::ZERO,
                );
                assert_eq!(tags.len(), 2, "{name} at {zoom}");
                let tag = &tags[0];
                assert!(!tag.galley.elided);
                assert_eq!(tag.galley.text().replace('\n', " "), name);
                assert!(tag.galley.rows.len() <= 2);
                if zoom == 8.0 {
                    assert_eq!(tag.galley.rows.len(), 1);
                }
                assert!(tag.rect.left() >= GAP / 2.0);
                assert!(tag.rect.right() + GAP <= tags[1].rect.left());
            }
        }
    }

    #[test]
    fn two_and_three_word_names_split_at_the_balanced_word_boundary() {
        let ctx = egui::Context::default();
        for (name, expected) in [
            ("Master Nameplate", "Master\nNameplate"),
            ("Sir Brokk Stonehelm", "Sir Brokk\nStonehelm"),
        ] {
            let tags = frame(&ctx, vec![caption(name, 40.0)], 1.0, Vec2::ZERO);
            assert_eq!(tags[0].galley.text(), expected);
            assert_eq!(tags[0].galley.rows.len(), 2);
            assert_eq!(tags[0].galley.job.sections[0].format.font_id.size, 11.0);
        }
    }

    #[test]
    fn names_that_fit_stay_on_one_line_and_wide_single_words_keep_every_letter() {
        let ctx = egui::Context::default();
        for name in ["Sir Flint", "iiiiiiiiiiii", "WWWWWWWWWWWW"] {
            let tags = frame(&ctx, vec![caption(name, 30.0)], 1.0, Vec2::ZERO);
            assert_eq!(tags.len(), 1);
            assert_eq!(tags[0].galley.rows.len(), 1);
            assert!(!tags[0].galley.elided);
            assert_eq!(tags[0].galley.text(), name);
        }
    }

    #[test]
    fn long_objectives_wrap_then_ellipsize_only_the_second_row() {
        let ctx = egui::Context::default();
        let name =
            "VROOM-4229: lite precompute computes performance improvements for the full hold";
        let tags = frame(&ctx, vec![caption(name, 55.0)], 1.0, Vec2::ZERO);
        let galley = &tags[0].galley;
        assert_eq!(galley.rows.len(), 2);
        assert!(galley.elided);
        assert!(!galley.rows[0].glyphs.iter().any(|g| g.chr == '…'));
        assert_eq!(galley.rows[1].glyphs.last().unwrap().chr, '…');
    }

    #[test]
    fn second_rows_reserve_space_against_vertically_offset_neighbours() {
        let ctx = egui::Context::default();
        let first = caption("Master Nameplate", 40.0);
        let mut second = caption("Captain Undertow", 100.0);
        second.top.y += 14.0;
        let tags = frame(&ctx, vec![first, second], 1.0, Vec2::ZERO);
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[0].galley.rows.len(), 2);
        assert!(tags[0].rect.bottom() > tags[1].rect.top());
        assert!(tags[0].rect.right() + GAP <= tags[1].rect.left());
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
