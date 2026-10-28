//! A reproducible guided scramble through twelve ridge landmarks, not a repeating orbit.
use super::{interior::LEVEL_HEIGHT, parkour::Platform, world::World};
use glam::{Vec2, Vec3};
use std::sync::OnceLock;

pub const FINISH: usize = 96;
pub const SECTION: usize = 16;
pub const NAMES: [&str; 6] = [
    "Quarry scramble",
    "Split timbers",
    "Broken aqueduct",
    "Wind ledges",
    "Needle crossing",
    "Crown ridge",
];
const LEG: usize = 8;
pub const CHECKPOINT: usize = 32;
const GUIDES: [[f32; 2]; 13] = [
    [33.0, 16.0],
    [54.0, 8.0],
    [76.0, 20.0],
    [55.0, 35.0],
    [75.0, 52.0],
    [98.0, 40.0],
    [119.0, 24.0],
    [141.0, 40.0],
    [120.0, 57.0],
    [99.0, 73.0],
    [121.0, 88.0],
    [143.0, 72.0],
    [160.0, 52.0],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Stone,
    Plank,
    Beam,
    Ledge,
    Ridge,
    Stair,
    Terrace,
}

impl Kind {
    fn size(self) -> Vec3 {
        match self {
            Self::Stone => Vec3::new(0.85, 1.6, 0.95),
            Self::Plank => Vec3::new(2.1, 0.18, 0.65),
            Self::Beam => Vec3::new(0.65, 0.32, 2.2),
            Self::Ledge => Vec3::new(1.3, 2.5, 1.1),
            Self::Ridge => Vec3::new(0.75, 4.0, 1.7),
            Self::Stair => Vec3::new(1.6, 0.65, 0.9),
            Self::Terrace => Vec3::new(2.6, 0.4, 2.6),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub platform: Platform,
    pub kind: Kind,
}

fn random(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed >> 8) as f32 / 16777216.0
}

pub fn steps() -> &'static [Step] {
    static STEPS: OnceLock<Vec<Step>> = OnceLock::new();
    STEPS.get_or_init(generate)
}

fn generate() -> Vec<Step> {
    let mut seed = 0x05c4_ab1e;
    let mut positions = vec![Vec2::from(GUIDES[0])];
    for leg in 0..GUIDES.len() - 1 {
        let from = Vec2::from(GUIDES[leg]);
        let to = Vec2::from(GUIDES[leg + 1]);
        let tangent = (to - from).normalize();
        let side = Vec2::new(-tangent.y, tangent.x);
        // Unequal strides and side steps, constrained only by the jump envelope.
        let segment = loop {
            let weights: Vec<f32> = (0..LEG).map(|_| 0.6 + random(&mut seed) * 0.8).collect();
            let total: f32 = weights.iter().sum();
            let mut fraction = 0.0;
            let mut points = vec![from];
            for (i, weight) in weights.iter().enumerate() {
                fraction += weight / total;
                let bend = if i + 1 == LEG {
                    0.0
                } else {
                    (random(&mut seed) - 0.5) * 1.4
                };
                points.push(from.lerp(to, fraction) + side * bend);
            }
            if points
                .windows(2)
                .all(|p| (2.15..=3.9).contains(&p[0].distance(p[1])))
            {
                break points;
            }
        };
        positions.extend(segment.into_iter().skip(1));
    }
    let mut height = LEVEL_HEIGHT;
    let mut previous = Kind::Terrace;
    positions
        .into_iter()
        .enumerate()
        .map(|(i, center)| {
            if i > 0 {
                height += match i {
                    25 => -7.0,
                    57 => -9.0,
                    81 => -6.0,
                    _ => 0.30 + random(&mut seed) * 0.42,
                };
            }
            let kind = if i.is_multiple_of(CHECKPOINT) {
                Kind::Terrace
            } else {
                let choices = [
                    Kind::Stone,
                    Kind::Plank,
                    Kind::Beam,
                    Kind::Ledge,
                    Kind::Ridge,
                    Kind::Stair,
                ];
                let mut pick = (random(&mut seed) * choices.len() as f32) as usize;
                if choices[pick] == previous {
                    pick = (pick + 1) % choices.len();
                }
                choices[pick]
            };
            previous = kind;
            let size = kind.size();
            let top = Vec3::new(center.x, height, center.y);
            Step {
                platform: Platform {
                    min: top - Vec3::new(size.x * 0.5, size.y, size.z * 0.5),
                    max: top + Vec3::new(size.x * 0.5, 0.0, size.z * 0.5),
                },
                kind,
            }
        })
        .collect()
}

pub fn in_scramble(eye: Vec3) -> bool {
    eye.x >= 21.5 && eye.x < 174.0 && eye.z > 0.0 && eye.z < 104.0
}

