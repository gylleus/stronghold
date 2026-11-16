//! The graveyard on the surface beside the archive: a fenced plot with a stone for each of the
//! newest dead ([`crate::graveyard::watch`] reads them off the UI thread). A dwarf that dies
//! floats up to it as a ghost and its stone rises; a dwarf summoned back climbs out of its grave.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eframe::egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

use super::death::Body;
use super::layout::{CELL, Scene, Spot};
use super::motion;
use super::surface::{GRAVEYARD_H, GRAVEYARD_W};
use super::world::{GOLD, INK, IRON, LIGHT, PARCHMENT, STONE_DARK, WOOD, WOOD_DARK};
use crate::graveyard::EulogyState;
use crate::graveyard::watch::{Grave, Plot};
use crate::model::{ClanSnapshot, Node, NodeId, NodeKind};

/// Stones in the plot; when more have died, the last one is a `+N` stone.
pub const SLOTS: usize = 8;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// A burial with no certificate in the burial queue waits this long for one (or for its ghost),
/// then its stone sinks away: the graveyard isn't burying that dwarf.
const CERT_WAIT_MS: i64 = 30 * 1000;
/// A pending stone sinking away when its wait runs out.
const SINK_MS: i64 = 1000;
/// How long before its release or close a ghost's index line may date its death.
const SLACK_MS: i64 = 2 * 60 * 1000;
/// A risen dwarf marked this recently climbs out of its grave even if it was already drawn.
const RECENT_RISE_MS: i64 = 60 * 1000;
/// A new stone rising out of the ground.
pub const RISE_S: f64 = 0.6;
/// A risen dwarf climbing out of its grave before it walks to its place.
pub const CLIMB_S: f64 = 1.2;
/// A ghost's float, by the length of its way.
const FLOAT_MIN_S: f64 = 1.8;
const FLOAT_MAX_S: f64 = 3.4;
/// Width of a slot in texels.
const PITCH: f32 = (GRAVEYARD_W - 10.0) / SLOTS as f32;
/// The tallest stone, its lantern included, in texels.
const STONE_TOP: f32 = 22.0;

const GRANITE: Color32 = Color32::from_rgb(0xb4, 0xb6, 0xae);
const GRANITE_LIGHT: Color32 = Color32::from_rgb(0xd2, 0xd3, 0xcb);
const EARTH: Color32 = Color32::from_rgb(0x5c, 0x43, 0x30);
const EARTH_LIGHT: Color32 = Color32::from_rgb(0x7a, 0x5a, 0x3e);
const GHOST: Color32 = Color32::from_rgb(0xe4, 0xf2, 0xf4);
const GHOST_EDGE: Color32 = Color32::from_rgb(0x8f, 0xaa, 0xb2);

/// A stone's shape, picked by its dwarf's seed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Slab,
    Cross,
    Rune,
}

impl Form {
    fn of(key: &str) -> Self {
        match crate::ui::dwarf::seed_of(key) % 3 {
            0 => Self::Slab,
            1 => Self::Cross,
            _ => Self::Rune,
        }
    }

    /// Height in texels, varied a little by `seed`.
    fn height(self, seed: u64) -> f32 {
        let base = match self {
            Self::Slab => 13.0,
            Self::Cross => 15.0,
            Self::Rune => 14.0,
        };
        base + (seed % 3) as f32 - 1.0
    }
}

/// Whose stone it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// A ghost in the index, by id.
    Ghost(String),
    /// A burial not yet in the index, by the dead dwarf's node id.
    Pending(String),
    /// The `+N` stone: this many more dead than fit.
    More(usize),
}

/// One stone in the plot.
#[derive(Debug, Clone, PartialEq)]
pub struct Stone {
    pub mark: Mark,
    pub form: Form,
    /// Died in the last day: a mound of turned earth.
    pub fresh: bool,
    /// Its eulogy is still being written.
    pub quill: bool,
    /// Pinned: never pruned.
    pub lantern: bool,
    /// Its dwarf was summoned back.
    pub cracked: bool,
    /// How far it has risen out of the ground, 0..=1.
    pub up: f32,
}

impl Stone {
    fn more(n: usize) -> Self {
        Self {
            mark: Mark::More(n),
            form: Form::Slab,
            fresh: false,
            quill: false,
            lantern: false,
            cracked: false,
            up: 1.0,
        }
    }

    /// The ghost or node it stands for; `+` for the `+N` stone.
    pub fn key(&self) -> &str {
        match &self.mark {
            Mark::Ghost(key) | Mark::Pending(key) => key,
            Mark::More(_) => "+",
        }
    }

    fn seed(&self) -> u64 {
        crate::ui::dwarf::seed_of(self.key())
    }
}

/// What the farm remembers of a living dwarf, to bury it when it leaves the clan.
#[derive(Debug, Clone, PartialEq)]
pub struct Mourner {
    pub label: String,
    /// For a risen dwarf, the ghost it came from: dying again may rebury that ghost.
    pub ghost_of: Option<String>,
    /// The node its stone's shape is seeded from: the one it was before it rose.
    pub face: String,
    pub released_at_ms: Option<i64>,
}

/// The mourner for `node`, when the graveyard buries its kind and Stronghold knows its agent.
pub fn mourner(node: &Node, snapshot: &ClanSnapshot) -> Option<Mourner> {
    let buried = node.agent.is_some()
        && !matches!(
            node.kind,
            NodeKind::King
                | NodeKind::Subagent
                | NodeKind::Envoy
                | NodeKind::Inspector
                | NodeKind::Lorekeeper
        );
    let risen = snapshot.risen.get(&node.id);
    buried.then(|| Mourner {
        label: node.label.clone(),
        ghost_of: risen.map(|r| r.ghost_id.clone()),
        face: risen.map_or_else(|| node.id.to_string(), |r| r.original_node_id.clone()),
        released_at_ms: node.released_at_ms,
    })
}

/// A ghost floating from where its dwarf died up to the graveyard.
#[derive(Debug, Clone, PartialEq)]
pub struct Flight {
    /// From the dwarf to above the shaft's mouth, relative to the farm's rect; the way across
    /// to its stone is added each frame, as the stones shift.
    way_up: Vec<Pos2>,
    start_s: f64,
    duration_s: f64,
    size: f32,
}

/// A death the graveyard is burying.
#[derive(Debug, Clone, PartialEq)]
pub struct Burial {
    node_id: String,
    mourner: Mourner,
    /// The earliest death its index line may carry.
    since_ms: i64,
    died_ms: i64,
    /// When its ghost reaches the grave and the stone starts rising; already past for a stone
    /// that stood when it died (a released worker is buried at release).
    rise_at_s: f64,
    flight: Option<Flight>,
    /// Reduce motion: a stone that won't be buried goes at once rather than sinking.
    still: bool,
}

