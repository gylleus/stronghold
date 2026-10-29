//! One setting-owned Inspector, sharing the hold's galleries and ladders with its dwarves.
use super::{
    Placed,
    layout::{Dwarf, Scene, Spot, TunnelKey},
    motion,
};
use crate::model::NodeId;
use eframe::egui::{Color32, Painter, Pos2, Rect, Stroke, pos2, vec2};
use std::hash::{Hash, Hasher};

pub(super) const IDLE_ID: &str = "hold:inspector";
const SEED: usize = 17;
const PAUSE_S: f64 = 2.5;

pub(super) fn idle_id() -> NodeId {
    NodeId(IDLE_ID.into())
}

/// Follow the current dossier's target, including while the Inspector walks over.
pub(super) fn paint_examination(
    painter: &Painter,
    scene: &Scene,
    placed: &[Placed],
    now: f64,
    still: bool,
) {
    let Some(target) = scene.dwarves.iter().find_map(|d| {
        if d.kind == crate::model::NodeKind::Inspector
            && let Spot::Trail(target, _) = &d.spot
        {
            Some(target)
        } else {
            None
        }
    }) else {
        return;
    };
    let Some((dwarf, at)) = scene
        .dwarves
        .iter()
        .zip(placed)
        .find(|(d, _)| &d.id == target)
    else {
        return;
    };
    let size = dwarf.size;
    let phase = if still {
        0.5
    } else {
        (now as f32 * 1.8).sin() * 0.5 + 0.5
    };
    let ink = Color32::from_rgb(246, 207, 116);
    let stroke = Stroke::new(scene.px.max(1.0), ink);
    let focus = Rect::from_center_size(at.pos, vec2(size * 0.92, size * 0.96));
    let arm = size * 0.18;
    for (corner, dx, dy) in [
        (focus.left_top(), 1.0, 1.0),
        (focus.right_top(), -1.0, 1.0),
        (focus.left_bottom(), 1.0, -1.0),
        (focus.right_bottom(), -1.0, -1.0),
    ] {
        painter.line_segment([corner + vec2(dx * arm, 0.0), corner], stroke);
        painter.line_segment([corner, corner + vec2(0.0, dy * arm)], stroke);
    }
    // A narrow light sweep rather than a flashing whole-body highlight.
    let y = focus.top() + focus.height() * (0.15 + phase * 0.7);
    painter.rect_filled(
        Rect::from_center_size(pos2(at.pos.x, y), vec2(focus.width(), size * 0.12)),
        0.0,
        ink.gamma_multiply(0.12),
    );
    painter.line_segment(
        [pos2(focus.left(), y), pos2(focus.right(), y)],
        Stroke::new(scene.px, ink.gamma_multiply(0.45)),
    );
    let lens = at.pos + vec2(-size * 0.22, -size * 0.72);
    let radius = size * 0.17;
    let handle_start = lens + vec2(radius * 0.7, radius * 0.7);
    let handle_end = lens + vec2(radius * 1.65, radius * 1.65);
    painter.circle_filled(lens, radius * 1.5, ink.gamma_multiply(0.06 + phase * 0.06));
    painter.line_segment(
        [handle_start, handle_end],
        Stroke::new(scene.px * 2.5, Color32::from_rgb(39, 32, 25)),
    );
    painter.line_segment([handle_start, handle_end], Stroke::new(scene.px * 1.4, ink));
    painter.circle_filled(lens, radius, Color32::from_rgb(39, 45, 43));
    painter.circle_stroke(lens, radius, stroke);
    painter.line_segment(
        [
            lens + vec2(-radius * 0.45, 0.0),
            lens + vec2(-radius * 0.1, -radius * 0.4),
        ],
        Stroke::new(scene.px, Color32::from_rgb(255, 242, 207)),
    );
}

pub(super) fn post(scene: &Scene) -> Pos2 {
    scene.storage.center_bottom() - vec2(0.0, scene.cell() * 0.5)
}

