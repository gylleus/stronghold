//! A walkable interpretation of the hold: court above, work tunnels below.
//! Cell boundaries drive both masonry and collision so openings cannot disagree.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use eframe::egui::vec2;
use glam::Vec3;

use super::world::{Target, World};
use crate::{
    model::NodeId,
    ui::farm::layout::{Area, Pose, Scene, TunnelKey},
};

pub(super) fn prepare_queue(scene: &mut Scene) {
    let ids = crate::ui::farm::landing::visible_ids(scene);
    let mut tail = Vec::new();
    scene.dwarves.retain(|d| {
        if ids.iter().skip(5).any(|id| id == &d.id) {
            tail.push(d.clone());
            false
        } else {
            true
        }
    });
    tail.sort_by(|a, b| a.pos.x.total_cmp(&b.pos.x));
    tail.append(&mut scene.landing_overflow);
    scene.landing_overflow = tail;
}

pub(super) fn queue_position(index: usize) -> Vec3 {
    Vec3::new(8.5 + index as f32 * 2.4, LEVEL_HEIGHT, 1.0)
}

pub const EYE_HEIGHT: f32 = 1.55;
pub const LEVEL_HEIGHT: f32 = 4.8;
pub(super) const CELL: f32 = 2.0;
const CEILING: f32 = 3.4;
const RADIUS: f32 = 0.25;
pub(super) const SHAFT: (i32, i32) = (0, -2);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    // Append-only while this view is open: live updates never move existing rooms.
    slots: BTreeMap<TunnelKey, usize>,
}

pub struct Interior {
    floors: Vec<BTreeSet<(i32, i32)>>,
    surface: BTreeSet<(i32, i32)>,
    pub positions: HashMap<NodeId, Vec3>,
    obstacles: Vec<(Vec3, Vec3)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Climb {
    from: [f32; 3],
    destination: i32,
    elapsed: f32,
}

impl Climb {
    pub fn valid(&self) -> bool {
        self.from.iter().all(|v| v.is_finite())
            && self.elapsed.is_finite()
            && (0.0..=1.4).contains(&self.elapsed)
            && self.destination >= -1
    }

    pub fn step(&mut self, dt: f32) -> (Vec3, bool) {
        self.elapsed += dt.clamp(0.0, 0.05);
        let from = Vec3::from(self.from);
        let top = Vec3::new(1.0, from.y, -3.0);
        let bottom = Vec3::new(
            1.0,
            EYE_HEIGHT - self.destination as f32 * LEVEL_HEIGHT,
            -3.0,
        );
        let end = Vec3::new(1.0, bottom.y, -0.6);
        let position = if self.elapsed < 0.25 {
            from.lerp(top, self.elapsed / 0.25)
        } else if self.elapsed < 1.15 {
            top.lerp(bottom, (self.elapsed - 0.25) / 0.9)
        } else {
            bottom.lerp(end, ((self.elapsed - 1.15) / 0.25).min(1.0))
        };
        (position, self.elapsed >= 1.4)
    }
}

impl Interior {
    pub fn level(position: Vec3) -> i32 {
        ((EYE_HEIGHT - position.y) / LEVEL_HEIGHT).round().max(-1.0) as i32
    }

    pub fn levels(&self) -> usize {
        self.floors.len()
    }

    pub fn can_stand(&self, eye: Vec3) -> bool {
        (eye.y - self.support(eye) - EYE_HEIGHT).abs() < 0.1 && self.can_occupy(eye)
    }

    pub fn support(&self, eye: Vec3) -> f32 {
        let mut ground = if super::parkour::in_mountain(eye) {
            -100.0
        } else {
            -(Self::level(eye) as f32) * LEVEL_HEIGHT
        };
        for (a, b) in &self.obstacles {
            if b.y <= eye.y - EYE_HEIGHT + 0.06
                && b.y > ground
                && eye.x + RADIUS > a.x
                && eye.x - RADIUS < b.x
                && eye.z + RADIUS > a.z
                && eye.z - RADIUS < b.z
            {
                ground = b.y;
            }
        }
        ground
    }

