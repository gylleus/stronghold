//! Hand-built furnishings keep the passage clear and give each chamber a purpose.
use super::world::World;
use glam::Vec3;

const BRONZE: [f32; 4] = [0.72, 0.49, 0.22, 1.0];
const IRON: [f32; 4] = [0.23, 0.28, 0.31, 1.0];
const WOOD: [f32; 4] = [0.48, 0.29, 0.15, 1.0];

impl World {
    fn piece(&mut self, at: Vec3, offset: Vec3, size: Vec3, color: [f32; 4]) {
        self.block(at + offset, at + offset + size, color, None);
    }

    /// Base is at the sconce bracket; all flame geometry stays above head height.
    pub(super) fn torch(&mut self, at: Vec3) {
        self.torches.push(at + Vec3::Y * 0.7);
        self.piece(
            at,
            Vec3::new(-0.12, -0.12, -0.12),
            Vec3::new(0.24, 0.16, 0.24),
            IRON,
        );
        self.piece(
            at,
            Vec3::new(-0.045, 0.0, -0.045),
            Vec3::new(0.09, 0.48, 0.09),
            WOOD,
        );
        self.piece(
            at,
            Vec3::new(-0.12, 0.36, -0.12),
            Vec3::new(0.24, 0.14, 0.24),
            BRONZE,
        );
        self.boulder(
            at + Vec3::new(-0.13, 0.48, -0.13),
            Vec3::new(0.26, 0.43, 0.26),
            [1.0, 0.39, 0.06, 1.0],
        );
        self.emissive_last();
        self.boulder(
            at + Vec3::new(-0.065, 0.5, -0.15),
            Vec3::new(0.13, 0.3, 0.3),
            [1.0, 0.86, 0.32, 1.0],
        );
        self.emissive_last();
    }

    /// A hanging cloth with a gold border and a simple geometric clan rune.
    fn banner(&mut self, at: Vec3, along_x: bool, color: [f32; 4]) {
        let map = |v: Vec3| if along_x { v } else { Vec3::new(v.z, v.y, v.x) };
        for (offset, size, tint) in [
            (
                Vec3::new(-0.52, 1.0, 0.0),
                Vec3::new(1.04, 1.5, 0.035),
                color,
            ),
            (
                Vec3::new(-0.63, 2.51, -0.035),
                Vec3::new(1.26, 0.07, 0.1),
                BRONZE,
            ),
            (
                Vec3::new(-0.5, 1.0, 0.04),
                Vec3::new(0.055, 1.5, 0.02),
                BRONZE,
            ),
            (
                Vec3::new(0.445, 1.0, 0.04),
                Vec3::new(0.055, 1.5, 0.02),
                BRONZE,
            ),
            (
                Vec3::new(-0.45, 1.0, 0.04),
                Vec3::new(0.9, 0.07, 0.02),
                BRONZE,
            ),
            (
                Vec3::new(-0.06, 1.4, 0.06),
                Vec3::new(0.12, 0.76, 0.025),
                BRONZE,
            ),
            (
                Vec3::new(-0.28, 1.95, 0.06),
                Vec3::new(0.56, 0.12, 0.025),
                BRONZE,
            ),
            (
                Vec3::new(-0.21, 1.6, 0.06),
                Vec3::new(0.42, 0.09, 0.025),
                BRONZE,
            ),
        ] {
            self.piece(at, map(offset), map(size), tint);
        }
    }