/// Stay on the target's row, including the room's leftmost slot. A hidden target is never
/// passed here: layout falls back to patrol, including when its resting room is collapsed.
pub(super) fn beside(scene: &Scene, target: &Dwarf) -> Pos2 {
    let left = target.pos - vec2(scene.cell() * 0.65, 0.0);
    let right = target.pos + vec2(scene.cell() * 0.65, 0.0);
    let room = match scene.destination(target) {
        Spot::Mouth(key, _) | Spot::Chamber(key, _) => {
            scene.tunnels.iter().find(|t| &t.key == key).map(|t| {
                Rect::from_min_max(
                    pos2(scene.tunnel_ladder(t).left(), t.chamber.top()),
                    t.chamber.max,
                )
            })
        }
        Spot::Audience(_) => scene.audience,
        Spot::Storage(_) => Some(scene.storage),
        Spot::Landing(_) => Some(scene.landing),
        Spot::Comms => scene.comms.map(|r| r.chamber),
        Spot::Ledger => scene.ledger,
        Spot::King => Some(scene.throne_hall),
        Spot::Trail(..) => None,
    };
    if room.is_some_and(|r| !r.shrink(scene.px).contains(left) && r.contains(right)) {
        right
    } else {
        left
    }
}

#[derive(Clone, PartialEq)]
struct Stop {
    spot: Spot,
    pos: Pos2,
}

struct Leg {
    path: Vec<Pos2>,
    length: f32,
}
impl Leg {
    fn new(path: Vec<Pos2>) -> Self {
        Self {
            length: motion::path_length(&path),
            path,
        }
    }
    fn duration(&self, speed: f32) -> f64 {
        f64::from(self.length / speed).max(0.1)
    }
    fn sample(&self, since: f64, speed: f32) -> Placed {
        self.sample_mapped(since, speed, |p| p)
    }
    fn sample_mapped(&self, since: f64, speed: f32, map: impl Fn(Pos2) -> Pos2) -> Placed {
        let t = (since / self.duration(speed)) as f32;
        if t >= 1.0 || self.length <= f32::EPSILON {
            return Placed {
                pos: map(*self.path.last().unwrap_or(&Pos2::ZERO)),
                heading: None,
            };
        }
        let mut left = self.length * motion::ease(t);
        for pair in self.path.windows(2) {
            let length = pair[0].distance(pair[1]);
            if left <= length && length > f32::EPSILON {
                let from = map(pair[0]);
                let to = map(pair[1]);
                return Placed {
                    pos: from.lerp(to, left / length),
                    heading: (t < 1.0).then_some(to - from),
                };
            }
            left -= length;
        }
        Placed {
            pos: map(*self.path.last().unwrap_or(&Pos2::ZERO)),
            heading: None,
        }
    }
}

/// Geometry, stops and all patrol legs are rebuilt only when the hold layout changes.
/// A visit/interruption builds one connecting route; animation reuses its segments.
#[derive(Default)]
pub(super) struct Patrol {
    /// Captured before room animation; only replaced when the destination layout changes.
    settled: Option<(u64, Scene)>,
    geometry: Option<u64>,
    scene: Option<Scene>,
    stops: Vec<Stop>,
    legs: Vec<Leg>,
    next: usize,
    start_s: f64,
    connection: Option<Leg>,
    target: Option<Stop>,
    initialized: bool,
}

impl Patrol {
    pub(super) fn prepare(&mut self, scene: &Scene) {
        if !scene
            .dwarves
            .iter()
            .any(|d| d.kind == crate::model::NodeKind::Inspector)
        {
            *self = Self::default();
            return;
        }
        let key = geometry(scene);
        if self
            .settled
            .as_ref()
            .is_none_or(|(before, _)| *before != key)
        {
            self.settled = Some((key, scene.clone()));
        }
    }

    pub(super) fn advance(
        &mut self,
        drawn: &Scene,
        dwarf: &Dwarf,
        now: f64,
        still: bool,
    ) -> Placed {
        let Some((key, settled)) = self.settled.take() else {
            return self.advance_settled(drawn, dwarf, drawn.destination(dwarf), now, still);
        };
        // Dwarf destinations still belong to layout, even though room frames now interpolate.
        let at = self.advance_settled(&settled, dwarf, drawn.destination(dwarf), now, still);
        let placed = if geometry(drawn) == key {
            at
        } else if still {
            Placed {
                pos: project(at.pos, &settled, drawn),
                ..at
            }
        } else {
            self.leg()
                .sample_mapped(now - self.start_s, self.speed(), |p| {
                    project(p, &settled, drawn)
                })
        };
        self.settled = Some((key, settled));
        placed
    }

