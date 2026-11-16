//! The hold's sunny courtyard and wooded mountain approach.
use super::{
    interior::{CELL, LEVEL_HEIGHT, SHAFT},
    world::{Target, World},
};
use glam::Vec3;
use std::collections::BTreeSet;

const STONE: [f32; 4] = [0.63, 0.66, 0.64, 1.0];
const TRIM: [f32; 4] = [0.78, 0.74, 0.58, 1.0];
const TIMBER: [f32; 4] = [0.47, 0.29, 0.14, 1.0];
const IRON: [f32; 4] = [0.28, 0.34, 0.36, 1.0];
const GOLD: [f32; 4] = [0.97, 0.74, 0.29, 1.0];

// The west side of the hatch, away from the gate and the eastern scramble approach.
pub(super) const TEMPLE: Vec3 = Vec3::new(-7.0, LEVEL_HEIGHT, -4.0);
pub(super) const ARCHIVE: Vec3 = Vec3::new(-14.0, LEVEL_HEIGHT, -4.0);
const RUNESTONE: Vec3 = Vec3::new(-10.5, LEVEL_HEIGHT, -4.0);
/// The graveyard's corners, in front of the archive and clear of the trees west of it.
pub(super) const GRAVEYARD: (Vec3, Vec3) = (
    Vec3::new(-16.0, LEVEL_HEIGHT, 2.0),
    Vec3::new(-10.5, LEVEL_HEIGHT, 5.0),
);

impl World {
    pub(super) fn surface_buildings(&mut self, envoy: bool) {
        for (at, temple) in [(TEMPLE, true), (ARCHIVE, false)] {
            if temple && !envoy {
                continue;
            }
            let target = if temple {
                Target::Envoy
            } else {
                Target::Ledger
            };
            let trim = if temple { TRIM } else { TIMBER };
            let mut piece = |offset: Vec3, size: Vec3, color| {
                self.block(at + offset, at + offset + size, color, Some(target.clone()));
            };
            // Open courtyard-facing portico: no wall or sill across the doorway.
            piece(Vec3::new(-2.7, 0.0, -2.0), Vec3::new(5.4, 3.0, 0.3), STONE);
            for x in [-2.7, 2.4] {
                piece(Vec3::new(x, 0.0, -2.0), Vec3::new(0.3, 3.0, 4.0), STONE);
                piece(Vec3::new(x - 0.1, 0.0, 1.5), Vec3::new(0.5, 3.0, 0.5), trim);
            }
            for tier in 0..4 {
                let inset = tier as f32 * 0.48;
                piece(
                    Vec3::new(-3.0 + inset, 3.0 + tier as f32 * 0.3, -2.3),
                    Vec3::new(6.0 - inset * 2.0, 0.3, 4.6),
                    trim,
                );
            }
            if !temple {
                for shelf in 0..3 {
                    let y = 0.4 + shelf as f32 * 0.65;
                    piece(Vec3::new(-2.2, y, -1.6), Vec3::new(4.4, 0.12, 0.55), TIMBER);
                    for book in 0..12 {
                        piece(
                            Vec3::new(-2.1 + book as f32 * 0.36, y + 0.12, -1.55),
                            Vec3::new(0.25, 0.45, 0.35),
                            if book % 2 == 0 {
                                GOLD
                            } else {
                                [0.25, 0.47, 0.61, 1.0]
                            },
                        );
                    }
                }
            }
            self.prop(
                at + Vec3::new(0.7, 0.0, 0.4),
                eframe::egui::vec2(0.9, 0.7),
                1.0,
                if temple {
                    [0.24, 0.65, 0.72, 1.0]
                } else {
                    TIMBER
                },
                target,
            );
            self.labels.push((
                if temple {
                    "ENVOY TEMPLE"
                } else {
                    "LEDGER ARCHIVE"
                }
                .into(),
                at + Vec3::new(0.0, 2.65, 2.05),
            ));
        }
        self.graveyard(GRAVEYARD.0, GRAVEYARD.1);
        if envoy {
            self.prop(
                RUNESTONE + Vec3::new(-0.35, 0.0, -0.35),
                eframe::egui::vec2(0.7, 0.7),
                1.2,
                IRON,
                Target::Envoy,
            );
            self.prop(
                RUNESTONE + Vec3::new(-0.12, 0.2, 0.35),
                eframe::egui::vec2(0.24, 0.05),
                0.65,
                [0.35, 0.85, 0.88, 1.0],
                Target::Envoy,
            );
        }
    }

