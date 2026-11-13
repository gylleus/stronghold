//! Bounded procedural effects. Geometry is rebuilt only while the 3D view is visible.
use glam::Vec3;

use super::{
    camera::{Camera, ray_box},
    gpu::Vertex,
    world::{MAX_DWARVES, World, quad},
};
use crate::{
    model::NodeState,
    ui::farm::{
        layout::{Dwarf, Pose, Scene},
        rot,
    },
};

const EFFECT_RANGE: f32 = 20.0;
const MAX_MINERS: usize = 32;
const MAX_TORCHES: usize = 24;

impl World {
    pub fn file_activity_mesh(
        &self,
        scene: &Scene,
        camera: &Camera,
        activity: &crate::ui::farm::carts::Activity,
        now: f64,
        still: bool,
    ) -> Vec<Vertex> {
        use crate::{file_activity::Kind, ui::farm::carts::DURATION};
        let mut out = Vec::new();
        for dwarf in scene.dwarves.iter().filter(|d| {
            crate::ui::farm::carts::room(scene, &d.id)
                == Some(super::super::layout::TunnelKey::AttentionQueue)
        }) {
            let at = self.foot(dwarf) + Vec3::Y;
            if !self.effect_visible(at, camera) {
                continue;
            }
            if still {
                if let Some((_, kind)) = activity.streams().find(|(id, _)| **id == dwarf.id) {
                    parcel(
                        &mut out,
                        at + camera.right() * 0.3,
                        camera,
                        crate::ui::farm::carts::cargo::Cargo::for_event(kind, 0),
                        0.7,
                    );
                }
            } else if let Some(f) = activity.flights.iter().find(|f| f.actor == dwarf.id) {
                let age = ((now - f.start) / DURATION).clamp(0.0, 1.0) as f32;
                for (phase, alpha) in crate::ui::farm::carts::stream_parcels(age) {
                    let phase = if f.kind == Kind::Write {
                        phase
                    } else {
                        1.0 - phase
                    };
                    parcel(
                        &mut out,
                        at + camera.right() * (0.2 + phase * 0.5),
                        camera,
                        f.cargo,
                        alpha * 0.8,
                    );
                }
                log::trace!(target: "stronghold::activity", "drawn-3d actor={} kind={:?} surface=true", dwarf.id.0, f.kind);
            }
        }
        if still {
            for (id, kind) in activity.streams() {
                let Some(key) = crate::ui::farm::carts::room(scene, id) else {
                    continue;
                };
                let (Some(cart), Some(dwarf)) = (self.carts.get(&key), scene.dwarf(id)) else {
                    continue;
                };
                for at in [*cart, self.foot(dwarf) + Vec3::Y] {
                    if self.effect_visible(at, camera) {
                        parcel(
                            &mut out,
                            at,
                            camera,
                            crate::ui::farm::carts::cargo::Cargo::for_event(kind, 0),
                            0.75,
                        );
                    }
                }
            }
            return out;
        }
        for (key, mark) in activity.writes.iter().take(32) {
            let Some(at) = self.carts.get(key) else {
                continue;
            };
            if !self.effect_visible(*at, camera) {
                continue;
            }
            let fade = ((mark.until - now) / 0.25).clamp(0.0, 1.0) as f32;
            chip(
                &mut out,
                *at + Vec3::Y * 0.2,
                0.13,
                [0.96, 0.78, 0.41, fade],
                true,
            );
            chip(
                &mut out,
                *at + Vec3::new(0.26, 0.4, 0.0),
                0.055,
                [0.96, 0.78, 0.41, fade],
                true,
            );
        }
        for flight in &activity.flights {
            let (Some(cart), Some(dwarf)) =
                (self.carts.get(&flight.tunnel), scene.dwarf(&flight.actor))
            else {
                continue;
            };
            let actor = self.foot(dwarf) + Vec3::Y;
            let age = ((now - flight.start) / DURATION).clamp(0.0, 1.0) as f32;
            let fade = ((1.0 - age) / 0.28).min(1.0);
            let color = if flight.kind == Kind::Write {
                [0.96, 0.78, 0.41, fade]
            } else {
                [0.57, 0.75, 0.72, fade * 0.7]
            };
            if still {
                for at in [*cart, actor] {
                    if self.effect_visible(at, camera) {
                        parcel(&mut out, at, camera, flight.cargo, color[3]);
                    }
                }
            } else {
                let (from, to) = if flight.kind == Kind::Write {
                    (actor, *cart)
                } else {
                    (*cart, actor)
                };
                for (phase, alpha) in crate::ui::farm::carts::stream_parcels(age) {
                    let head = from.lerp(to, phase)
                        + Vec3::Y * (std::f32::consts::PI * phase).sin() * 0.15;
                    if self.effect_visible(head, camera) {
                        parcel(&mut out, head, camera, flight.cargo, alpha);
                        log::trace!(target: "stronghold::activity", "drawn-3d actor={} kind={:?}", flight.actor.0, flight.kind);
                    }
                }
                if flight.kind == Kind::Search && self.effect_visible(*cart, camera) {
                    chip(
                        &mut out,
                        *cart + Vec3::X * (age - 0.5) * 0.7,
                        0.05,
                        color,
                        true,
                    );
                }
            }
        }
        out
    }

