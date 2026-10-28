use super::interior::{EYE_HEIGHT, Interior};
use glam::Vec3;
use serde::{Deserialize, Serialize};

pub const WALK_SPEED: f32 = 3.0;
pub const SPRINT_SPEED: f32 = 7.0;
const GRAVITY: f32 = 15.0;
const JUMP_SPEED: f32 = 5.8;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Movement {
    velocity: f32,
    in_air: bool,
    coyote: f32,
    buffer: f32,
}

impl Movement {
    pub fn airborne(&self) -> bool {
        self.in_air
    }

    pub fn step(
        &mut self,
        interior: &Interior,
        eye: Vec3,
        direction: Vec3,
        sprint: bool,
        jump: bool,
        dt: f32,
    ) -> Vec3 {
        let dt = dt.clamp(0.0, 0.05);
        if jump {
            self.buffer = 0.10;
        }
        let steps = (dt / (1.0 / 120.0)).ceil().max(1.0) as usize;
        let mut at = eye;
        for _ in 0..steps {
            at = self.substep(interior, at, direction, sprint, dt / steps as f32);
        }
        at
    }

    pub fn sanitize(&mut self) {
        if !self.velocity.is_finite() || !self.coyote.is_finite() || !self.buffer.is_finite() {
            *self = Self::default();
        }
    }

    fn substep(
        &mut self,
        interior: &Interior,
        eye: Vec3,
        direction: Vec3,
        sprint: bool,
        dt: f32,
    ) -> Vec3 {
        let grounded =
            (eye.y - interior.support(eye) - EYE_HEIGHT).abs() < 0.02 && self.velocity <= 0.0;
        self.coyote = if grounded {
            0.09
        } else {
            (self.coyote - dt).max(0.0)
        };
        if self.buffer > 0.0 && self.coyote > 0.0 {
            self.velocity = JUMP_SPEED;
            self.coyote = 0.0;
            self.buffer = 0.0;
        }
        self.buffer = (self.buffer - dt).max(0.0);
        let speed = if sprint { SPRINT_SPEED } else { WALK_SPEED };
        let mut at = interior.move_by(eye, direction.normalize_or_zero() * speed * dt);
        let ground = interior.support(at) + EYE_HEIGHT;
        let grounded = at.y <= ground + 0.01;
        if !grounded || self.velocity > 0.0 {
            self.velocity -= GRAVITY * dt;
            let delta = self.velocity * dt;
            let steps = (delta.abs() / 0.025).ceil().max(1.0) as usize;
            for _ in 0..steps {
                let mut next = at + Vec3::Y * delta / steps as f32;
                let floor = interior.support(at) + EYE_HEIGHT;
                if next.y <= floor {
                    next.y = floor;
                    self.velocity = 0.0;
                }
                if !interior.can_occupy(next) {
                    self.velocity = 0.0;
                    break;
                }
                at = next;
            }
        } else {
            self.velocity = 0.0;
        }
        self.in_air = self.velocity > 0.0 || at.y > interior.support(at) + EYE_HEIGHT + 0.01;
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::farm::{
        layout_tests::{scene, snapshot},
        three_d::{interior::Plan, world::World},
    };

    #[test]
    fn coyote_time_allows_a_late_jump_but_never_a_second_air_jump() {
        use crate::ui::farm::three_d::parkour::platform;
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.unwrap();
        let p = platform(17);
        let start = Vec3::new(p.max.x + 0.23, p.eye().y, p.eye().z);
        let mut motion = Movement::default();
        let edge = motion.step(&interior, start, Vec3::X, true, false, 1.0 / 60.0);
        let jumped = motion.step(&interior, edge, Vec3::X, true, true, 1.0 / 60.0);
        assert!(jumped.y > edge.y);
        let first_velocity = motion.velocity;
        motion.step(&interior, jumped, Vec3::ZERO, true, true, 1.0 / 60.0);
        assert!(
            motion.velocity < first_velocity,
            "jump cannot replenish upward velocity in air"
        );
    }

    #[test]
    fn platform_underside_stops_upward_motion() {
        use crate::ui::farm::three_d::parkour::platform;
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.unwrap();
        let p = platform(17);
        let mut at = Vec3::new(p.eye().x, p.min.y - 0.16, p.eye().z);
        assert!(interior.can_occupy(at));
        let mut motion = Movement {
            velocity: JUMP_SPEED,
            in_air: true,
            ..Default::default()
        };
        at = motion.step(&interior, at, Vec3::ZERO, false, false, 0.05);
        assert!(at.y + 0.15 <= p.min.y);
        assert!(motion.velocity <= 0.0);
    }

    #[test]
    fn jump_lands_and_sprint_is_faster_without_passing_walls() {
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.unwrap();
        let start = Vec3::new(1.0, EYE_HEIGHT, 3.0);
        let mut motion = Movement::default();
        let mut at = start;
        let mut peak = at.y;
        for frame in 0..120 {
            at = motion.step(&interior, at, Vec3::ZERO, false, frame == 0, 1.0 / 60.0);
            peak = peak.max(at.y);
        }
        assert!(peak > start.y + 0.8 && peak < start.y + 1.3);
        assert!((at.y - start.y).abs() < 0.01);
        let walk = motion.step(&interior, start, Vec3::Z, false, false, 0.05);
        let sprint = motion.step(&interior, start, Vec3::Z, true, false, 0.05);
        assert!(sprint.z - start.z > 2.0 * (walk.z - start.z));
        for _ in 0..200 {
            at = motion.step(&interior, at, -Vec3::X, true, false, 0.05);
        }
        assert!(at.x > -2.0);
    }
}