    fn advance_settled(
        &mut self,
        scene: &Scene,
        dwarf: &Dwarf,
        destination: &Spot,
        now: f64,
        still: bool,
    ) -> Placed {
        let target = matches!(dwarf.spot, Spot::Trail(..)).then(|| Stop {
            spot: destination.clone(),
            pos: dwarf.pos,
        });
        let key = geometry(scene);
        let changed = self.geometry != Some(key);
        let old = self.initialized.then(|| self.sample(now));
        let old_spot = self
            .target
            .as_ref()
            .or_else(|| self.stops.get(self.next))
            .map(|s| s.spot.clone())
            .unwrap_or(Spot::Storage(usize::MAX));
        if changed {
            self.stops = stops(scene);
            self.legs = (0..self.stops.len())
                .map(|i| {
                    let a = &self.stops[(i + self.stops.len() - 1) % self.stops.len()];
                    let b = &self.stops[i];
                    Leg::new(motion::route(a.pos, b.pos, &a.spot, &b.spot, scene))
                })
                .collect();
            self.next %= self.stops.len();
            self.geometry = Some(key);
        }
        if changed || target != self.target || !self.initialized {
            let destination = target.as_ref().unwrap_or(&self.stops[self.next]);
            let from = old.map_or(post(scene), |p| p.pos);
            let path = if changed && let Some(before) = &self.scene {
                motion::route(
                    project(from, before, scene),
                    destination.pos,
                    &old_spot,
                    &destination.spot,
                    scene,
                )
            } else {
                motion::route(from, destination.pos, &old_spot, &destination.spot, scene)
            };
            self.connection = Some(Leg::new(path));
            self.target = target;
            self.start_s = now;
            self.initialized = true;
        }
        if changed {
            self.scene = Some(scene.clone());
        }
        if still {
            return Placed {
                pos: self.target.as_ref().map_or(post(scene), |t| t.pos),
                heading: None,
            };
        }
        if self.target.is_none() {
            // Advance against the clock, not frame count, so pauses and speed are deterministic.
            let cycle: f64 = self
                .legs
                .iter()
                .map(|l| l.duration(motion::SPEED * 0.5) + PAUSE_S)
                .sum();
            if self.connection.is_none() && now - self.start_s > cycle {
                self.start_s += ((now - self.start_s) / cycle).floor() * cycle;
            }
            loop {
                let duration = self.leg().duration(motion::SPEED * 0.5) + PAUSE_S;
                if now < self.start_s + duration {
                    break;
                }
                self.start_s += duration;
                self.connection = None;
                self.next = (self.next + 1) % self.stops.len();
                if now - self.start_s > cycle {
                    self.start_s += ((now - self.start_s) / cycle).floor() * cycle;
                }
            }
        }
        self.sample(now)
    }

    fn leg(&self) -> &Leg {
        self.connection.as_ref().unwrap_or(&self.legs[self.next])
    }
    fn speed(&self) -> f32 {
        motion::SPEED * if self.target.is_some() { 1.0 } else { 0.5 }
    }
    fn sample(&self, now: f64) -> Placed {
        self.leg().sample(now - self.start_s, self.speed())
    }
}