    fn outdoor_box(&mut self, at: Vec3, size: Vec3, color: [f32; 4]) {
        self.block(at, at + size, color, None);
    }

    fn outdoor_rock(&mut self, at: Vec3, size: Vec3, color: [f32; 4]) {
        self.outdoor_box(at, size, color);
        let block = self.blocks.last_mut().unwrap();
        block.rock = true;
        block.faceted = true;
    }

    pub(super) fn outdoor_tree(&mut self, at: Vec3, variant: usize) {
        let height = 3.1 + (variant % 3) as f32 * 0.35;
        self.outdoor_box(at, Vec3::new(0.55, height, 0.55), TIMBER);
        // Exposed roots and branches break up the straight trunks.
        for offset in [Vec3::new(-0.3, 0.0, 0.15), Vec3::new(0.1, 0.0, -0.3)] {
            self.outdoor_rock(at + offset, Vec3::new(0.8, 0.3, 0.8), TIMBER);
        }
        if variant.is_multiple_of(3) {
            // Broad golden birch crowns alternate with the alpine evergreens.
            for (offset, size) in [
                (Vec3::new(-1.8, 2.1, -1.3), Vec3::new(3.2, 2.4, 3.0)),
                (Vec3::new(0.2, 2.8, -0.8), Vec3::new(2.5, 2.2, 2.5)),
                (Vec3::new(-0.7, 3.5, -0.5), Vec3::new(2.0, 1.7, 2.0)),
            ] {
                self.outdoor_rock(at + offset, size, [0.65, 0.69, 0.27, 1.0]);
            }
        } else {
            for tier in 0..4 {
                let width = 4.0 - tier as f32 * 0.8;
                self.outdoor_rock(
                    at + Vec3::new(-width * 0.5, 1.5 + tier as f32 * 0.95, -width * 0.5),
                    Vec3::new(width, 2.0, width),
                    [0.20 + tier as f32 * 0.025, 0.43, 0.29, 1.0],
                );
            }
        }
    }

    fn outdoor_banner(&mut self, at: Vec3) {
        self.outdoor_box(at, Vec3::new(0.12, 3.1, 0.12), TIMBER);
        self.outdoor_box(at + Vec3::new(-0.08, 2.95, -0.08), Vec3::splat(0.28), GOLD);
        self.outdoor_box(
            at + Vec3::new(-0.65, 2.7, 0.0),
            Vec3::new(1.4, 0.12, 0.12),
            GOLD,
        );
        let cloth = at + Vec3::new(-0.55, 1.1, 0.12);
        self.outdoor_box(cloth, Vec3::new(1.2, 1.55, 0.05), [0.18, 0.49, 0.61, 1.0]);
        for x in [0.0, 1.1] {
            self.outdoor_box(cloth + Vec3::X * x, Vec3::new(0.1, 1.55, 0.07), GOLD);
        }
        // A gold hammer is legible from the ladder landing.
        self.outdoor_box(
            cloth + Vec3::new(0.53, 0.3, 0.06),
            Vec3::new(0.14, 0.8, 0.04),
            GOLD,
        );
        self.outdoor_box(
            cloth + Vec3::new(0.25, 0.9, 0.06),
            Vec3::new(0.7, 0.25, 0.04),
            GOLD,
        );
    }