impl Burial {
    /// This death's line in the index, once it is there.
    fn grave<'a>(&self, plot: &'a Plot) -> Option<&'a Grave> {
        plot.graves.iter().find(|g| {
            (g.entry.node_id == self.node_id
                || self.mourner.ghost_of.as_ref() == Some(&g.entry.ghost_id))
                && g.entry.died_at_ms >= self.since_ms
        })
    }

    fn up(&self, now_s: f64) -> f32 {
        ((now_s - self.rise_at_s) / RISE_S).clamp(0.0, 1.0) as f32
    }

    /// Whether its certificate waits in the burial queue.
    fn certified(&self, plot: &Plot) -> bool {
        plot.queued.iter().any(|q| q.node_id == self.node_id)
    }

    /// When its wait for a certificate runs out.
    fn deadline_ms(&self) -> i64 {
        self.died_ms + CERT_WAIT_MS
    }

    /// How much of its pending stone is left as its wait runs out without a certificate: it
    /// sinks back into the ground over the last [`SINK_MS`], or under reduced motion goes at once.
    fn left(&self, plot: &Plot, now_ms: i64) -> f32 {
        if self.certified(plot) {
            return 1.0;
        }
        let left = self.deadline_ms().saturating_sub(now_ms);
        if self.still {
            return if left > 0 { 1.0 } else { 0.0 };
        }
        (left as f32 / SINK_MS as f32).clamp(0.0, 1.0)
    }

    /// The key of the stone it ends in.
    fn key<'a>(&'a self, plot: &'a Plot) -> &'a str {
        self.grave(plot)
            .map_or(&self.node_id, |g| &g.entry.ghost_id)
    }
}

/// The stones to draw, newest first: deaths not yet in the index (burials the farm saw, and
/// certificates waiting in the queue), then the dead from the index apart from dwarves still
/// alive (a parked snapshot), then a `+N` stone when more than [`SLOTS`] remain. Also counts the
/// dead from the index that rest here.
pub fn stones(
    plot: &Plot,
    burials: &[Burial],
    risen: &HashSet<&str>,
    living: &HashSet<&str>,
    now_ms: i64,
    now_s: f64,
) -> (Vec<Stone>, usize) {
    let mut rising: HashMap<&str, f32> = HashMap::new();
    let mut pending: Vec<&Burial> = Vec::new();
    for burial in burials {
        match burial.grave(plot) {
            Some(grave) => {
                rising.insert(&grave.entry.ghost_id, burial.up(now_s));
            }
            None => pending.push(burial),
        }
    }
    let pending_stone = |node: &str, face: &str, up: f32| Stone {
        mark: Mark::Pending(node.to_owned()),
        form: Form::of(face),
        fresh: true,
        quill: true,
        lantern: false,
        cracked: false,
        up,
    };
    let mut early: Vec<(i64, Stone)> = pending
        .iter()
        .map(|b| {
            let up = b.up(now_s).min(b.left(plot, now_ms));
            (b.died_ms, pending_stone(&b.node_id, &b.mourner.face, up))
        })
        .collect();
    early.extend(
        plot.queued
            .iter()
            .filter(|q| {
                !q.held
                    && !living.contains(q.node_id.as_str())
                    && !burials.iter().any(|b| b.node_id == q.node_id)
                    && !plot.graves.iter().any(|g| {
                        g.entry.node_id == q.node_id
                            && g.entry.died_at_ms >= q.died_at_ms.saturating_sub(SLACK_MS)
                    })
            })
            .map(|q| (q.died_at_ms, pending_stone(&q.node_id, &q.node_id, 1.0))),
    );
    early.sort_by_key(|(died, _)| std::cmp::Reverse(*died));
    let pending_count = early.len();
    let mut out: Vec<Stone> = early.into_iter().map(|(_, stone)| stone).collect();
    let mut resting = 0;
    for g in plot
        .graves
        .iter()
        .filter(|g| !living.contains(g.entry.node_id.as_str()))
    {
        resting += 1;
        if out.len() >= SLOTS {
            continue;
        }
        let e = &g.entry;
        let seed = if e.node_id.is_empty() {
            &e.ghost_id
        } else {
            &e.node_id
        };
        out.push(Stone {
            mark: Mark::Ghost(e.ghost_id.clone()),
            form: Form::of(seed),
            fresh: now_ms.saturating_sub(e.died_at_ms) < DAY_MS,
            quill: e.eulogy == EulogyState::Pending,
            lantern: e.pinned,
            cracked: risen.contains(e.ghost_id.as_str()),
            up: rising.get(e.ghost_id.as_str()).copied().unwrap_or(1.0),
        });
    }
    let total = pending_count + resting;
    if total > SLOTS {
        out.truncate(SLOTS - 1);
        out.push(Stone::more(total - (SLOTS - 1)));
    }
    (out, resting)
}

/// Screen points per texel of the plot.
fn plot_px(plot: Rect) -> f32 {
    plot.height() / GRAVEYARD_H
}

/// Where slot `slot`'s stone stands: the middle of its foot.
pub fn slot_foot(plot: Rect, slot: usize) -> Pos2 {
    let px = plot_px(plot);
    pos2(
        plot.left() + (5.0 + (slot as f32 + 0.5) * PITCH) * px,
        plot.bottom() - px,
    )
}

fn slot_rect(plot: Rect, slot: usize) -> Rect {
    let px = plot_px(plot);
    let foot = slot_foot(plot, slot);
    Rect::from_min_max(
        pos2(foot.x - PITCH / 2.0 * px, plot.bottom() - STONE_TOP * px),
        pos2(foot.x + PITCH / 2.0 * px, plot.bottom()),
    )
}

/// What the pointer is over in the plot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Stone(usize),
    Plot,
}

/// A risen dwarf climbing out of its grave, from `start_s`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rising {
    /// The grave's foot, relative to the farm's rect.
    grave: Pos2,
    start_s: f64,
}

impl Rising {
    /// How far it has climbed, 0..1, while it climbs.
    fn climb(&self, now_s: f64) -> Option<f32> {
        let t = now_s - self.start_s;
        (0.0..CLIMB_S).contains(&t).then(|| (t / CLIMB_S) as f32)
    }

    fn running(&self, now_s: f64) -> bool {
        now_s - self.start_s < CLIMB_S.max(f64::from(super::rot::RISING_S))
    }
}

/// The graveyard's state in the farm.
#[derive(Default)]
pub struct Yard {
    dead: Arc<Plot>,
    /// The dead with a stone: those whose dwarf isn't alive again.
    resting: usize,
    burials: Vec<Burial>,
    /// Risen nodes, with the ghost each came from and when it rose.
    risen: HashMap<NodeId, (String, i64)>,
    risings: HashMap<NodeId, Rising>,
    /// Nodes whose rising has been started.
    risen_seen: HashSet<NodeId>,
    /// This frame's stones.
    stones: Vec<Stone>,
}

