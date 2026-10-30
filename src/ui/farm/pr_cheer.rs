//! Short, coalesced PR arrivals, shared by the side view and projected 3D view.
use crate::{model::NodeId, ui::dwarf};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, StrokeKind, vec2};

pub(super) const DURATION: f64 = 1.7;
const STAGGER: f64 = 0.14;

#[derive(Default)]
pub(super) struct Cheers {
    events: Vec<Event>,
}

struct Event {
    id: Option<NodeId>,
    start: f64,
    count: usize,
}

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub age: f32,
    pub count: usize,
    pub still: bool,
}

impl Cheers {
    pub fn push(&mut self, id: Option<NodeId>, now: f64) {
        self.tick(now);
        // Bound a discovery flood to five individual cheers plus one Treasury batch.
        let id = if self.events.len() >= 5 && !self.events.iter().any(|e| e.id == id) {
            None
        } else {
            id
        };
        if let Some(event) = self.events.iter_mut().find(|e| e.id == id) {
            // Coalesce without restarting the animation or prolonging it.
            event.count += 1;
            return;
        }
        let start = self
            .events
            .last()
            .map_or(now, |e| (e.start + STAGGER).max(now));
        self.events.push(Event {
            id,
            start,
            count: 1,
        });
    }

    pub fn tick(&mut self, now: f64) {
        self.events.retain(|e| now - e.start < DURATION);
    }

    pub fn active(&self) -> bool {
        !self.events.is_empty()
    }

    pub fn frames(&self, now: f64, still: bool) -> impl Iterator<Item = (Option<&NodeId>, Frame)> {
        self.events.iter().filter_map(move |e| {
            let age = now - e.start;
            (0.0..DURATION).contains(&age).then_some((
                e.id.as_ref(),
                Frame {
                    age: age as f32,
                    count: e.count,
                    still,
                },
            ))
        })
    }

    pub fn frame(&self, id: &NodeId, now: f64, still: bool) -> Option<Frame> {
        self.frames(now, still)
            .find_map(|(target, frame)| (target == Some(id)).then_some(frame))
    }
}

impl Frame {
    pub fn lift(self) -> f32 {
        if self.still {
            return 0.0;
        }
        let t = ((self.age - 0.10) / 0.62).clamp(0.0, 1.0);
        0.38 * 4.0 * t * (1.0 - t)
    }

    pub fn stretch(self) -> f32 {
        if self.still {
            return 0.0;
        }
        if self.age < 0.10 {
            -0.14 * (self.age / 0.10)
        } else if self.age < 0.72 {
            0.12 * (self.lift() / 0.38)
        } else {
            -0.10 * (1.0 - (self.age - 0.72) / 0.18).clamp(0.0, 1.0)
        }
    }

    pub fn pose(self) -> dwarf::Pose {
        dwarf::Pose {
            arm: 2.7,
            back_arm: 2.8,
            brows: 1.0,
            stretch: self.stretch(),
            ..dwarf::pose(dwarf::Action::Still, 0.0)
        }
    }

    pub fn paint(self, painter: &egui::Painter, center: Pos2, size: f32, bounds: Rect) {
        let scale = size.clamp(30.0, 64.0);
        if self.still {
            super::particles::glint(
                painter,
                center + vec2(scale * 0.48, -scale * 0.3),
                5.0,
                Color32::GOLD,
            );
        } else {
            super::particles::gold(painter, center, scale, self.age);
        }
        let text = if self.count > 1 {
            format!("Yahoo! ×{}", self.count)
        } else {
            "Yahoo!".into()
        };
        let font = FontId::proportional(13.0);
        let galley = painter.layout_no_wrap(text.clone(), font.clone(), Color32::BLACK);
        let bubble_size = galley.size() + vec2(14.0, 8.0);
        let desired = center + vec2(0.0, -size * 0.65 - self.lift() * size - 12.0);
        let half = bubble_size * 0.5;
        let bubble_center = egui::pos2(
            desired.x.clamp(
                bounds.left() + half.x,
                (bounds.right() - half.x).max(bounds.left() + half.x),
            ),
            desired.y.clamp(
                bounds.top() + half.y,
                (bounds.bottom() - half.y).max(bounds.top() + half.y),
            ),
        );
        let bubble = Rect::from_center_size(bubble_center, bubble_size);
        let alpha = ((1.0 - (self.age - 1.35) / 0.35).clamp(0.0, 1.0) * 255.0) as u8;
        let fill = Color32::from_rgba_unmultiplied(255, 239, 180, alpha);
        painter.line_segment(
            [
                bubble.center_bottom(),
                bubble.center_bottom() + vec2(-4.0, 5.0),
            ],
            Stroke::new(3.0, fill),
        );
        painter.rect(
            bubble,
            6.0,
            fill,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(166, 112, 27, alpha)),
            StrokeKind::Inside,
        );
        painter.text(
            bubble.center(),
            Align2::CENTER_CENTER,
            text,
            font,
            Color32::from_rgba_unmultiplied(65, 43, 20, alpha),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_flood_is_bounded_and_finishes_promptly() {
        let mut cheers = Cheers::default();
        for i in 0..200 {
            cheers.push(Some(NodeId::terminal(&i.to_string())), 10.0);
        }
        assert_eq!(cheers.events.len(), 6);
        assert_eq!(cheers.events.last().unwrap().count, 195);
        cheers.tick(12.41);
        assert!(!cheers.active());
    }

    #[test]
    fn coalesces_one_dwarf_and_staggers_different_dwarves_without_extending() {
        let mut cheers = Cheers::default();
        let a = NodeId::terminal("a");
        cheers.push(Some(a.clone()), 10.0);
        cheers.push(Some(a.clone()), 10.05);
        cheers.push(Some(NodeId::terminal("b")), 10.05);
        assert_eq!(cheers.events.len(), 2);
        assert_eq!(cheers.frame(&a, 10.05, false).unwrap().count, 2);
        assert_eq!(cheers.frames(10.05, false).count(), 1);
        assert_eq!(cheers.frames(10.2, false).count(), 2);
        cheers.tick(11.71);
        assert!(cheers.frame(&a, 11.71, false).is_none());
        cheers.tick(12.0);
        assert!(!cheers.active());
    }
    #[test]
    fn reduced_motion_has_no_jump_or_stretch() {
        for age in [0.05, 0.3, 0.8, 1.5] {
            let frame = Frame {
                age,
                count: 1,
                still: true,
            };
            assert_eq!(frame.lift(), 0.0);
            assert_eq!(frame.stretch(), 0.0);
        }
        assert!(
            Frame {
                age: 0.4,
                count: 1,
                still: false
            }
            .lift()
                > 0.3
        );
    }
}
