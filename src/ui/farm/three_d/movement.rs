use super::interior::{EYE_HEIGHT, Interior};
use glam::Vec3;

pub const WALK_SPEED: f32 = 3.0;
pub const SPRINT_SPEED: f32 = 7.0;
const GRAVITY: f32 = 15.0;
const JUMP_SPEED: f32 = 5.8;

#[derive(Default)]
pub struct Movement {
    velocity: f32,
    in_air: bool,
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
        let speed = if sprint { SPRINT_SPEED } else { WALK_SPEED };
        let mut at = interior.move_by(eye, direction.normalize_or_zero() * speed * dt);
        let ground = interior.support(at) + EYE_HEIGHT;
        let grounded = at.y <= ground + 0.01;
        if jump && grounded {
            self.velocity = JUMP_SPEED;
        }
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