    pub(super) fn command_center(
        &self,
        dwarf: &Dwarf,
        now: f64,
        still: bool,
        cheers: &crate::ui::farm::pr_cheer::Cheers,
    ) -> Vec3 {
        let lift = crate::ui::farm::landing::lift(dwarf, now, still)
            + cheers
                .frame(&dwarf.id, now, still)
                .map_or(0.0, |f| f.lift());
        self.foot(dwarf) + Vec3::Y * self.body_height(dwarf) * (0.5 + lift)
    }

    pub(super) fn command_mesh(
        &self,
        scene: &Scene,
        camera: &Camera,
        commands: &crate::ui::farm::command_pulses::Pulses,
        now: f64,
        still: bool,
        cheers: &crate::ui::farm::pr_cheer::Cheers,
    ) -> Vec<Vertex> {
        let mut out = Vec::new();
        for dwarf in scene.dwarves.iter().take(MAX_DWARVES) {
            let Some(frame) = commands.frame(&dwarf.id, now, still) else {
                continue;
            };
            let at = self.command_center(dwarf, now, still, cheers) - camera.forward() * 0.02;
            if !self.effect_visible(at, camera) {
                continue;
            }
            let color = frame
                .color
                .to_srgba_unmultiplied()
                .map(|v| v as f32 / 255.0);
            let right = camera.right();
            if still {
                let p = at + right * 0.3;
                quad(
                    &mut out,
                    [
                        p,
                        p + right * 0.1,
                        p + right * 0.1 + Vec3::Y * 0.035,
                        p + Vec3::Y * 0.035,
                    ],
                    [[-4.0; 2]; 4],
                    color,
                );
            } else {
                let radius = frame.radius * self.body_height(dwarf) * 0.65;
                for n in 0..16 {
                    let a = n as f32 * std::f32::consts::TAU / 16.0;
                    let b = (n + 1) as f32 * std::f32::consts::TAU / 16.0;
                    let axis = |angle: f32| right * angle.cos() + Vec3::Y * angle.sin();
                    quad(
                        &mut out,
                        [
                            at + axis(a) * radius,
                            at + axis(b) * radius,
                            at + axis(b) * (radius + 0.025),
                            at + axis(a) * (radius + 0.025),
                        ],
                        [[-4.0; 2]; 4],
                        color,
                    );
                }
            }
        }
        out
    }

