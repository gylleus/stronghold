//! Where everything in the farm goes: a function of the snapshot, the view's rect and the
//! room plan ([`super::rooms`]), so the state → position mapping is testable without drawing.
//!
//! The farm is a side view: sky above the surface, the "the user" landing on the surface at the
//! left, one throne-room row beneath the surface walkway, and horizontal working
//! galleries cut into the rock below. Runs and repos keep
//! separate horizontal segments, with local ladders and access passages joining the main shaft.
//! Parked agents sleep in the resting area's beds; coordinators stand at their room's mouth.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};
use serde::{Deserialize, Serialize};

use crate::model::{ClanSnapshot, EdgeKind, Node, NodeId, NodeKind, NodeState, RepoIndex};
use crate::orca::AgentIdentity;

use super::rooms::{Demand, LABEL_GAP, RoomPlan};

/// Side of a sprite cell in texels.
pub const CELL: f32 = 16.0;
/// The user's rune portal in texels.
pub const PORTAL_W: f32 = 32.0;
pub const PORTAL_H: f32 = 40.0;
/// Characters of a tunnel label before it is cut.
const LABEL_CHARS: usize = 28;
/// Distance between rows of dwarves, in cells: room for a row's bubbles above and name tags
/// below.
pub(super) const ROW: f32 = 2.5;
/// Width of a dwarf's slot in a row, in cells: room for its name tag.
pub(super) const SLOT: f32 = 2.1;
/// Room under a dwarf for its name tag, in cells.
const TAG: f32 = 0.85;
/// Width reserved at the left of all work levels for their shared ladder.
pub(super) const LADDER_GAP: f32 = 1.8;
/// A bed in texels: its size, and the mattress top's height above the floor.
pub const BED_W: f32 = 20.0;
pub const BED_H: f32 = 9.0;
pub const MATTRESS_TOP: f32 = 6.0;
/// Texels a sleeper is raised to lie on its bed's mattress, under the blanket.
pub const SLEEPER_LIFT: f32 = 2.0;

/// What a tunnel belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TunnelKey {
    Run(String),
    /// Loose terminals of a repo (see [`crate::model::node_repo`]).
    Repo(String),
    /// Parked agents, asleep ([`crate::park`]).
    RestingArea,
    /// Accepted only when migrating saved tunnel plans.
    AttentionQueue,
}

/// A logical place a dwarf occupies. A dwarf walks when its spot changes; a spot keeping its
/// place while the view resizes does not.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Spot {
    Audience(usize),
    /// The librarian beside the Ledger lectern.
    Ledger,
    King,
    Comms,
    /// On the surface waiting for the user, the nth in line.
    Landing(usize),
    /// In the storage chamber with its crumb, the nth on the pile.
    Storage(usize),
    /// At the mouth of a tunnel (coordinators and attendants).
    Mouth(TunnelKey, usize),
    /// In the chamber at a tunnel's end.
    Chamber(TunnelKey, usize),
    /// Trailing its parent, the nth behind it (subagents).
    Trail(NodeId, usize),
}

/// The area a spot is in; dwarves walk along the gallery between areas and straight within one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Area {
    Audience,
    Ledger,
    King,
    Comms,
    Landing,
    Storage,
    Tunnel(TunnelKey),
    Trail,
}

impl Spot {
    pub fn area(&self) -> Area {
        match self {
            Spot::Audience(_) => Area::Audience,
            Spot::Ledger => Area::Ledger,
            Spot::King => Area::King,
            Spot::Comms => Area::Comms,
            Spot::Landing(_) => Area::Landing,
            Spot::Storage(_) => Area::Storage,
            Spot::Mouth(t, _) | Spot::Chamber(t, _) => Area::Tunnel(t.clone()),
            Spot::Trail(..) => Area::Trail,
        }
    }
}

/// What a dwarf is doing, which picks its animation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pose {
    /// Recent librarian lookup or read.
    Read,
    /// Recent librarian edit or live report.
    Write,
    /// Standing at its post (a coordinator at work).
    Stand,
    /// Digging at the chamber's face (working: reading, searching, thinking).
    Dig,
    /// Building at the chamber's face (editing or building).
    Build,
    /// Lying still (idle, stalled or done without review work).
    Sleep,
    /// Waving on the landing for the user.
    Wait,
    /// Holding its crumb in storage.
    Carry,
    /// Red and still.
    Failed,
    King,
}

/// The bubble over a dwarf, so its state does not rely on pose or color alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Waiting on the user.
    Alert,
    /// Idle or done without review work.
    Sleep,
    /// Stalled: a pebble bonks the helmet.
    Stalled,
    Failed,
    /// Done with a PR ready for review.
    PrReady,
    /// A report or gate is waiting for Karl.
    WaitingOnKarl,
}

/// One dwarf to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Dwarf {
    pub id: NodeId,
    pub kind: NodeKind,
    pub state: NodeState,
    /// An open question/blocker report, excluding parked dwarves and done reports.
    pub has_open_question: bool,
    pub spot: Spot,
    /// Center of the dwarf's cell, in screen points.
    pub pos: Pos2,
    /// Side of the dwarf's cell in points.
    pub size: f32,
    pub pose: Pose,
    pub mark: Option<Mark>,
    /// Faces right (towards the dig face); the sprites face left.
    pub facing_right: bool,
    /// Opacity, for released workers and finished subagents.
    pub alpha: f32,
    /// Name shown under the dwarf (its node label); `None` for the King, subagents,
    /// and coordinators at their labelled tunnel's mouth.
    pub tag: Option<String>,
    /// The coding agent it runs, when known.
    pub agent: Option<AgentIdentity>,
    /// Set when it was summoned back from the graveyard: it is drawn as a zombie.
    pub risen: Option<Risen>,
}

/// A dwarf summoned back from the graveyard ([`crate::risen`]), as the hold draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Risen {
    /// Picks its face: the seed of the node it was before it died.
    pub face_seed: u64,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tunnel {
    pub key: TunnelKey,
    pub label: String,
    /// The chamber at the tunnel's end.
    pub chamber: Rect,
    /// Completed share of the run's tasks, when known.
    pub progress: Option<f32>,
    /// `(completed, total)` tasks of the run, when known.
    pub tasks: Option<(usize, usize)>,
    /// The middle of the top of the tunnel's label.
    pub label_top: Pos2,
}

/// A bed in the resting area, with the parked dwarf lying on it, if any.
#[derive(Debug, Clone, PartialEq)]
pub struct Bed {
    pub rect: Rect,
    pub sleeper: Option<NodeId>,
}

