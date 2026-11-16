use eframe::egui::{Color32, ColorImage, Pos2, Rect, Vec2, pos2, vec2};
use glam::Vec3;

use super::{
    camera::{Camera, ray_box},
    gpu::Vertex,
};
use crate::{
    model::NodeId,
    ui::{
        dwarf,
        farm::{self, art::ArtSettings, layout::Scene},
    },
};

pub const CANVAS: Vec2 = vec2(1600.0, 1000.0);
const SCALE: f32 = 40.0;
const TILE: usize = 128;
pub const MAX_DWARVES: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Dwarf(NodeId),
    Ledger,
    Graveyard,
    Envoy,
    Reviews,
    Gold,
}

pub struct Block {
    pub(super) min: Vec3,
    pub(super) max: Vec3,
    color: [f32; 4],
    pub(super) rock: bool,
    pub(super) faceted: bool,
    pub(super) taper: Option<[f32; 2]>,
    pub(super) peak: bool,
    pub(super) scenery: bool,
    pub(super) shell: bool,
    pub(super) water: bool,
    pub(super) inverted: bool,
    pub(super) emissive: bool,
    target: Option<Target>,
}

pub struct World {
    pub(super) blocks: Vec<Block>,
    pub(super) torches: Vec<Vec3>,
    pub carts: std::collections::BTreeMap<farm::layout::TunnelKey, Vec3>,
    pub labels: Vec<(String, Vec3)>,
    pub interior: Option<super::interior::Interior>,
}

pub fn ground(point: Pos2) -> Vec3 {
    Vec3::new(
        (point.x - CANVAS.x * 0.5) / SCALE,
        0.13,
        (point.y - CANVAS.y * 0.5) / SCALE,
    )
}

pub fn foot(dwarf: &farm::layout::Dwarf) -> Vec3 {
    ground(dwarf.pos)
}

pub fn body_height(dwarf: &farm::layout::Dwarf) -> f32 {
    (dwarf.size / SCALE).max(1.5)
}