    pub fn can_occupy(&self, eye: Vec3) -> bool {
        let level = Self::level(eye);
        if !super::parkour::in_mountain(eye) {
            if eye.y < EYE_HEIGHT - level as f32 * LEVEL_HEIGHT - 0.01 {
                return false;
            }
            let cells = if level == -1 {
                &self.surface
            } else {
                let Some(cells) = self.floors.get(level as usize) else {
                    return false;
                };
                cells
            };
            for dx in [-RADIUS, 0.0, RADIUS] {
                for dz in [-RADIUS, 0.0, RADIUS] {
                    let cell = (
                        ((eye.x + dx) / CELL).floor() as i32,
                        ((eye.z + dz) / CELL).floor() as i32,
                    );
                    if cell == SHAFT || !cells.contains(&cell) {
                        return false;
                    }
                }
            }
        }
        let feet = eye.y - EYE_HEIGHT;
        !self.obstacles.iter().any(|(a, b)| {
            b.y > feet + 0.05
                && a.y < eye.y + 0.15
                && eye.x + RADIUS > a.x
                && eye.x - RADIUS < b.x
                && eye.z + RADIUS > a.z
                && eye.z - RADIUS < b.z
        })
    }

    pub fn move_by(&self, eye: Vec3, delta: Vec3) -> Vec3 {
        // Short steps prevent tunnelling through a wall after a delayed frame.
        let steps = (delta.length() / 0.12).ceil().clamp(1.0, 100.0) as usize;
        let delta = delta / steps as f32;
        let mut at = eye;
        for _ in 0..steps {
            let x = at + Vec3::X * delta.x;
            if self.can_occupy(x) {
                at = x;
            }
            let z = at + Vec3::Z * delta.z;
            if self.can_occupy(z) {
                at = z;
            }
        }
        at
    }

    pub fn near_ladder(&self, eye: Vec3) -> bool {
        (eye.x - 1.0).abs() < 1.6 && (-2.0..2.3).contains(&eye.z)
    }

    pub fn climb(&self, eye: Vec3, down: bool) -> Option<Climb> {
        if !self.near_ladder(eye) || !self.can_stand(eye) {
            return None;
        }
        let level = Self::level(eye);
        let destination = if down {
            level.checked_add(1)?
        } else {
            level.checked_sub(1)?
        };
        (destination >= -1 && destination < self.levels() as i32).then_some(Climb {
            from: eye.into(),
            destination,
            elapsed: 0.0,
        })
    }