/// The Envoy temple and its freestanding receiver beside the archive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CommsRoom {
    pub chamber: Rect,
    pub receiver: Pos2,
    pub px: f32,
}

impl CommsRoom {
    /// The stone and its orbiting runes share one click target, clear of both buildings.
    pub fn receiver_rect(&self) -> Rect {
        Rect::from_min_max(
            self.receiver - vec2(36.0, 48.0) * self.px,
            self.receiver + vec2(36.0, 0.0) * self.px,
        )
    }

    pub fn dwarf_position(&self) -> Pos2 {
        self.chamber.min + vec2(28.0, 31.0) * self.px
    }

    pub fn feed(&self) -> Pos2 {
        self.receiver + vec2(3.0, -24.0) * self.px
    }

    pub fn pool(&self) -> Pos2 {
        pos2(
            self.chamber.right() - 40.0 * self.px,
            self.chamber.top() + 23.0 * self.px,
        )
    }

    /// Low enough for the priest's raised hands to hover over the water. Its rim
    /// overlaps the front of his cell; his figure is painted over the basin.
    pub fn basin_rect(&self) -> Rect {
        let foot = self.pool() + vec2(0.0, 23.0) * self.px;
        Rect::from_min_size(
            foot - vec2(14.0, 18.0) * self.px,
            vec2(28.0, 18.0) * self.px,
        )
    }

    pub fn tray_rect(&self) -> Rect {
        Rect::from_min_size(
            self.chamber.min + vec2(61.0, 20.0) * self.px,
            vec2(17.0, 25.0) * self.px,
        )
    }

    pub fn rune_port(&self) -> Pos2 {
        self.pool() + vec2(-8.0, 2.0) * self.px
    }

    pub fn rune_turn(&self) -> Pos2 {
        pos2(self.receiver.x, self.rune_port().y)
    }
}

/// The farm laid out in a rect.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub rect: Rect,
    /// Screen points per sprite texel; whole, so pixel art stays crisp.
    pub px: f32,
    pub surface_y: f32,
    /// The passage under the surface linking the chambers and tunnel mouths.
    pub gallery: Rect,
    /// Where dwarves waiting on the user stand, on the surface.
    pub landing: Rect,
    pub throne_hall: Rect,
    pub audience: Option<Rect>,
    pub comms: Option<CommsRoom>,
    pub storage: Rect,
    /// The surface archive; optional while frames interpolate.
    pub ledger: Option<Rect>,
    /// The fenced graveyard on the surface strip, after the buildings.
    pub graveyard: Option<Rect>,
    pub tunnels: Vec<Tunnel>,
    pub beds: Vec<Bed>,
    /// In draw order: parents before the subagents trailing them.
    pub dwarves: Vec<Dwarf>,
    /// Collapsed surface tail, in queue order; accessible through the +N menu.
    pub landing_overflow: Vec<Dwarf>,
    /// Dwarves with a PR ready for review: one coin each on the storage pile.
    pub pr_ready: usize,
}

pub(super) fn cell_size(px: f32) -> f32 {
    CELL * px
}

impl Scene {
    /// Side of a normal dwarf's cell in points.
    pub fn cell(&self) -> f32 {
        cell_size(self.px)
    }

    fn work_ladder_left(&self) -> f32 {
        self.rect.left() + 0.3 * self.cell()
    }

    /// The main ladder joins the access passages, outside all packed segments.
    pub fn work_ladder(&self) -> Rect {
        let a = self.cell();
        let bottom = self
            .tunnels
            .iter()
            .map(|t| t.chamber.bottom() - TAG * a)
            .fold(self.gallery.center().y, f32::max);
        Rect::from_min_max(
            pos2(self.work_ladder_left(), self.gallery.center().y),
            pos2(self.work_ladder_left() + 1.2 * a, bottom),
        )
    }

    /// Excavated horizontal rows, each belonging to one workspace band.
    pub fn work_galleries(&self) -> Vec<Rect> {
        let a = self.cell();
        let mut rows: Vec<Rect> = Vec::new();
        for t in &self.tunnels {
            let left = self.tunnel_ladder(t).left();
            let mut top = t.chamber.top();
            while top + a < t.chamber.bottom() {
                let row = Rect::from_min_max(
                    pos2(left, top),
                    pos2(t.chamber.right(), (top + 1.4 * a).min(t.chamber.bottom())),
                );
                rows.push(row);
                top += room_row_pitch(a, t.key == TunnelKey::RestingArea);
            }
        }
        rows
    }

    /// A group's ladder connects all its work rows to the access passage above its label.
    pub fn tunnel_ladder(&self, tunnel: &Tunnel) -> Rect {
        let a = self.cell();
        Rect::from_min_max(
            pos2(
                tunnel.chamber.left() - LADDER_GAP * a,
                self.access_y(tunnel),
            ),
            pos2(
                tunnel.chamber.left() - 0.6 * a,
                tunnel.chamber.bottom() - TAG * a,
            ),
        )
    }

    pub fn access_y(&self, tunnel: &Tunnel) -> f32 {
        tunnel.chamber.top() - (LABEL_GAP + 0.6) * self.cell()
    }

    pub fn access_gallery(&self, tunnel: &Tunnel) -> Option<Rect> {
        let y = self.access_y(tunnel);
        ((y - self.gallery.center().y).abs() >= self.px).then(|| {
            Rect::from_min_max(
                pos2(self.work_ladder_left(), y - 0.6 * self.cell()),
                pos2(self.tunnel_ladder(tunnel).right(), y + 0.6 * self.cell()),
            )
        })
    }

    /// Service passages reach the local ladders without cutting through another group's
    /// work row or its label. The first level uses the existing main gallery.
    pub fn access_galleries(&self) -> Vec<Rect> {
        let mut rows: Vec<Rect> = Vec::new();
        for tunnel in &self.tunnels {
            let Some(row) = self.access_gallery(tunnel) else {
                continue;
            };
            let y = row.center().y;
            if let Some(existing) = rows.iter_mut().find(|r| (r.center().y - y).abs() < self.px) {
                *existing = existing.union(row);
            } else {
                rows.push(row);
            }
        }
        rows
    }

    /// The royal row can shrink independently of the working tunnels.
    pub fn court_cell(&self) -> f32 {
        self.throne_hall.height() / 3.2
    }

    pub fn court(&self) -> Rect {
        self.throne_hall
            .union(self.storage)
            .union(self.audience.unwrap_or(self.throne_hall))
    }

    pub fn king_shaft(&self) -> Rect {
        let x = self.throne_hall.center().x;
        Rect::from_min_max(
            pos2(x - 0.6 * self.cell(), self.throne_hall.bottom() - self.px),
            pos2(x + 0.6 * self.cell(), self.gallery.center().y),
        )
    }