impl Yard {
    pub fn set_dead(&mut self, dead: Arc<Plot>) {
        self.dead = dead;
    }

    pub fn stones(&self) -> &[Stone] {
        &self.stones
    }

    /// Updates the risen set and this frame's stones, and drops finished burials and risings.
    pub fn tick(&mut self, snapshot: &ClanSnapshot, now_ms: i64, now_s: f64) {
        self.risen = snapshot
            .risen
            .iter()
            .map(|(id, r)| (id.clone(), (r.ghost_id.clone(), r.risen_at_ms)))
            .collect();
        let dead = &self.dead;
        self.burials.retain(|b| {
            let landing = b
                .flight
                .as_ref()
                .is_some_and(|f| now_s < f.start_s + f.duration_s + RISE_S);
            landing
                || if b.grave(dead).is_some() {
                    b.up(now_s) < 1.0
                } else {
                    b.certified(dead) || now_ms < b.deadline_ms()
                }
        });
        self.risings.retain(|_, r| r.running(now_s));
        self.risen_seen
            .retain(|id| snapshot.node(id).is_some() || self.risen.contains_key(id));
        let risen: HashSet<&str> = self.risen.values().map(|(g, _)| g.as_str()).collect();
        let living: HashSet<&str> = snapshot
            .nodes
            .iter()
            .filter(|n| n.live && n.released_at_ms.is_none())
            .map(|n| n.id.as_str())
            .collect();
        (self.stones, self.resting) =
            stones(&self.dead, &self.burials, &risen, &living, now_ms, now_s);
    }

    /// Whether something in the graveyard moves this frame.
    pub fn animating(&self, now_ms: i64, now_s: f64) -> bool {
        self.burials.iter().any(|b| {
            b.up(now_s) < 1.0
                || b.left(&self.dead, now_ms) < 1.0
                || b.flight
                    .as_ref()
                    .is_some_and(|f| now_s < f.start_s + f.duration_s)
        }) || self.risings.values().any(|r| r.running(now_s))
    }

    /// How long until a waiting stone must go, if one waits: the farm repaints then even when
    /// idle.
    pub fn next_change(&self, now_ms: i64) -> Option<std::time::Duration> {
        self.burials
            .iter()
            .filter(|b| b.grave(&self.dead).is_none() && !b.certified(&self.dead))
            .map(|b| {
                let start = if b.still {
                    b.deadline_ms()
                } else {
                    b.deadline_ms() - SINK_MS
                };
                start.saturating_sub(now_ms).max(0)
            })
            .min()
            .map(|ms| std::time::Duration::from_millis(ms as u64))
    }

    /// Sends the ghost of a dwarf that just left the clan up to the graveyard. Under reduced
    /// motion its stone just appears.
    #[allow(clippy::too_many_arguments)]
    pub fn bury(
        &mut self,
        scene: &Scene,
        id: &NodeId,
        mourner: &Mourner,
        body: &Body,
        spot: &Spot,
        now_ms: i64,
        now_s: f64,
        still: bool,
    ) {
        let Some(plot) = scene.graveyard else {
            return;
        };
        let mut burial = Burial {
            node_id: id.as_str().to_owned(),
            mourner: mourner.clone(),
            since_ms: mourner.released_at_ms.unwrap_or(now_ms).min(now_ms) - SLACK_MS,
            died_ms: now_ms,
            rise_at_s: now_s - RISE_S,
            flight: None,
            still,
        };
        let stood = burial.grave(&self.dead).is_some();
        if !still {
            let from = motion::from_unit(body.at, scene.rect);
            let way_up = way_up(scene, plot, from, spot);
            let last = *way_up.last().expect("a way up has points");
            let length = motion::path_length(&way_up)
                + (plot.center().x - last.x).abs()
                + (plot.bottom() - last.y).abs();
            let speed = 6.0 * scene.cell().max(CELL * plot_px(plot));
            let duration_s = f64::from(length / speed).clamp(FLOAT_MIN_S, FLOAT_MAX_S);
            if !stood {
                burial.rise_at_s = now_s + duration_s;
            }
            burial.flight = Some(Flight {
                way_up: way_up
                    .into_iter()
                    .map(|p| motion::to_unit(p, scene.rect))
                    .collect(),
                start_s: now_s,
                duration_s,
                size: body.size,
            });
        }
        self.burials.push(burial);
    }

    /// The slot a stone with `key` stands in; the `+N` stone for one that doesn't fit.
    fn slot_of(&self, key: &str) -> Option<usize> {
        self.stones.iter().position(|s| s.key() == key).or_else(|| {
            self.stones
                .iter()
                .position(|s| matches!(s.mark, Mark::More(_)))
        })
    }

    /// The foot of the grave a risen dwarf from `ghost_id` climbs out of.
    fn grave_of(&self, plot: Rect, ghost_id: &str) -> Pos2 {
        self.slot_of(ghost_id)
            .map_or(plot.center_bottom(), |slot| slot_foot(plot, slot))
    }

    /// Starts `id`'s climb out of its grave if it is newly risen in this view (just drawn or just
    /// marked), and returns the grave's foot. Under reduced motion it is only marked as seen.
    pub fn start_rising(
        &mut self,
        scene: &Scene,
        id: &NodeId,
        born: bool,
        now_ms: i64,
        now_s: f64,
        still: bool,
    ) -> Option<Pos2> {
        let plot = scene.graveyard?;
        let (ghost, at_ms) = self.risen.get(id)?;
        if self.risen_seen.contains(id) || !(born || now_ms - at_ms < RECENT_RISE_MS) {
            return None;
        }
        self.risen_seen.insert(id.clone());
        let grave = self.grave_of(plot, ghost);
        if !still {
            self.risings.insert(
                id.clone(),
                Rising {
                    grave: motion::to_unit(grave, scene.rect),
                    start_s: now_s,
                },
            );
        }
        Some(grave)
    }

    /// Where a climbing dwarf `size` points tall is drawn, its feet still in the grave.
    pub fn climbing(&self, id: &NodeId, scene: &Scene, size: f32, now_s: f64) -> Option<Pos2> {
        let rising = self.risings.get(id)?;
        let k = rising.climb(now_s)?;
        let grave = motion::from_unit(rising.grave, scene.rect);
        let eased = 1.0 - (1.0 - k) * (1.0 - k);
        Some(grave - vec2(0.0, size / 2.0) + vec2(0.0, (1.0 - eased) * size))
    }