    fn outdoor_gateway(&mut self, y: f32) {
        for x in [-5.0, 4.0] {
            let base = Vec3::new(x, y, 3.1);
            self.outdoor_box(base, Vec3::new(3.0, 0.35, 2.8), TRIM);
            self.outdoor_box(
                base + Vec3::new(0.2, 0.35, 0.2),
                Vec3::new(2.6, 4.5, 2.4),
                STONE,
            );
            for height in [1.0, 3.6, 4.7] {
                self.outdoor_box(base + Vec3::Y * height, Vec3::new(3.0, 0.22, 2.8), TRIM);
            }
            for corner in [
                Vec3::ZERO,
                Vec3::X * 2.3,
                Vec3::Z * 2.1,
                Vec3::new(2.3, 0.0, 2.1),
            ] {
                self.outdoor_box(
                    base + corner + Vec3::Y * 4.9,
                    Vec3::new(0.7, 0.75, 0.7),
                    STONE,
                );
            }
            // Recessed dark embrasures and relief trim on the courtyard face.
            self.outdoor_box(
                base + Vec3::new(1.1, 2.3, -0.02),
                Vec3::new(0.8, 0.9, 0.22),
                IRON,
            );
            self.outdoor_box(
                base + Vec3::new(0.9, 3.1, -0.08),
                Vec3::new(1.2, 0.15, 0.3),
                TRIM,
            );
        }
        self.outdoor_box(
            Vec3::new(-2.0, y + 4.15, 3.3),
            Vec3::new(6.0, 0.75, 2.4),
            STONE,
        );
        self.outdoor_box(
            Vec3::new(-2.0, y + 4.1, 3.2),
            Vec3::new(6.0, 0.16, 2.6),
            TRIM,
        );
        self.outdoor_banner(Vec3::new(-2.65, y, 2.8));
        self.outdoor_banner(Vec3::new(4.5, y, 2.8));
        self.labels
            .push(("THE STRONGHOLD".into(), Vec3::new(1.0, y + 4.55, 3.1)));
    }

    fn outdoor_cart(&mut self, at: Vec3) {
        self.outdoor_box(at + Vec3::Y * 0.45, Vec3::new(1.6, 0.2, 2.2), TIMBER);
        for x in [-0.15, 1.55] {
            for z in [0.3, 1.6] {
                self.outdoor_rock(at + Vec3::new(x, 0.0, z), Vec3::new(0.2, 0.7, 0.7), IRON);
            }
        }
        for x in [0.0, 1.45] {
            for row in 0..3 {
                self.outdoor_box(
                    at + Vec3::new(x, 0.68 + row as f32 * 0.2, 0.0),
                    Vec3::new(0.15, 0.16, 2.2),
                    TIMBER,
                );
            }
        }
        for z in [0.0, 2.05] {
            self.outdoor_box(
                at + Vec3::new(0.0, 0.65, z),
                Vec3::new(1.6, 0.65, 0.15),
                TIMBER,
            );
        }
        for x in [0.2, 1.2] {
            self.outdoor_box(
                at + Vec3::new(x, 0.5, -1.6),
                Vec3::new(0.15, 0.15, 1.6),
                TIMBER,
            );
        }
        for i in 0..3 {
            self.outdoor_rock(
                at + Vec3::new(0.2 + (i % 2) as f32 * 0.6, 0.8, 0.3 + i as f32 * 0.45),
                Vec3::new(0.65, 0.65, 0.6),
                [0.63, 0.55, 0.36, 1.0],
            );
        }
    }

    fn outdoor_flowers(&mut self, at: Vec3, variant: usize) {
        let petals = [
            [0.94, 0.62, 0.19, 1.0],
            [0.73, 0.43, 0.79, 1.0],
            [0.96, 0.85, 0.63, 1.0],
        ];
        for i in 0..3 {
            let stem = at + Vec3::new(i as f32 * 0.22, 0.0, (i % 2) as f32 * 0.25);
            let height = 0.25 + (i % 2) as f32 * 0.18;
            self.outdoor_box(
                stem,
                Vec3::new(0.045, height, 0.045),
                [0.30, 0.52, 0.21, 1.0],
            );
            self.outdoor_rock(
                stem + Vec3::new(-0.08, height, -0.08),
                Vec3::new(0.22, 0.12, 0.22),
                petals[variant % petals.len()],
            );
        }
    }

