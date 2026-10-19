//! Walking journeys along horizontal galleries and their shared ladders.

use super::layout::{Scene, Spot};
use eframe::egui::{Pos2, Rect, Vec2, pos2};

/// Walking speed in points per second.
pub const SPEED: f32 = 240.0;
pub const MIN_WALK_S: f64 = 0.5;
pub const MAX_WALK_S: f64 = 2.5;

/// Walk through each group's ladder and its level's access passage. Resolve the
/// current physical segment first so an interrupted walk cannot cut through a wall.
pub fn route(from: Pos2, to: Pos2, from_spot: &Spot, to_spot: &Spot, scene: &Scene) -> Vec<Pos2> {
    if let Some(room) = scene.audience
        && room.contains(from)
        && room.contains(to)
    {
        let x = super::attention::entrance_x(room, scene.cell());
        return if from.y == to.y {
            vec![from, to]
        } else {
            vec![from, pos2(x, from.y), pos2(x, to.y), to]
        };
    }
    let underground = |p: Pos2| p.y > scene.gallery.bottom();
    if underground(from)
        && underground(to)
        && let (Some(a), Some(b)) = (tunnel_at(scene, from), tunnel_at(scene, to))
        && a.key == b.key
    {
        let x = scene.tunnel_ladder(a).center().x;
        let mut path = if from.y == to.y {
            vec![from, to]
        } else {
            vec![from, pos2(x, from.y), pos2(x, to.y), to]
        };
        path.dedup();
        return path;
    }
    if !underground(from)
        && !underground(to)
        && from_spot.area() == to_spot.area()
        && !matches!(from_spot, Spot::Audience(_))
        && from.y == to.y
    {
        return vec![from, to];
    }
    join_routes(
        gallery_route(from, from_spot, scene),
        gallery_route(to, to_spot, scene),
    )
}

pub(super) fn spot_anchor(spot: &Spot, scene: &Scene) -> Pos2 {
    if let Some(dwarf) = scene.dwarves.iter().find(|dwarf| dwarf.spot == *spot) {
        return dwarf.pos;
    }
    let king = scene.hall_door();
    match spot {
        Spot::Mouth(key, _) | Spot::Chamber(key, _) => scene
            .tunnels
            .iter()
            .find(|tunnel| tunnel.key == *key)
            .map_or(king, |tunnel| tunnel.chamber.center()),
        Spot::Audience(_) => scene.audience.map_or(king, |room| {
            super::attention::position(room, 0, 0, scene.cell())
        }),
        Spot::Landing(_) => scene.landing.center(),
        Spot::Storage(_) => scene.storage.center(),
        Spot::Comms => scene.comms.map_or(king, |room| room.dwarf_position()),
        Spot::Ledger => scene.ledger.map_or(king, |room| room.center()),
        Spot::King | Spot::Trail(..) => king,
    }
}

pub(super) fn route_between(
    from: Pos2,
    to: Pos2,
    from_spot: &Spot,
    to_spot: &Spot,
    drawn: &Scene,
    target: &Scene,
) -> Vec<Pos2> {
    if let (Some(before), Some(after)) = (drawn.audience, target.audience)
        && before.right_top() == after.right_top()
        && drawn.cell() == target.cell()
        && before.contains(from)
        && after.contains(to)
    {
        return route(from, to, from_spot, to_spot, target);
    }
    let mut start = gallery_route(from, from_spot, drawn);
    let end = gallery_route(to, to_spot, target);
    let old_y = drawn.gallery.center().y;
    let new_y = target.gallery.center().y;
    if old_y != new_y {
        let old_x = drawn.work_ladder().center().x;
        let new_x = target.work_ladder().center().x;
        if old_x == new_x
            && let [.., before, last] = start.as_mut_slice()
            && before.x == old_x
            && last.x == old_x
        {
            last.y = new_y;
        } else {
            start.extend([pos2(old_x, old_y), pos2(new_x, old_y), pos2(new_x, new_y)]);
        }
    }
    join_routes(start, end)
}

