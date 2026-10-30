//! Short, coalesced PR arrivals, shared by the side view and projected 3D view.
use crate::{model::NodeId, ui::dwarf};
use eframe::egui::{self, Color32, Pos2, vec2};

pub(super) const DURATION: f64 = 1.7;
const STAGGER: f64 = 0.14;
const JUMP_HEIGHT: f32 = 0.6;

#[derive(Default)]
pub(super) struct Cheers {
    events: Vec<Event>,
}

struct Event {
    id: Option<NodeId>,
    start: f64,
}

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub age: f32,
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
        if self.events.iter().any(|e| e.id == id) {
            // Coalesce without restarting the animation or prolonging it.
            return;
        }
        let start = self
            .events
            .last()
            .map_or(now, |e| (e.start + STAGGER).max(now));
        self.events.push(Event { id, start });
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
        JUMP_HEIGHT * 4.0 * t * (1.0 - t)
    }

    pub fn stretch(self) -> f32 {
        if self.still {
            return 0.0;
        }
        if self.age < 0.10 {
            -0.14 * (self.age / 0.10)
        } else if self.age < 0.72 {
            0.16 * (self.lift() / JUMP_HEIGHT)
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

    pub fn paint(self, painter: &egui::Painter, center: Pos2, size: f32) {
        let scale = (size * 2.2).clamp(66.0, 140.0);
        if self.still {
            super::particles::glint(
                painter,
                center + vec2(size * 0.7 + 8.0, -size * 0.15),
                8.0,
                Color32::GOLD,
            );
        } else {
            super::particles::gold(painter, center, scale, self.age);
        }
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
        assert_eq!(cheers.events[0].start, 10.0);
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
            let frame = Frame { age, still: true };
            assert_eq!(frame.lift(), 0.0);
            assert_eq!(frame.stretch(), 0.0);
        }
        assert!(
            Frame {
                age: 0.4,
                still: false
            }
            .lift()
                > 0.3
        );
    }
}