    pub(super) fn passage_decor(&mut self, y: f32, level: usize) {
        let cloth = if level == 0 {
            [0.63, 0.16, 0.20, 1.0]
        } else {
            [0.16, 0.44, 0.49, 1.0]
        };
        for z in [1.0, 7.0, 15.0, 21.0, 28.0] {
            for x in [-1.76, 3.55] {
                let at = Vec3::new(x, y, z);
                self.piece(at, Vec3::ZERO, Vec3::new(0.22, 3.2, 0.28), WOOD);
                for height in [0.12, 2.6] {
                    self.piece(
                        at,
                        Vec3::new(-0.04, height, -0.04),
                        Vec3::new(0.3, 0.14, 0.36),
                        BRONZE,
                    );
                }
                self.torch(at + Vec3::new(0.08, 1.75, 0.5));
            }
            self.piece(
                Vec3::new(-1.8, y + 3.05, z),
                Vec3::ZERO,
                Vec3::new(5.6, 0.3, 0.32),
                WOOD,
            );
        }
        for z in [3.5, 12.0, 18.0, 25.5] {
            self.banner(Vec3::new(-1.94, y, z), false, cloth);
            // Keep the ornate face toward the hallway on the opposite wall too.
            self.banner(Vec3::new(3.82, y, z), false, cloth);
        }
        // A shallow central runner and brass edge inlay do not impede footsteps.
        for (x, width, color) in [
            (0.0, 2.0, cloth),
            (-0.06, 0.05, BRONZE),
            (2.01, 0.05, BRONZE),
        ] {
            self.piece(
                Vec3::new(x, y, 2.0),
                Vec3::ZERO,
                Vec3::new(width, 0.005, 25.0),
                color,
            );
        }
        if level > 0 {
            for z in [4.0, 12.0, 18.0, 26.0] {
                self.piece(
                    Vec3::new(3.55, y + 0.3, z),
                    Vec3::ZERO,
                    Vec3::new(0.12, 0.12, 2.0),
                    IRON,
                );
            }
        }
    }

    pub(super) fn crate_at(&mut self, at: Vec3, size: Vec3) {
        self.piece(at, Vec3::ZERO, size, WOOD);
        for x in [0.03, size.x - 0.11] {
            self.piece(
                at,
                Vec3::new(x, 0.0, -0.025),
                Vec3::new(0.08, size.y, size.z + 0.05),
                BRONZE,
            );
        }
        for h in [0.05, size.y - 0.13] {
            self.piece(
                at,
                Vec3::new(-0.025, h, -0.03),
                Vec3::new(size.x + 0.05, 0.08, size.z + 0.06),
                [0.32, 0.19, 0.11, 1.0],
            );
        }
    }

    pub(super) fn court_decor(&mut self, center: Vec3, slot: usize) {
        let cloth = if slot == 2 {
            [0.15, 0.35, 0.56, 1.0]
        } else {
            [0.64, 0.15, 0.2, 1.0]
        };
        for x in [-3.0, 0.0, 3.0] {
            self.banner(center + Vec3::new(x, 0.0, -4.93), true, cloth);
        }
        for x in [-3.6, 3.6] {
            self.torch(center + Vec3::new(x, 1.7, -4.2));
            // Carved pale-stone pillars with bronze capital bands.
            self.piece(
                center,
                Vec3::new(x - 0.2, 0.0, -4.7),
                Vec3::new(0.4, 3.3, 0.4),
                [0.68, 0.61, 0.46, 1.0],
            );
            for h in [0.0, 2.9] {
                self.piece(
                    center,
                    Vec3::new(x - 0.3, h, -4.8),
                    Vec3::new(0.6, 0.18, 0.6),
                    BRONZE,
                );
            }
        }
        if slot == 2 {
            // Archive shelves against the back wall, filled with coloured volumes.
            for x in [-2.8, 1.2] {
                for h in [0.1, 0.8, 1.5] {
                    self.piece(center, Vec3::new(x, h, 3.8), Vec3::new(1.6, 0.1, 0.7), WOOD);
                    for book in 0..6 {
                        let color = [
                            [0.55, 0.19, 0.16, 1.0],
                            [0.19, 0.43, 0.38, 1.0],
                            [0.61, 0.45, 0.22, 1.0],
                        ][book % 3];
                        self.piece(
                            center,
                            Vec3::new(x + 0.08 + book as f32 * 0.24, h + 0.1, 3.95),
                            Vec3::new(0.18, 0.4 + (book % 2) as f32 * 0.12, 0.43),
                            color,
                        );
                    }
                }
            }
        } else if slot == 3 {
            for (x, z) in [(-3.2, 3.5), (-1.8, 3.5), (2.4, 3.5), (2.4, 2.2)] {
                self.crate_at(center + Vec3::new(x, 0.0, z), Vec3::new(1.0, 0.85, 1.0));
            }
        } else {
            for x in [-2.4, 1.1] {
                self.piece(
                    center,
                    Vec3::new(x, 0.45, 3.7),
                    Vec3::new(1.3, 0.16, 0.65),
                    WOOD,
                );
                for dx in [0.1, 1.05] {
                    self.piece(
                        center,
                        Vec3::new(x + dx, 0.0, 3.8),
                        Vec3::new(0.15, 0.45, 0.4),
                        IRON,
                    );
                }
            }
        }
    }
}