    /// [`rot::frame`]'s motes for each risen dwarf, as flat quads facing the camera.
    pub(super) fn rot_mesh(
        &self,
        scene: &Scene,
        camera: &Camera,
        now: f64,
        still: bool,
        cheers: &crate::ui::farm::pr_cheer::Cheers,
    ) -> Vec<Vertex> {
        let mut out = Vec::new();
        let now_ms = crate::ui::farm::now_ms();
        for dwarf in scene.dwarves.iter().take(MAX_DWARVES) {
            let Some(risen) = dwarf
                .risen
                .as_ref()
                .filter(|_| self.rot_visible(dwarf, camera))
            else {
                continue;
            };
            let height = self.body_height(dwarf);
            let foot = self.command_center(dwarf, now, still, cheers) - Vec3::Y * height * 0.5;
            let key = dwarf.id.as_str();
            let action =
                crate::ui::farm::dwarf_action(dwarf, false, dwarf.pose == Pose::Carry, false);
            let mut motes = rot::frame(&rot::Rot {
                seed: crate::ui::dwarf::seed_of(key),
                t: crate::ui::farm::art::clock(key, now),
                // Billboards stand still, and only nearby ones get effects: flies always show.
                walking: false,
                lying: action.lying(),
                height: rot::FLY_MIN_HEIGHT,
                risen_s: (now_ms - risen.risen_at_ms) as f64 / 1000.0,
                still,
            });
            motes.iter_mut().for_each(|m| m.alpha *= dwarf.alpha);
            let dir = if dwarf.facing_right { 1.0 } else { -1.0 };
            let right = camera.right();
            let place = |v: glam::Vec2| {
                foot + right * v.x * dir * height - Vec3::Y * v.y * height - camera.forward() * 0.02
            };
            for mote in &motes {
                let color = mote
                    .color()
                    .to_srgba_unmultiplied()
                    .map(|v| v as f32 / 255.0);
                if let rot::Kind::Stink { .. } = mote.kind {
                    let line = mote.line().map(|p| place(glam::Vec2::new(p.x, p.y)));
                    for pair in line.windows(2) {
                        let across = (pair[1] - pair[0])
                            .cross(camera.forward())
                            .normalize_or_zero()
                            * height
                            * 0.01;
                        quad(
                            &mut out,
                            [
                                pair[0] - across,
                                pair[0] + across,
                                pair[1] + across,
                                pair[1] - across,
                            ],
                            [[-4.0; 2]; 4],
                            color,
                        );
                    }
                    continue;
                }
                let at = place(glam::Vec2::new(mote.at.x, mote.at.y));
                let r = mote.size * height;
                let flat = if mote.kind == rot::Kind::Smoke {
                    rot::SMOKE_FLAT
                } else {
                    1.0
                };
                let (x, y) = (right * r, Vec3::Y * r * flat);
                quad(
                    &mut out,
                    [at - x - y, at + x - y, at + x + y, at - x + y],
                    [[-4.0; 2]; 4],
                    color,
                );
            }
        }
        out
    }

    /// Eight nearby lamps keep fragment cost independent of the size of the hold.
    pub fn lights(&self, camera: &Camera, time: f32) -> [[f32; 4]; 8] {
        let mut nearby: Vec<_> = self
            .torches
            .iter()
            .filter(|at| (at.y - camera.eye().y).abs() < 3.0)
            .collect();
        nearby.sort_by(|a, b| {
            a.distance_squared(camera.eye())
                .total_cmp(&b.distance_squared(camera.eye()))
        });
        let mut lights = [[0.0; 4]; 8];
        for (lamp, at) in lights.iter_mut().zip(nearby) {
            let flicker = 1.0 + 0.08 * (time * 7.0 + at.x * 1.7 + at.z).sin();
            *lamp = [at.x, at.y, at.z, flicker];
        }
        lights
    }

    pub(super) fn effect_visible(&self, at: Vec3, camera: &Camera) -> bool {
        let delta = at - camera.eye();
        delta.length_squared() < EFFECT_RANGE * EFFECT_RANGE
            && (!camera.first_person || (delta.y.abs() < 3.5 && camera.forward().dot(delta) > -1.0))
            && self.unobstructed(camera.eye(), at)
    }

    fn active_miner(&self, dwarf: &Dwarf, camera: &Camera) -> bool {
        dwarf.state == NodeState::Working
            && matches!(dwarf.pose, Pose::Dig | Pose::Build)
            && dwarf.alpha > 0.5
            && self.effect_visible(self.foot(dwarf) + Vec3::Y, camera)
    }

    pub fn has_visible_effects(&self, scene: &Scene, camera: &Camera) -> bool {
        self.torches
            .iter()
            .any(|at| self.effect_visible(*at + Vec3::Y * 0.35, camera))
            || scene
                .dwarves
                .iter()
                .take(MAX_DWARVES)
                .any(|d| self.active_miner(d, camera) || self.rot_visible(d, camera))
    }

    /// Whether `dwarf` is risen and near enough to give off rot.
    fn rot_visible(&self, dwarf: &Dwarf, camera: &Camera) -> bool {
        dwarf.risen.is_some()
            && dwarf.alpha > 0.0
            && self.effect_visible(
                self.foot(dwarf) + Vec3::Y * self.body_height(dwarf) * 0.5,
                camera,
            )
    }

