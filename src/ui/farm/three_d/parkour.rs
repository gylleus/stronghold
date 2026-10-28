//! A fixed course: rendering, checkpoints and reachability tests share these platforms.
use glam::Vec3;
use serde::{Deserialize, Serialize};

use super::{
    interior::{EYE_HEIGHT, LEVEL_HEIGHT},
    world::World,
};

pub const FINISH: usize = 60;
pub const CENTER_Z: f32 = 45.5;
pub const SECTION: usize = 10;
pub const CHECKPOINT: usize = 20;
pub const NAMES: [&str; 6] = [
    "Timber approach",
    "Broken ledges",
    "Needle beams",
    "Stepping stones",
    "Knife ridge",
    "Summit steps",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Course {
    #[default]
    Skyhammer,
    Scramble,
}

impl Course {
    pub fn finish(self) -> usize {
        match self {
            Self::Skyhammer => FINISH,
            Self::Scramble => super::scramble::FINISH,
        }
    }
    pub fn section(self) -> usize {
        match self {
            Self::Skyhammer => SECTION,
            Self::Scramble => super::scramble::SECTION,
        }
    }
    pub fn checkpoint_spacing(self) -> usize {
        match self {
            Self::Skyhammer => CHECKPOINT,
            Self::Scramble => super::scramble::CHECKPOINT,
        }
    }
    pub fn platform(self, index: usize) -> Platform {
        match self {
            Self::Skyhammer => platform(index),
            Self::Scramble => super::scramble::steps()[index.min(self.finish())].platform,
        }
    }
    pub fn facing(self, index: usize) -> f32 {
        let d = self.platform((index + 1).min(self.finish())).eye() - self.platform(index).eye();
        (-d.x).atan2(-d.z)
    }
    fn names(self) -> [&'static str; 6] {
        match self {
            Self::Skyhammer => NAMES,
            Self::Scramble => super::scramble::NAMES,
        }
    }
    fn slot(self) -> usize {
        match self {
            Self::Skyhammer => 0,
            Self::Scramble => 1,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Platform {
    pub min: Vec3,
    pub max: Vec3,
}

impl Platform {
    pub fn eye(self) -> Vec3 {
        Vec3::new(
            (self.min.x + self.max.x) * 0.5,
            self.max.y + EYE_HEIGHT,
            (self.min.z + self.max.z) * 0.5,
        )
    }

    pub fn standing(self, eye: Vec3) -> bool {
        (eye.y - EYE_HEIGHT - self.max.y).abs() < 0.03
            && eye.x >= self.min.x
            && eye.x <= self.max.x
            && eye.z >= self.min.z
            && eye.z <= self.max.z
    }
}

pub fn platform(index: usize) -> Platform {
    let i = index.min(FINISH) as f32;
    let angle = -std::f32::consts::FRAC_PI_2 + i * std::f32::consts::PI / 10.0;
    let radius = 13.0 - i * 0.08;
    let center = Vec3::new(
        1.0 + radius * angle.cos(),
        LEVEL_HEIGHT + i * 0.45,
        CENTER_Z + radius * angle.sin(),
    );
    let (x, z) = if index.is_multiple_of(SECTION) {
        (2.8, 2.8)
    } else {
        match index / SECTION {
            0 => (1.9, 0.95),
            1 => (1.25, 1.25),
            2 => (2.0, 0.65),
            3 => (0.9, 0.9),
            4 => (0.65, 2.0),
            _ => (0.85, 1.05),
        }
    };
    Platform {
        min: center - Vec3::new(x * 0.5, 0.28, z * 0.5),
        max: center + Vec3::new(x * 0.5, 0.0, z * 0.5),
    }
}

/// Outside the existing courtyard, air is traversable and has no invisible floor.
pub fn in_mountain(eye: Vec3) -> bool {
    (eye.z >= 33.5 && eye.z < 74.0 && eye.x > -24.0 && eye.x < 26.0)
        || super::scramble::in_scramble(eye)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    // Missing in old saves: changed geometry must not resume at an obsolete landing.
    #[serde(default)]
    pub revision: u32,
    pub checkpoint: usize,
    pub reached: usize,
    pub elapsed: f64,
    pub best: [Option<f64>; 2],
    pub course: Course,
    pub falls: u32,
    pub started: bool,
    pub finished: bool,
    pub armed: bool,
}

impl Default for Run {
    fn default() -> Self {
        Self {
            revision: 1,
            checkpoint: 0,
            reached: 0,
            elapsed: 0.0,
            best: [None; 2],
            course: Course::default(),
            falls: 0,
            started: false,
            finished: false,
            armed: false,
        }
    }
}

impl Run {
    pub fn restart(&mut self) {
        *self = Self {
            best: self.best,
            course: self.course,
            armed: true,
            ..Default::default()
        };
    }

    /// Returns true when an old active attempt needs relocating to its new start.
    pub fn sanitize(&mut self) -> bool {
        let obsolete = self.revision != 1;
        let relocate = obsolete && (self.started || self.armed);
        if obsolete {
            self.best[1] = None;
        }
        for best in &mut self.best {
            *best = best.filter(|v| v.is_finite() && *v > 0.0);
        }
        if obsolete
            || self.checkpoint > self.course.finish()
            || !self
                .checkpoint
                .is_multiple_of(self.course.checkpoint_spacing())
            || self.reached > self.course.finish()
            || self.checkpoint > self.reached
            || !self.elapsed.is_finite()
            || self.elapsed < 0.0
        {
            *self = Self {
                best: self.best,
                course: self.course,
                ..Default::default()
            };
        }
        relocate
    }

    /// Called only during active walking; view switches, focus loss and restarts pause time.
    pub fn step(&mut self, eye: Vec3, dt: f32) -> Option<Vec3> {
        // Keep the result on screen at START; the next departure begins a fresh run.
        if self.finished {
            if self.course.platform(0).standing(eye) {
                return None;
            }
            self.restart();
        }
        if !self.started && !self.armed {
            for course in [Course::Skyhammer, Course::Scramble] {
                if course.platform(0).standing(eye) {
                    self.course = course;
                }
            }
        }
        if !self.started && self.course.platform(0).standing(eye) {
            self.armed = true;
        }
        if self.armed && !self.started && !self.course.platform(0).standing(eye) {
            self.started = true;
        }
        if !self.started {
            return None;
        }
        if !self.finished {
            self.elapsed += f64::from(dt.max(0.0));
        }
        // Checkpoints must be reached in order; clever skips within a section are allowed.
        let next_checkpoint =
            (self.checkpoint + self.course.checkpoint_spacing()).min(self.course.finish());
        for next in self.reached + 1..=next_checkpoint {
            if self.course.platform(next).standing(eye) {
                self.reached = next;
                if next.is_multiple_of(self.course.checkpoint_spacing()) {
                    self.checkpoint = next;
                }
                if next == self.course.finish() {
                    self.finished = true;
                    let best = &mut self.best[self.course.slot()];
                    *best = Some(best.map_or(self.elapsed, |best| best.min(self.elapsed)));
                    self.checkpoint = 0;
                    return Some(self.course.platform(0).eye());
                }
                break;
            }
        }
        // A plunge remains alive until below its target, not just below its takeoff.
        let last = self.course.platform(self.reached).max.y;
        let next = self.course.platform(self.reached + 1).max.y;
        if eye.y - EYE_HEIGHT < last.min(next) - 2.4 || eye.y < -70.0 {
            self.falls = self.falls.saturating_add(1);
            self.reached = self.checkpoint;
            return Some(self.course.platform(self.checkpoint).eye());
        }
        None
    }

    pub fn status(&self) -> String {
        let best = self.best[self.course.slot()].map_or_else(|| "—".into(), time);
        let state = if self.finished {
            "FINISHED! · Back at START"
        } else if !self.started {
            "Jump from START"
        } else {
            self.course.names()[(self.reached / self.course.section()).min(5)]
        };
        format!(
            "{state} · {}/{} · {} · Best {best} · Falls {} · Checkpoint {}/2",
            self.reached,
            self.course.finish(),
            time(self.elapsed),
            self.falls,
            (self.checkpoint / self.course.checkpoint_spacing()).min(2)
        )
    }
}

fn time(seconds: f64) -> String {
    format!("{}:{:05.2}", seconds as u64 / 60, seconds % 60.0)
}

impl World {
    pub(super) fn parkour_mountain(&mut self) {
        let stone = [0.42, 0.49, 0.54, 1.0];
        let gold = [0.98, 0.73, 0.22, 1.0];
        // Small stepped rock masses stay inside the spiral, away from every jump arc.
        for tier in 0..12 {
            let y = LEVEL_HEIGHT - 1.0 + tier as f32 * 2.35;
            let half = 7.0 - tier as f32 * 0.30;
            self.block(
                Vec3::new(1.0 - half, y, CENTER_Z - half),
                Vec3::new(1.0 + half, y + 2.6, CENTER_Z + half),
                if tier > 9 {
                    [0.83, 0.87, 0.86, 1.0]
                } else {
                    stone
                },
                None,
            );
            let b = self.blocks.last_mut().unwrap();
            b.rock = true;
            b.faceted = true;
            b.taper = Some([0.95, 0.95]);
        }
        for i in 0..=FINISH {
            let p = platform(i);
            let checkpoint = i.is_multiple_of(CHECKPOINT);
            let color = if checkpoint {
                [0.18, 0.65, 0.62, 1.0]
            } else if i < 10 || (20..30).contains(&i) {
                [0.60, 0.38, 0.19, 1.0]
            } else {
                [0.66, 0.70, 0.72, 1.0]
            };
            self.block(p.min, p.max, color, None);
            // Bright edge marks and numbered landings make the route readable from above.
            let mark = Vec3::new(p.min.x, p.max.y + 0.002, p.min.z);
            self.block(
                mark,
                mark + Vec3::new(p.max.x - p.min.x, 0.012, 0.07),
                gold,
                None,
            );
            self.labels.push((
                if i == 0 {
                    "START · Skyhammer ascent".into()
                } else if i == FINISH {
                    "FINISH · Skyhammer summit".into()
                } else if checkpoint {
                    format!("CHECKPOINT {} · {}", i / CHECKPOINT, NAMES[i / SECTION])
                } else {
                    i.to_string()
                },
                p.eye() - Vec3::Y * 1.0,
            ));
            if checkpoint {
                // Flags stand outside the playable top, never in the landing corridor.
                let pole = Vec3::new(p.min.x - 0.25, p.max.y, p.min.z);
                self.block(pole, pole + Vec3::new(0.09, 2.7, 0.09), gold, None);
                self.block(
                    pole + Vec3::Y * 1.9,
                    pole + Vec3::new(0.85, 2.65, 0.04),
                    if i == FINISH {
                        gold
                    } else {
                        [0.14, 0.73, 0.73, 1.0]
                    },
                    None,
                );
            }
        }
        self.labels.push((
            "PARKOUR ↑ · Follow the meadow path".into(),
            Vec3::new(1.0, LEVEL_HEIGHT + 1.2, 27.0),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::farm::{
        layout_tests::{scene, snapshot},
        three_d::{
            interior::Plan,
            movement::{Movement, SPRINT_SPEED},
        },
    };

    #[test]
    fn plunge_jumps_survive_the_descent_and_misses_return_to_checkpoint() {
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.as_ref().unwrap();
        let course = Course::Scramble;
        for takeoff in [24, 56, 80] {
            for hz in [30, 144] {
                let mut run = Run {
                    course,
                    started: true,
                    reached: takeoff,
                    checkpoint: takeoff / course.checkpoint_spacing() * course.checkpoint_spacing(),
                    ..Default::default()
                };
                let mut at = course.platform(takeoff).eye();
                let target = course.platform(takeoff + 1).eye();
                assert!(at.y - target.y >= 6.0);
                let mut movement = Movement::default();
                let dt = 1.0 / hz as f32;
                for frame in 0..hz * 3 {
                    let delta = (target - at) * Vec3::new(1.0, 0.0, 1.0);
                    let direction = if delta.length() < SPRINT_SPEED * dt * 0.55 {
                        Vec3::ZERO
                    } else {
                        delta.normalize()
                    };
                    at = movement.step(interior, at, direction, true, frame == 0, dt);
                    assert!(
                        run.step(at, dt).is_none(),
                        "premature fall at drop {takeoff}"
                    );
                    if run.reached == takeoff + 1 {
                        break;
                    }
                }
                assert_eq!(
                    run.reached,
                    takeoff + 1,
                    "drop {takeoff} at {hz} Hz: {at:?}"
                );
                // Miss the same target instead; the lower safety plane now triggers.
                run.reached = takeoff;
                assert_eq!(
                    run.step(target - Vec3::Y * 2.5, dt),
                    Some(course.platform(run.checkpoint).eye())
                );
                assert_eq!(run.falls, 1);
            }
        }
    }

    #[test]
    fn only_two_intermediate_checkpoints_and_finish_returns_to_start() {
        for course in [Course::Skyhammer, Course::Scramble] {
            let mut run = Run {
                course,
                ..Default::default()
            };
            run.restart();
            let mut checkpoints = Vec::new();
            for i in 1..=course.finish() {
                let previous = run.checkpoint;
                let teleport = run.step(course.platform(i).eye(), 1.0);
                if i == course.finish() {
                    assert_eq!(teleport, Some(course.platform(0).eye()));
                } else if run.checkpoint != previous {
                    checkpoints.push(run.checkpoint);
                }
            }
            assert_eq!(checkpoints.len(), 2);
            let best = run.best;
            assert!(run.finished);
            run.step(course.platform(0).eye(), 50.0);
            assert_eq!(run.elapsed, course.finish() as f64);
            run.step(course.platform(1).eye(), 0.5);
            assert_eq!(run.elapsed, 0.5);
            assert_eq!(run.checkpoint, 0);
            assert_eq!(run.best, best);
        }
    }

    #[test]
    fn every_jump_is_reachable_with_the_real_solver_at_multiple_frame_rates() {
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.as_ref().unwrap();
        for hz in [20, 30, 60, 144] {
            let dt = 1.0 / hz as f32;
            let mut at = platform(0).eye();
            let mut movement = Movement::default();
            let mut run = Run::default();
            run.restart();
            for i in 1..=FINISH {
                let target = platform(i).eye();
                let mut landed = false;
                for frame in 0..hz * 3 {
                    let delta = (target - at) * Vec3::new(1.0, 0.0, 1.0);
                    let direction = if delta.length() < SPRINT_SPEED * dt * 0.55 {
                        Vec3::ZERO
                    } else {
                        delta.normalize()
                    };
                    at = movement.step(interior, at, direction, true, frame == 0, dt);
                    let teleport = run.step(at, dt);
                    if i == FINISH && run.finished {
                        assert_eq!(teleport, Some(platform(0).eye()));
                        landed = true;
                        break;
                    }
                    assert!(teleport.is_none(), "fell on jump {i} at {hz} Hz: {at:?}");
                    if run.reached == i && delta.length() < 0.2 {
                        landed = true;
                        break;
                    }
                }
                assert!(
                    landed,
                    "jump {i} at {hz} Hz: {at:?}, target {target:?}, reached {}",
                    run.reached
                );
            }
            assert!(run.finished);
            assert_eq!(run.falls, 0);
            assert_eq!(run.best[0], Some(run.elapsed));
        }
    }

    #[test]
    fn courses_keep_separate_bests_and_use_their_own_checkpoints() {
        let mut run = Run {
            course: Course::Scramble,
            best: [Some(55.0), None],
            ..Default::default()
        };
        run.restart();
        run.step(Course::Scramble.platform(3).eye(), 1.0);
        assert_eq!(run.reached, 3);
        run.step(Course::Scramble.platform(64).eye(), 1.0);
        assert_eq!(run.reached, 3, "cannot skip checkpoint one");
        run.step(Course::Scramble.platform(32).eye(), 1.0);
        assert_eq!(run.checkpoint, 32);
        assert_eq!(
            run.step(Course::Scramble.platform(32).eye() - Vec3::Y * 3.0, 1.0),
            Some(Course::Scramble.platform(32).eye())
        );
        for checkpoint in [64, 96] {
            run.step(Course::Scramble.platform(checkpoint).eye(), 1.0);
        }
        assert!(run.finished);
        assert_eq!(run.best, [Some(55.0), Some(6.0)]);
        run.course = Course::Skyhammer;
        run.restart();
        assert_eq!(run.best, [Some(55.0), Some(6.0)]);
    }

    #[test]
    fn checkpoint_falls_restart_and_best_time() {
        let mut run = Run::default();
        run.restart();
        assert!(!run.started);
        run.step(platform(0).eye(), 5.0);
        assert_eq!(run.elapsed, 0.0);
        for i in 1..=23 {
            run.step(platform(i).eye(), 1.0);
        }
        assert_eq!(run.checkpoint, 20);
        assert_eq!(
            run.step(platform(23).eye() - Vec3::Y * 3.0, 0.5),
            Some(platform(20).eye())
        );
        assert_eq!((run.reached, run.falls), (20, 1));
        // A lower terrace cannot erase the checkpoint; skipping steps cannot finish.
        run.step(platform(10).eye(), 0.5);
        assert_eq!(run.checkpoint, 20);
        run.step(platform(FINISH).eye(), 1.0);
        assert!(!run.finished);
        for i in 21..=FINISH {
            run.step(platform(i).eye(), 1.0);
        }
        let best = run.best[0].unwrap();
        assert_eq!(run.checkpoint, 0);
        assert!(run.finished);
        assert_eq!(run.step(platform(0).eye(), 100.0), None);
        assert_eq!(run.elapsed, best);
        run.step(platform(1).eye(), 1.0);
        assert!(!run.finished);
        assert_eq!(run.reached, 1);
        assert_eq!(run.elapsed, 1.0);
        run.restart();
        assert_eq!(run.best[0], Some(best));
        for i in 1..=FINISH {
            run.step(platform(i).eye(), 2.0);
        }
        assert_eq!(run.best[0], Some(best));
        run.restart();
        for i in 1..=FINISH {
            run.step(platform(i).eye(), 0.5);
        }
        assert_eq!(run.best[0], Some(30.0));
    }

    #[test]
    fn platform_tops_sides_undersides_and_void_are_solid_or_open_as_drawn() {
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.as_ref().unwrap();
        let p = platform(17);
        assert!(interior.can_stand(p.eye()));
        let beside = Vec3::new(p.min.x - 0.4, p.max.y + 0.5, p.eye().z);
        assert!(interior.can_occupy(beside));
        let moved = interior.move_by(beside, Vec3::X * 3.0);
        assert!(moved.x <= p.min.x - 0.20);
        let mut movement = Movement::default();
        let mut at = p.eye() + Vec3::Y * 2.0;
        for _ in 0..120 {
            at = movement.step(interior, at, Vec3::ZERO, false, false, 1.0 / 60.0);
        }
        assert!((at.y - p.eye().y).abs() < 0.03);
        assert!(!interior.can_occupy(p.eye() - Vec3::Y * 1.0));
        let void = Vec3::new(-20.0, LEVEL_HEIGHT + EYE_HEIGHT, 70.0);
        assert!(interior.can_occupy(void));
        assert!(interior.support(void) < -50.0);
        let mut at = void;
        for _ in 0..120 {
            at = movement.step(interior, at, Vec3::ZERO, false, false, 1.0 / 60.0);
        }
        assert!(at.y < -8.0);
    }
}