impl World {
    pub(super) fn scramble(&mut self) {
        let copper = [0.97, 0.51, 0.23, 1.0];
        // A side trail branches from the courtyard. It never crosses the hatch or hold.
        self.block(
            Vec3::new(20.0, LEVEL_HEIGHT - 0.35, 14.8),
            Vec3::new(34.0, LEVEL_HEIGHT, 17.2),
            [0.48, 0.42, 0.31, 1.0],
            None,
        );
        self.labels.push((
            "RAVEN'S SCRAMBLE →".into(),
            Vec3::new(19.0, LEVEL_HEIGHT + 1.4, 16.0),
        ));
        for (i, step) in steps().iter().enumerate() {
            let p = step.platform;
            let checkpoint = i.is_multiple_of(CHECKPOINT);
            let color = match step.kind {
                Kind::Plank | Kind::Beam => [0.51, 0.30, 0.16, 1.0],
                Kind::Ridge => [0.36, 0.43, 0.49, 1.0],
                Kind::Terrace => [0.69, 0.43, 0.25, 1.0],
                Kind::Stair => [0.76, 0.72, 0.59, 1.0],
                _ => [0.54, 0.59, 0.57, 1.0],
            };
            self.block(p.min, p.max, color, None);
            if matches!(step.kind, Kind::Stone | Kind::Ridge | Kind::Ledge) {
                self.rock_last();
            }
            // Vertical spires, hanging planks and broken masonry give each crossing a silhouette.
            if checkpoint && i > 0 {
                // The finish crosses above the approach. Leave headroom through any
                // earlier jump corridor instead of plugging it with a solid pillar.
                let mut bottom = LEVEL_HEIGHT - 2.0;
                for earlier in steps()[..i].windows(2) {
                    let a = earlier[0].platform.eye();
                    let b = earlier[1].platform.eye();
                    let low = a.min(b) - Vec3::new(0.5, 0.0, 0.5);
                    let high = a.max(b) + Vec3::new(0.5, 0.0, 0.5);
                    if high.x > p.min.x && low.x < p.max.x && high.z > p.min.z && low.z < p.max.z {
                        bottom = bottom.max(a.y.max(b.y) + 1.3);
                    }
                }
                if bottom < p.min.y {
                    self.block(
                        Vec3::new(p.min.x, bottom, p.min.z),
                        p.max - Vec3::Y * 0.4,
                        [0.39, 0.44, 0.48, 1.0],
                        None,
                    );
                }
                self.rock_last();
                for side in [p.min.x - 0.32, p.max.x + 0.18] {
                    let at = Vec3::new(side, p.max.y, p.min.z);
                    self.block(at, at + Vec3::new(0.14, 2.6, 0.14), copper, None);
                }
            }
            if matches!(step.kind, Kind::Beam | Kind::Plank) {
                let at = Vec3::new(p.min.x + 0.08, p.min.y - 1.6, p.min.z + 0.08);
                self.block(
                    at,
                    at + Vec3::new(0.12, 1.6, 0.12),
                    [0.31, 0.23, 0.16, 1.0],
                    None,
                );
            }
            let mark = Vec3::new(p.min.x, p.max.y + 0.002, p.min.z);
            self.block(
                mark,
                mark + Vec3::new(p.max.x - p.min.x, 0.012, 0.07),
                copper,
                None,
            );
            let label = if i == 0 {
                "START · Raven's scramble".into()
            } else if i == FINISH {
                "FINISH · Raven's crown".into()
            } else if checkpoint {
                format!("CHECKPOINT {} · {}", i / CHECKPOINT, NAMES[i / SECTION])
            } else if matches!(i, 24 | 56 | 80) {
                format!("{i} · DROP ↓ aim for the orange edge")
            } else {
                format!(
                    "{i} · {}",
                    match step.kind {
                        Kind::Stone => "Stone",
                        Kind::Plank => "Plank",
                        Kind::Beam => "Beam",
                        Kind::Ledge => "Ledge",
                        Kind::Ridge => "Ridge",
                        Kind::Stair => "Step",
                        Kind::Terrace => "Rest",
                    }
                )
            };
            self.labels.push((label, p.eye() - Vec3::Y));
            if i == 0 || i == FINISH {
                let pole = Vec3::new(p.min.x - 0.3, p.max.y, p.min.z);
                self.block(pole, pole + Vec3::new(0.1, 3.0, 0.1), copper, None);
                self.block(
                    pole + Vec3::Y * 2.0,
                    pole + Vec3::new(1.0, 2.9, 0.06),
                    [0.75, 0.23, 0.20, 1.0],
                    None,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_landings_have_standing_room_in_the_rendered_world() {
        use crate::ui::farm::{
            layout_tests::{scene, snapshot},
            three_d::{interior::Plan, world::World},
        };
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.as_ref().unwrap();
        for (i, step) in steps().iter().enumerate() {
            assert!(
                interior.can_stand(step.platform.eye()),
                "landing {i} has no standing room"
            );
        }
    }

    #[test]
    fn guided_route_has_variety_and_stays_inside_the_jump_envelope() {
        let route = steps();
        assert_eq!(route.len(), FINISH + 1);
        assert!(route[0].platform.eye().xz().distance(Vec2::from(GUIDES[0])) < 0.001);
        assert!(
            route[FINISH]
                .platform
                .eye()
                .xz()
                .distance(Vec2::from(GUIDES[12]))
                < 0.001
        );
        let mut gaps = Vec::new();
        let mut drops = 0;
        for pair in route.windows(2) {
            assert_ne!(pair[0].kind, pair[1].kind);
            let a = pair[0].platform.eye();
            let b = pair[1].platform.eye();
            let rise = b.y - a.y;
            let distance = a.xz().distance(b.xz());
            let flight = (5.8 + (5.8_f32.powi(2) - 2.0 * 15.0 * rise).sqrt()) / 15.0;
            assert!(
                distance < 7.0 * flight - 0.25,
                "jump exceeds arc: {a:?} → {b:?}"
            );
            if rise < 0.0 {
                drops += 1;
            }
            gaps.push(distance);
        }
        assert!(drops >= 3);
        assert!(
            gaps.iter().copied().fold(f32::NEG_INFINITY, f32::max)
                - gaps.iter().copied().fold(f32::INFINITY, f32::min)
                > 1.2
        );
        assert!(route[FINISH].platform.max.y > LEVEL_HEIGHT + 18.0);
    }
    use glam::Vec3Swizzles;
}