    /// The ground line hiding what of a climbing dwarf is still in its grave.
    pub fn ground(&self, id: &NodeId, scene: &Scene, now_s: f64) -> Option<f32> {
        let rising = self.risings.get(id)?;
        rising.climb(now_s)?;
        Some(motion::from_unit(rising.grave, scene.rect).y)
    }

    pub fn hit(&self, scene: &Scene, p: Pos2) -> Option<Hit> {
        let plot = scene.graveyard?;
        if !plot.contains(p) {
            return None;
        }
        Some(
            (0..self.stones.len())
                .find(|&slot| slot_rect(plot, slot).contains(p))
                .map_or(Hit::Plot, Hit::Stone),
        )
    }

    /// The ghost a click on `hit` opens the Graveyard window at.
    pub fn ghost_at(&self, hit: Hit) -> Option<String> {
        match hit {
            Hit::Stone(slot) => match &self.stones.get(slot)?.mark {
                Mark::Ghost(id) => Some(id.clone()),
                _ => None,
            },
            Hit::Plot => None,
        }
    }

    /// The hover card for `hit`.
    pub fn describe(&self, hit: Hit) -> String {
        let mark = match hit {
            Hit::Stone(slot) => self.stones.get(slot).map(|s| &s.mark),
            Hit::Plot => None,
        };
        match mark {
            Some(Mark::More(n)) => format!("{n} more in the graveyard · click to see them all"),
            Some(Mark::Ghost(id)) => match self.dead.get(id) {
                Some(grave) => format!(
                    "{}\nDied {} · {}\n{}",
                    grave.name(),
                    crate::ui::graveyard::local_time(grave.entry.died_at_ms, "%-d %b %Y, %H:%M"),
                    grave.ending.label(),
                    grave.line()
                ),
                None => "The graveyard".into(),
            },
            Some(Mark::Pending(node)) => {
                let label = self
                    .burials
                    .iter()
                    .find(|b| &b.node_id == node)
                    .map(|b| b.mourner.label.as_str())
                    .or_else(|| {
                        self.dead
                            .queued
                            .iter()
                            .find(|q| &q.node_id == node)
                            .map(|q| q.name.as_str())
                    })
                    .unwrap_or("A dwarf");
                format!("{label}\nDied just now · being buried")
            }
            None => match self.resting {
                0 => "The graveyard · no one is buried here yet".into(),
                1 => "The graveyard · 1 dwarf rests here".into(),
                n => format!("The graveyard · {n} dwarves rest here"),
            },
        }
    }

    /// The fence, the sign and the stones.
    pub(super) fn paint(&self, painter: &Painter, scene: &Scene, hovered: Option<Hit>) {
        let Some(plot) = scene.graveyard else {
            return;
        };
        let px = plot_px(plot);
        fence(painter, plot, px);
        sign(painter, plot, px, self.resting);
        let ground = Rect::everything_above(plot.bottom());
        let buried = super::zoom::clipped(painter, scene.rect, ground);
        for (slot, stone) in self.stones.iter().enumerate() {
            let foot = slot_foot(plot, slot);
            let height = stone.form.height(stone.seed());
            let sunk = foot + vec2(0.0, (1.0 - stone.up) * (height + 1.0) * px);
            let lit = hovered == Some(Hit::Stone(slot));
            paint_stone(&buried, stone, sunk, height, px, lit);
            if stone.fresh {
                mound(painter, foot, px, stone.up);
            }
        }
    }

    /// Ghosts floating up, and earth bursting out of graves being climbed out of.
    pub(super) fn paint_spirits(&self, painter: &Painter, scene: &Scene, now_s: f64) {
        let Some(plot) = scene.graveyard else {
            return;
        };
        for burial in &self.burials {
            let Some(flight) = &burial.flight else {
                continue;
            };
            let slot = self.slot_of(burial.key(&self.dead));
            let foot = slot.map_or(plot.center_bottom(), |s| slot_foot(plot, s));
            if let Some((center, size, alpha, facing_right)) =
                flight.frame(scene.rect, foot, CELL * plot_px(plot), now_s)
            {
                for shape in ghost(center, size, now_s, facing_right, alpha) {
                    painter.add(shape);
                }
            }
        }
        for rising in self.risings.values() {
            let grave = motion::from_unit(rising.grave, scene.rect);
            let age = (now_s - rising.start_s) as f32;
            let height = 1.4 * CELL * plot_px(plot);
            for shape in super::rot::rising(grave, height, age, false) {
                painter.add(shape);
            }
        }
    }
}

/// A ghost's way up from `from`: through the hold to the shaft's mouth as a dwarf walks, then
/// straight up to the plot's sky line.
fn way_up(scene: &Scene, plot: Rect, from: Pos2, spot: &Spot) -> Vec<Pos2> {
    let sky = plot.top() + 2.0 * plot_px(plot);
    let mut path = if from.y < scene.surface_y {
        vec![from]
    } else {
        let mouth = pos2(scene.entrance_x(), scene.surface_y - 0.5 * scene.cell());
        motion::route(from, mouth, spot, &Spot::Landing(0), scene)
    };
    let last = *path.last().unwrap_or(&from);
    path.push(pos2(last.x, sky));
    path.dedup();
    path
}

impl Flight {
    /// The ghost at `now_s`, ending in the grave at `foot`, where it is `end_size` tall: its
    /// middle, size, opacity and heading; `None` once it is in the ground.
    fn frame(
        &self,
        rect: Rect,
        foot: Pos2,
        end_size: f32,
        now_s: f64,
    ) -> Option<(Pos2, f32, f32, bool)> {
        let t = ((now_s - self.start_s) / self.duration_s) as f32;
        if !(0.0..1.0).contains(&t) {
            return None;
        }
        let mut path: Vec<Pos2> = self
            .way_up
            .iter()
            .map(|p| motion::from_unit(*p, rect))
            .collect();
        let top = *path.last()?;
        path.extend([pos2(foot.x, top.y), foot - vec2(0.0, 0.2 * end_size)]);
        let eased = motion::ease(t);
        let (at, heading) = motion::along(&path, eased);
        let size = self.size + (end_size - self.size) * eased;
        let sway = (now_s * 4.0).sin() as f32 * 0.08 * size;
        let alpha = (t / 0.1).min(1.0) * ((1.0 - t) / 0.15).min(1.0);
        Some((at + vec2(sway, -0.1 * size), size, alpha, heading.x >= 0.0))
    }
}