pub(super) fn join_routes(mut path: Vec<Pos2>, mut end: Vec<Pos2>) -> Vec<Pos2> {
    path.dedup();
    end.dedup();
    // Join at the nearest shared junction instead of walking up and back down.
    while path.len() > 1
        && end.len() > 1
        && path.last() == end.last()
        && path[path.len() - 2] == end[end.len() - 2]
    {
        path.pop();
        end.pop();
    }
    if let ([.., before, junction], [.., other, meeting]) = (path.as_slice(), end.as_slice())
        && junction == meeting
    {
        let incoming = *before - *junction;
        let outgoing = *other - *junction;
        if (incoming.x == 0.0 && outgoing.x == 0.0 && incoming.y * outgoing.y >= 0.0)
            || (incoming.y == 0.0 && outgoing.y == 0.0 && incoming.x * outgoing.x >= 0.0)
        {
            path.pop();
            end.pop();
        }
    }
    path.extend(end.into_iter().rev());
    path.dedup();
    path
}

fn tunnel_at(scene: &Scene, at: Pos2) -> Option<&super::layout::Tunnel> {
    scene.tunnels.iter().find(|t| {
        let ladder = scene.tunnel_ladder(t);
        ladder.contains(at)
            || Rect::from_min_max(pos2(ladder.left(), t.chamber.top()), t.chamber.max).contains(at)
    })
}

pub(super) fn gallery_route(at: Pos2, spot: &Spot, scene: &Scene) -> Vec<Pos2> {
    let physical = if at.y <= scene.surface_y || scene.landing.contains(at) {
        Some(Spot::Landing(0))
    } else if scene.storage.contains(at) {
        Some(Spot::Storage(0))
    } else if scene.comms.is_some_and(|room| room.chamber.contains(at)) {
        Some(Spot::Comms)
    } else if scene.throne_hall.contains(at) || scene.king_shaft().contains(at) {
        Some(Spot::King)
    } else if scene.ledger.is_some_and(|room| room.contains(at))
        || scene
            .ledger
            .is_some_and(|room| super::ledger::shaft(room, scene).contains(at))
    {
        Some(Spot::Ledger)
    } else {
        None
    };
    let spot = physical.as_ref().unwrap_or(spot);
    let gy = scene.gallery.center().y;
    if at.y > scene.gallery.bottom() {
        let work = scene.work_ladder();
        let main_x = work.center().x;
        if work.contains(at)
            || scene
                .tunnels
                .iter()
                .any(|t| scene.access_gallery(t).is_some_and(|r| r.contains(at)))
        {
            return vec![at, pos2(main_x, at.y), pos2(main_x, gy)];
        }
        if let Some(t) = tunnel_at(scene, at).or_else(|| {
            scene.tunnels.iter().find(
                |t| matches!(spot, Spot::Mouth(key, _) | Spot::Chamber(key, _) if *key == t.key),
            )
        }) {
            let x = scene.tunnel_ladder(t).center().x;
            let y = scene.access_y(t);
            return vec![
                at,
                pos2(x, at.y),
                pos2(x, y),
                pos2(main_x, y),
                pos2(main_x, gy),
            ];
        }
        return vec![at, pos2(main_x, at.y), pos2(main_x, gy)];
    }
    if !scene.gallery.contains(at) {
        if let Some(room) = scene.audience {
            let x = super::attention::entrance_x(room, scene.cell());
            if room.contains(at)
                || scene
                    .audience_shaft()
                    .is_some_and(|shaft| shaft.contains(at))
            {
                return vec![at, pos2(x, at.y), pos2(x, gy)];
            }
        }
        if physical.is_none() {
            for upper in [Spot::Landing(0), Spot::Storage(0), Spot::Comms] {
                let shaft = scene.upper_shaft(&upper);
                if let Some(index) = shaft.windows(2).position(|pair| {
                    Rect::from_two_pos(pair[0], pair[1])
                        .expand(scene.px)
                        .contains(at)
                }) {
                    let mut path = vec![at];
                    path.extend_from_slice(&shaft[index + 1..]);
                    return path;
                }
            }
        }
        let shaft = scene.upper_shaft(spot);
        if let Some(start) = shaft.first() {
            if let Some(index) = shaft
                .windows(2)
                .position(|pair| at.y >= pair[0].y && at.y <= pair[1].y)
            {
                let mut path = vec![at, pos2(shaft[index].x, at.y)];
                path.extend_from_slice(&shaft[index + 1..]);
                return path;
            }
            let mut path = vec![at, pos2(start.x, at.y)];
            path.extend(shaft);
            return path;
        }
    }
    let x = if scene.gallery.contains(at) {
        at.x
    } else {
        match spot {
            Spot::Audience(_) => scene.audience.map_or(at.x, |room| {
                super::attention::entrance_x(room, scene.cell())
            }),
            Spot::King => scene.throne_hall.center().x,
            Spot::Ledger => scene.ledger.map_or(at.x, |r| r.center().x),
            Spot::Landing(_)
            | Spot::Storage(_)
            | Spot::Comms
            | Spot::Mouth(..)
            | Spot::Chamber(..)
            | Spot::Trail(..) => at.x,
        }
    };
    vec![at, pos2(x, at.y), pos2(x, gy)]
}

