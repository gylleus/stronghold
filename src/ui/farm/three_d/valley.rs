//! A distant lake and wooded basin give the cliff courses a visible sense of height.
use glam::Vec3;

use super::world::World;

impl World {
    pub(super) fn valley(&mut self) {
        let first = self.blocks.len();
        // A hollow mountain skin under the courtyard, without a lid across the hatch.
        self.block(
            Vec3::new(-44.0, -61.0, -40.0),
            Vec3::new(46.0, 4.56, 58.0),
            [0.37, 0.42, 0.40, 1.0],
            None,
        );
        let mountain = self.blocks.last_mut().unwrap();
        mountain.rock = true;
        mountain.faceted = true;
        mountain.taper = Some([21.0 / 45.0, 25.0 / 49.0]);
        mountain.shell = true;

        // Broad, cheap terrain tiles form an uneven shoreline around a long blue lake.
        self.block(
            Vec3::new(-145.0, -66.0, -140.0),
            Vec3::new(290.0, -62.0, 235.0),
            [0.19, 0.32, 0.24, 1.0],
            None,
        );
        self.block(
            Vec3::new(34.0, -61.5, -25.0),
            Vec3::new(194.0, -60.8, 126.0),
            [0.12, 0.44, 0.58, 1.0],
            None,
        );
        self.blocks.last_mut().unwrap().water = true;
        // Thin pale streaks suggest reflected sky, without textures or transparency.
        for i in 0..24 {
            let x = 45.0 + (i * 37 % 137) as f32;
            let z = -18.0 + (i * 23 % 136) as f32;
            self.block(
                Vec3::new(x, -60.79, z),
                Vec3::new(x + 2.0 + (i % 4) as f32, -60.77, z + 0.13),
                [0.38, 0.62, 0.68, 1.0],
                None,
            );
        }
        for i in 0..40 {
            let angle = i as f32 * std::f32::consts::TAU / 40.0;
            let center = Vec3::new(
                112.0 + angle.cos() * (83.0 + (i % 3) as f32 * 4.0),
                -61.0,
                49.0 + angle.sin() * (82.0 + (i % 4) as f32 * 3.0),
            );
            let h = 3.0 + (i * 7 % 9) as f32;
            self.block(
                center - Vec3::new(15.0, 1.0, 15.0),
                center + Vec3::new(15.0, h, 15.0),
                [0.30 + (i % 3) as f32 * 0.025, 0.43, 0.29, 1.0],
                None,
            );
            let hill = self.blocks.last_mut().unwrap();
            hill.rock = true;
            hill.faceted = true;
            hill.taper = Some([0.65, 0.65]);
            self.outdoor_tree(center + Vec3::Y * h, i);
        }
        // Carry the existing horizon peaks down to the same valley floor.
        for (x, z, width) in [
            (-35.0, -24.0, 17.0),
            (23.0, -24.0, 17.0),
            (-38.0, 6.0, 17.0),
            (185.0, 14.0, 18.0),
            (-28.0, 87.0, 21.0),
            (13.0, 92.0, 24.0),
        ] {
            self.block(
                Vec3::new(x - 12.0, -61.0, z - 12.0),
                Vec3::new(x + width + 12.0, 4.6, z + width + 12.0),
                [0.42, 0.49, 0.48, 1.0],
                None,
            );
            let base = self.blocks.last_mut().unwrap();
            base.rock = true;
            base.faceted = true;
            base.taper = Some([width / (width + 24.0); 2]);
        }
        // A buttress anchors Skyhammer's central spire down in the basin.
        self.block(
            Vec3::new(-10.0, -61.0, 35.0),
            Vec3::new(12.0, 4.0, 56.0),
            [0.40, 0.46, 0.46, 1.0],
            None,
        );
        let buttress = self.blocks.last_mut().unwrap();
        buttress.rock = true;
        buttress.faceted = true;
        buttress.taper = Some([0.64, 0.67]);
        // Visual background has no collision, picking targets or indoor rendering cost.
        for block in &mut self.blocks[first..] {
            block.scenery = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::farm::{
        layout_tests::{scene, snapshot},
        three_d::interior::Plan,
    };

    #[test]
    fn mountain_skin_leaves_hold_sightlines_and_hatch_open() {
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        assert!(
            world
                .blocks
                .iter()
                .any(|block| block.scenery && block.shell)
        );
        assert!(world.unobstructed(Vec3::new(1.0, 1.55, 1.0), Vec3::new(1.0, 1.55, 2.0)));
        assert!(world.unobstructed(Vec3::new(1.0, 2.0, -3.0), Vec3::new(1.0, 6.35, -3.0)));
    }
}