/// A translucent dwarf silhouette `size` tall around `center`: hood, beard and a body that thins
/// into a waving tail.
pub fn ghost(center: Pos2, size: f32, now_s: f64, facing_right: bool, alpha: f32) -> Vec<Shape> {
    let fill = GHOST.gamma_multiply(0.82 * alpha);
    let edge = Stroke::new((size * 0.03).max(0.5), GHOST_EDGE.gamma_multiply(alpha));
    let dir = if facing_right { 1.0 } else { -1.0 };
    let at = |x: f32, y: f32| center + vec2(x * dir, y) * size;
    let wave = (now_s * 6.0) as f32;
    let mut out = Vec::new();
    // The hood trails behind, pointed like a dwarf's.
    out.push(Shape::convex_polygon(
        vec![at(-0.16, -0.26), at(-0.42, -0.5), at(0.12, -0.36)],
        fill,
        edge,
    ));
    out.push(Shape::convex_polygon(
        vec![
            at(-0.22, -0.12),
            at(-0.18, -0.24),
            at(0.18, -0.24),
            at(0.22, -0.12),
            at(0.2, 0.3),
            at(-0.2, 0.3),
        ],
        fill,
        edge,
    ));
    out.push(Shape::circle_filled(at(0.0, -0.26), 0.17 * size, fill));
    for i in 0..3 {
        let x = -0.14 + 0.14 * i as f32;
        let bob = 0.04 * (wave + i as f32 * 2.1).sin();
        out.push(Shape::circle_filled(at(x, 0.3 + bob), 0.075 * size, fill));
    }
    // The beard, a paler wedge under the face.
    out.push(Shape::convex_polygon(
        vec![at(-0.12, -0.18), at(0.16, -0.18), at(0.04, 0.02)],
        GHOST.gamma_multiply(alpha),
        Stroke::NONE,
    ));
    for x in [0.02, 0.1] {
        out.push(Shape::circle_filled(
            at(x, -0.28),
            (0.028 * size).max(0.6),
            INK.gamma_multiply(0.8 * alpha),
        ));
    }
    out
}

fn fence(painter: &Painter, plot: Rect, px: f32) {
    let at = |x: f32, y: f32| pos2(plot.left() + x * px, plot.bottom() + y * px);
    let post = |x: f32| {
        Shape::convex_polygon(
            vec![
                at(x, 0.0),
                at(x, -9.0),
                at(x + 1.0, -10.5),
                at(x + 2.0, -9.0),
                at(x + 2.0, 0.0),
            ],
            WOOD,
            Stroke::new(0.5 * px, WOOD_DARK),
        )
    };
    for y in [-7.5, -3.5] {
        painter.rect_filled(
            Rect::from_min_max(at(1.0, y), at(GRAVEYARD_W - 1.0, y + 1.3)),
            0.0,
            WOOD_DARK,
        );
    }
    for x in [0.0, 16.0, 32.0, 48.0, 64.0, 80.0, GRAVEYARD_W - 2.0] {
        painter.add(post(x));
    }
}

fn sign(painter: &Painter, plot: Rect, px: f32, count: usize) {
    let text = if count == 0 {
        "GRAVEYARD".to_owned()
    } else {
        format!("GRAVEYARD · {count}")
    };
    let galley = painter.layout_no_wrap(text, FontId::monospace(4.0 * px + 2.0), PARCHMENT);
    let board = Rect::from_min_size(
        plot.left_top() + vec2(1.0, 0.0) * px,
        galley.size() + vec2(4.0, 2.0) * px,
    );
    for x in [board.left() + 2.0 * px, board.right() - 3.0 * px] {
        painter.rect_filled(
            Rect::from_min_max(
                pos2(x, board.bottom()),
                pos2(x + px, plot.bottom() - 9.0 * px),
            ),
            0.0,
            WOOD_DARK,
        );
    }
    painter.rect_filled(board, px, WOOD_DARK);
    painter.rect_stroke(
        board,
        px,
        Stroke::new(0.5 * px, WOOD),
        eframe::egui::StrokeKind::Inside,
    );
    painter.galley(board.min + vec2(2.0, 1.0) * px, galley, PARCHMENT);
}

/// One stone with its marks, standing on `foot`.
fn paint_stone(painter: &Painter, stone: &Stone, foot: Pos2, height: f32, px: f32, lit: bool) {
    let at = |x: f32, y: f32| foot + vec2(x, y) * px;
    let h = height;
    let edge = Stroke::new(
        if lit { 1.2 * px } else { 0.6 * px },
        if lit { LIGHT } else { STONE_DARK },
    );
    match stone.form {
        Form::Slab => {
            painter.add(Shape::convex_polygon(
                vec![
                    at(-4.0, 0.0),
                    at(-4.0, -h + 3.0),
                    at(-3.2, -h + 1.2),
                    at(-1.6, -h + 0.2),
                    at(1.6, -h + 0.2),
                    at(3.2, -h + 1.2),
                    at(4.0, -h + 3.0),
                    at(4.0, 0.0),
                ],
                GRANITE,
                edge,
            ));
            if !matches!(stone.mark, Mark::More(_)) {
                for y in [-h + 5.0, -h + 7.0] {
                    painter
                        .line_segment([at(-2.0, y), at(2.0, y)], Stroke::new(0.5 * px, STONE_DARK));
                }
            }
        }
        Form::Cross => {
            let upright = Rect::from_min_max(at(-1.6, -h), at(1.6, 0.0));
            let arms = Rect::from_min_max(at(-4.2, -h + 3.0), at(4.2, -h + 6.2));
            for r in [upright, arms] {
                painter.rect_filled(r.expand(edge.width), 0.0, edge.color);
            }
            for r in [upright, arms] {
                painter.rect_filled(r, 0.0, GRANITE);
            }
            painter.rect_filled(
                Rect::from_min_max(at(-1.6, -h), at(-0.8, 0.0)),
                0.0,
                GRANITE_LIGHT,
            );
        }
        Form::Rune => {
            painter.add(Shape::convex_polygon(
                vec![
                    at(-3.8, 0.0),
                    at(-4.4, -h + 4.0),
                    at(-2.0, -h),
                    at(1.6, -h + 0.8),
                    at(4.0, -h + 5.0),
                    at(3.6, 0.0),
                ],
                GRANITE,
                edge,
            ));
            let rune = Stroke::new(0.7 * px, STONE_DARK);
            painter.line_segment([at(-0.5, -h + 3.0), at(-0.5, -h + 10.0)], rune);
            painter.line_segment([at(-0.5, -h + 3.5), at(1.5, -h + 5.5)], rune);
            painter.line_segment([at(1.5, -h + 5.5), at(-0.5, -h + 7.0)], rune);
        }
    }
    if let Mark::More(n) = stone.mark {
        painter.text(
            at(0.0, -h / 2.0 + 0.5),
            Align2::CENTER_CENTER,
            format!("+{n}"),
            FontId::monospace(3.5 * px + 1.5),
            STONE_DARK,
        );
    }
    if stone.cracked {
        // A split down the face: a dark line with a pale broken edge beside it.
        let points = [
            (1.2, -h),
            (0.0, -h + 3.0),
            (1.6, -h + 5.5),
            (0.2, -h + 8.0),
            (1.2, -h + 10.5),
        ];
        for (dx, stroke) in [
            (0.7, Stroke::new(0.5 * px, GRANITE_LIGHT)),
            (0.0, Stroke::new(0.8 * px, INK)),
        ] {
            for pair in points.windows(2) {
                painter.line_segment(
                    [at(pair[0].0 + dx, pair[0].1), at(pair[1].0 + dx, pair[1].1)],
                    stroke,
                );
            }
        }
    }
    if stone.quill {
        // A faint quill leaning on the stone: the eulogy is being written.
        let tip = at(3.4, -h - 2.5);
        let nib = at(1.2, -h + 6.0);
        let side = vec2(1.0, 0.25) * px;
        painter.add(Shape::convex_polygon(
            vec![
                tip,
                tip.lerp(nib, 0.45) + side,
                nib,
                tip.lerp(nib, 0.45) - side,
            ],
            PARCHMENT.gamma_multiply(0.75),
            Stroke::NONE,
        ));
        painter.line_segment([tip, nib], Stroke::new(0.4 * px, INK.gamma_multiply(0.6)));
    }
    if stone.lantern {
        let hook = at(3.0, -h + 1.0);
        painter.circle_filled(
            hook + vec2(0.0, -2.0) * px,
            4.5 * px,
            LIGHT.gamma_multiply(0.22),
        );
        painter.line_segment(
            [hook, hook + vec2(0.0, -1.0) * px],
            Stroke::new(0.5 * px, IRON),
        );
        let body = Rect::from_center_size(hook + vec2(0.0, -2.6) * px, vec2(2.4, 3.2) * px);
        painter.rect_filled(body, 0.4 * px, GOLD);
        painter.rect_stroke(
            body,
            0.4 * px,
            Stroke::new(0.4 * px, IRON),
            eframe::egui::StrokeKind::Outside,
        );
    }
}