    pub fn animated_mesh(&self, scene: &Scene, camera: &Camera, time: f32) -> Vec<Vertex> {
        let mut out = Vec::new();
        for at in self
            .torches
            .iter()
            .filter(|at| self.effect_visible(**at + Vec3::Y * 0.35, camera))
            .take(MAX_TORCHES)
        {
            let phase = time * 8.0 + at.x * 2.0 + at.z;
            let sway = camera.right() * (phase.sin() * 0.045);
            flame(
                &mut out,
                *at + sway,
                camera.right(),
                0.17,
                0.42 + phase.cos() * 0.07,
                [1.0, 0.39, 0.035, 1.0],
            );
            flame(
                &mut out,
                *at + (camera.eye() - *at).normalize_or_zero() * 0.025 + sway * 0.5,
                camera.right(),
                0.08,
                0.26,
                [1.0, 0.88, 0.30, 1.0],
            );
            for i in 0..3 {
                let age = (time * 0.55 + i as f32 * 0.33 + at.x * 0.12).rem_euclid(1.0);
                let p = *at
                    + Vec3::Y * (0.25 + age * 0.75)
                    + Vec3::new((phase + i as f32).sin(), 0.0, phase.cos()) * age * 0.13;
                chip(
                    &mut out,
                    p,
                    0.018 * (1.0 - age * 0.7),
                    [1.0, 0.66, 0.12, 1.0],
                    true,
                );
            }
        }
        for dwarf in scene
            .dwarves
            .iter()
            .take(MAX_DWARVES)
            .filter(|d| self.active_miner(d, camera))
            .take(MAX_MINERS)
        {
            let base = self.foot(dwarf);
            let direction = Vec3::X * if base.x < 0.0 { -1.0 } else { 1.0 };
            let hand = base + Vec3::Y * 0.95 + direction * 0.30;
            let seed = dwarf
                .id
                .as_str()
                .bytes()
                .fold(0_u32, |a, b| a.wrapping_mul(31).wrapping_add(b.into()));
            let phase = (time * 1.3 + (seed % 100) as f32 * 0.01).rem_euclid(1.0);
            // Lift slowly, strike sharply, then rest at the face before the next swing.
            let lift = if phase < 0.48 {
                phase / 0.48
            } else if phase < 0.64 {
                (0.64 - phase) / 0.16
            } else {
                0.0
            };
            let tip = hand + direction * (0.75 - lift * 0.5) + Vec3::Y * (0.03 + lift * 0.85);
            beam(
                &mut out,
                hand - direction * 0.2,
                tip,
                0.055,
                [0.58, 0.34, 0.15, 1.0],
            );
            let head = (tip - hand).normalize().cross(Vec3::Z) * 0.28;
            beam(
                &mut out,
                tip - head,
                tip + head,
                0.085,
                [0.70, 0.76, 0.79, 1.0],
            );
            let origin = base + Vec3::Y * 1.0;
            let hit = self
                .blocks
                .iter()
                .filter(|b| b.rock)
                .filter_map(|b| {
                    ray_box(origin, direction, b.min, b.max)
                        .filter(|distance| *distance > 0.2 && *distance < 2.0)
                })
                .min_by(f32::total_cmp);
            if let Some(distance) = hit {
                // Bursts begin with the downstroke, then fall and vanish within half a second.
                let age = (phase - 0.62).rem_euclid(1.0) / 1.3;
                if age < 0.42 {
                    let impact = origin + direction * (distance - 0.04);
                    for i in 0..8 {
                        let angle = i as f32 * 2.399 + (seed % 7) as f32;
                        let velocity = -direction * (0.65 + (i % 3) as f32 * 0.35)
                            + Vec3::Y * (1.2 + angle.sin() * 0.7)
                            + Vec3::Z * angle.cos() * 1.1;
                        let position = impact + velocity * age - Vec3::Y * age * age * 4.0;
                        let spark = i < 3;
                        let color = if spark {
                            [1.0, 0.80, 0.29, 1.0]
                        } else {
                            [0.60, 0.55, 0.43, 1.0]
                        };
                        chip(
                            &mut out,
                            position,
                            (if spark { 0.024 } else { 0.045 }) * (1.0 - age),
                            color,
                            spark,
                        );
                    }
                }
            }
        }
        out
    }
}