    pub fn focus(&self, point: Vec3) -> Option<Vec3> {
        // Try nearby points on the same floor, never inside a wall or the shaft.
        for offset in [Vec3::Z * 3.0, -Vec3::Z * 3.0, Vec3::X * 3.0, -Vec3::X * 3.0] {
            let eye = point + offset + Vec3::Y * EYE_HEIGHT;
            if self.can_stand(eye) {
                return Some(eye);
            }
        }
        None
    }
}

fn room_cells(cells: &mut BTreeSet<(i32, i32)>, slot: usize, cave: bool) -> Vec3 {
    let left = slot.is_multiple_of(2);
    let z = if slot < 2 { 2 } else { 9 };
    let xs = if left { -7..=-3 } else { 3..=7 };
    for x in xs {
        for row in z..z + 5 {
            // Rounded, uneven cavern outlines; court chambers remain square.
            if !cave
                || !((x == if left { -7 } else { 3 } || x == if left { -3 } else { 7 })
                    && (row == z || row == z + 4))
            {
                cells.insert((x, row));
            }
        }
    }
    cells.insert((if left { -2 } else { 2 }, z + 2));
    Vec3::new(
        if left { -9.0 } else { 11.0 },
        0.0,
        (z + 2) as f32 * CELL + 1.0,
    )
}

impl World {
    pub fn inside(scene: &Scene, plan: &mut Plan, gold: u64) -> Self {
        for tunnel in &scene.tunnels {
            let next = plan.slots.len();
            plan.slots.entry(tunnel.key.clone()).or_insert(next);
        }
        let levels = 1 + plan.slots.len().div_ceil(4).max(1);
        let mut floors = Vec::new();
        let mut centers = Vec::new();
        for level in 0..levels {
            let mut cells = BTreeSet::new();
            for x in -1..=1 {
                for z in -2..=14 {
                    cells.insert((x, z));
                }
            }
            let mut rooms = Vec::new();
            for slot in 0..4 {
                rooms.push(
                    room_cells(&mut cells, slot, level > 0) - Vec3::Y * level as f32 * LEVEL_HEIGHT,
                );
            }
            centers.push(rooms);
            floors.push(cells);
        }
        let mut world = World {
            blocks: vec![],
            labels: vec![],
            torches: vec![],
            interior: None,
            carts: Default::default(),
        };
        for (level, cells) in floors.iter().enumerate() {
            let y = -(level as f32) * LEVEL_HEIGHT;
            for &(x, z) in cells {
                let a = Vec3::new(x as f32 * CELL, y, z as f32 * CELL);
                let cave = level > 0 && !(-2..=2).contains(&x);
                let ceiling = if cave { 3.8 } else { CEILING };
                if (x, z) != SHAFT || level == levels - 1 {
                    world.block(
                        a - Vec3::Y * 0.24,
                        a + Vec3::new(CELL, 0.0, CELL),
                        if cave {
                            [0.31, 0.32, 0.34, 1.0]
                        } else {
                            [0.39, 0.35, 0.29, 1.0]
                        },
                        None,
                    );
                }
                if level > 0 && !(-2..=2).contains(&x) {
                    world.rock_last();
                }
                if (x, z) != SHAFT {
                    world.block(
                        a + Vec3::Y * ceiling,
                        a + Vec3::new(CELL, ceiling + 0.25, CELL),
                        if cave {
                            [0.28, 0.30, 0.33, 1.0]
                        } else {
                            [0.43, 0.40, 0.35, 1.0]
                        },
                        None,
                    );
                }
                if cave {
                    world.rock_last();
                }
                // Shaft walls bridge the inter-floor rock, keeping the whole ladder enclosed.
                let height = if (x, z) == SHAFT {
                    LEVEL_HEIGHT
                } else {
                    ceiling
                };
                for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    if cells.contains(&(x + dx, z + dz)) {
                        continue;
                    }
                    let (min, max) = match (dx, dz) {
                        (-1, 0) => (a - Vec3::X * 0.18, a + Vec3::new(0.0, height, CELL)),
                        (1, 0) => (a + Vec3::X * CELL, a + Vec3::new(CELL + 0.18, height, CELL)),
                        (0, -1) => (a - Vec3::Z * 0.18, a + Vec3::new(CELL, height, 0.0)),
                        _ => (a + Vec3::Z * CELL, a + Vec3::new(CELL, height, CELL + 0.18)),
                    };
                    world.block(
                        min,
                        max,
                        if cave {
                            [0.35, 0.37, 0.40, 1.0]
                        } else {
                            [0.47, 0.43, 0.36, 1.0]
                        },
                        None,
                    );
                    if cave {
                        world.rock_last();
                    }
                }
            }
            world.passage_decor(y, level);
            world.labels.push((
                format!("LEVEL {level} · E down / Q up"),
                Vec3::new(1.0, y + 2.3, -3.72),
            ));
        }
        // The shaft is open through floor slabs; rails and rungs span every level.
        let bottom = -((levels - 1) as f32) * LEVEL_HEIGHT;
        for x in [0.45, 1.55] {
            world.block(
                Vec3::new(x, bottom, -3.75),
                Vec3::new(x + 0.12, LEVEL_HEIGHT + 2.8, -3.62),
                [0.48, 0.30, 0.14, 1.0],
                None,
            );
        }
        let mut y = bottom + 0.2;
        while y < LEVEL_HEIGHT + 2.8 {
            world.block(
                Vec3::new(0.45, y, -3.7),
                Vec3::new(1.67, y + 0.09, -3.57),
                [0.64, 0.42, 0.19, 1.0],
                None,
            );
            y += 0.32;
        }
        // Close the rock between landings around the shaft, leaving each floor's
        // entrance open. Without these faces a climber could see into the void.
        for level in 0..levels {
            let base = -(level as f32) * LEVEL_HEIGHT;
            for x in [-0.18, 2.0] {
                world.block(
                    Vec3::new(x, base, -4.0),
                    Vec3::new(x + 0.18, base + LEVEL_HEIGHT - 0.24, -2.0),
                    [0.47, 0.43, 0.36, 1.0],
                    None,
                );
            }
            world.block(
                Vec3::new(0.0, base + CEILING, -2.0),
                Vec3::new(2.0, base + LEVEL_HEIGHT - 0.24, -1.82),
                [0.47, 0.43, 0.36, 1.0],
                None,
            );
        }
        let surface = world.surface();
        world.surface_buildings(scene.comms.is_some());
        world.parkour_mountain();
        world.scramble();
        world.valley();
        let mut areas: HashMap<Area, Vec3> = HashMap::from([
            (Area::King, centers[0][0]),
            (Area::Audience, centers[0][1]),
            (Area::Ledger, super::outdoors::ARCHIVE),
            (Area::Storage, centers[0][3]),
            (Area::Landing, Vec3::new(0.0, 0.0, 4.0)),
            (Area::Comms, super::outdoors::TEMPLE),
        ]);
        for (slot, label) in ["THRONE HALL", "AUDIENCE", "COMMON ROOM", "TREASURY"]
            .iter()
            .enumerate()
        {
            world.room_sign(centers[0][slot], slot, label);
            world.court_decor(centers[0][slot], slot);
        }
        for (key, &slot) in &plan.slots {
            let center = centers[1 + slot / 4][slot % 4];
            areas.insert(Area::Tunnel(key.clone()), center);
            let label = scene
                .tunnels
                .iter()
                .find(|t| &t.key == key)
                .map_or("Quiet chamber", |t| t.label.as_str());
            world.room_sign(center, slot % 4, label);
            world.cave(center, slot);
            if scene
                .dwarves
                .iter()
                .any(|d| crate::ui::farm::carts::room(scene, &d.id).as_ref() == Some(key))
            {
                world
                    .carts
                    .insert(key.clone(), center + Vec3::new(0.05, 1.05, 3.7));
            }
        }
        let throne = centers[0][0] + Vec3::new(-2.0, 0.0, 0.0);
        world.block(
            throne - Vec3::new(0.5, 0.0, 0.3),
            throne + Vec3::new(0.5, 2.0, 0.1),
            [0.66, 0.44, 0.17, 1.0],
            None,
        );
        world.block(
            throne + Vec3::new(-0.5, 0.0, 0.1),
            throne + Vec3::new(0.5, 0.5, 0.8),
            [0.55, 0.16, 0.14, 1.0],
            None,
        );
        world.prop(
            centers[0][3] + Vec3::new(1.0, 0.0, -2.0),
            vec2(1.4, 1.0),
            0.8,
            [0.70, 0.46, 0.16, 1.0],
            Target::Reviews,
        );
        let pile = centers[0][0] + Vec3::new(2.5, 0.0, 2.0);
        world.prop(
            pile,
            vec2(1.2, 1.2),
            0.15,
            [0.40, 0.34, 0.26, 1.0],
            Target::Gold,
        );
        if gold > 0 {
            for i in 0..(gold.ilog10() as usize * 4).clamp(4, 24) {
                let at = pile
                    + Vec3::new(
                        (i % 4) as f32 * 0.24,
                        0.15 + (i / 12) as f32 * 0.2,
                        (i / 4 % 3) as f32 * 0.28,
                    );
                world.block(
                    at,
                    at + Vec3::splat(0.25),
                    [0.95, 0.69, 0.22, 1.0],
                    Some(Target::Gold),
                );
            }
        }
        let queue = crate::ui::farm::landing::visible_ids(scene);
        let mut positions = HashMap::new();
        let mut counts: HashMap<Area, usize> = HashMap::new();
        let mut miners: HashMap<Area, usize> = HashMap::new();
        for dwarf in &scene.dwarves {
            let area = scene.destination(dwarf).area();
            let center = areas
                .get(&area)
                .copied()
                .unwrap_or(Vec3::new(1.0, 0.0, 4.0));
            let index = counts.entry(area.clone()).or_default();
            // Up to 25 body slots in a chamber; dense crowds continue in small offsets.
            let offset = Vec3::new(
                (*index % 5) as f32 * 1.3 - 2.6,
                0.0,
                (*index / 5 % 5) as f32 * 1.3 - 2.6,
            );
            let mut at = match scene.destination(dwarf).area() {
                Area::Landing => queue_position(
                    queue
                        .iter()
                        .position(|id| id == &dwarf.id)
                        .expect("surface member"),
                ),
                Area::Comms | Area::Ledger => center + Vec3::new(-0.65, 0.0, 1.0),
                Area::King => throne + Vec3::new(0.0, 0.0, 1.0),
                _ => center + offset,
            };
            if matches!(area, Area::Tunnel(_)) && matches!(dwarf.pose, Pose::Dig | Pose::Build) {
                let miner = miners.entry(area).or_default();
                // Working miners face the exposed ore instead of swinging in empty space.
                if *miner < 5 {
                    at = center
                        + Vec3::new(center.x.signum() * 2.6, 0.0, -2.6 + *miner as f32 * 1.3);
                }
                *miner += 1;
            }
            positions.insert(dwarf.id.clone(), at);
            *index += 1;
        }
        for dwarf in &scene.landing_overflow {
            positions.insert(dwarf.id.clone(), queue_position(queue.len()));
        }
        let obstacles = world
            .blocks
            .iter()
            .filter(|b| !b.scenery)
            .map(|b| (b.min, b.max))
            .collect();
        world.interior = Some(Interior {
            floors,
            surface,
            positions,
            obstacles,
        });
        world
    }