    pub(super) fn surface(&mut self) -> BTreeSet<(i32, i32)> {
        let mut cells = BTreeSet::new();
        let y = LEVEL_HEIGHT;
        for x in -10i32..=10 {
            for z in -8i32..=16 {
                cells.insert((x, z));
                if (x, z) == SHAFT {
                    continue;
                }
                let a = Vec3::new(x as f32 * CELL, y, z as f32 * CELL);
                let path = x == 0 || (z == 0 && (-3..=3).contains(&x));
                let variation = ((x * 13 + z * 7).rem_euclid(7)) as f32 * 0.008;
                self.outdoor_box(
                    a - Vec3::Y * 0.24,
                    Vec3::new(CELL, 0.24, CELL),
                    if path {
                        [0.64 + variation, 0.57 + variation, 0.40, 1.0]
                    } else {
                        [0.36 + variation, 0.53 + variation, 0.26, 1.0]
                    },
                );
                self.rock_last();
            }
        }
        // Preserve the hatch and the ladder's unobstructed landing exactly.
        for x in [-0.18, 2.0] {
            self.outdoor_box(Vec3::new(x, y, -4.0), Vec3::new(0.18, 0.35, 2.0), TRIM);
        }
        self.outdoor_box(Vec3::new(0.0, y, -4.18), Vec3::new(2.0, 2.8, 0.18), STONE);
        self.labels.push((
            "SURFACE · E to enter the hold".into(),
            Vec3::new(1.0, y + 2.4, -3.8),
        ));
        self.outdoor_gateway(y);

        // Flagstones and low edging guide the eye from the gate into the meadow.
        for z in 7..30 {
            if z % 2 == 0 {
                self.outdoor_box(
                    Vec3::new(0.18, y + 0.002, z as f32),
                    Vec3::new(1.64, 0.015, 0.68),
                    [0.74, 0.70, 0.55, 1.0],
                );
            }
            if z % 3 == 0 {
                for x in [-0.45, 2.3] {
                    self.outdoor_rock(Vec3::new(x, y, z as f32), Vec3::new(0.25, 0.18, 0.5), TRIM);
                }
            }
        }
        for (i, (x, z)) in [
            (-18.0, 5.0),
            (12.0, 7.0),
            (-8.0, 18.0),
            (15.0, 23.0),
            (-16.0, 28.0),
            (8.0, -10.0),
            (-18.0, -11.0),
            (7.0, 28.0),
            (-4.5, 30.0),
        ]
        .into_iter()
        .enumerate()
        {
            self.outdoor_tree(Vec3::new(x, y, z), i);
        }
        for i in 0..30 {
            let side = if i % 2 == 0 { -1.0 } else { 1.0 };
            let x = 1.0 + side * (3.6 + (i % 3) as f32 * 2.8);
            let z = 8.0 + (i / 2) as f32 * 1.45;
            self.outdoor_flowers(Vec3::new(x, y, z), i);
            if i % 4 == 0 {
                self.outdoor_rock(
                    Vec3::new(x + side, y, z + 0.8),
                    Vec3::new(1.0, 0.6, 1.1),
                    [0.31, 0.49, 0.24, 1.0],
                );
            }
        }
        self.outdoor_cart(Vec3::new(6.5, y, 12.0));
        // A timber resting bench and stacked supplies make this a working entrance.
        for x in [-6.8, -4.4] {
            self.outdoor_box(Vec3::new(x, y, 11.0), Vec3::new(0.25, 0.65, 0.9), TIMBER);
        }
        self.outdoor_box(
            Vec3::new(-7.0, y + 0.65, 10.9),
            Vec3::new(3.0, 0.18, 1.1),
            TIMBER,
        );
        self.outdoor_box(
            Vec3::new(-7.0, y + 1.05, 11.8),
            Vec3::new(3.0, 0.42, 0.15),
            TIMBER,
        );
        for i in 0..4 {
            let at = Vec3::new(9.5 + (i % 2) as f32 * 0.85, y, 13.0 + (i / 2) as f32 * 0.85);
            self.outdoor_box(at, Vec3::new(0.8, 0.75, 0.8), TIMBER);
            for h in [0.12, 0.58] {
                self.outdoor_box(
                    at + Vec3::new(-0.02, h, -0.02),
                    Vec3::new(0.84, 0.07, 0.84),
                    IRON,
                );
            }
        }
        // Layered distant ridges frame the valley, leaving the courtyard open.
        for (x, z, h, width) in [
            (-35.0, -24.0, 20.0, 17.0),
            (23.0, -24.0, 24.0, 17.0),
            (-38.0, 6.0, 18.0, 17.0),
            (185.0, 14.0, 18.0, 18.0),
            (-28.0, 87.0, 16.0, 21.0),
            (13.0, 92.0, 20.0, 24.0),
        ] {
            let at = Vec3::new(x, y - 0.2, z);
            self.outdoor_rock(at, Vec3::new(width, h, width), [0.48, 0.55, 0.59, 1.0]);
            self.blocks.last_mut().unwrap().peak = true;
            self.outdoor_rock(
                at + Vec3::new(width * 0.32, h * 0.60, width * 0.32),
                Vec3::new(width * 0.36, h * 0.40, width * 0.36),
                [0.86, 0.89, 0.88, 1.0],
            );
            self.blocks.last_mut().unwrap().peak = true;
        }
        cells
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::farm::{
        layout_tests::{scene, snapshot},
        three_d::interior::{EYE_HEIGHT, Plan},
    };

    #[test]
    fn decorations_leave_the_gate_and_surface_path_walkable_both_directions() {
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.unwrap();
        let landing = Vec3::new(1.0, LEVEL_HEIGHT + EYE_HEIGHT, -0.6);
        let mut eye = landing;
        for _ in 0..124 {
            eye = interior.move_by(eye, Vec3::Z * 0.25);
        }
        assert!(eye.z > 30.0, "gate and meadow path must stay open: {eye:?}");
        for _ in 0..124 {
            eye = interior.move_by(eye, -Vec3::Z * 0.25);
        }
        assert!(eye.distance(landing) < 0.01);
        assert!(interior.climb(eye, true).is_some());
    }
}

#[cfg(test)]
mod building_tests {
    use super::*;
    use crate::{
        model::{NodeKind, NodeState},
        ui::farm::{
            layout_tests::{node, scene, snapshot},
            three_d::{
                camera::Camera,
                interior::{EYE_HEIGHT, Plan},
            },
        },
    };
    use eframe::egui::{Rect, pos2, vec2};