    pub fn audience_shaft(&self) -> Option<Rect> {
        let room = self.audience?;
        let a = self.court_cell();
        let x = super::attention::entrance_x(room, a);
        Some(Rect::from_min_max(
            pos2(x - 0.35 * a, room.top() + super::attention::FIRST_ROW_Y * a),
            pos2(x + 0.35 * a, self.gallery.center().y),
        ))
    }

    pub fn upper_shaft_half_width(&self, spot: &Spot) -> f32 {
        let px = if matches!(spot, Spot::Landing(_) | Spot::Storage(_)) {
            self.court_cell() / CELL
        } else if *spot == Spot::Comms {
            self.comms.map_or(self.px, |room| room.px)
        } else {
            self.px
        };
        0.6 * CELL * px
    }

    /// Shaft from an upper room to the gallery, bending above the Audience and throne hall.
    pub fn upper_shaft(&self, spot: &Spot) -> Vec<Pos2> {
        let start = match spot {
            Spot::Landing(_) => pos2(self.entrance_x(), self.surface_y - self.px),
            Spot::Storage(_) => self.storage.center_bottom() - vec2(0.0, self.px),
            Spot::Comms => return vec![],
            _ => return vec![],
        };
        let bottom = self.gallery.center().y;
        if matches!(spot, Spot::Landing(_)) {
            let x = self.rect.left() + 0.75 * self.court_cell();
            let turn = self.surface_y + 0.65 * self.cell().max(self.court_cell());
            return vec![start, pos2(start.x, turn), pos2(x, turn), pos2(x, bottom)];
        }
        vec![start, pos2(start.x, bottom)]
    }

    /// The mine portal stands beside the waiting queue, clear of the rune stone.
    pub fn entrance_x(&self) -> f32 {
        self.landing.left() - 0.6 * self.cell()
    }

    /// The pithead winch beside the shaft, at 0.8 of the hold's scale.
    pub fn winch(&self) -> Rect {
        let [w, h] = super::world::Prop::PitheadWinch
            .size()
            .map(|n| n as f32 * 0.8 * self.px);
        let foot = pos2(self.entrance_x() - 31.0 * self.px, self.surface_y);
        Rect::from_min_size(foot - vec2(w / 2.0, h), vec2(w, h))
    }

    /// Texture foot, with the stone threshold sunk into the turf. The drawing has two
    /// texels of padding below its base, so this seats the stone one texel into the rock.
    pub fn user_portal(&self) -> Pos2 {
        let left = self.landing.left() - 2.8 * self.cell();
        pos2(
            left + 0.3 * self.cell() + PORTAL_W / 2.0 * self.px,
            self.surface_y + 3.0 * self.px,
        )
    }

    /// Rubble stays right of the portal and waiting dwarves; reserve a worker-width gap.
    /// This reservation does not alter any room or tunnel geometry.
    pub fn rubble_space(&self) -> Rect {
        let left = (self.landing.right() + 0.5 * self.cell())
            .max(self.user_portal().x + (PORTAL_W / 2.0 + 44.0) * self.px);
        Rect::from_min_max(
            pos2(left, self.rect.top() + 6.0 * self.px),
            pos2(
                (self.rect.right() - 6.0 * self.px).max(left),
                self.surface_y,
            ),
        )
    }

    /// The heart of the portal, where scrolls materialise and disappear.
    pub fn user_portal_focus(&self) -> Pos2 {
        self.user_portal() - vec2(0.0, PORTAL_H * 0.525 * self.px)
    }

    pub fn hall_door(&self) -> Pos2 {
        pos2(
            self.throne_hall.center().x,
            self.throne_hall.top() + super::attention::FIRST_ROW_Y * self.court_cell(),
        )
    }

    pub fn destination<'a>(&'a self, dwarf: &'a Dwarf) -> &'a Spot {
        match &dwarf.spot {
            Spot::Trail(parent, _) => self
                .dwarf(parent)
                .map_or(&dwarf.spot, |parent| &parent.spot),
            spot => spot,
        }
    }

    pub fn dwarf(&self, id: &NodeId) -> Option<&Dwarf> {
        self.dwarves
            .iter()
            .chain(&self.landing_overflow)
            .find(|a| &a.id == id)
    }
}

/// What the farm is drawn from: the clan's snapshot and its filters.
pub struct FarmInput<'a> {
    pub snapshot: &'a ClanSnapshot,
    pub attention: &'a [crate::attention::Entry],
    /// Nodes filtered out; they are not drawn.
    pub hidden: &'a BTreeSet<NodeId>,
    pub pr_ready: &'a HashSet<NodeId>,
    /// Nodes whose agent is editing or building: their diggers build instead.
    pub building: &'a HashSet<NodeId>,
    pub now_ms: i64,
}

/// How many dwarves the surface band holds, which decides its height.
#[derive(Debug, Clone, Copy, Default)]
pub struct Crowd {
    pub landing: usize,
    pub storage: usize,
    pub envoy: bool,
    pub audience: usize,
}

pub(super) struct Band {
    surface: f32,
    pub surface_fits: bool,
    landing_left: f32,
    landing_right: f32,
    storage_h: f32,
    surface_px: f32,
    court_cell: f32,
    king_w: f32,
    audience_w: f32,
}

impl Band {
    pub(super) fn gallery_top(&self, a: f32) -> f32 {
        self.surface + 1.4 * a.max(self.court_cell) + self.storage_h + 0.6 * a
    }
}

// Fitting and placement share the same reservations for the rune stone, room and waiting dwarves.
pub(super) fn band(size: Vec2, a: f32, crowd: Crowd) -> Band {
    // Buildings keep their own scale, so even a packed hold has a usable surface.
    let surface_px = super::surface::scale(size, a / CELL, crowd.envoy);
    let strip_w = super::surface::width(crowd.envoy) * surface_px;
    // The portal and its pithead winch, which reaches 3.14 cells back from the landing.
    let landing_left = strip_w + 3.15 * a;
    let free = (size.x - landing_left).max(0.0);
    let rubble_w = (5.25 * a).min(free * 0.3);
    let landing_right = (size.x - rubble_w - 0.25 * a).max(landing_left);
    let required_surface = (2.4 * a).max(super::surface::height() * surface_px);
    let surface = required_surface.min(size.y * 0.5);
    // One continuous court. Scale this row independently of the excavations below:
    // adding Audience/review slots must never grow a second royal floor.
    let audience_cells = if crowd.audience == 0 {
        0.0
    } else {
        3.0 + crowd.audience.saturating_sub(1) as f32 * SLOT
    };
    // Keep room for review slots on the left and the stacked display on the right.
    // Extra width is distributed proportionally across all three sections.
    let storage_cells = 6.0 + 2.0 * crowd.storage.div_ceil(2) as f32 * SLOT;
    let court_cells = audience_cells + 4.0 + storage_cells;
    let unit = size.x / court_cells;
    let court_cell = a.max(CELL).min(unit);
    let audience_w = audience_cells * unit;
    let king_w = 4.0 * unit;
    let storage_h = 3.2 * court_cell;
    Band {
        surface,
        surface_fits: required_surface <= size.y * 0.5,
        landing_left,
        landing_right,
        storage_h,
        surface_px,
        court_cell,
        king_w,
        audience_w,
    }
}