impl World {
    pub fn new(scene: &Scene, gold: u64) -> Self {
        let mut world = Self {
            blocks: Vec::new(),
            torches: Vec::new(),
            labels: Vec::new(),
            interior: None,
            carts: Default::default(),
        };
        world.block(
            Vec3::new(-20.5, -0.65, -12.8),
            Vec3::new(20.5, -0.05, 13.0),
            [0.18, 0.20, 0.23, 1.0],
            None,
        );
        world.floor(scene.gallery, [0.33, 0.31, 0.27, 1.0]);
        world.floor(scene.work_ladder(), [0.33, 0.31, 0.27, 1.0]);
        for access in scene.access_galleries() {
            world.floor(access, [0.33, 0.31, 0.27, 1.0]);
        }
        world.room("THE GATE", scene.landing, [0.23, 0.29, 0.24, 1.0]);
        world.room("THRONE HALL", scene.throne_hall, [0.39, 0.32, 0.23, 1.0]);
        world.room("TREASURY", scene.storage, [0.33, 0.28, 0.21, 1.0]);
        if let Some(room) = scene.audience {
            world.room("AUDIENCE", room, [0.33, 0.29, 0.24, 1.0]);
        }
        if let Some(room) = scene.comms {
            world.surface_house("ENVOY TEMPLE", room.chamber, Target::Envoy);
            world.prop(
                ground(room.receiver) - Vec3::new(0.2, 0.0, 0.2),
                vec2(0.4, 0.4),
                1.2,
                [0.35, 0.85, 0.88, 1.0],
                Target::Envoy,
            );
            let at = ground(room.chamber.left_top() + vec2(25.0, 35.0));
            world.prop(
                at,
                vec2(0.5, 0.6),
                1.5,
                [0.24, 0.65, 0.72, 1.0],
                Target::Envoy,
            );
        }
        if let Some(room) = scene.ledger {
            world.surface_house("LEDGER ARCHIVE", room, Target::Ledger);
            let at = ground(room.left_top() + vec2(28.0, 35.0));
            world.prop(
                at,
                vec2(0.7, 0.5),
                0.9,
                [0.63, 0.39, 0.20, 1.0],
                Target::Ledger,
            );
        }
        if let Some(plot) = scene.graveyard {
            world.graveyard(ground(plot.min), ground(plot.max));
        }
        for tunnel in &scene.tunnels {
            world.room(&tunnel.label, tunnel.chamber, [0.30, 0.32, 0.35, 1.0]);
        }
        let throne = ground(scene.throne_hall.center_top() + vec2(0.0, 25.0));
        world.block(
            throne - Vec3::new(0.6, 0.0, 0.25),
            throne + Vec3::new(0.6, 1.8, 0.15),
            [0.54, 0.38, 0.16, 1.0],
            None,
        );
        world.block(
            throne + Vec3::new(-0.5, 0.0, 0.15),
            throne + Vec3::new(0.5, 0.5, 0.75),
            [0.51, 0.19, 0.17, 1.0],
            None,
        );
        let treasury = ground(scene.storage.left_top() + vec2(28.0, 38.0));
        world.prop(
            treasury,
            vec2(0.8, 0.55),
            0.65,
            [0.70, 0.46, 0.16, 1.0],
            Target::Reviews,
        );
        let pile = ground(scene.throne_hall.right_bottom() + vec2(28.0, -18.0));
        world.block(
            pile - Vec3::new(0.1, 0.08, 0.1),
            pile + Vec3::new(1.0, 0.0, 0.8),
            [0.38, 0.32, 0.24, 1.0],
            Some(Target::Gold),
        );
        let count = if gold == 0 {
            0
        } else {
            (gold.ilog10() as usize * 4).clamp(4, 24)
        };
        for i in 0..count {
            let offset = Vec3::new(
                (i % 4) as f32 * 0.22,
                (i / 12) as f32 * 0.18,
                (i / 4 % 3) as f32 * 0.23,
            );
            world.block(
                pile + offset,
                pile + offset + Vec3::splat(0.24),
                [0.94, 0.68, 0.24, 1.0],
                Some(Target::Gold),
            );
        }
        for bed in &scene.beds {
            let a = ground(bed.rect.left_top());
            let b = ground(bed.rect.right_bottom());
            world.block(a, Vec3::new(b.x, 0.28, b.z), [0.43, 0.27, 0.20, 1.0], None);
        }
        for cart in farm::carts::positions(scene) {
            let at = ground(cart.anchor()) - Vec3::new(0.7, 0.0, 0.55);
            world.file_cart(at);
            world
                .carts
                .insert(cart.key, at + Vec3::new(0.7, 1.05, 0.55));
        }
        world
    }

    pub(super) fn emissive_last(&mut self) {
        if let Some(block) = self.blocks.last_mut() {
            block.emissive = true;
        }
    }

    pub(super) fn prop(
        &mut self,
        at: Vec3,
        size: Vec2,
        height: f32,
        color: [f32; 4],
        target: Target,
    ) {
        self.block(
            at,
            at + Vec3::new(size.x, height, size.y),
            color,
            Some(target),
        );
    }

    pub(super) fn block(&mut self, min: Vec3, max: Vec3, color: [f32; 4], target: Option<Target>) {
        self.blocks.push(Block {
            min,
            max,
            color,
            rock: false,
            faceted: false,
            taper: None,
            peak: false,
            scenery: false,
            shell: false,
            water: false,
            inverted: false,
            emissive: false,
            target,
        });
    }

    fn floor(&mut self, rect: Rect, color: [f32; 4]) {
        let a = ground(rect.min);
        let b = ground(rect.max);
        self.block(
            Vec3::new(a.x, -0.04, a.z),
            Vec3::new(b.x, 0.10, b.z),
            color,
            None,
        );
    }