/// Turned earth in front of a fresh grave, heaped as its stone rises.
fn mound(painter: &Painter, foot: Pos2, px: f32, up: f32) {
    let h = 1.0 + 2.0 * up;
    let at = |x: f32, y: f32| foot + vec2(x, y) * px;
    painter.add(Shape::convex_polygon(
        vec![
            at(-5.0, 1.0),
            at(-3.5, -h * 0.7),
            at(0.0, -h),
            at(3.5, -h * 0.7),
            at(5.0, 1.0),
        ],
        EARTH,
        Stroke::NONE,
    ));
    painter.line_segment(
        [at(-2.5, -h * 0.75), at(1.0, -h * 0.9)],
        Stroke::new(0.5 * px, EARTH_LIGHT),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graveyard::watch::{Ending, Queued};
    use crate::graveyard::{Agent, Cause, IndexEntry};

    const NOW_MS: i64 = 1_794_312_000_000;

    fn grave(id: &str, died: i64) -> Grave {
        Grave {
            entry: IndexEntry {
                ghost_id: id.into(),
                name: Some(format!("Sir {id}")),
                label: id.into(),
                repo: Some("app".into()),
                branch: None,
                died_at_ms: died,
                cause: Cause::Closed,
                agent: Agent::Claude,
                dir: format!("2026/11/{id}"),
                soul_kept: true,
                soul_bytes: 0,
                pinned: false,
                eulogy: EulogyState::Written,
                summary: "Fixed it.".into(),
                node_id: format!("term:{id}"),
                sessions: Vec::new(),
                forgotten: false,
            },
            ending: Ending::Died(Cause::Closed),
            eulogy_line: None,
        }
    }

    fn plot(n: usize) -> Plot {
        Plot {
            graves: (0..n)
                .map(|i| grave(&format!("g{i}"), NOW_MS - 2 * DAY_MS - i as i64))
                .collect(),
            queued: Vec::new(),
        }
    }

    fn burial(node: &str, died_ms: i64, rise_at_s: f64) -> Burial {
        Burial {
            node_id: node.into(),
            mourner: mourner_of(node),
            since_ms: died_ms - SLACK_MS,
            died_ms,
            rise_at_s,
            flight: None,
            still: false,
        }
    }

    fn keys(stones: &[Stone]) -> Vec<String> {
        stones.iter().map(|s| s.key().to_owned()).collect()
    }

    fn none() -> HashSet<&'static str> {
        HashSet::new()
    }

    #[test]
    fn stones_are_newest_first_and_eight_fit() {
        let (s, _) = stones(&plot(8), &[], &none(), &none(), NOW_MS, 0.0);
        assert_eq!(
            keys(&s),
            (0..8).map(|i| format!("g{i}")).collect::<Vec<_>>()
        );
        assert!(
            s.iter()
                .all(|s| matches!(s.mark, Mark::Ghost(_)) && s.up == 1.0)
        );
        let (s, _) = stones(&plot(9), &[], &none(), &none(), NOW_MS, 0.0);
        assert_eq!(s.len(), SLOTS);
        assert_eq!(s[6].key(), "g6");
        assert_eq!(s[7].mark, Mark::More(2));
        let (s, resting) = stones(&Plot::default(), &[], &none(), &none(), NOW_MS, 0.0);
        assert!(s.is_empty() && resting == 0);
    }

    #[test]
    fn stones_show_fresh_quill_lantern_and_crack() {
        let mut p = plot(4);
        p.graves[0].entry.died_at_ms = NOW_MS - DAY_MS + 1;
        p.graves[1].entry.eulogy = EulogyState::Pending;
        p.graves[2].entry.pinned = true;
        let risen: HashSet<&str> = ["g3"].into();
        let (s, _) = stones(&p, &[], &risen, &none(), NOW_MS, 0.0);
        let marks = |s: &Stone| (s.fresh, s.quill, s.lantern, s.cracked);
        assert_eq!(marks(&s[0]), (true, false, false, false));
        assert_eq!(marks(&s[1]), (false, true, false, false));
        assert_eq!(marks(&s[2]), (false, false, true, false));
        assert_eq!(marks(&s[3]), (false, false, false, true));
    }

    #[test]
    fn shapes_vary_by_seed_and_survive_the_burial() {
        let forms: HashSet<_> = (0..30)
            .map(|i| format!("term:t{i}"))
            .map(|k| Form::of(&k))
            .map(|f| f as u8)
            .collect();
        assert_eq!(forms.len(), 3);
        // A pending stone keeps its shape once its index line arrives.
        let (pending, _) = stones(
            &Plot::default(),
            &[burial("term:g0", NOW_MS, 0.0)],
            &none(),
            &none(),
            NOW_MS,
            1.0,
        );
        let (buried, _) = stones(&plot(1), &[], &none(), &none(), NOW_MS, 1.0);
        assert_eq!(pending[0].form, buried[0].form);
    }

    #[test]
    fn burials_come_first_and_take_over_their_grave_in_place() {
        let p = plot(8);
        let b = [
            burial("term:new", NOW_MS, 10.0),
            burial("term:newer", NOW_MS + 5, 10.0),
        ];
        let (s, _) = stones(&p, &b, &none(), &none(), NOW_MS, 10.3);
        assert_eq!(&keys(&s)[..3], ["term:newer", "term:new", "g0"]);
        assert_eq!(s[7].mark, Mark::More(3));
        assert!(s[0].fresh && s[0].quill && (s[0].up - 0.5).abs() < 0.01);
        // The index line arrives while the stone is still rising: it stays risen just as far.
        let mut p = plot(2);
        let mut g = grave("ghost-new", NOW_MS + 1_000);
        g.entry.node_id = "term:new".into();
        p.graves.insert(0, g);
        let (s, _) = stones(
            &p,
            &[burial("term:new", NOW_MS, 10.0)],
            &none(),
            &none(),
            NOW_MS,
            10.3,
        );
        assert_eq!(keys(&s), ["ghost-new", "g0", "g1"]);
        assert!((s[0].up - 0.5).abs() < 0.01);
    }

    #[test]
    fn an_older_ghost_of_the_same_dwarf_is_not_this_death() {
        let mut p = plot(1);
        p.graves[0].entry.node_id = "term:new".into();
        p.graves[0].entry.died_at_ms = NOW_MS - DAY_MS;
        let b = burial("term:new", NOW_MS, 10.0);
        assert!(b.grave(&p).is_none());
        // A risen dwarf dying again reburies the ghost it came from.
        let mut again = b.clone();
        again.mourner.ghost_of = Some("g0".into());
        p.graves[0].entry.died_at_ms = NOW_MS;
        assert!(again.grave(&p).is_some());
    }

    #[test]
    fn stones_skip_dwarves_still_alive() {
        let living: HashSet<&str> = ["term:g1"].into();
        let (s, resting) = stones(&plot(3), &[], &none(), &living, NOW_MS, 0.0);
        assert_eq!(keys(&s), ["g0", "g2"]);
        assert_eq!(resting, 2);
    }

    #[test]
    fn a_ghost_floats_from_its_dwarf_to_its_stone_and_sinks_in() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let flight = Flight {
            way_up: vec![pos2(0.5, 0.8), pos2(0.5, 0.05)],
            start_s: 10.0,
            duration_s: 2.0,
            size: 30.0,
        };
        let foot = pos2(100.0, 120.0);
        let start = flight.frame(rect, foot, 16.0, 10.0).unwrap();
        assert!((start.0.y - (480.0 - 3.0)).abs() < 3.0, "{start:?}");
        assert_eq!(start.2, 0.0);
        let middle = flight.frame(rect, foot, 16.0, 11.0).unwrap();
        assert!(middle.0.y < start.0.y && middle.2 == 1.0);
        let end = flight.frame(rect, foot, 16.0, 11.99).unwrap();
        assert!((end.0.x - foot.x).abs() < 2.0 && end.2 < 0.1, "{end:?}");
        assert!(flight.frame(rect, foot, 16.0, 12.0).is_none());
    }

    #[test]
    fn the_way_up_leaves_through_the_landing_shaft() {
        use super::super::layout_tests::{scene, typical_clan};
        let scene = scene(&typical_clan(12));
        let plot = scene.graveyard.unwrap();
        let deep = scene
            .dwarves
            .iter()
            .find(|d| d.pos.y > scene.gallery.bottom())
            .unwrap();
        let path = way_up(&scene, plot, deep.pos, &deep.spot);
        assert_eq!(path[0], deep.pos);
        let top = path.last().unwrap();
        assert!(top.y < plot.center().y, "{top:?}");
        assert!((top.x - scene.entrance_x()).abs() < 1.0);
        let on_surface = way_up(
            &scene,
            plot,
            pos2(300.0, scene.surface_y - 5.0),
            &Spot::Landing(0),
        );
        assert_eq!(on_surface.len(), 2);
    }

    fn risen_yard(risen_ago_ms: i64) -> (Yard, Scene, ClanSnapshot) {
        use super::super::layout_tests::{id, scene, snapshot};
        let now = crate::control::server::now_ms();
        let mut s = snapshot();
        let mut risen = crate::risen::fixture("loose");
        risen.ghost_id = "g2".into();
        risen.risen_at_ms = now - risen_ago_ms;
        s.risen.insert(id("loose"), risen);
        let mut yard = Yard::default();
        yard.set_dead(Arc::new(plot(4)));
        yard.tick(&s, now, 0.0);
        (yard, scene(&s), s)
    }

    #[test]
    fn a_risen_dwarf_climbs_out_of_its_grave_once() {
        use super::super::layout_tests::id;
        let now = crate::control::server::now_ms();
        let (mut yard, scene, _) = risen_yard(10 * 60_000);
        let loose = id("loose");
        let grave = slot_foot(scene.graveyard.unwrap(), 2);
        assert_eq!(
            yard.start_rising(&scene, &loose, true, now, 1.0, false),
            Some(grave)
        );
        assert!(yard.stones()[2].cracked);
        assert_eq!(
            yard.start_rising(&scene, &loose, true, now, 1.1, false),
            None
        );
        let pos = yard.climbing(&loose, &scene, 30.0, 1.3).unwrap();
        assert_eq!(yard.ground(&loose, &scene, 1.3), Some(grave.y));
        assert!(
            pos.y > grave.y - 15.0,
            "still partly in the ground: {pos:?}"
        );
        assert!(
            yard.climbing(&loose, &scene, 30.0, 1.0 + CLIMB_S + 0.1)
                .is_none()
        );
    }

    /// End to end from P4's record of a summon: `risen.json` written by `AfterSummon::finish`,
    /// reread as the app does when its mtime changes, marked on the snapshot.
    #[test]
    fn a_resurrect_recorded_in_risen_json_cracks_its_stone_and_climbs_out() {
        use super::super::layout_tests::{scene, snapshot};
        use crate::graveyard::summon::{AfterSummon, Mode};
        let tmp = tempfile::tempdir().unwrap();
        let mut risings = crate::risen::Risings::load(tmp.path().join(crate::risen::FILE));
        let after = |mode| AfterSummon {
            ghost_id: "g2".into(),
            mode,
            name: "Sir Two".into(),
            label: "loose".into(),
            repo: None,
            original_node_id: "term:old".into(),
            died_at_ms: 1,
            worktree: None,
            temp_copy: None,
            graveyard_root: tmp.path().join("graveyard"),
            data_dir: tmp.path().to_path_buf(),
        };
        let risen_id = NodeId::terminal("risen1");
        let mut s = snapshot();
        let loose = s
            .nodes
            .iter_mut()
            .find(|n| n.id.as_str() == "loose")
            .unwrap();
        loose.id = risen_id.clone();
        s.add_king();
        let mut yard = Yard::default();
        yard.set_dead(Arc::new(plot(4)));

        // A séance brings no one out of the grave.
        after(Mode::Seance).finish(Some("risen1"), true);
        risings.refresh();
        assert!(risings.entries().is_empty());

        after(Mode::Resurrect).finish(Some("risen1"), true);
        risings.refresh();
        s.mark_risen(risings.entries());
        let now = crate::control::server::now_ms();
        yard.tick(&s, now, 0.0);
        let scene = scene(&s);
        assert!(yard.stones()[2].cracked);
        let foot = yard.start_rising(&scene, &risen_id, true, now, 1.0, false);
        assert_eq!(foot, Some(slot_foot(scene.graveyard.unwrap(), 2)));
        assert!(yard.climbing(&risen_id, &scene, 30.0, 1.2).is_some());
    }

    #[test]
    fn only_a_newly_risen_dwarf_climbs() {
        use super::super::layout_tests::id;
        let now = crate::control::server::now_ms();
        let (mut yard, scene, _) = risen_yard(10 * 60_000);
        assert_eq!(
            yard.start_rising(&scene, &id("loose"), false, now, 1.0, false),
            None
        );
        let (mut yard, scene, _) = risen_yard(5_000);
        assert!(
            yard.start_rising(&scene, &id("loose"), false, now, 1.0, false)
                .is_some()
        );
        assert_eq!(
            yard.start_rising(&scene, &id("idle"), true, now, 1.0, false),
            None
        );
    }

    #[test]
    fn under_reduced_motion_nothing_climbs_or_floats() {
        use super::super::layout_tests::id;
        let now = crate::control::server::now_ms();
        let (mut yard, scene, s) = risen_yard(1_000);
        let loose = id("loose");
        assert!(
            yard.start_rising(&scene, &loose, true, now, 1.0, true)
                .is_some()
        );
        assert!(yard.climbing(&loose, &scene, 30.0, 1.2).is_none());
        assert!(!yard.animating(now, 1.2), "no earth bursts");
        yard.bury(
            &scene,
            &id("gone"),
            &mourner_of("gone"),
            &body(),
            &Spot::Landing(0),
            now,
            2.0,
            true,
        );
        yard.tick(&s, now, 2.0);
        assert!(!yard.animating(now, 2.0), "no ghost floats");
        assert_eq!(yard.stones()[0].key(), "gone");
        assert_eq!(yard.stones()[0].up, 1.0, "its stone just appears");
    }

    /// A yard where `gone` just died and was buried, with `queued` certificates waiting.
    fn buried_gone(still: bool, queued: Vec<Queued>) -> (Yard, ClanSnapshot, i64) {
        use super::super::layout_tests::id;
        let now = crate::control::server::now_ms();
        let (mut yard, scene, s) = risen_yard(10 * 60_000);
        yard.set_dead(Arc::new(Plot {
            graves: plot(4).graves,
            queued,
        }));
        let spot = Spot::Landing(0);
        yard.bury(
            &scene,
            &id("gone"),
            &mourner_of("gone"),
            &body(),
            &spot,
            now,
            2.0,
            still,
        );
        (yard, s, now)
    }

    fn queued(node: &str, held: bool) -> Queued {
        Queued {
            node_id: node.into(),
            name: format!("Sir {node}"),
            died_at_ms: crate::control::server::now_ms(),
            held,
        }
    }

    #[test]
    fn a_stone_nobody_certified_sinks_away() {
        let (mut yard, s, now) = buried_gone(false, Vec::new());
        let sinking = now + CERT_WAIT_MS - SINK_MS / 2;
        yard.tick(&s, sinking, 100.0);
        assert_eq!(yard.stones()[0].key(), "gone");
        assert!((yard.stones()[0].up - 0.5).abs() < 0.01);
        assert!(yard.animating(sinking, 100.0));
        assert_eq!(
            yard.next_change(now),
            Some(std::time::Duration::from_millis(
                (CERT_WAIT_MS - SINK_MS) as u64
            ))
        );
        yard.tick(&s, now + CERT_WAIT_MS + 1, 100.0);
        assert_ne!(yard.stones()[0].key(), "gone");
    }

    #[test]
    fn under_reduced_motion_an_uncertified_stone_goes_at_once() {
        let (mut yard, s, now) = buried_gone(true, Vec::new());
        yard.tick(&s, now + CERT_WAIT_MS - 1, 2.0);
        assert_eq!(yard.stones()[0].up, 1.0);
        assert!(!yard.animating(now + CERT_WAIT_MS - 1, 2.0));
        yard.tick(&s, now + CERT_WAIT_MS, 2.0);
        assert_ne!(yard.stones()[0].key(), "gone");
    }

    #[test]
    fn a_certified_burial_waits_for_its_ghost() {
        let (mut yard, s, now) = buried_gone(true, vec![queued("gone", false)]);
        yard.tick(&s, now + 10 * CERT_WAIT_MS, 2.0);
        assert_eq!(yard.stones()[0].key(), "gone");
        assert_eq!(yard.stones()[0].up, 1.0);
        assert!(yard.stones()[0].quill);
        assert_eq!(yard.next_change(now), None);
    }

    #[test]
    fn a_queued_certificate_has_a_stone_unless_held() {
        let now = crate::control::server::now_ms();
        let (mut yard, _, s) = risen_yard(10 * 60_000);
        yard.set_dead(Arc::new(Plot {
            graves: plot(2).graves,
            queued: vec![
                queued("closed-elsewhere", false),
                queued("held", true),
                queued("loose", false),
            ],
        }));
        yard.tick(&s, now, 2.0);
        // `loose` is still in the clan: its certificate was queued just before its close.
        assert_eq!(keys(yard.stones()), ["closed-elsewhere", "g0", "g1"]);
        assert_eq!(
            yard.describe(Hit::Stone(0)),
            "Sir closed-elsewhere\nDied just now · being buried"
        );
    }

    fn mourner_of(name: &str) -> Mourner {
        Mourner {
            label: name.into(),
            ghost_of: None,
            face: name.into(),
            released_at_ms: None,
        }
    }

    fn body() -> Body {
        Body {
            at: pos2(0.5, 0.5),
            size: 30.0,
            facing_right: true,
            alpha: 1.0,
            look: crate::ui::dwarf::Look::from_seed(1),
            seed: 0,
        }
    }
}