/// Map route vertices onto the same passages in the drawn layout. Interpolate between
/// mapped vertices, rather than mapping the sampled point (which could jump at a junction).
/// This only scans room landmarks; it never constructs a route or clones the scene.
fn project(at: Pos2, from: &Scene, to: &Scene) -> Pos2 {
    let rect = |old: Rect, new: Rect| {
        eframe::egui::emath::RectTransform::from_to(old, new).transform_pos(at)
    };
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    let main_x = from.work_ladder().center().x;
    if near(at.x, main_x) && near(at.y, from.gallery.center().y) {
        return pos2(to.work_ladder().center().x, to.gallery.center().y);
    }
    for old in &from.tunnels {
        let Some(new) = to.tunnels.iter().find(|t| t.key == old.key) else {
            continue;
        };
        let old_ladder = from.tunnel_ladder(old);
        let new_ladder = to.tunnel_ladder(new);
        if near(at.y, from.access_y(old)) && near(at.x, main_x) {
            return pos2(to.work_ladder().center().x, to.access_y(new));
        }
        if near(at.x, old_ladder.center().x) {
            let y = if at.y < old.chamber.top() {
                let t = (at.y - from.access_y(old)) / (old.chamber.top() - from.access_y(old));
                to.access_y(new) + t * (new.chamber.top() - to.access_y(new))
            } else {
                new.chamber.top() + (at.y - old.chamber.top()) * to.cell() / from.cell()
            };
            if old_ladder.contains(at) {
                return pos2(new_ladder.center().x, y);
            }
        }
    }
    // A gliding room can overlap its neighbour's ladder. Resolve every ladder before
    // mapping points inside rooms, so the neighbour's route keeps its right angles.
    for old in &from.tunnels {
        let Some(new) = to.tunnels.iter().find(|t| t.key == old.key) else {
            continue;
        };
        let old_ladder = from.tunnel_ladder(old);
        let new_ladder = to.tunnel_ladder(new);
        let row = Rect::from_min_max(pos2(old_ladder.left(), old.chamber.top()), old.chamber.max);
        if row.contains(at) {
            let x = if at.x < old.chamber.left() {
                let t =
                    (at.x - old_ladder.center().x) / (old.chamber.left() - old_ladder.center().x);
                new_ladder.center().x + t * (new.chamber.left() - new_ladder.center().x)
            } else {
                new.chamber.right() + (at.x - old.chamber.right()) * to.cell() / from.cell()
            };
            return pos2(
                x,
                new.chamber.top() + (at.y - old.chamber.top()) * to.cell() / from.cell(),
            );
        }
    }
    for spot in [Spot::Landing(0), Spot::Storage(0), Spot::Comms] {
        let old = from.upper_shaft(&spot);
        let new = to.upper_shaft(&spot);
        if old.len() == new.len() {
            for (a, b) in old.windows(2).zip(new.windows(2)) {
                if Rect::from_two_pos(a[0], a[1]).expand(0.01).contains(at) {
                    let length = a[0].distance(a[1]);
                    if length > f32::EPSILON {
                        return b[0].lerp(b[1], a[0].distance(at) / length);
                    }
                }
            }
        }
    }
    for (old, new) in [
        (Some(from.storage), Some(to.storage)),
        (Some(from.landing), Some(to.landing)),
        (Some(from.throne_hall), Some(to.throne_hall)),
        (from.audience, to.audience),
        (from.ledger, to.ledger),
        (from.comms.map(|r| r.chamber), to.comms.map(|r| r.chamber)),
        (Some(from.king_shaft()), Some(to.king_shaft())),
        (from.audience_shaft(), to.audience_shaft()),
        (Some(from.gallery), Some(to.gallery)),
    ] {
        if let (Some(old), Some(new)) = (old, new)
            && old.contains(at)
        {
            return rect(old, new);
        }
    }
    rect(from.rect, to.rect)
}

fn stops(scene: &Scene) -> Vec<Stop> {
    let mut stops = vec![
        Stop {
            spot: Spot::Storage(usize::MAX),
            pos: post(scene),
        },
        Stop {
            spot: Spot::King,
            pos: scene.hall_door(),
        },
        Stop {
            spot: Spot::Landing(0),
            pos: scene.landing.center(),
        },
    ];
    if let Some(room) = scene.audience {
        stops.push(Stop {
            spot: Spot::Audience(0),
            pos: super::attention::position(room, 0, 0, scene.cell()),
        });
    }
    if let Some(room) = scene.comms {
        stops.push(Stop {
            spot: Spot::Comms,
            pos: room.dwarf_position(),
        });
    }
    if let Some(room) = scene.ledger {
        stops.push(Stop {
            spot: Spot::Ledger,
            pos: room.center(),
        });
    }
    for tunnel in &scene.tunnels {
        let mut y = tunnel.chamber.top() + scene.cell() * 0.9;
        let mut row = 0;
        while y + scene.cell() * 0.4 < tunnel.chamber.bottom() {
            stops.push(Stop {
                spot: Spot::Chamber(tunnel.key.clone(), row),
                pos: pos2(tunnel.chamber.right() - scene.cell() * 0.6, y),
            });
            y += super::layout::room_row_pitch(scene.cell(), tunnel.key == TunnelKey::RestingArea);
            row += 1;
        }
    }
    let n = stops.len();
    stops.rotate_left(SEED % n);
    stops
}