/// Dwarves that fit side by side in a chamber `width` wide: slots need their gap only between
/// them.
pub(super) fn chamber_per_row(width: f32, a: f32) -> usize {
    (((width + (SLOT - 2.0) * a) / (SLOT * a)).floor() as usize).max(1)
}

pub(super) fn rows_height(rows: usize, a: f32) -> f32 {
    (rows.max(1) as f32 - 1.0) * ROW * a + (1.4 + TAG) * a
}

/// Sleeping rows leave room for two-line name tags even at the minimum pixel scale.
pub(super) fn room_row_pitch(a: f32, resting: bool) -> f32 {
    ROW * a + rest_label_extra(a, resting)
}

fn rest_label_extra(a: f32, resting: bool) -> f32 {
    if resting {
        (32.0 - TAG * a).max(0.0)
    } else {
        0.0
    }
}

pub(super) fn room_rows_height(rows: usize, a: f32, resting: bool) -> f32 {
    rows_height(rows, a) + rows.max(1) as f32 * rest_label_extra(a, resting)
}

/// Chamber slots a dwarf takes with `trail` subagents behind it, each `sub` cells wide: its
/// own, and enough empty ones behind it to hold the trail.
fn footprint(trail: usize, sub: f32) -> usize {
    1 + (trail as f32 * sub / SLOT).ceil() as usize
}

/// `(row, slot)` of each footprint packed into rows of `per_row` slots, in order, and the
/// number of rows. A footprint that does not fit what is left of a row starts the next.
pub(super) fn pack(footprints: &[usize], per_row: usize) -> (Vec<(usize, usize)>, usize) {
    let (mut row, mut slot) = (0, 0);
    let places = footprints
        .iter()
        .map(|&f| {
            let f = f.min(per_row);
            if slot > 0 && slot + f > per_row {
                (row, slot) = (row + 1, 0);
            }
            let at = (row, slot);
            slot += f;
            at
        })
        .collect();
    (places, row + 1)
}

/// Where a dwarf of `kind` in `state` belongs, before slots are assigned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    Audience,
    King,
    Comms,
    Landing,
    Storage,
    Mouth,
    Chamber,
    Trail,
}

/// Waiting goes to the landing; an active review hold keeps non-workers in storage.
/// Subagents trail their parent; other dwarves stay at their post.
pub fn home(kind: NodeKind, state: NodeState, pr_ready: bool) -> Home {
    match kind {
        NodeKind::King => return Home::King,
        NodeKind::Envoy => return Home::Comms,
        NodeKind::Subagent => return Home::Trail,
        NodeKind::Coordinator
        | NodeKind::Attendant
        | NodeKind::Worker
        | NodeKind::Terminal
        | NodeKind::Lorekeeper
        | NodeKind::Inspector => {}
    }
    match state {
        NodeState::NeedsInput => Home::Landing,
        NodeState::Working | NodeState::Done | NodeState::Idle
            if pr_ready && kind != NodeKind::Worker =>
        {
            Home::Storage
        }
        NodeState::Working
        | NodeState::Idle
        | NodeState::Stalled
        | NodeState::Done
        | NodeState::Failed => {
            if matches!(kind, NodeKind::Coordinator | NodeKind::Attendant) {
                Home::Mouth
            } else {
                Home::Chamber
            }
        }
    }
}

pub fn pose(kind: NodeKind, state: NodeState, home: Home) -> Pose {
    if kind == NodeKind::Envoy {
        return Pose::Stand;
    }
    if kind == NodeKind::Lorekeeper && state == NodeState::Working {
        return Pose::Stand;
    }
    if kind == NodeKind::King {
        return Pose::King;
    }
    match state {
        NodeState::NeedsInput => Pose::Wait,
        NodeState::Done | NodeState::Idle if home == Home::Storage => Pose::Carry,
        NodeState::Failed => Pose::Failed,
        NodeState::Idle | NodeState::Stalled | NodeState::Done => Pose::Sleep,
        NodeState::Working if home == Home::Chamber => Pose::Dig,
        NodeState::Working => Pose::Stand,
    }
}

pub fn mark(state: NodeState, pr_ready: bool) -> Option<Mark> {
    match state {
        NodeState::NeedsInput => Some(Mark::Alert),
        NodeState::Idle | NodeState::Done if pr_ready => Some(Mark::PrReady),
        NodeState::Idle | NodeState::Done => Some(Mark::Sleep),
        NodeState::Stalled => Some(Mark::Stalled),
        NodeState::Failed => Some(Mark::Failed),
        NodeState::Working => pr_ready.then_some(Mark::PrReady),
    }
}

/// The tunnel a node digs in: its run's, else its repo's.
fn tunnel_key(node: &Node, repos: &HashMap<NodeId, String>) -> TunnelKey {
    match &node.run_id {
        _ if node.is_parked() => TunnelKey::RestingArea,
        Some(run) => TunnelKey::Run(run.clone()),
        None => TunnelKey::Repo(repos.get(&node.id).cloned().unwrap_or_default()),
    }
}

/// Order in a chamber: diggers first (filled from the face at the right), then failed, then
/// sleepers further from the face.
fn chamber_rank(state: NodeState) -> u8 {
    match state {
        NodeState::Working => 0,
        NodeState::Failed => 1,
        NodeState::Stalled => 2,
        _ => 3,
    }
}

/// Runs whose tasks have all completed or failed and that have no worker left in `nodes`:
/// their coordinator may be at other work, so the run gets no tunnel.
fn finished_runs<'a>(snapshot: &'a ClanSnapshot, nodes: &[&Node]) -> HashSet<&'a str> {
    snapshot
        .runs
        .iter()
        .filter(|r| {
            r.task_counts
                .is_some_and(|c| c.total() > 0 && c.completed + c.failed == c.total())
        })
        .filter(|r| {
            !nodes
                .iter()
                .any(|n| n.kind == NodeKind::Worker && n.run_id.as_ref() == Some(&r.id))
        })
        .map(|r| r.id.as_str())
        .collect()
}

