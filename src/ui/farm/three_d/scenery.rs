//! Faceted rock formations and working mine chambers.
use super::world::World;
use glam::Vec3;

impl World {
    pub(super) fn rock_last(&mut self) {
        if let Some(block) = self.blocks.last_mut() {
            block.rock = true;
        }
    }

    pub(super) fn boulder(&mut self, at: Vec3, size: Vec3, color: [f32; 4]) {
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
        // Braced timber frames distinguish the worked cavern from untouched rock.
        for x in [-2.9, 2.9] {
            for z in [-3.35, 3.35] {
                let at = center + Vec3::new(x, 0.0, z);
                self.block(
                    at,
                    at + Vec3::new(0.22, 2.9, 0.24),
                    [0.46, 0.29, 0.16, 1.0],
                    None,
                );
                self.block(
                    at + Vec3::Y * 0.2 - Vec3::splat(0.025),
                    at + Vec3::new(0.245, 0.38, 0.265),
                    [0.26, 0.29, 0.31, 1.0],
                    None,
                );
            }
            self.block(
                center + Vec3::new(x - 0.06, 2.85, -3.4),
                center + Vec3::new(x + 0.28, 3.12, 3.65),
                [0.54, 0.35, 0.18, 1.0],
                None,
            );
        }
        for x in [-2.6, 2.6] {
            self.torch(center + Vec3::new(x, 1.65, -3.45));
        }
        self.torch(center + Vec3::new(-sign * 3.4, 1.7, 3.45));

        // An ore railway hugs the back of the chamber, outside the worker slots.
        for z in [3.25, 4.05] {
            self.block(
                center + Vec3::new(-3.0, 0.015, z),
                center + Vec3::new(3.0, 0.04, z + 0.07),
                [0.42, 0.47, 0.49, 1.0],
                None,
            );
        }
        for i in 0..10 {
            let x = -3.0 + i as f32 * 0.62;
            self.block(
                center + Vec3::new(x, 0.0, 3.1),
                center + Vec3::new(x + 0.16, 0.025, 4.25),
                [0.43, 0.27, 0.14, 1.0],
                None,
            );
        }
        self.file_cart(center + Vec3::new(-0.65, 0.0, 3.15));
        self.crate_at(
            center + Vec3::new(-sign * 3.3, 0.0, -3.5),
            Vec3::new(0.8, 0.65, 0.8),
        );
        for i in 0..4 {
            self.boulder(
                center + Vec3::new(-1.8 + i as f32 * 0.9, 0.0, -4.4),
                Vec3::new(0.5, 0.25 + (i % 2) as f32 * 0.15, 0.45),
                [0.49, 0.47, 0.42, 1.0],
            );
        }
    }

    pub(super) fn file_cart(&mut self, cart: Vec3) {
        // Four iron wheels, an open-sided timber cart and bright ore cargo.
        for x in [0.12, 1.0] {
            for z in [0.0, 1.03] {
                self.boulder(
                    cart + Vec3::new(x, 0.08, z),
                    Vec3::new(0.28, 0.32, 0.12),
                    [0.21, 0.25, 0.28, 1.0],
                );
            }
        }
        self.block(
            cart + Vec3::new(0.0, 0.3, 0.08),
            cart + Vec3::new(1.4, 0.43, 1.08),
            [0.49, 0.31, 0.17, 1.0],
            None,
        );
        for z in [0.08, 0.97] {
            self.block(
                cart + Vec3::new(0.0, 0.42, z),
                cart + Vec3::new(1.4, 0.85, z + 0.11),
                [0.58, 0.37, 0.18, 1.0],
                None,
            );
        }
        for x in [0.0, 1.28] {
            self.block(
                cart + Vec3::new(x, 0.42, 0.08),
                cart + Vec3::new(x + 0.12, 0.85, 1.08),
                [0.42, 0.27, 0.15, 1.0],
                None,
            );
        }
        for i in 0..6 {
            self.boulder(
                cart + Vec3::new(
                    0.15 + (i % 3) as f32 * 0.35,
                    0.48,
                    0.25 + (i / 3) as f32 * 0.35,
                ),
                Vec3::new(0.34, 0.5, 0.34),
                if i % 2 == 0 {
                    [0.94, 0.72, 0.25, 1.0]
                } else {
                    [0.73, 0.49, 0.13, 1.0]
                },
            );
        }

        for x in [0.3, 0.9] {
            self.block(
                cart + Vec3::new(x, 0.65, 0.7),
                cart + Vec3::new(x + 0.08, 1.45, 0.78),
                [0.48, 0.30, 0.14, 1.0],
                None,
            );
            self.block(
                cart + Vec3::new(x - 0.2, 1.36, 0.64),
                cart + Vec3::new(x + 0.3, 1.48, 0.84),
                [0.58, 0.65, 0.67, 1.0],
                None,
            );
        }
    }
}