    #[test]
    fn surface_residents_are_walkable_focusable_and_clear_of_courses() {
        let mut clan = snapshot();
        clan.nodes
            .push(node("envoy", NodeKind::Envoy, None, NodeState::NeedsInput));
        clan.nodes.push(node(
            "librarian",
            NodeKind::Lorekeeper,
            None,
            NodeState::Idle,
        ));
        let scene = scene(&clan);
        let world = World::inside(&scene, &mut Plan::default(), 0);
        let interior = world.interior.as_ref().unwrap();
        for (name, center) in [("envoy", TEMPLE), ("librarian", ARCHIVE)] {
            let at = interior.positions[&crate::model::NodeId(name.into())];
            assert_eq!(at.y, LEVEL_HEIGHT);
            assert!(interior.can_stand(at + Vec3::Y * EYE_HEIGHT));
            assert!(interior.focus(at).is_some());
            assert!(!super::super::parkour::in_mountain(at));
            let outside = center + Vec3::new(0.0, EYE_HEIGHT, 4.0);
            assert!(interior.can_stand(outside));
            let inside = interior.move_by(outside, -Vec3::Z * 4.0);
            assert!(
                (inside.z - center.z).abs() < 0.01,
                "open doorway: {inside:?}"
            );
            // Direct courtyard route from the hatch to each open portico.
            let landing = Vec3::new(1.0, LEVEL_HEIGHT + EYE_HEIGHT, -0.6);
            let approach = interior.move_by(landing, Vec3::X * (center.x - 1.0));
            assert!((approach.x - center.x).abs() < 0.01);
        }
        for course in [
            super::super::parkour::Course::Skyhammer,
            super::super::parkour::Course::Scramble,
        ] {
            assert!(interior.can_stand(course.platform(0).eye()));
        }
    }