fn geometry(scene: &Scene) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for rect in [
        Some(scene.rect),
        Some(scene.gallery),
        Some(scene.storage),
        Some(scene.landing),
        Some(scene.throne_hall),
        scene.audience,
        scene.ledger,
        scene.comms.map(|r| r.chamber),
    ] {
        rect.is_some().hash(&mut hash);
        if let Some(r) = rect {
            for n in [r.min.x, r.min.y, r.max.x, r.max.y] {
                n.to_bits().hash(&mut hash);
            }
        }
    }
    scene.px.to_bits().hash(&mut hash);
    scene.surface_y.to_bits().hash(&mut hash);
    for t in &scene.tunnels {
        t.key.hash(&mut hash);
        for n in [
            t.chamber.min.x,
            t.chamber.min.y,
            t.chamber.max.x,
            t.chamber.max.y,
        ] {
            n.to_bits().hash(&mut hash);
        }
    }
    hash.finish()
}

#[cfg(test)]
mod tests {
    use super::super::{
        FarmView, hit,
        layout_tests::{id, node, scene},
    };
    use super::*;
    use crate::model::{ClanSnapshot, NodeKind, NodeState};

    fn snapshot() -> ClanSnapshot {
        let mut s = ClanSnapshot::default();
        s.inspector_enabled = true;
        for i in 0..18 {
            s.nodes.push(node(
                &format!("miner-{i}"),
                NodeKind::Terminal,
                None,
                NodeState::Working,
            ));
        }
        s.nodes
            .push(node("pass", NodeKind::Inspector, None, NodeState::Working));
        s
    }
    fn inspector(scene: &Scene) -> &Dwarf {
        scene
            .dwarves
            .iter()
            .find(|d| d.kind == NodeKind::Inspector)
            .unwrap()
    }
    fn walkable(scene: &Scene) -> Vec<Rect> {
        let mut cells = vec![
            Rect::from_min_max(scene.rect.min, pos2(scene.rect.right(), scene.surface_y)),
            scene.gallery,
            scene.storage,
            scene.landing,
            scene.throne_hall,
            scene.king_shaft(),
            scene.work_ladder(),
        ];
        cells.extend(scene.work_galleries());
        cells.extend(scene.access_galleries());
        cells.extend(scene.tunnels.iter().map(|t| scene.tunnel_ladder(t)));
        cells.extend(scene.audience);
        cells.extend(scene.audience_shaft());
        if let Some(room) = scene.ledger {
            cells.push(room);
        }
        if let Some(room) = scene.comms {
            cells.push(room.chamber);
        }
        for spot in [Spot::Landing(0), Spot::Storage(0), Spot::Comms] {
            cells.extend(scene.upper_shaft(&spot).windows(2).map(|p| {
                Rect::from_two_pos(p[0], p[1]).expand(scene.upper_shaft_half_width(&spot))
            }));
        }
        cells
    }
    fn assert_path(scene: &Scene, path: &[Pos2]) {
        let cells = walkable(scene);
        for segment in path.windows(2) {
            assert!(
                (segment[0].x - segment[1].x).abs() < 0.01
                    || (segment[0].y - segment[1].y).abs() < 0.01,
                "diagonal {segment:?}, path {path:?}"
            );
            for i in 0..=100 {
                let p = segment[0].lerp(segment[1], i as f32 / 100.0);
                assert!(
                    cells.iter().any(|r| r.contains(p)),
                    "route crosses rock at {p:?}, segment {segment:?}, path {path:?}, cells {cells:?}"
                );
            }
        }
    }