fn cut(label: &str) -> String {
    if label.chars().count() <= LABEL_CHARS {
        return label.to_string();
    }
    let mut cut: String = label.chars().take(LABEL_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// Lays the farm out in `rect` afresh, as on a first frame.
pub fn layout(input: &FarmInput, rect: Rect) -> Scene {
    layout_in(input, rect, &mut RoomPlan::default())
}

/// Lays the farm out in `rect`, keeping the rooms where `plan` has them and bringing it up
/// to the clan (see [`super::rooms`]).
pub fn layout_in(input: &FarmInput, rect: Rect, plan: &mut RoomPlan) -> Scene {
    plan.surface_wait.sync(input.snapshot, input.now_ms);
    let mut scene = if plan.resting_collapsed {
        // Visibility is local to the hold: the snapshot and API still contain every sleeper.
        let mut hidden = input.hidden.clone();
        hidden.extend(input.snapshot.parked_nodes().map(|n| n.id.clone()));
        layout_inspectors(
            &FarmInput {
                hidden: &hidden,
                ..*input
            },
            rect,
            plan,
        )
    } else {
        layout_inspectors(input, rect, plan)
    };
    if !input.snapshot.risen.is_empty() {
        for dwarf in &mut scene.dwarves {
            dwarf.risen = input.snapshot.risen.get(&dwarf.id).map(|r| Risen {
                face_seed: crate::ui::dwarf::seed_of(&r.original_node_id),
                at_ms: r.risen_at_ms,
            });
        }
    }
    scene
}

fn layout_inspectors(input: &FarmInput, rect: Rect, plan: &mut RoomPlan) -> Scene {
    // A pass terminal only supplies selection identity. Presence belongs to the setting.
    let mut hidden = input.hidden.clone();
    hidden.extend(
        input
            .snapshot
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Inspector)
            .map(|n| n.id.clone()),
    );
    let mut scene = layout_librarians(
        &FarmInput {
            hidden: &hidden,
            ..*input
        },
        rect,
        plan,
    );
    if !input.snapshot.inspector_enabled {
        return scene;
    }
    let live = input.snapshot.nodes.iter().find(|n| {
        n.kind == NodeKind::Inspector
            && n.live
            && n.released_at_ms.is_none()
            && n.state != NodeState::Done
            && !input.hidden.contains(&n.id)
    });
    let target = live
        .and(input.snapshot.inspector_target.as_ref())
        .and_then(|id| scene.dwarf(id));
    let (spot, pos) = target.map_or_else(
        || (Spot::Storage(usize::MAX), super::inspector::post(&scene)),
        |d| {
            (
                Spot::Trail(d.id.clone(), 0),
                super::inspector::beside(&scene, d),
            )
        },
    );
    let facing_right = target.is_some_and(|d| d.pos.x > pos.x);
    scene.dwarves.push(Dwarf {
        id: live.map_or_else(super::inspector::idle_id, |n| n.id.clone()),
        kind: NodeKind::Inspector,
        state: NodeState::Idle,
        has_open_question: false,
        spot,
        pos,
        size: scene.cell(),
        pose: Pose::Stand,
        mark: None,
        facing_right,
        alpha: 1.0,
        tag: Some(live.map_or_else(|| "Inspector".into(), |n| n.label.clone())),
        agent: None,
        risen: None,
    });
    scene
}

fn layout_librarians(input: &FarmInput, rect: Rect, plan: &mut RoomPlan) -> Scene {
    let librarians: Vec<&Node> = input
        .snapshot
        .nodes
        .iter()
        .filter(|n| {
            n.kind == NodeKind::Lorekeeper
                && !input.hidden.contains(&n.id)
                && !n.is_history()
                && !input
                    .attention
                    .iter()
                    .any(|e| e.is_slot() && e.node_id == n.id.as_str())
        })
        .collect();
    if librarians.is_empty() {
        return layout_rooms(input, rect, plan);
    }
    // The librarian must not consume a tunnel slot or change any other room's demand.
    let mut hidden = input.hidden.clone();
    hidden.extend(librarians.iter().map(|n| n.id.clone()));
    let mut library_plan = plan.clone();
    let mut scene = layout_rooms(
        &FarmInput {
            hidden: &hidden,
            ..*input
        },
        rect,
        &mut library_plan,
    );
    let Some((pos, size)) = super::ledger::librarian(&scene) else {
        return layout_rooms(input, rect, plan);
    };
    *plan = library_plan;
    for node in librarians {
        let mut placed = dwarf(
            node,
            Spot::Ledger,
            pos,
            size,
            Home::Chamber,
            false,
            input.now_ms,
        );
        placed.pose = super::ledger::librarian_pose(
            node.state,
            input.snapshot.lorekeeper_activity,
            input.now_ms,
        );
        placed.facing_right = false;
        if placed.mark == Some(Mark::Sleep) {
            placed.mark = None;
        }
        scene.dwarves.push(placed);
    }
    scene
}

fn layout_rooms(input: &FarmInput, rect: Rect, plan: &mut RoomPlan) -> Scene {
    let snapshot = input.snapshot;
    let present: Vec<&Node> = snapshot
        .nodes
        .iter()
        .filter(|n| !input.hidden.contains(&n.id) && !n.is_history())
        .collect();
    let finished = finished_runs(snapshot, &present);
    // A finished run's coordinator is just a terminal now: no tunnel of its own.
    let visible: Vec<Cow<Node>> = present
        .into_iter()
        .map(|n| match &n.run_id {
            Some(run)
                if finished.contains(run.as_str())
                    && matches!(n.kind, NodeKind::Coordinator | NodeKind::Attendant) =>
            {
                Cow::Owned(Node {
                    kind: NodeKind::Terminal,
                    run_id: None,
                    ..n.clone()
                })
            }
            _ => Cow::Borrowed(n),
        })
        .collect();
    let repos = RepoIndex::new(snapshot).by_node;
    let queued: HashMap<&str, usize> = input
        .attention
        .iter()
        .filter(|e| e.is_slot())
        .enumerate()
        .map(|(i, e)| (e.node_id.as_str(), i))
        .collect();
    let parents: HashMap<&NodeId, &NodeId> = snapshot
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Subagent)
        .map(|e| (&e.to, &e.from))
        .collect();
    let shown: HashSet<&NodeId> = visible.iter().map(|n| &n.id).collect();
    // A subagent whose parent is not drawn digs in its repo's tunnel instead.
    let homes: HashMap<&NodeId, Home> = visible
        .iter()
        .map(|n| {
            let mut home = home(n.kind, n.state, input.pr_ready.contains(&n.id));
            if plan.surface_wait.contains(&n.id)
                && !matches!(home, Home::King | Home::Comms | Home::Trail)
            {
                home = Home::Landing;
            }
            if n.is_parked() && !matches!(home, Home::King | Home::Comms | Home::Trail) {
                home = Home::Chamber;
            }
            if home == Home::Trail && !parents.get(&n.id).is_some_and(|p| shown.contains(p)) {
                home = Home::Chamber;
            }
            if queued.contains_key(n.id.as_str()) {
                home = Home::Audience;
            }
            (&n.id, home)
        })
        .collect();

    // Tunnels: runs in run-list order, then runs the list lacks, then repos by name, then
    // the resting area.
    let mut keys: Vec<TunnelKey> = Vec::new();
    for n in &visible {
        if matches!(
            homes[&n.id],
            Home::King | Home::Comms | Home::Trail | Home::Audience
        ) {
            continue;
        }
        let key = tunnel_key(n, &repos);
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    if !plan.resting_collapsed && !keys.contains(&TunnelKey::RestingArea) {
        keys.push(TunnelKey::RestingArea);
    }
    let run_order = |key: &TunnelKey| match key {
        TunnelKey::Run(id) => (
            0,
            snapshot
                .runs
                .iter()
                .position(|r| &r.id == id)
                .unwrap_or(usize::MAX),
            String::new(),
        ),
        TunnelKey::Repo(repo) => (1, 0, repo.clone()),
        TunnelKey::AttentionQueue | TunnelKey::RestingArea => (2, 0, String::new()),
    };
    keys.sort_by_key(run_order);
    let tunnel_of: HashMap<&TunnelKey, usize> =
        keys.iter().enumerate().map(|(i, k)| (k, i)).collect();
    // The dwarf each subagent trails: its nearest ancestor not itself trailing.
    let root_of = |id: &NodeId| -> NodeId {
        let mut at = id;
        while homes.get(at) == Some(&Home::Trail) {
            at = parents[at];
        }
        at.clone()
    };
    let mut trails: HashMap<NodeId, usize> = HashMap::new();
    for node in &visible {
        if homes[&node.id] == Home::Trail {
            *trails.entry(root_of(&node.id)).or_default() += 1;
        }
    }
    let trail_of = |id: &NodeId| trails.get(id).copied().unwrap_or(0);
    // Each room's dwarves in rank order, with their footprints sized for subagents as big as
    // their parents: the plan digs for those, so the dwarves fit at any scale.
    let mut mouth_nodes: HashMap<TunnelKey, &Node> = HashMap::new();
    let mut chamber_nodes: Vec<Vec<&Node>> = vec![Vec::new(); keys.len()];
    for node in &visible {
        if matches!(homes[&node.id], Home::Chamber | Home::Mouth) {
            let key = tunnel_key(node, &repos);
            // One unlabelled taskmaster fits beside the row's workers. Additional
            // attendants and taskmasters with apprentices need full packed slots.
            if homes[&node.id] == Home::Mouth
                && trail_of(&node.id) == 0
                && !mouth_nodes.contains_key(&key)
            {
                mouth_nodes.insert(key, node);
            } else {
                chamber_nodes[tunnel_of[&key]].push(node);
            }
        }
    }
    for nodes in &mut chamber_nodes {
        nodes.sort_by_key(|n| (homes[&n.id] == Home::Mouth, chamber_rank(n.state)));
    }
    let mut audience_nodes: Vec<&Node> = visible
        .iter()
        .filter(|n| homes[&n.id] == Home::Audience)
        .map(|n| n.as_ref())
        .collect();
    audience_nodes.sort_by_key(|n| queued[n.id.as_str()]);
    let count = |home: Home| homes.values().filter(|h| **h == home).count();
    let envoy = visible.iter().any(|n| n.kind == NodeKind::Envoy);
    let demand = Demand {
        rooms: keys
            .iter()
            .zip(&chamber_nodes)
            .map(|(key, nodes)| {
                let footprints = nodes.iter().map(|n| footprint(trail_of(&n.id), 1.0));
                (key.clone(), footprints.collect())
            })
            .collect(),
        audience: audience_nodes.iter().map(|n| 1 + trail_of(&n.id)).sum(),
        landing: count(Home::Landing),
        storage: visible
            .iter()
            .filter(|n| homes[&n.id] == Home::Storage)
            .map(|n| 1 + trail_of(&n.id))
            .sum(),
        envoy,
    };
    plan.update(&demand, rect.size(), input.now_ms);
    let crowd = plan.crowd(envoy);
    let ground = plan
        .ground(rect.size(), envoy)
        .expect("an updated plan has a grid");
    let px = ground.px;
    let a = CELL * px;
    let sub = (CELL * (px - 1.0).max(1.0)).min(a);

    // Both the surface queue and the court stay on one row.
    let band = band(rect.size(), a, crowd);
    let Band {
        surface, storage_h, ..
    } = band;
    let surface_y = rect.top() + surface;
    let landing_left = rect.left() + band.landing_left;
    let landing_right = rect.left() + band.landing_right;
    let landing_h = surface_y - (rect.top() + 0.4 * a);
    let landing = Rect::from_min_max(
        pos2(landing_left, surface_y - landing_h),
        pos2(landing_right, surface_y),
    );
    let court_a = band.court_cell;
    let chamber_h = storage_h;
    let court_top = surface_y + 1.4 * a.max(court_a);
    let throne_hall = Rect::from_min_size(
        pos2(rect.left() + band.audience_w, court_top),
        vec2(band.king_w, chamber_h),
    );
    let audience = (crowd.audience > 0)
        .then(|| Rect::from_min_max(pos2(rect.left(), court_top), throne_hall.left_bottom()));
    let storage = Rect::from_min_max(
        throne_hall.right_top(),
        pos2(rect.right(), throne_hall.bottom()),
    );
    let gallery_top = rect.top() + band.gallery_top(a);
    let gallery = Rect::from_min_max(
        pos2(rect.left() + 0.5 * a, gallery_top),
        pos2(rect.right() - 0.5 * a, gallery_top + 1.2 * a),
    );

    let (comms, ledger) = super::surface::buildings(rect, surface_y, band.surface_px, crowd.envoy);

    // Each group owns a packed segment; wrapped rows stay beneath its label.
    let dwarves_of: HashMap<&TunnelKey, &Vec<&Node>> = keys.iter().zip(&chamber_nodes).collect();
    let none = Vec::new();
    let band_top = |level: usize| rect.top() + ground.band_top(level);
    let mut room_nodes: Vec<&Vec<&Node>> = Vec::new();
    let mut packed: Vec<(Vec<(usize, usize)>, usize)> = Vec::new();
    let mut slot_ws: Vec<f32> = Vec::new();
    let mut per_rows: Vec<usize> = Vec::new();
    let tunnels: Vec<Tunnel> = plan
        .rooms
        .iter()
        .map(|room| {
            let key = &room.key;
            let nodes = dwarves_of.get(key).copied().unwrap_or(&none);
            let chamber_w = ground.chamber_w(room.span);
            let resting = *key == TunnelKey::RestingArea;
            let per_row = ground.room_per_row(room.span, resting);
            let footprints: Vec<usize> = nodes
                .iter()
                .map(|n| footprint(trail_of(&n.id), sub / a))
                .collect();
            let (places, rows) = pack(&footprints, per_row);
            // A full row spreads across the chamber.
            let margin = if resting {
                super::resting::alcove(chamber_w, a) + 2.0 * a
            } else {
                3.0 * a
            };
            slot_ws.push(if per_row > 1 {
                ((chamber_w - margin) / (per_row - 1) as f32).max(SLOT * a)
            } else {
                SLOT * a
            });
            room_nodes.push(nodes);
            per_rows.push(per_row);
            packed.push((places, rows));
            let left = rect.left() + ground.chamber_left(room.col);
            let height = room_rows_height(room.rows.max(rows), a, resting);
            let tasks = match key {
                TunnelKey::Run(id) => snapshot
                    .runs
                    .iter()
                    .find(|r| &r.id == id)
                    .and_then(|r| r.task_counts)
                    .filter(|c| c.total() > 0)
                    .map(|c| (c.completed, c.total())),
                TunnelKey::Repo(_) | TunnelKey::RestingArea | TunnelKey::AttentionQueue => None,
            };
            let progress = tasks.map(|(done, total)| done as f32 / total as f32);
            let top = band_top(room.level);
            let chamber = Rect::from_min_size(pos2(left, top), vec2(chamber_w, height));
            let label_top = pos2(chamber.center().x, top - LABEL_GAP * a + px);
            let label = match key {
                TunnelKey::Run(id) => snapshot
                    .runs
                    .iter()
                    .find(|r| &r.id == id)
                    .and_then(|r| r.objective.as_deref())
                    .unwrap_or(id),
                TunnelKey::Repo(repo) => repo,
                TunnelKey::RestingArea => crate::park::RESTING_AREA,
                TunnelKey::AttentionQueue => crate::attention::ROOM,
            };
            Tunnel {
                key: key.clone(),
                label: cut(label),
                chamber,
                progress,
                tasks,
                label_top,
            }
        })
        .collect();
    // Slots, in snapshot order within each place.
    let mut landing_n = 0;
    let mut storage_n = 0;
    let mut storage_slot = 0;
    let mut storage_slots = HashMap::new();
    let mut dwarves: Vec<Dwarf> = Vec::new();
    let mut pr_ready = 0;
    let mut trailing: Vec<&Node> = Vec::new();
    for node in &visible {
        let home = homes[&node.id];
        let is_pr = input.pr_ready.contains(&node.id);
        let (spot, pos) = match home {
            Home::Trail => {
                trailing.push(node);
                continue;
            }
            Home::Chamber | Home::Audience => continue,
            Home::Mouth => {
                let key = tunnel_key(node, &repos);
                if mouth_nodes.get(&key).is_none_or(|n| n.id != node.id) {
                    continue;
                }
                let chamber = tunnels
                    .iter()
                    .find(|t| t.key == key)
                    .expect("room for taskmaster")
                    .chamber;
                (Spot::Mouth(key, 0), chamber.min + vec2(0.5, 0.9) * a)
            }
            Home::Comms => (
                Spot::Comms,
                comms.expect("Envoy has a room").dwarf_position(),
            ),
            Home::King => (
                Spot::King,
                pos2(
                    throne_hall.center().x,
                    throne_hall.top() + super::attention::FIRST_ROW_Y * court_a,
                ),
            ),
            Home::Landing => {
                let k = landing_n;
                landing_n += 1;
                let pos = pos2(landing.center().x, surface_y - 0.5 * a);
                (Spot::Landing(k), pos)
            }
            Home::Storage => {
                let k = storage_n;
                storage_n += 1;
                pr_ready += usize::from(is_pr);
                storage_slots.insert(node.id.clone(), storage_slot);
                let pos = storage_position(storage, storage_slot, court_a);
                storage_slot += 1 + trail_of(&node.id);
                (Spot::Storage(k), pos)
            }
        };
        let size = if home == Home::Comms {
            CELL * band.surface_px
        } else if matches!(home, Home::King | Home::Storage) {
            court_a
        } else {
            a
        };
        let placed = dwarf(node, spot, pos, size, home, is_pr, input.now_ms);
        dwarves.push(placed);
    }
    let mut beds = Vec::new();
    for (t, nodes) in room_nodes.iter().enumerate() {
        let chamber = tunnels[t].chamber;
        let pitch = room_row_pitch(a, tunnels[t].key == TunnelKey::RestingArea);
        let slot = |row: usize, col: usize| {
            pos2(
                chamber.right() - a - col as f32 * slot_ws[t],
                chamber.top() + 0.9 * a + row as f32 * pitch,
            )
        };
        if tunnels[t].key == TunnelKey::RestingArea {
            // A bed under each sleeper, and a spare one where the last row has room.
            let (places, rows) = &packed[t];
            let used = places
                .iter()
                .filter(|(row, _)| row + 1 == *rows)
                .map(|(_, col)| col + 1)
                .max()
                .unwrap_or(0);
            let spare = (used < per_rows[t]).then_some((rows - 1, used));
            let sleepers = nodes.iter().map(|n| Some(n.id.clone()));
            for (sleeper, &(row, col)) in sleepers
                .chain([None])
                .zip(places.iter().chain(spare.as_ref()))
            {
                beds.push(Bed {
                    rect: bed_rect(slot(row, col), a, px),
                    sleeper,
                });
            }
        }
        let mut mouth_n = usize::from(mouth_nodes.contains_key(&tunnels[t].key));
        for (k, (node, &(row, col))) in nodes.iter().zip(&packed[t].0).enumerate() {
            // Taskmasters face left; their apprentices trail to the right within the
            // reserved footprint, unlike miners digging towards the right-hand face.
            let col = if homes[&node.id] == Home::Mouth {
                col + footprint(trail_of(&node.id), sub / a).min(per_rows[t]) - 1
            } else {
                col
            };
            let pos = slot(row, col);
            let is_pr = input.pr_ready.contains(&node.id);
            let home = homes[&node.id];
            let spot = if home == Home::Mouth {
                let spot = Spot::Mouth(tunnels[t].key.clone(), mouth_n);
                mouth_n += 1;
                spot
            } else {
                Spot::Chamber(tunnels[t].key.clone(), k)
            };
            dwarves.push(dwarf(node, spot, pos, a, home, is_pr, input.now_ms));
        }
    }
    let mut audience_slots = HashMap::new();
    if let Some(room) = audience {
        let mut slot = 0;
        for (k, node) in audience_nodes.iter().enumerate() {
            let mut placed = dwarf(
                node,
                Spot::Audience(k),
                super::attention::position(room, 0, slot, court_a),
                court_a,
                Home::Audience,
                false,
                input.now_ms,
            );
            if !node.live {
                placed.alpha = 0.45;
            }
            dwarves.push(placed);
            audience_slots.insert(node.id.clone(), slot);
            slot += 1 + trail_of(&node.id);
        }
    }
    let parked: HashSet<&NodeId> = visible
        .iter()
        .filter(|n| n.is_parked())
        .map(|n| &n.id)
        .collect();
    for dwarf in &mut dwarves {
        if queued.contains_key(dwarf.id.as_str()) {
            dwarf.tag = visible.iter().find(|n| n.id == dwarf.id).map(|n| {
                if n.live {
                    n.label.clone()
                } else {
                    format!("{} · closed", n.label)
                }
            });
            dwarf.pose = Pose::Stand;
            dwarf.mark = None;
            dwarf.facing_right = true;
        } else if parked.contains(&dwarf.id) {
            dwarf.pose = Pose::Sleep;
            dwarf.mark = Some(Mark::Sleep);
            dwarf.facing_right = false;
        } else if dwarf.pose == Pose::Dig && input.building.contains(&dwarf.id) {
            dwarf.pose = Pose::Build;
        }
    }
    // Subagents, nested ones too, trail the dwarf they belong to in a line, nearest first.
    let mut behind: HashMap<NodeId, usize> = HashMap::new();
    for node in trailing {
        let root = root_of(&node.id);
        let Some(at) = dwarves.iter().find(|x| x.id == root) else {
            continue;
        };
        let k = behind.entry(root.clone()).or_default();
        let dir = if at.facing_right { -1.0 } else { 1.0 };
        let step = (at.size + sub) / 2.0 + *k as f32 * sub;
        let sub = sub.min(at.size);
        let pos = if let (Some(room), Some(slot)) = (audience, audience_slots.get(&root)) {
            let slot = slot + 1 + *k;
            super::attention::position(room, 0, slot, court_a) + vec2(0.0, (court_a - sub) / 2.0)
        } else if let Some(slot) = storage_slots.get(&root) {
            storage_position(storage, slot + 1 + *k, court_a) + vec2(0.0, (court_a - sub) / 2.0)
        } else {
            pos2(at.pos.x + dir * step, at.pos.y + (at.size - sub) / 2.0)
        };
        let facing_right = at.facing_right;
        let mut trail = dwarf(
            node,
            Spot::Trail(root, *k),
            pos,
            sub,
            Home::Trail,
            false,
            input.now_ms,
        );
        trail.facing_right = facing_right;
        *k += 1;
        dwarves.push(trail);
    }

    for dwarf in &mut dwarves {
        dwarf.has_open_question = !parked.contains(&dwarf.id)
            && input.attention.iter().any(|entry| {
                entry.node_id == dwarf.id.as_str()
                    && entry.report.as_ref().is_some_and(|report| {
                        !report.acknowledged
                            && matches!(report.kind.as_str(), "question" | "blocked")
                    })
            });
        if input.snapshot.waiting_on_karl.nodes.contains(&dwarf.id)
            && !matches!(dwarf.mark, Some(Mark::Alert | Mark::PrReady))
        {
            dwarf.mark = Some(Mark::WaitingOnKarl);
        }
    }
    let mut scene = Scene {
        rect,
        px,
        surface_y,
        gallery,
        landing,
        throne_hall,
        audience,
        comms,
        storage,
        ledger,
        graveyard: Some(super::surface::graveyard(
            rect,
            surface_y,
            band.surface_px,
            crowd.envoy,
        )),
        tunnels,
        beds,
        dwarves,
        landing_overflow: Vec::new(),
        pr_ready,
    };
    super::landing::arrange(&mut scene);
    scene
}

/// Keep review groups together to the left of the stacked treasury display.
fn storage_position(room: Rect, slot: usize, a: f32) -> Pos2 {
    pos2(
        room.left() + (0.75 + (slot as f32 + 0.5) * SLOT) * a,
        room.top() + super::attention::FIRST_ROW_Y * a,
    )
}

/// The bed under a sleeper lying at `pos`: centered on it, its legs on the floor the sleeper
/// would lie on without one.
fn bed_rect(pos: Pos2, a: f32, px: f32) -> Rect {
    let floor = pos.y + 0.5 * a + 2.0 * px;
    Rect::from_min_max(
        pos2(pos.x - BED_W / 2.0 * px, floor - BED_H * px),
        pos2(pos.x + BED_W / 2.0 * px, floor),
    )
}

fn dwarf(
    node: &Node,
    spot: Spot,
    pos: Pos2,
    size: f32,
    home: Home,
    pr: bool,
    now_ms: i64,
) -> Dwarf {
    let pose = pose(node.kind, node.state, home);
    Dwarf {
        id: node.id.clone(),
        kind: node.kind,
        state: node.state,
        has_open_question: false,
        spot,
        pos,
        size,
        pose,
        mark: if matches!(node.kind, NodeKind::King | NodeKind::Envoy) {
            None
        } else {
            mark(node.state, pr && node.kind != NodeKind::Worker)
        },
        facing_right: pose == Pose::Dig || node.kind == NodeKind::Envoy,
        tag: match node.kind {
            _ if node.is_parked() => Some(node.label.clone()),
            NodeKind::Envoy => Some("Envoy".into()),
            NodeKind::Worker | NodeKind::Terminal | NodeKind::Lorekeeper | NodeKind::Inspector => {
                Some(node.label.clone())
            }
            NodeKind::Coordinator | NodeKind::Attendant
                if matches!(home, Home::Landing | Home::Storage) =>
            {
                Some(node.label.clone())
            }
            NodeKind::Coordinator | NodeKind::Attendant | NodeKind::Subagent | NodeKind::King => {
                None
            }
        },
        alpha: crate::ui::clan_view::fade_alpha(node.released_at_ms, now_ms),
        agent: node.agent.clone(),
        risen: None,
    }
}
