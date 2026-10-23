//! Surface terrain and the rock/ore work chambers, using the same collidable solids.
use super::{
    interior::{CELL, LEVEL_HEIGHT, SHAFT},
    world::World,
};
use glam::Vec3;
use std::collections::BTreeSet;

impl World {
    pub(super) fn rock_last(&mut self) {
        if let Some(block) = self.blocks.last_mut() {
            block.rock = true;
        }
    }

    fn boulder(&mut self, at: Vec3, size: Vec3, color: [f32; 4]) {
        self.block(at, at + size, color, None);
        let block = self.blocks.last_mut().unwrap();
        block.rock = true;
        block.faceted = true;
    }

    pub(super) fn cave(&mut self, center: Vec3, slot: usize) {
        let sign = if slot.is_multiple_of(2) { -1.0 } else { 1.0 };
        let far_x = center.x + sign * 4.2;
        // Sloping rock shoulders form a vaulted cavern around the clear middle.
        for (offset, size) in [
            (Vec3::new(-5.0, 2.4, -4.8), Vec3::new(2.1, 1.5, 9.6)),
            (Vec3::new(2.9, 2.55, -4.8), Vec3::new(2.1, 1.35, 9.6)),
            (Vec3::new(-3.0, 2.5, -5.0), Vec3::new(6.0, 1.4, 2.1)),
            (Vec3::new(-3.0, 2.6, 2.9), Vec3::new(6.0, 1.3, 2.1)),
        ] {
            self.boulder(center + offset, size, [0.32, 0.34, 0.37, 1.0]);
            self.blocks.last_mut().unwrap().inverted = true;
        }

        for i in 0..5 {
            let z = center.z - 4.5 + i as f32 * 1.8;
            self.boulder(
                Vec3::new(far_x - 0.6, center.y, z),
                Vec3::new(1.2, 2.4 + (i % 3) as f32 * 0.4, 1.7),
                [0.32, 0.34, 0.37, 1.0],
            );
            // Copper and crystal seams are embedded in the mining face.
            let ore_x = far_x - sign * 0.65;
            self.boulder(
                Vec3::new(ore_x - 0.15, center.y + 0.6 + (i % 2) as f32 * 0.5, z + 0.4),
                Vec3::new(0.3, 0.55, 0.65),
                if i % 2 == 0 {
                    [0.32, 0.71, 0.76, 1.0]
                } else {
                    [0.81, 0.48, 0.20, 1.0]
                },
            );
            // Jagged overhangs leave generous headroom in the walkable middle.
            self.boulder(
                Vec3::new(
                    center.x - 3.8 + i as f32 * 1.5,
                    center.y + 2.9,
                    center.z - 4.8,
                ),
                Vec3::new(1.3, 0.7, 1.2),
                [0.32, 0.33, 0.36, 1.0],
            );
        }
        // Loose stone and a timber ore crate beside the entrance to the working face.
        self.boulder(
            center + Vec3::new(sign * 2.6, 0.0, 3.5),
            Vec3::new(1.0, 0.55, 0.8),
            [0.40, 0.42, 0.44, 1.0],
        );
        self.block(
            center + Vec3::new(-0.5, 0.0, 3.5),
            center + Vec3::new(0.5, 0.65, 4.3),
            [0.48, 0.29, 0.14, 1.0],
            None,
        );
        self.boulder(
            center + Vec3::new(-0.3, 0.65, 3.7),
            Vec3::new(0.6, 0.3, 0.4),
            [0.65, 0.46, 0.26, 1.0],
        );
    }

    pub(super) fn surface(&mut self) -> BTreeSet<(i32, i32)> {
        let mut cells = BTreeSet::new();
        let y = LEVEL_HEIGHT;
        for x in -10..=10 {
            for z in -8..=16 {
                cells.insert((x, z));
                if (x, z) == SHAFT {
                    continue;
                }
                let a = Vec3::new(x as f32 * CELL, y, z as f32 * CELL);
                let path = x == 0 || (z == 0 && (-3..=3).contains(&x));
                self.block(
                    a - Vec3::Y * 0.24,
                    a + Vec3::new(CELL, 0.0, CELL),
                    if path {
                        [0.53, 0.46, 0.32, 1.0]
                    } else {
                        [0.29, 0.43, 0.20, 1.0]
                    },
                    None,
                );
                self.rock_last();
            }
        }
        // A stone hatch and timber sign make the way back underground obvious.
        for x in [-0.18, 2.0] {
            self.block(
                Vec3::new(x, y, -4.0),
                Vec3::new(x + 0.18, y + 0.35, -2.0),
                [0.47, 0.43, 0.36, 1.0],
                None,
            );
        }
        self.block(
            Vec3::new(0.0, y, -4.18),
            Vec3::new(2.0, y + 2.8, -4.0),
            [0.47, 0.43, 0.36, 1.0],
            None,
        );
        self.labels.push((
            "SURFACE · E to enter the hold".into(),
            Vec3::new(1.0, y + 2.4, -3.8),
        ));
        self.labels
            .push(("THE STRONGHOLD".into(), Vec3::new(1.0, y + 2.5, 7.0)));
        for (i, (x, z)) in [
            (-12.0, 3.0),
            (12.0, 7.0),
            (-8.0, 18.0),
            (15.0, 23.0),
            (-16.0, 28.0),
            (8.0, -10.0),
        ]
        .iter()
        .enumerate()
        {
            let at = Vec3::new(*x, y, *z);
            self.block(
                at,
                at + Vec3::new(0.5, 2.8, 0.5),
                [0.36, 0.23, 0.12, 1.0],
                None,
            );
            for tier in 0..3 {
                let width = 3.8 - tier as f32 * 0.8;
                self.boulder(
                    at + Vec3::new(-width / 2.0, 1.5 + tier as f32 * 1.1, -width / 2.0),
                    Vec3::new(width, 2.3, width),
                    [0.16, 0.30 + (i % 2) as f32 * 0.04, 0.17, 1.0],
                );
            }
        }
        for (x, z, h) in [
            (-29.0, -17.0, 15.0),
            (22.0, -20.0, 19.0),
            (-33.0, 13.0, 12.0),
            (23.0, 22.0, 13.0),
            (-8.0, 35.0, 17.0),
        ] {
            self.boulder(
                Vec3::new(x, y, z),
                Vec3::new(15.0, h, 14.0),
                [0.40, 0.44, 0.47, 1.0],
            );
        }
        cells
    }
}