    fn room_sign(&mut self, center: Vec3, slot: usize, label: &str) {
        let x = if slot.is_multiple_of(2) { -3.92 } else { 5.92 };
        self.labels
            .push((label.to_owned(), Vec3::new(x, center.y + 2.5, center.z)));
        // Lintel and posts surround the two-metre opening.
        let x = if slot.is_multiple_of(2) { -4.1 } else { 5.85 };
        for z in [center.z - 1.0, center.z + 0.85] {
            self.block(
                Vec3::new(x, center.y, z),
                Vec3::new(x + 0.25, center.y + 2.8, z + 0.15),
                [0.36, 0.25, 0.16, 1.0],
                None,
            );
        }
        self.block(
            Vec3::new(x, center.y + 2.65, center.z - 1.0),
            Vec3::new(x + 0.25, center.y + 2.95, center.z + 1.0),
            [0.36, 0.25, 0.16, 1.0],
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::farm::layout_tests::{scene, snapshot};

    #[test]
    fn attention_queue_stands_right_of_the_gate_on_walkable_ground() {
        use crate::{
            model::{NodeKind, NodeState},
            ui::farm::layout_tests::node,
        };
        let mut snapshot = snapshot();
        for i in 0..24 {
            let mut n = node(
                &format!("queue-{i}"),
                NodeKind::Terminal,
                None,
                NodeState::NeedsInput,
            );
            n.worktree_path = Some("/x/orca/workspaces/queue/wt".into());
            snapshot.nodes.push(n);
        }
        let mut scene = scene(&snapshot);
        prepare_queue(&mut scene);
        let queue = crate::ui::farm::landing::visible_ids(&scene);
        assert!(!queue.is_empty() && queue.len() <= 5);
        assert!(!scene.landing_overflow.is_empty());
        let world = World::inside(&scene, &mut Plan::default(), 0);
        let interior = world.interior.as_ref().unwrap();
        for dwarf in &scene.landing_overflow {
            let at = world.foot(dwarf);
            assert_eq!(at, queue_position(queue.len()));
            assert!(interior.focus(at).is_some());
        }
        let mut previous = 7.0;
        for id in queue {
            let at = world.foot(scene.dwarf(&id).unwrap());
            assert!(at.x > previous);
            assert_eq!(at.y, LEVEL_HEIGHT);
            assert_eq!(at.z, 1.0);
            assert!(
                interior.can_stand(at + Vec3::Y * EYE_HEIGHT),
                "{id}: {at:?}"
            );
            previous = at.x;
        }
    }

    #[test]
    fn walls_stop_walking_but_doors_join_rooms_and_corridor() {
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.unwrap();
        let eye = Vec3::new(1.0, EYE_HEIGHT, 9.0);
        let room = interior.move_by(eye, Vec3::new(-9.0, 0.0, 0.0));
        assert!(room.x < -7.0, "walk through the doorway: {room:?}");
        let wall = interior.move_by(Vec3::new(1.0, EYE_HEIGHT, 5.0), Vec3::new(-8.0, 0.0, 0.0));
        assert!(wall.x > -2.0, "hall wall must block: {wall:?}");
        let shaft = interior.move_by(Vec3::new(1.0, EYE_HEIGHT, -0.6), -Vec3::Z * 5.0);
        assert!(shaft.z > -2.0, "shaft requires using the ladder");
    }

    #[test]
    fn ladder_traverses_continuously_both_directions_and_lands_on_walkable_floor() {
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.unwrap();
        let start = Vec3::new(1.0, EYE_HEIGHT, -0.6);
        assert!(interior.climb(start, false).is_some());
        let mut down = interior.climb(start, true).unwrap();
        let mut previous = start;
        loop {
            let (next, done) = down.step(1.0 / 60.0);
            assert!(next.distance(previous) < 0.35);
            previous = next;
            if done {
                break;
            }
        }
        assert_eq!(Interior::level(previous), 1);
        assert!(interior.can_stand(previous));
        let mut up = interior.climb(previous, false).unwrap();
        for _ in 0..240 {
            previous = up.step(1.0 / 60.0).0;
        }
        assert!(previous.distance(start) < 0.01);
        assert!(
            interior
                .climb(Vec3::new(1.0, EYE_HEIGHT, 20.0), true)
                .is_none()
        );
    }

    #[test]
    fn surface_is_reachable_and_ladders_finish_in_under_one_and_a_half_seconds() {
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let interior = world.interior.unwrap();
        let start = Vec3::new(1.0, EYE_HEIGHT, -0.6);
        let mut climb = interior.climb(start, false).unwrap();
        let mut frames = 0;
        let mut at = loop {
            let (next, done) = climb.step(1.0 / 60.0);
            frames += 1;
            if done {
                break next;
            }
            assert!(frames < 90);
        };
        assert_eq!(Interior::level(at), -1);
        assert!(interior.can_stand(at));
        assert!(interior.climb(at, false).is_none());
        let outside = interior.move_by(at, Vec3::Z * 8.0);
        assert!(outside.z > 7.0);
        let mut back = interior.climb(at, true).unwrap();
        for _ in 0..90 {
            at = back.step(1.0 / 60.0).0;
        }
        assert!(at.distance(start) < 0.01);
    }

    #[test]
    fn low_ceiling_stops_jump_and_gravity_still_lands() {
        let world = World::inside(&scene(&snapshot()), &mut Plan::default(), 0);
        let mut interior = world.interior.unwrap();
        interior
            .obstacles
            .push((Vec3::new(-1.0, 2.0, 2.0), Vec3::new(3.0, 2.4, 4.0)));
        let mut motion = super::super::movement::Movement::default();
        let mut at = Vec3::new(1.0, EYE_HEIGHT, 3.0);
        for frame in 0..120 {
            at = motion.step(&interior, at, Vec3::ZERO, false, frame == 0, 1.0 / 60.0);
            assert!(at.y + 0.15 <= 2.01);
            if at.y > EYE_HEIGHT + 0.02 {
                assert!(motion.airborne());
            }
        }
        assert!((at.y - EYE_HEIGHT).abs() < 0.01);
    }

    #[test]
    fn working_miners_have_clear_standing_and_conversation_positions_by_the_ore() {
        use crate::model::{NodeKind, NodeState};
        use crate::ui::farm::layout_tests::node;
        let mut snapshot = snapshot();
        for n in 0..4 {
            snapshot.nodes.push(node(
                &format!("extra-miner-{n}"),
                NodeKind::Worker,
                Some("r1"),
                NodeState::Working,
            ));
        }
        let scene = scene(&snapshot);
        let world = World::inside(&scene, &mut Plan::default(), 0);
        let interior = world.interior.as_ref().unwrap();
        let mut checked = 0;
        for dwarf in &scene.dwarves {
            if matches!(scene.destination(dwarf).area(), Area::Tunnel(_))
                && matches!(dwarf.pose, Pose::Dig | Pose::Build)
            {
                let foot = interior.positions[&dwarf.id];
                assert!(
                    interior.can_stand(foot + Vec3::Y * EYE_HEIGHT),
                    "{} at {foot:?}",
                    dwarf.id
                );
                assert!(
                    interior.focus(foot).is_some(),
                    "{} must be approachable",
                    dwarf.id
                );
                assert!((foot.x.abs() - 11.6).abs() < 0.01);
                checked += 1;
            }
        }
        assert_eq!(checked, 5);
    }

    #[test]
    fn existing_rooms_keep_their_floor_when_live_groups_disappear() {
        let mut scene = scene(&snapshot());
        let mut plan = Plan::default();
        World::inside(&scene, &mut plan, 0);
        let before = plan.slots.clone();
        scene.tunnels.reverse();
        scene.tunnels.pop();
        World::inside(&scene, &mut plan, 0);
        assert_eq!(before, plan.slots);
    }
}