fn flame(out: &mut Vec<Vertex>, at: Vec3, right: Vec3, width: f32, height: f32, color: [f32; 4]) {
    quad(
        out,
        [
            at - right * width,
            at + right * width,
            at + Vec3::Y * height,
            at - right * width,
        ],
        [[-4.0; 2]; 4],
        color,
    );
}

fn parcel(
    out: &mut Vec<Vertex>,
    center: Vec3,
    camera: &Camera,
    cargo: crate::ui::farm::carts::cargo::Cargo,
    alpha: f32,
) {
    let pixel = 0.035;
    let right = camera.right() * pixel;
    let up = Vec3::Y * pixel;
    for (x, y, color) in cargo.cells() {
        let top = center + right * (x as f32 - 4.5) + up * (4.5 - y as f32);
        let [r, g, b, _] = color.to_array();
        quad(
            out,
            [top, top - up, top + right - up, top + right],
            [[-4.0; 2]; 4],
            [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, alpha],
        );
    }
}

fn chip(out: &mut Vec<Vertex>, at: Vec3, size: f32, color: [f32; 4], emissive: bool) {
    let top = at + Vec3::Y * size;
    let bottom = at - Vec3::Y * size;
    let ring = [
        at + Vec3::X * size,
        at + Vec3::Z * size,
        at - Vec3::X * size,
        at - Vec3::Z * size,
    ];
    for i in 0..4 {
        quad(
            out,
            [top, ring[i], bottom, ring[(i + 1) % 4]],
            [[if emissive { -4.0 } else { -3.0 }; 2]; 4],
            color,
        );
    }
}