    /// A fenced graveyard on the ground between the corners `a` and `b`, with a row of
    /// headstones. They stand for the graveyard as a whole: the 2D hold draws one per ghost.
    pub(super) fn graveyard(&mut self, a: Vec3, b: Vec3) {
        const TURF: [f32; 4] = [0.30, 0.36, 0.22, 1.0];
        const TIMBER: [f32; 4] = [0.47, 0.29, 0.14, 1.0];
        const GRANITE: [f32; 4] = [0.71, 0.71, 0.68, 1.0];
        let (a, b) = (a.min(b), a.max(b));
        let target = Some(Target::Graveyard);
        let y = a.y;
        self.block(
            Vec3::new(a.x, y - 0.04, a.z),
            Vec3::new(b.x, y + 0.06, b.z),
            TURF,
            target.clone(),
        );
        let (width, depth) = (b.x - a.x, b.z - a.z);
        for z in [a.z, b.z] {
            self.block(
                Vec3::new(a.x, y + 0.3, z - 0.04),
                Vec3::new(b.x, y + 0.4, z + 0.04),
                TIMBER,
                target.clone(),
            );
        }
        let posts = (width / 0.9).ceil().max(1.0) as usize;
        for i in 0..=posts {
            let x = a.x + width * i as f32 / posts as f32;
            for z in [a.z, b.z] {
                self.block(
                    Vec3::new(x - 0.06, y, z - 0.06),
                    Vec3::new(x + 0.06, y + 0.6, z + 0.06),
                    TIMBER,
                    target.clone(),
                );
            }
        }
        let stones = 5;
        let z = a.z + depth * 0.5;
        for i in 0..stones {
            let x = a.x + width * (i as f32 + 0.5) / stones as f32;
            let tall = 0.55 + 0.12 * (i % 3) as f32;
            self.block(
                Vec3::new(x - 0.16, y, z - 0.06),
                Vec3::new(x + 0.16, y + tall, z + 0.06),
                GRANITE,
                target.clone(),
            );
        }
        self.labels.push((
            "GRAVEYARD".into(),
            Vec3::new((a.x + b.x) / 2.0, y + 1.1, a.z),
        ));
    }

    fn surface_house(&mut self, label: &str, rect: Rect, target: Target) {
        let temple = target == Target::Envoy;
        let trim = if temple {
            [0.78, 0.74, 0.58, 1.0]
        } else {
            [0.47, 0.29, 0.14, 1.0]
        };
        let first = self.blocks.len();
        self.room(label, rect, [0.30, 0.32, 0.29, 1.0]);
        for block in &mut self.blocks[first..] {
            block.target = Some(target.clone());
        }
        let a = ground(rect.min);
        let b = ground(rect.max);
        // A cutaway roof over the rear wall keeps orbit's dwarf selection unobstructed.
        for tier in 0..3 {
            let inset = (b.x - a.x) * tier as f32 * 0.12;
            self.block(
                Vec3::new(a.x + inset - 0.15, 1.15 + tier as f32 * 0.2, a.z - 0.3),
                Vec3::new(b.x - inset + 0.15, 1.35 + tier as f32 * 0.2, a.z + 0.3),
                trim,
                Some(target.clone()),
            );
        }
    }

    fn room(&mut self, label: &str, rect: Rect, color: [f32; 4]) {
        if !rect.is_positive() {
            return;
        }
        self.floor(rect, color);
        let a = ground(rect.min);
        let b = ground(rect.max);
        // Open front and low side walls keep this first cutaway legible from orbit.
        self.block(
            Vec3::new(a.x, 0.10, a.z - 0.2),
            Vec3::new(b.x, 1.15, a.z),
            [0.40, 0.43, 0.46, 1.0],
            None,
        );
        for x in [a.x, b.x] {
            self.block(
                Vec3::new(x - 0.12, 0.10, a.z),
                Vec3::new(x + 0.12, 0.45, b.z),
                [0.35, 0.38, 0.42, 1.0],
                None,
            );
            self.block(
                Vec3::new(x - 0.19, 0.10, a.z - 0.27),
                Vec3::new(x + 0.19, 1.35, a.z + 0.1),
                [0.47, 0.46, 0.43, 1.0],
                None,
            );
        }
        self.labels
            .push((label.to_owned(), Vec3::new((a.x + b.x) / 2.0, 1.55, a.z)));
    }