    #[test]
    fn patrol_cache_and_clock_follow_settled_layout_through_room_and_frame_glides() {
        for frame_glide in [false, true] {
            let before = scene(&snapshot());
            let mut farm = FarmView::default();
            farm.set_reduce_motion(false);
            farm.glide_rooms(&mut before.clone(), 0.0);
            farm.advance(&before, 0.0);
            let old_paths = farm.inspector.legs.as_ptr();
            let mut settled = before.clone();
            if frame_glide {
                settled.storage = settled.storage.translate(vec2(-30.0, 10.0));
            } else {
                settled.tunnels[0].chamber = settled.tunnels[0].chamber.translate(vec2(20.0, 10.0));
                settled.tunnels[0].label_top += vec2(20.0, 10.0);
            }
            let mut drawn = settled.clone();
            farm.glide_rooms(&mut drawn, 1.0);
            farm.advance(&drawn, 1.0);
            assert_eq!(farm.inspector.geometry, Some(geometry(&settled)));
            let paths = farm.inspector.legs.as_ptr();
            assert_ne!(
                old_paths, paths,
                "a changed settled layout rebuilds the routes"
            );
            let start = farm.inspector.start_s;
            let mut positions = Vec::new();
            for tick in 1..=30 {
                let now = 1.0 + tick as f64 * 0.033;
                let mut drawn = settled.clone();
                farm.glide_rooms(&mut drawn, now);
                let placed = farm.advance(&drawn, now);
                positions.push(placed.last().unwrap().pos);
                assert_eq!(farm.inspector.geometry, Some(geometry(&settled)));
                assert_eq!(
                    farm.inspector.legs.as_ptr(),
                    paths,
                    "cached legs survive animation frames"
                );
                assert_eq!(
                    farm.inspector.start_s, start,
                    "the walk clock must not restart"
                );
                for leg in &farm.inspector.legs {
                    let path: Vec<_> = leg
                        .path
                        .iter()
                        .map(|p| project(*p, &settled, &drawn))
                        .collect();
                    assert_path(&drawn, &path);
                }
            }
            assert!(
                positions.windows(2).all(|p| p[0] != p[1]),
                "patrol keeps walking during the glide"
            );
        }
    }