fn beam(out: &mut Vec<Vertex>, a: Vec3, b: Vec3, width: f32, color: [f32; 4]) {
    let axis = (b - a).normalize_or_zero();
    let across = Vec3::Z * width;
    let other = axis.cross(Vec3::Z) * width;
    let corners = [
        -across - other,
        across - other,
        across + other,
        -across + other,
    ];
    for i in 0..4 {
        let next = (i + 1) % 4;
        quad(
            out,
            [
                a + corners[i],
                a + corners[next],
                b + corners[next],
                b + corners[i],
            ],
            [[-2.0; 2]; 4],
            color,
        );
    }
    quad(out, corners.map(|p| a + p), [[-2.0; 2]; 4], color);
    quad(out, corners.map(|p| b + p), [[-2.0; 2]; 4], color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::farm::layout_tests::{scene, snapshot};

    #[test]
    fn risen_dwarves_give_off_the_farm_rot_frame_and_hold_still_when_reduced() {
        use crate::ui::farm::pr_cheer::Cheers;
        let mut scene = scene(&snapshot());
        scene
            .dwarves
            .retain(|d| d.kind == crate::model::NodeKind::Terminal);
        let mut world = World::new(&scene, 0);
        world.blocks.clear();
        world.torches.clear();
        let dwarf = &scene.dwarves[0];
        let at = world.foot(dwarf) + Vec3::Y * world.body_height(dwarf) * 0.5;
        let camera = Camera {
            position: (at + Vec3::Z * 3.0).into(),
            look_yaw: 0.0,
            look_pitch: 0.0,
            first_person: true,
            ..Default::default()
        };
        let cheers = Cheers::default();
        assert!(
            world
                .rot_mesh(&scene, &camera, 1.0, false, &cheers)
                .is_empty()
        );
        assert!(!world.has_visible_effects(&scene, &camera));
        scene.dwarves[0].risen = Some(crate::risen::RisenAgent {
            node_id: scene.dwarves[0].id.to_string(),
            handle: "loose".into(),
            ghost_id: "ghost".into(),
            original_node_id: "term:old".into(),
            name: "Grimdok Coalbeard".into(),
            label: "loose".into(),
            risen_at_ms: 0,
            died_at_ms: 0,
        });
        assert!(world.has_visible_effects(&scene, &camera));
        let moving = world.rot_mesh(&scene, &camera, 1.0, false, &cheers);
        assert!(!moving.is_empty());
        let places = |mesh: Vec<Vertex>| mesh.iter().map(|v| v.position).collect::<Vec<_>>();
        assert_ne!(
            places(moving),
            places(world.rot_mesh(&scene, &camera, 1.5, false, &cheers))
        );
        // Reduced motion: one fly and two stink lines of five segments, the same every frame.
        let still = world.rot_mesh(&scene, &camera, 1.0, true, &cheers);
        assert_eq!(still.len(), 6 * 11);
        assert_eq!(
            places(still),
            places(world.rot_mesh(&scene, &camera, 9.0, true, &cheers))
        );
    }

    #[test]
    fn command_ring_uses_the_same_outcome_and_reduced_motion_frame() {
        use crate::ui::farm::{command_pulses::Pulses, pr_cheer::Cheers};
        let scene = scene(&snapshot());
        let dwarf = scene
            .dwarves
            .iter()
            .find(|d| crate::ui::farm::command_pulses::eligible(&scene, d))
            .unwrap();
        let mut world = World::new(&scene, 0);
        world.blocks.clear();
        let at = world.foot(dwarf) + Vec3::Y * world.body_height(dwarf) * 0.5;
        let camera = Camera {
            position: (at + Vec3::Z * 3.0).into(),
            look_yaw: 0.0,
            look_pitch: 0.0,
            first_person: true,
            ..Default::default()
        };
        let mut pulses = Pulses::default();
        let cheers = Cheers::default();
        pulses.push(dwarf.id.clone(), true, 0.0);
        pulses.tick(0.0, |_| true);
        let success = world.command_mesh(&scene, &camera, &pulses, 0.1, false, &cheers);
        assert_eq!(success.len(), 96);
        pulses.push(dwarf.id.clone(), false, 0.1);
        let failure = world.command_mesh(&scene, &camera, &pulses, 0.1, false, &cheers);
        assert_ne!(success[0].color, failure[0].color);
        let still = world.command_mesh(&scene, &camera, &pulses, 0.2, true, &cheers);
        assert_eq!(still.len(), 6);
        assert!(
            world
                .command_mesh(&scene, &camera, &pulses, 0.5, false, &cheers)
                .is_empty()
        );
    }

    #[test]
    fn file_carts_share_tunnel_identity_and_reduced_motion_stays_at_endpoints() {
        use crate::{
            file_activity::Kind,
            ui::farm::carts::{self, Activity},
        };
        let scene = scene(&snapshot());
        let actor = scene
            .dwarves
            .iter()
            .find(|d| carts::room(&scene, &d.id).is_some())
            .unwrap();
        let key = carts::room(&scene, &actor.id).unwrap();
        let mut world = World::inside(&scene, &mut super::super::interior::Plan::default(), 0);
        assert_eq!(world.carts.len(), carts::positions(&scene).len());
        let cart = world.carts[&key];
        world.blocks.clear();
        let camera = Camera {
            position: (cart + Vec3::Z * 3.0).into(),
            look_yaw: 0.0,
            ..Default::default()
        };
        let mut activity = Activity::default();
        activity.push(actor.id.clone(), Kind::Write, 0.0);
        activity.tick(0.2, |id| carts::room(&scene, id));
        let before = world.file_activity_mesh(&scene, &camera, &activity, 0.3, true);
        let after = world.file_activity_mesh(&scene, &camera, &activity, 0.4, true);
        assert!(!before.is_empty());
        assert_eq!(
            before.iter().map(|v| v.position).collect::<Vec<_>>(),
            after.iter().map(|v| v.position).collect::<Vec<_>>()
        );
        activity.tick(2.0, |id| carts::room(&scene, id));
        assert!(
            world
                .file_activity_mesh(&scene, &camera, &activity, 2.0, true)
                .is_empty()
        );
    }

    #[test]
    fn mining_effects_follow_work_state_and_stop_behind_walls() {
        let mut scene = scene(&snapshot());
        scene.dwarves.truncate(1);
        scene.dwarves[0].state = NodeState::Working;
        scene.dwarves[0].pose = Pose::Dig;
        scene.dwarves[0].alpha = 1.0;
        let at = super::super::world::foot(&scene.dwarves[0]);
        let mut world = World::new(&scene, 0);
        world.blocks.clear();
        world.torches.clear();
        let camera = Camera {
            position: (at + Vec3::new(0.0, 1.2, 3.0)).into(),
            look_yaw: 0.0,
            ..Default::default()
        };
        assert!(!world.animated_mesh(&scene, &camera, 0.0).is_empty());
        scene.dwarves[0].state = NodeState::Idle;
        assert!(world.animated_mesh(&scene, &camera, 0.0).is_empty());
        scene.dwarves[0].state = NodeState::Working;
        world.block(
            at + Vec3::new(-2.0, 0.0, 1.0),
            at + Vec3::new(2.0, 3.0, 1.2),
            [1.0; 4],
            None,
        );
        assert!(!world.has_visible_effects(&scene, &camera));
    }

    #[test]
    fn nearest_lights_are_bounded_and_exclude_other_floors() {
        let scene = scene(&snapshot());
        let mut world = World::new(&scene, 0);
        world.torches = (0..20).map(|i| Vec3::new(i as f32, 1.8, 0.0)).collect();
        world.torches.push(Vec3::new(0.0, -3.0, 0.0));
        let camera = Camera {
            position: [0.0, 1.55, 1.0],
            ..Default::default()
        };
        let lights = world.lights(&camera, 2.0);
        assert_eq!(lights[0][0], 0.0);
        assert_eq!(lights[7][0], 7.0);
        assert!(lights.iter().all(|light| light[1] == 1.8 && light[3] > 0.9));
    }

    #[test]
    fn flame_geometry_stays_bounded_with_many_torches() {
        let mut scene = scene(&snapshot());
        scene.dwarves.clear();
        let mut world = World::new(&scene, 0);
        world.blocks.clear();
        world.torches = vec![Vec3::new(0.0, 1.5, 0.0); 1000];
        let camera = Camera {
            position: [0.0, 1.55, 3.0],
            look_yaw: 0.0,
            ..Default::default()
        };
        let vertices = world.animated_mesh(&scene, &camera, 0.5);
        assert_eq!(vertices.len(), MAX_TORCHES * (12 + 3 * 24));
        assert!(
            vertices
                .iter()
                .all(|v| v.position.iter().all(|p| p.is_finite()))
        );
    }

    #[test]
    fn mining_bursts_follow_impact_and_require_reachable_rock() {
        let mut scene = scene(&snapshot());
        scene.dwarves.truncate(1);
        // A phase-zero identity makes the lift and impact instants deterministic.
        scene.dwarves[0].id = crate::model::NodeId("d".into());
        scene.dwarves[0].state = NodeState::Working;
        scene.dwarves[0].pose = Pose::Dig;
        scene.dwarves[0].alpha = 1.0;
        let at = super::super::world::foot(&scene.dwarves[0]);
        let direction = Vec3::X * if at.x < 0.0 { -1.0 } else { 1.0 };
        let camera = Camera {
            position: (at + Vec3::new(0.0, 1.2, 3.0)).into(),
            look_yaw: 0.0,
            ..Default::default()
        };
        let mut world = World::new(&scene, 0);
        world.blocks.clear();
        world.torches.clear();
        let face = at + direction * 1.2 + Vec3::Y;
        world.block(
            face - Vec3::splat(0.2),
            face + Vec3::splat(0.2),
            [0.4; 4],
            None,
        );
        world.blocks.last_mut().unwrap().rock = true;
        let impact = world.animated_mesh(&scene, &camera, 0.75 / 1.3);
        assert!(
            impact.iter().any(|v| v.uv[0] == -4.0),
            "impact throws emissive sparks"
        );
        assert!(
            impact.iter().any(|v| v.uv[0] == -3.0),
            "impact throws stone chips"
        );
        let lift = world.animated_mesh(&scene, &camera, 0.4 / 1.3);
        assert!(
            lift.iter().all(|v| v.uv[0] == -2.0),
            "lift only draws the tool"
        );
        let block = &mut world.blocks[0];
        block.min += direction * 2.0;
        block.max += direction * 2.0;
        let distant = world.animated_mesh(&scene, &camera, 0.75 / 1.3);
        assert!(
            distant.iter().all(|v| v.uv[0] == -2.0),
            "distant rock cannot produce an impact"
        );
        world.blocks.clear();
        let empty = world.animated_mesh(&scene, &camera, 0.75 / 1.3);
        assert!(
            empty.iter().all(|v| v.uv[0] == -2.0),
            "swinging in air cannot produce an impact"
        );
    }
}