    #[test]
    fn the_graveyard_stands_clear_of_the_buildings_and_picks() {
        let scene = scene(&snapshot());
        let world = World::inside(&scene, &mut Plan::default(), 0);
        let (a, b) = GRAVEYARD;
        assert!(ARCHIVE.z + 2.3 < a.z, "in front of the archive");
        assert!(b.x < TEMPLE.x - 3.0 && a.x > -20.0);
        let camera = Camera {
            position: [-9.0, 6.35, 9.0],
            look_yaw: 0.0,
            look_pitch: -0.12,
            ..Default::default()
        };
        for size in [vec2(320.0, 240.0), vec2(1280.0, 800.0)] {
            let rect = Rect::from_min_size(pos2(17.0, 31.0), size);
            let stone = Vec3::new(b.x - 0.6, LEVEL_HEIGHT + 0.3, (a.z + b.z) / 2.0);
            let at = camera.project(stone, rect).unwrap();
            assert!(rect.contains(at));
            assert_eq!(
                world.hit(&scene, &camera, camera.ray(at, rect)),
                Some(Target::Graveyard)
            );
        }
    }

    #[test]
    fn both_surface_facades_project_and_pick_at_small_and_large_sizes() {
        let mut clan = snapshot();
        clan.nodes
            .push(node("envoy", NodeKind::Envoy, None, NodeState::NeedsInput));
        clan.nodes.push(node(
            "librarian",
            NodeKind::Lorekeeper,
            None,
            NodeState::Idle,
        ));
        let scene = scene(&clan);
        let world = World::inside(&scene, &mut Plan::default(), 0);
        let camera = Camera {
            position: [-9.0, 6.35, 9.0],
            look_yaw: 0.0,
            look_pitch: -0.12,
            ..Default::default()
        };
        let stone = world
            .blocks
            .iter()
            .find(|b| {
                b.min.y == LEVEL_HEIGHT
                    && b.max.y == LEVEL_HEIGHT + 1.2
                    && b.min.x < RUNESTONE.x
                    && b.max.x > RUNESTONE.x
            })
            .expect("freestanding runestone");
        assert!(ARCHIVE.x + 3.0 < stone.min.x);
        assert!(stone.max.x < TEMPLE.x - 3.0);
        for size in [vec2(320.0, 240.0), vec2(480.0, 360.0), vec2(1280.0, 800.0)] {
            let rect = Rect::from_min_size(pos2(17.0, 31.0), size);
            let rune = camera
                .project(RUNESTONE + Vec3::new(0.0, 0.6, 0.4), rect)
                .unwrap();
            assert!(rect.contains(rune));
            assert_eq!(
                world.hit(&scene, &camera, camera.ray(rune, rect)),
                Some(Target::Envoy)
            );
            for (center, target) in [(TEMPLE, Target::Envoy), (ARCHIVE, Target::Ledger)] {
                for x in [-3.0, 3.0] {
                    for y in [0.0, 4.2] {
                        assert!(rect.contains(
                            camera.project(center + Vec3::new(x, y, 0.0), rect).unwrap()
                        ));
                    }
                }
                let facade = center + Vec3::new(0.0, 3.15, 2.25);
                let at = camera.project(facade, rect).unwrap();
                assert_eq!(
                    world.hit(&scene, &camera, camera.ray(at, rect)),
                    Some(target)
                );
            }
        }
    }
}