    #[test]
    fn target_filtering_and_restart_keep_only_the_setting_owned_presence() {
        use super::super::layout::{FarmInput, layout};
        use std::collections::{BTreeSet, HashSet};
        let mut snapshot = snapshot();
        snapshot.inspector_target = Some(id("miner-0"));
        let hidden = [id("miner-0")].into_iter().collect::<BTreeSet<_>>();
        let visible = |snapshot: &ClanSnapshot| {
            layout(
                &FarmInput {
                    snapshot,
                    hidden: &hidden,
                    attention: &[],
                    pr_ready: &HashSet::new(),
                    building: &HashSet::new(),
                    now_ms: 10,
                },
                Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0)),
            )
        };
        assert!(!matches!(
            inspector(&visible(&snapshot)).spot,
            Spot::Trail(..)
        ));
        // A visible parked target has a real bedside point; collapsed sleepers patrol instead.
        snapshot.nodes[0].parked_at_ms = Some(1);
        let parked = scene(&snapshot);
        let bed = parked.dwarf(&id("miner-0")).unwrap();
        assert!(inspector(&parked).pos.distance(bed.pos) < parked.cell());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("finished.jsonl");
        let row = serde_json::json!({"kind":"Inspector", "node_id":"pass", "label":"Inspector",
            "outcome":"done", "summary":"Finished", "at_ms":1});
        std::fs::write(&path, format!("{row}\n")).unwrap();
        let log = crate::finish::FinishLog::load(path, 0);
        assert_eq!(log.recent(10, 100).count(), 0);
        snapshot.add_finished(log.maintenance());
        snapshot.add_finished(log.recent(10, 100));
        assert!(!snapshot.nodes.iter().any(|n| n.kind == NodeKind::Inspector));
        let restarted = scene(&snapshot);
        assert_eq!(inspector(&restarted).id, idle_id());
        assert_eq!(
            restarted
                .dwarves
                .iter()
                .filter(|d| d.kind == NodeKind::Inspector)
                .count(),
            1
        );
        snapshot.inspector_enabled = false;
        assert!(
            !scene(&snapshot)
                .dwarves
                .iter()
                .any(|d| d.kind == NodeKind::Inspector)
        );
    }

    #[test]
    fn other_dwarves_name_tags_win_over_the_inspector_body() {
        let s = scene(&snapshot());
        let point = pos2(50.0, 50.0);
        let tags = vec![(
            id("miner-0"),
            Rect::from_center_size(point, vec2(40.0, 20.0)),
        )];
        assert_eq!(
            super::super::hover_with_tags(&s, Some(id("pass")), &tags, Some(point)),
            Some(id("miner-0"))
        );
        assert_eq!(
            super::super::hover_with_tags(&s, Some(id("pass")), &tags, Some(Pos2::ZERO)),
            Some(id("pass"))
        );
    }

    #[test]
    fn patrol_covers_real_rooms_and_rows_without_crossing_rock() {
        let s = scene(&snapshot());
        let mut patrol = Patrol::default();
        patrol.advance(&s, inspector(&s), 0.0, false);
        assert!(
            patrol
                .stops
                .iter()
                .any(|s| matches!(s.spot, Spot::Chamber(..)))
        );
        for t in &s.tunnels {
            assert!(
                patrol
                    .stops
                    .iter()
                    .any(|s| matches!(&s.spot, Spot::Chamber(k, _) if k == &t.key))
            );
        }
        for leg in &patrol.legs {
            assert_path(&s, &leg.path);
        }
        assert_path(&s, &patrol.connection.as_ref().unwrap().path);
        // Interrupt every route segment and visit a candidate through the real junctions.
        let target = s.dwarf(&id("miner-10")).unwrap();
        for leg in &patrol.legs {
            for segment in leg.path.windows(2) {
                let from = segment[0].lerp(segment[1], 0.5);
                assert_path(
                    &s,
                    &motion::route(
                        from,
                        beside(&s, target),
                        &Spot::Storage(0),
                        &target.spot,
                        &s,
                    ),
                );
            }
        }
    }

    #[test]
    fn patrol_uses_upper_room_shafts_at_narrow_and_wide_sizes() {
        use super::super::layout::{FarmInput, layout};
        use std::collections::{BTreeSet, HashSet};
        let mut snapshot = snapshot();
        snapshot
            .nodes
            .push(node("envoy", NodeKind::Envoy, None, NodeState::Idle));
        for n in &mut snapshot.nodes {
            n.terminal_handle = Some(n.id.to_string());
        }
        snapshot.add_king();
        let mut audience = crate::attention::AttentionQueue::default();
        audience.enqueue(snapshot.node(&id("miner-0")).unwrap(), 1, 0);
        for size in [vec2(1280.0, 800.0), vec2(600.0, 800.0), vec2(800.0, 600.0)] {
            let s = layout(
                &FarmInput {
                    snapshot: &snapshot,
                    hidden: &BTreeSet::new(),
                    attention: audience.ordered_entries(),
                    pr_ready: &HashSet::new(),
                    building: &HashSet::new(),
                    now_ms: 10,
                },
                Rect::from_min_size(Pos2::ZERO, size),
            );
            assert!(s.comms.is_some() && s.audience.is_some());
            let mut patrol = Patrol::default();
            patrol.advance(&s, inspector(&s), 0.0, false);
            for leg in &patrol.legs {
                assert_path(&s, &leg.path);
            }
            for d in &s.dwarves {
                if d.kind == NodeKind::Inspector {
                    continue;
                }
                assert_path(
                    &s,
                    &motion::route(
                        post(&s),
                        beside(&s, d),
                        &Spot::Storage(0),
                        s.destination(d),
                        &s,
                    ),
                );
            }
        }
    }

    #[test]
    fn idle_patrol_is_half_speed_pauses_and_reuses_routes() {
        let s = scene(&snapshot());
        let mut patrol = Patrol::default();
        let d = inspector(&s);
        patrol.advance(&s, d, 0.0, false);
        let duration = patrol.leg().duration(motion::SPEED * 0.5);
        assert_eq!(
            duration,
            f64::from(patrol.leg().length / (motion::SPEED * 0.5)).max(0.1)
        );
        let paths = patrol.legs.as_ptr();
        let first = patrol.advance(&s, d, duration * 0.25, false);
        let second = patrol.advance(&s, d, duration * 0.75, false);
        assert_ne!(first.pos, second.pos);
        assert!(second.heading.is_some());
        let paused = patrol.advance(&s, d, duration + 1.0, false);
        assert!(paused.heading.is_none());
        assert_eq!(paused.pos, patrol.advance(&s, d, duration + 2.0, false).pos);
        assert_eq!(paths, patrol.legs.as_ptr());
        assert!(
            patrol
                .advance(&s, d, duration + PAUSE_S + 0.2, false)
                .heading
                .is_some()
        );
    }

    #[test]
    fn pass_progress_walks_to_target_waits_then_resumes_without_jumping() {
        let mut snapshot = snapshot();
        let s = scene(&snapshot);
        let mut patrol = Patrol::default();
        patrol.advance(&s, inspector(&s), 0.0, false);
        let before = patrol.advance(&s, inspector(&s), 0.8, false);
        snapshot.inspector_target = Some(id("miner-10"));
        let visit = scene(&snapshot);
        let d = inspector(&visit);
        assert_eq!(patrol.advance(&visit, d, 0.8, false).pos, before.pos);
        assert_path(&visit, &patrol.connection.as_ref().unwrap().path);
        assert_eq!(patrol.advance(&visit, d, 100.0, false).pos, d.pos);
        assert!(patrol.advance(&visit, d, 101.0, false).heading.is_none());
        snapshot.inspector_target = Some(id("miner-0"));
        let next = scene(&snapshot);
        assert_eq!(
            patrol.advance(&next, inspector(&next), 101.0, false).pos,
            d.pos
        );
        let reached = patrol.advance(&next, inspector(&next), 200.0, false);
        assert_eq!(reached.pos, inspector(&next).pos);
        snapshot.inspector_target = None;
        let ended = scene(&snapshot);
        assert_eq!(
            patrol.advance(&ended, inspector(&ended), 200.0, false).pos,
            reached.pos
        );
        assert!(patrol.target.is_none());
        assert!(
            patrol
                .advance(&ended, inspector(&ended), 200.5, false)
                .heading
                .is_some()
        );
    }

    #[test]
    fn one_setting_owned_sprite_and_no_finished_or_disabled_ghosts() {
        let mut snapshot = snapshot();
        assert_eq!(
            scene(&snapshot)
                .dwarves
                .iter()
                .filter(|d| d.kind == NodeKind::Inspector)
                .count(),
            1
        );
        snapshot.nodes.last_mut().unwrap().live = false;
        snapshot.nodes.last_mut().unwrap().state = NodeState::Done;
        snapshot.nodes.last_mut().unwrap().released_at_ms = Some(1);
        snapshot.inspector_target = Some(id("miner-0"));
        let ended = scene(&snapshot);
        assert_eq!(inspector(&ended).id, idle_id());
        assert!(!matches!(inspector(&ended).spot, Spot::Trail(..)));
        snapshot.inspector_enabled = false;
        assert!(
            !scene(&snapshot)
                .dwarves
                .iter()
                .any(|d| d.kind == NodeKind::Inspector)
        );
        snapshot.nodes.last_mut().unwrap().live = true;
        snapshot.nodes.last_mut().unwrap().state = NodeState::Working;
        snapshot.nodes.last_mut().unwrap().released_at_ms = None;
        assert!(
            !scene(&snapshot)
                .dwarves
                .iter()
                .any(|d| d.kind == NodeKind::Inspector)
        );
    }

    #[test]
    fn inspector_yields_hits_and_idle_sprite_is_not_selectable() {
        let mut snapshot = snapshot();
        let mut s = scene(&snapshot);
        let target = s.dwarf(&id("miner-0")).unwrap().pos;
        let mut farm = FarmView::default();
        let mut placed = farm.advance(&s, 0.0);
        let last = placed.last_mut().unwrap();
        last.pos = target;
        assert_eq!(hit(&s, &placed, target), Some(id("miner-0")));
        let alone = pos2(-100.0, -100.0);
        placed.last_mut().unwrap().pos = alone;
        assert_eq!(hit(&s, &placed, alone), Some(id("pass")));
        snapshot.nodes.pop();
        s = scene(&snapshot);
        placed = farm.advance(&s, 1.0);
        placed.last_mut().unwrap().pos = alone;
        assert_eq!(hit(&s, &placed, alone), None);
        assert!(!super::super::boxed_dwarves(&s, &placed, Rect::EVERYTHING).contains(&idle_id()));
    }
}
