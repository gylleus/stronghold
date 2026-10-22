//! One setting-owned Inspector, sharing the hold's galleries and ladders with its dwarves.
use super::{
    Placed,
    layout::{Dwarf, Scene, Spot, TunnelKey},
    motion,
};
use crate::model::NodeId;
use eframe::egui::{Pos2, Rect, pos2, vec2};
use std::hash::{Hash, Hasher};

pub(super) const IDLE_ID: &str = "hold:inspector";
const SEED: usize = 17;
const PAUSE_S: f64 = 2.5;

pub(super) fn idle_id() -> NodeId {
    NodeId(IDLE_ID.into())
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
        let t = (since / self.duration(speed)) as f32;
        let (pos, heading) = motion::along(&self.path, motion::ease(t));
        Placed {
            pos,
            heading: (t < 1.0).then_some(heading),
        }
    }
}

/// Geometry, stops and all patrol legs are rebuilt only when the hold layout changes.
/// A visit/interruption builds one connecting route; sampling never allocates or pathfinds.
#[derive(Default)]
pub(super) struct Patrol {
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
    pub(super) fn advance(
        &mut self,
        scene: &Scene,
        dwarf: &Dwarf,
        now: f64,
        still: bool,
    ) -> Placed {
        let target = matches!(dwarf.spot, Spot::Trail(..)).then(|| Stop {
            spot: scene.destination(dwarf).clone(),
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
                motion::route_between(
                    from,
                    destination.pos,
                    &old_spot,
                    &destination.spot,
                    before,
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
    fn sample(&self, now: f64) -> Placed {
        self.leg().sample(
            now - self.start_s,
            motion::SPEED * if self.target.is_some() { 1.0 } else { 0.5 },
        )
    }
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
            cells.push(super::super::ledger::shaft(room, scene));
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
            assert!(segment[0].x == segment[1].x || segment[0].y == segment[1].y);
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