    pub fn hit(&self, scene: &Scene, camera: &Camera, ray: (Vec3, Vec3)) -> Option<Target> {
        let (origin, direction) = ray;
        let wall = self
            .blocks
            .iter()
            .filter(|b| !b.scenery)
            .filter_map(|b| ray_box(origin, direction, b.min, b.max).map(|d| (d, b.target.clone())))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let mut nearest = wall.unwrap_or((f32::INFINITY, None));
        let right = camera.right();
        let normal = right.cross(Vec3::Y);
        for dwarf in scene.dwarves.iter().take(MAX_DWARVES) {
            if dwarf.id.as_str() == farm::inspector::IDLE_ID {
                continue;
            }
            let denominator = direction.dot(normal);
            if denominator.abs() < 1e-5 {
                continue;
            }
            let distance = (self.foot(dwarf) - origin).dot(normal) / denominator;
            let local = origin + direction * distance - self.foot(dwarf);
            let height = self.body_height(dwarf);
            // A tight body proxy ignores the atlas's transparent padding and long tools.
            if distance >= 0.0
                && distance < nearest.0
                && local.dot(right).abs() < height * 0.38
                && local.y >= 0.0
                && local.y
                    <= height
                        * if farm::landing::waiting(dwarf) {
                            1.32
                        } else {
                            1.0
                        }
            {
                nearest = (distance, Some(Target::Dwarf(dwarf.id.clone())));
            }
        }
        nearest.1
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn vertices(
        &self,
        scene: &Scene,
        camera: &Camera,
        columns: usize,
        cheers: &farm::pr_cheer::Cheers,
        now: f64,
        still: bool,
    ) -> Vec<Vertex> {
        let mut out = Vec::new();
        for block in &self.blocks {
            if block.scenery
                && camera.eye().y < super::interior::LEVEL_HEIGHT
                && !super::parkour::in_mountain(camera.eye())
            {
                continue;
            }
            if camera.first_person
                && !block.peak
                && camera
                    .eye()
                    .distance_squared(camera.eye().clamp(block.min, block.max))
                    > if block.scenery {
                        280.0 * 280.0
                    } else {
                        45.0 * 45.0
                    }
            {
                continue;
            }
            cube(&mut out, block);
        }
        for (i, dwarf) in scene.dwarves.iter().take(MAX_DWARVES).enumerate() {
            let base = self.foot(dwarf);
            if camera.first_person && base.distance_squared(camera.eye()) > 45.0 * 45.0 {
                continue;
            }
            let height = self.body_height(dwarf);
            let frame = cheers
                .frame(&dwarf.id, now, still)
                .filter(|_| dwarf.pose != farm::layout::Pose::Sleep);
            let lift = frame.map_or(0.0, |f| f.lift()) + farm::landing::lift(dwarf, now, still);
            let stretch = frame.map_or(0.0, |f| f.stretch());
            let right = camera.right() * height * 0.8 * (1.0 - stretch * 0.6);
            let bottom = base + Vec3::Y * height * (lift - 0.10);
            let top = bottom + Vec3::Y * height * 1.6 * (1.0 + stretch);
            let x = (i % columns) as f32 / columns as f32;
            let y = (i / columns) as f32 / columns as f32;
            let step = 1.0 / columns as f32;
            quad(
                &mut out,
                [bottom - right, bottom + right, top + right, top - right],
                [[x, y + step], [x + step, y + step], [x + step, y], [x, y]],
                [1.0; 4],
            );
        }
        out
    }

    pub fn foot(&self, dwarf: &farm::layout::Dwarf) -> Vec3 {
        self.interior
            .as_ref()
            .and_then(|i| i.positions.get(&dwarf.id).copied())
            .unwrap_or_else(|| foot(dwarf))
    }

    pub fn body_height(&self, dwarf: &farm::layout::Dwarf) -> f32 {
        if self.interior.is_some() {
            1.45
        } else {
            body_height(dwarf)
        }
    }

    pub fn unobstructed(&self, from: Vec3, to: Vec3) -> bool {
        let delta = to - from;
        let distance = delta.length();
        !self.blocks.iter().filter(|b| !b.scenery).any(|b| {
            ray_box(from, delta.normalize_or_zero(), b.min, b.max)
                .is_some_and(|d| d < distance - 0.1)
        })
    }

    /// A forgiving aim cone at conversational distance; walls always block it.
    pub fn talk_target(&self, scene: &Scene, camera: &Camera) -> Option<NodeId> {
        let forward =
            camera.forward() * camera.look_pitch.cos() - Vec3::Y * camera.look_pitch.sin();
        scene
            .dwarves
            .iter()
            .take(MAX_DWARVES)
            .filter(|d| d.id.as_str() != farm::inspector::IDLE_ID)
            .filter_map(|d| {
                let target = self.foot(d) + Vec3::Y * self.body_height(d) * 0.7;
                let delta = target - camera.eye();
                let distance = delta.length();
                let alignment = forward.dot(delta.normalize_or_zero());
                (distance <= 3.5 && alignment > 0.94 && self.unobstructed(camera.eye(), target))
                    .then_some((alignment - distance * 0.01, d.id.clone()))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id)
    }
}

pub(super) fn quad(out: &mut Vec<Vertex>, points: [Vec3; 4], uv: [[f32; 2]; 4], color: [f32; 4]) {
    for i in [0, 1, 2, 0, 2, 3] {
        out.push(Vertex {
            position: points[i].into(),
            uv: uv[i],
            color,
        });
    }
}

pub(super) fn cube(out: &mut Vec<Vertex>, block: &Block) {
    let a = block.min;
    let b = block.max;
    let mut p = [
        Vec3::new(a.x, a.y, a.z),
        Vec3::new(b.x, a.y, a.z),
        Vec3::new(b.x, a.y, b.z),
        Vec3::new(a.x, a.y, b.z),
        Vec3::new(a.x, b.y, a.z),
        Vec3::new(b.x, b.y, a.z),
        Vec3::new(b.x, b.y, b.z),
        Vec3::new(a.x, b.y, b.z),
    ];
    if block.faceted {
        let center = (a + b) * 0.5;
        for (i, point) in p.iter_mut().enumerate() {
            if (i < 4) == block.inverted {
                let taper = block.taper.unwrap_or(if block.peak {
                    [0.04, 0.05]
                } else {
                    [0.45, 0.55]
                });
                point.x = center.x + (point.x - center.x) * taper[0];
                point.z = center.z + (point.z - center.z) * taper[1];
                if block.taper.is_none() {
                    point.y += (if block.inverted { 1.0 } else { -1.0 })
                        * (b.y - a.y)
                        * (i % 3) as f32
                        * 0.12;
                }
            }
        }
    }
    for (indices, shade) in [
        ([0, 3, 2, 1], 0.72),
        ([4, 5, 6, 7], 1.0),
        ([0, 1, 5, 4], 0.82),
        ([1, 2, 6, 5], 0.88),
        ([2, 3, 7, 6], 0.94),
        ([3, 0, 4, 7], 0.85),
    ] {
        if block.shell && (indices == [0, 3, 2, 1] || indices == [4, 5, 6, 7]) {
            continue;
        }
        let mut color = block.color;
        for c in &mut color[..3] {
            *c *= if block.emissive { 1.0 } else { shade };
        }
        let stone = (block.color[0] - block.color[1]).abs() < 0.09
            && (block.color[1] - block.color[2]).abs() < 0.1;
        quad(
            out,
            indices.map(|i| p[i]),
            [[if block.water {
                -5.0
            } else if block.emissive {
                -4.0
            } else if block.rock {
                -3.0
            } else if stone {
                -1.0
            } else {
                -2.0
            }; 2]; 4],
            color,
        );
    }
}

pub fn atlas_key(scene: &Scene, art: &ArtSettings) -> String {
    let mut key = format!("{art:?}");
    for d in scene.dwarves.iter().take(MAX_DWARVES) {
        use std::fmt::Write;
        let _ = write!(
            key,
            "{} {:?} {:?} {}",
            d.id,
            farm::dwarf_look(d),
            farm::dwarf_action(d, false, d.pose == farm::layout::Pose::Carry, false),
            d.facing_right
        );
    }
    key
}

pub(super) fn atlas(
    scene: &Scene,
    art: &ArtSettings,
    cheering: &std::collections::BTreeSet<NodeId>,
) -> (ColorImage, usize) {
    let count = scene.dwarves.len().clamp(1, MAX_DWARVES);
    let columns = (count as f32).sqrt().ceil() as usize;
    let side = columns * TILE;
    let mut image = ColorImage::filled([side, side], Color32::TRANSPARENT);
    let mut mapper = dwarf::pixel::Mapper::selection(&art.palette);
    for (i, d) in scene.dwarves.iter().take(MAX_DWARVES).enumerate() {
        let look = farm::dwarf_look(d);
        let action = farm::dwarf_action(d, false, d.pose == farm::layout::Pose::Carry, false);
        let pose = if cheering.contains(&d.id) {
            farm::pr_cheer::Frame {
                age: 1.0,
                still: false,
            }
            .pose()
        } else {
            dwarf::pose_of(&look, action, 0.0)
        };
        let drawing = dwarf::draw(
            pos2(64.0, 120.0),
            80.0,
            &look,
            &pose,
            d.facing_right,
            &art.outline.finish(1.25),
        );
        let mut tile = dwarf::pixel::rasterize(
            &drawing.shapes,
            Rect::from_min_size(Pos2::ZERO, Vec2::splat(TILE as f32)),
            [TILE, TILE],
            1,
        );
        if let Some(mapper) = &mut mapper {
            mapper.apply(&mut tile);
        }
        for row in 0..TILE {
            let dest = (i / columns * TILE + row) * side + i % columns * TILE;
            image.pixels[dest..dest + TILE]
                .copy_from_slice(&tile.pixels[row * TILE..(row + 1) * TILE]);
        }
    }
    (image, columns)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::farm::layout_tests::{scene, snapshot};

    #[test]
    fn billboard_hit_keeps_identity_and_walls_block_selection() {
        let mut scene = scene(&snapshot());
        scene.dwarves.truncate(1);
        let dwarf = &scene.dwarves[0];
        let height = body_height(dwarf);
        let center = foot(dwarf) + Vec3::Y * height * 0.5;
        let camera = Camera {
            yaw: 0.0,
            ..Default::default()
        };
        let ray = (center + Vec3::Z * 10.0, -Vec3::Z);
        let mut world = World {
            blocks: vec![],
            torches: vec![],
            labels: vec![],
            interior: None,
            carts: Default::default(),
        };
        assert_eq!(
            world.hit(&scene, &camera, ray),
            Some(Target::Dwarf(dwarf.id.clone()))
        );
        world.block(
            center + Vec3::new(-1.0, -1.0, 2.0),
            center + Vec3::new(1.0, 1.0, 3.0),
            [1.0; 4],
            None,
        );
        assert_eq!(world.hit(&scene, &camera, ray), None);
    }

    #[test]
    fn talk_requires_a_nearby_visible_dwarf_in_front() {
        let mut scene = scene(&snapshot());
        scene.dwarves.truncate(1);
        let dwarf = &scene.dwarves[0];
        let center = foot(dwarf) + Vec3::Y * body_height(dwarf) * 0.7;
        let mut camera = Camera {
            position: (center + Vec3::Z * 2.5).into(),
            look_yaw: 0.0,
            ..Default::default()
        };
        let mut world = World {
            blocks: vec![],
            torches: vec![],
            labels: vec![],
            interior: None,
            carts: Default::default(),
        };
        assert_eq!(world.talk_target(&scene, &camera), Some(dwarf.id.clone()));
        camera.position = (center + Vec3::Z * 5.0).into();
        assert!(world.talk_target(&scene, &camera).is_none());
        camera.position = (center - Vec3::Z * 2.5).into();
        assert!(world.talk_target(&scene, &camera).is_none());
        camera.position = (center + Vec3::Z * 2.5).into();
        world.block(
            center + Vec3::new(-1.0, -1.0, 1.0),
            center + Vec3::new(1.0, 1.0, 1.2),
            [1.0; 4],
            None,
        );
        assert!(world.talk_target(&scene, &camera).is_none());
    }

    #[test]
    fn moving_a_dwarf_keeps_the_atlas_but_changing_its_state_invalidates_it() {
        let mut scene = scene(&snapshot());
        let art = ArtSettings::default();
        let before = atlas_key(&scene, &art);
        scene.dwarves[0].pos += vec2(100.0, 100.0);
        assert_eq!(atlas_key(&scene, &art), before);
        let worker = scene
            .dwarves
            .iter_mut()
            .find(|d| d.kind == crate::model::NodeKind::Worker)
            .unwrap();
        worker.pose = farm::layout::Pose::Failed;
        worker.state = crate::model::NodeState::Failed;
        assert_ne!(atlas_key(&scene, &art), before);
    }
}