pub fn path_length(path: &[Pos2]) -> f32 {
    path.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

/// The point `t` (0..=1) of the way along `path` by distance, and the direction it heads.
pub fn along(path: &[Pos2], t: f32) -> (Pos2, Vec2) {
    let Some(&first) = path.first() else {
        return (Pos2::ZERO, Vec2::ZERO);
    };
    if t >= 1.0 {
        let n = path.len();
        return (path[n - 1], path[n - 1] - path[n.saturating_sub(2)]);
    }
    let total = path_length(path);
    if total <= f32::EPSILON {
        return (first, Vec2::ZERO);
    }
    let mut left = total * t.clamp(0.0, 1.0);
    for w in path.windows(2) {
        let d = w[1] - w[0];
        let len = d.length();
        if left <= len && len > 0.0 {
            return (w[0] + d * (left / len), d);
        }
        left -= len;
    }
    let n = path.len();
    (path[n - 1], path[n - 1] - path[n.saturating_sub(2)])
}

/// Eases a walk in and out, so dwarves start and stop gently.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A walk in progress, in coordinates relative to the farm's rect (0..1 on each axis) so a
/// resize mid-walk keeps it on track.
#[derive(Debug, Clone, PartialEq)]
pub struct Walk {
    pub path: Vec<Pos2>,
    pub start_s: f64,
    pub duration_s: f64,
}

impl Walk {
    /// A walk along `path` (screen points in `rect`) starting at `now_s`.
    pub fn new(path: &[Pos2], rect: Rect, now_s: f64) -> Self {
        let duration_s =
            (f64::from(path_length(path)) / f64::from(SPEED)).clamp(MIN_WALK_S, MAX_WALK_S);
        Self {
            path: path.iter().map(|p| to_unit(*p, rect)).collect(),
            start_s: now_s,
            duration_s,
        }
    }

    /// A straight walk from `from` to `to` taking `duration_s`, as when its room moved.
    pub fn glide(from: Pos2, to: Pos2, rect: Rect, now_s: f64, duration_s: f64) -> Self {
        Self {
            path: vec![to_unit(from, rect), to_unit(to, rect)],
            start_s: now_s,
            duration_s,
        }
    }

    pub fn done(&self, now_s: f64) -> bool {
        now_s >= self.start_s + self.duration_s
    }

    /// Where the walker is at `now_s` in `rect`, and the direction it heads.
    pub fn sample(&self, rect: Rect, now_s: f64) -> (Pos2, Vec2) {
        let t = ((now_s - self.start_s) / self.duration_s) as f32;
        let path: Vec<Pos2> = self.path.iter().map(|p| from_unit(*p, rect)).collect();
        along(&path, ease(t))
    }

    /// Moves the walk's end to `to` (screen points in `rect`), as when the view resized.
    pub fn retarget(&mut self, to: Pos2, rect: Rect) {
        let to = to_unit(to, rect);
        let n = self.path.len();
        if n > 2 {
            let old = self.path[n - 1];
            if self.path[n - 2].x == old.x {
                self.path[n - 2].x = to.x;
            }
            if self.path[n - 2].y == old.y {
                self.path[n - 2].y = to.y;
            }
        }
        if let Some(last) = self.path.last_mut() {
            *last = to;
        }
    }
}

pub fn to_unit(p: Pos2, rect: Rect) -> Pos2 {
    let size = rect.size().max(Vec2::splat(1.0));
    ((p - rect.min) / size).to_pos2()
}

pub fn from_unit(p: Pos2, rect: Rect) -> Pos2 {
    rect.min + p.to_vec2() * rect.size()
}
