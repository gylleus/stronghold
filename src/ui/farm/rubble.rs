//! Stale worktrees on the mountainside, filtered by the cleanup planner.
//! Plain heaps can be removed; amber pennants mark work requiring an archive decision.
//! A shared heap grows with count and measured bytes; cleanup chips off the removed portion.

use std::collections::HashSet;

use eframe::egui::{self, Align2, FontId, Pos2, Rect, Vec2, pos2, vec2};

use super::layout::Scene;
use super::sprites::{Palette, Sprites};
use super::world::{
    Canvas, GOLD, INK, Prop, STONE, STONE_DARK, STONE_LIGHT, WOOD, WOOD_DARK, WOOD_LIGHT, pts, rgb,
};
use crate::model::Node;
use crate::orca::spawn::Worktree;
use crate::worktrees::Plan;

/// Chunk flight and fade duration, in seconds.
pub(super) const BREAK_S: f64 = 1.35;
/// Bound simultaneous bursts even when a poll removes many worktrees at once.
pub(super) const MAX_BURSTS: usize = 4;
/// Stable identity keeps the cleanup worker at the shared heap across worktree changes.
const HEAP_ID: &str = "worktree-rubble";

/// Size and detail grow independently of the available screen space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Appearance {
    pub scale: f32,
    pub tier: u8,
}

impl Appearance {
    pub fn new(count: usize, bytes: u64) -> Self {
        if count == 0 {
            return Self {
                scale: 0.0,
                tier: 0,
            };
        }
        let mess = (count as f64).sqrt() * 0.15
            + (1.0 + bytes as f64 / (1024.0 * 1024.0 * 1024.0)).log2() * 0.11;
        Self {
            scale: (0.65 + mess).min(2.0) as f32,
            tier: if mess < 0.4 {
                0
            } else if mess < 0.85 {
                1
            } else if mess < 1.35 {
                2
            } else {
                3
            },
        }
    }
}

/// What is in a worktree, as its heap shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Health {
    Removable,
    Archive,
}

impl Health {
    fn variant(self) -> u8 {
        match self {
            Self::Removable => 2,
            Self::Archive => 0,
        }
    }
}

/// One planner-approved stale worktree contributing to the heap.
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    pub id: String,
    pub name: String,
    pub health: Health,
    /// None means disk usage could not be measured.
    pub bytes: Option<u64>,
}

/// The cleanup at work: its progress, the worktree being cleared and the ones already removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CleanupJob {
    pub done: usize,
    pub total: usize,
    /// Id of the worktree being removed now.
    pub current: Option<String>,
    /// Ids removed so far: their heaps burst right away, before the next poll drops them.
    pub cleared: Vec<String>,
}

/// Only the planner's stale entries become rubble. A new live/parked agent or pin
/// suppresses a cached verdict immediately; missing or failed evaluations show no heaps.
pub fn sites(worktrees: &[Worktree], nodes: &[Node], plan: Option<&Plan>) -> Vec<Site> {
    let Some(plan) = plan else {
        return Vec::new();
    };
    let trim = |p: &str| p.trim_end_matches('/').to_owned();
    let occupied: HashSet<String> = nodes
        .iter()
        .filter(|n| n.live || n.parked_at_ms.is_some())
        .filter_map(|n| n.worktree_path.as_deref().map(trim))
        .collect();
    let mut entries: Vec<_> = plan
        .entries
        .iter()
        .filter_map(|entry| {
            if !(entry.verdict.remove || entry.verdict.archivable)
                || occupied.contains(&trim(&entry.path))
            {
                return None;
            }
            let tree = worktrees.iter().find(|w| w.id == entry.id);
            if tree.is_some_and(|w| w.is_main_worktree || w.is_archived || w.is_pinned)
                || (tree.is_none() && !entry.unlisted)
            {
                return None;
            }
            Some((tree.and_then(|w| w.created_at).unwrap_or(i64::MAX), entry))
        })
        .collect();
    entries.sort_by(|a, b| (a.0, &a.1.id).cmp(&(b.0, &b.1.id)));
    entries
        .into_iter()
        .map(|(_, entry)| Site {
            id: entry.id.clone(),
            name: entry.name.clone(),
            bytes: entry.bytes,
            health: if entry.verdict.archivable || entry.verdict.archive_required {
                Health::Archive
            } else {
                Health::Removable
            },
        })
        .collect()
}

/// The single shared heap and the worktrees represented by it.
#[derive(Debug, Clone, PartialEq)]
pub struct Heap {
    pub sites: Vec<Site>,
    pub bytes: u64,
    pub appearance: Appearance,
    pub foot: Pos2,
    /// Screen points per sprite texel, bounded by the free space beside the portal.
    pub k: f32,
}

impl Heap {
    fn prop(&self) -> Prop {
        let health = if self.sites.iter().any(|s| s.health == Health::Archive) {
            Health::Archive
        } else {
            Health::Removable
        };
        Prop::Rubble(health.variant(), self.appearance.tier)
    }

    pub fn rect(&self) -> Rect {
        Rect::from_min_size(
            self.foot - vec2(18.0, 22.0) * self.k,
            vec2(36.0, 22.0) * self.k,
        )
    }

    /// Chip at the near edge so the worker never stands inside a growing heap.
    fn impact(&self) -> Pos2 {
        pos2(
            self.rect().left() + 2.0 * self.k,
            self.foot.y - 10.0 * self.k,
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rubble {
    pub heap: Option<Heap>,
}

/// The portal, landing and underground rooms keep their existing positions.
/// The reserved strip includes room for the demolition worker at the near edge.
pub fn place(scene: &Scene, sites: &[Site]) -> Rubble {
    if sites.is_empty() {
        return Rubble::default();
    }
    let bytes = sites
        .iter()
        .filter_map(|s| s.bytes)
        .fold(0u64, u64::saturating_add);
    let appearance = Appearance::new(sites.len(), bytes);
    let room = scene.rubble_space();
    let k = (appearance.scale * scene.px)
        .min(room.width() / 36.0)
        .min(room.height() / 22.0)
        .max(0.0);
    if k == 0.0 {
        return Rubble::default();
    }
    Rubble {
        heap: Some(Heap {
            sites: sites.to_vec(),
            bytes,
            appearance,
            foot: pos2(room.left() + 18.0 * k, room.bottom()),
            k,
        }),
    }
}

pub fn hit(rubble: &Rubble, pointer: Pos2) -> Option<&Heap> {
    rubble
        .heap
        .as_ref()
        .filter(|heap| heap.rect().contains(pointer))
}

/// FNV-1a keeps the shared heap's chips deterministic.
fn hash(id: &str) -> u32 {
    id.bytes().fold(0x811c_9dc5, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// A heap broken down (or whose worktree closed), scattering where it stood.
#[derive(Debug, Clone)]
struct Cleared {
    heap: Heap,
    start_s: f64,
}

impl Cleared {
    fn over(&self, now_s: f64) -> bool {
        now_s - self.start_s >= BREAK_S
    }
}

/// The rubble across frames: what the app last told it, and the heaps scattering.
#[derive(Default)]
pub struct RubbleView {
    sites: Vec<Site>,
    hammer: Option<CleanupJob>,
    /// Last frame's membership, plus the shared burst origin.
    shown: HashSet<String>,
    previous: Option<Heap>,
    cleared: Vec<Cleared>,
    /// Whether the shared summary is pinned.
    pinned: bool,
    /// Reduce motion: no shiver, debris or hammer swing.
    still: bool,
    worker: super::hammer::Demolisher,
}

impl RubbleView {
    pub fn set(&mut self, sites: Vec<Site>, hammer: Option<CleanupJob>) {
        self.sites = sites;
        self.hammer = hammer;
    }

    /// Eligibility changes hide heaps quietly; only a reported demolition breaks one.
    pub fn set_stale(&mut self, sites: Vec<Site>, hammer: Option<CleanupJob>) {
        self.shown.retain(|id| {
            sites.iter().any(|s| &s.id == id)
                || hammer
                    .as_ref()
                    .is_some_and(|job| job.cleared.contains(id) || job.current.as_ref() == Some(id))
        });
        self.set(sites, hammer);
    }

    /// This frame's heaps, without those the hammer has cleared. Heaps gone since the last frame
    /// start scattering (not after a gap, `away`, when the farm was off screen).
    pub fn layout(&mut self, scene: &Scene, now_s: f64, away: bool, still: bool) -> Rubble {
        self.still = still;
        let cleared: HashSet<&str> = self
            .hammer
            .iter()
            .flat_map(|s| s.cleared.iter().map(String::as_str))
            .collect();
        let sites: Vec<Site> = self
            .sites
            .iter()
            .filter(|g| !cleared.contains(g.id.as_str()))
            .cloned()
            .collect();
        let rubble = place(scene, &sites);
        let alive: HashSet<&str> = sites.iter().map(|g| g.id.as_str()).collect();
        if away || still {
            self.cleared.clear();
        } else if self.shown.iter().any(|id| !alive.contains(id.as_str()))
            && let Some(heap) = &self.previous
        {
            // Coalesce bulk removals into one burst at the shared heap.
            self.cleared.push(Cleared {
                heap: heap.clone(),
                start_s: now_s,
            });
        }
        self.cleared.retain(|f| !f.over(now_s));
        if self.cleared.len() > MAX_BURSTS {
            self.cleared.drain(..self.cleared.len() - MAX_BURSTS);
        }
        self.shown = sites.iter().map(|s| s.id.clone()).collect();
        self.previous = rubble.heap.clone();
        if sites.is_empty() {
            self.pinned = false;
        }
        let target = self
            .hammer
            .as_ref()
            .filter(|job| job.current.is_some())
            .and(rubble.heap.as_ref())
            .map(|heap| super::hammer::Target {
                id: HEAP_ID.into(),
                impact: heap.impact(),
                ground: heap.foot.y,
                px: scene.px.min(heap.k / 0.8),
            });
        self.worker.update(target, now_s, still, away);
        rubble
    }

    /// Whether anything moves: a heap scatters or the hammer swings.
    pub fn animating(&self) -> bool {
        !self.cleared.is_empty() || (!self.still && self.worker.frame.is_some())
    }

    #[cfg(test)]
    pub(super) fn burst_count(&self) -> usize {
        self.cleared.len()
    }

    /// Preserve the existing click-to-pin label interaction.
    pub fn click(&mut self, _heap: &Heap) {
        self.pinned = !self.pinned;
    }

    /// The shared heap and its scattering chips, behind the surface actors.
    pub fn paint_heaps(
        &self,
        painter: &egui::Painter,
        sprites: &Sprites,
        scene: &Scene,
        rubble: &Rubble,
        _palette: Palette,
        now_s: f64,
    ) {
        let still = self.still;
        let striking = self.worker.frame.as_ref().filter(|_| !still);
        if let Some(heap) = &rubble.heap {
            let shiver = striking
                .and_then(|f| f.phase)
                .map_or(Vec2::ZERO, impact_shake)
                * scene.px;
            sprites.prop(painter, heap.prop(), heap.rect().translate(shiver), 1.0);
        }
        for f in &self.cleared {
            paint_cleared(painter, f, now_s);
        }
    }

    /// The hovered or pinned summary and the cleanup worker.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_overlay(
        &self,
        painter: &egui::Painter,
        sprites: &Sprites,
        scene: &Scene,
        rubble: &Rubble,
        hovered: bool,
        palette: Palette,
        art: &super::art::ArtSettings,
    ) {
        let still = self.still;
        if let Some(heap) = &rubble.heap
            && (hovered || self.pinned)
        {
            super::label(
                painter,
                heap.rect().center_top() - vec2(0.0, scene.px),
                Align2::CENTER_BOTTOM,
                &format!(
                    "{} stale worktrees · {}",
                    heap.sites.len(),
                    crate::worktrees::format_bytes(heap.bytes)
                ),
                FontId::proportional((5.5 * scene.px).clamp(10.0, 14.0)),
                12.0 * scene.cell(),
                scene.px,
                palette,
            );
        }
        if let Some(frame) = &self.worker.frame {
            self.worker.paint(painter, art, |rect, turn, alpha| {
                sprites.prop_turned(painter, Prop::CleanupHammer, rect, turn, alpha);
            });
            if !still && let Some(phase) = frame.phase {
                let k = rubble.heap.as_ref().map_or(scene.px, |heap| heap.k);
                for particle in impact_particles(phase, hash(&frame.target.id)) {
                    paint_particle(painter, frame.target.impact, k, particle, 1.0);
                }
            }
            if let Some(job) = &self.hammer {
                let label_at = rubble.heap.as_ref().map_or(frame.foot, |heap| {
                    pos2(
                        heap.rect().center().x,
                        heap.rect()
                            .top()
                            .min(scene.user_portal().y - super::layout::PORTAL_H * scene.px),
                    )
                }) - vec2(0.0, 4.0 * scene.px);
                super::label(
                    painter,
                    label_at,
                    Align2::CENTER_BOTTOM,
                    &format!("Clearing worktrees {}/{}", job.done, job.total),
                    FontId::proportional((5.5 * scene.px).clamp(11.0, 14.0)),
                    12.0 * scene.cell(),
                    scene.px,
                    palette,
                );
            }
        }
    }

    /// Measured total, unknown sizes, archive requirements and the largest worktrees.
    pub fn tooltip(heap: &Heap) -> String {
        use crate::worktrees::format_bytes;
        let mut text = format!(
            "{} stale worktrees\n{} total measured",
            heap.sites.len(),
            format_bytes(heap.bytes)
        );
        let unknown = heap.sites.iter().filter(|s| s.bytes.is_none()).count();
        if unknown > 0 {
            text.push_str(&format!(" · {unknown} size unknown"));
        }
        let archive = heap
            .sites
            .iter()
            .filter(|s| s.health == Health::Archive)
            .count();
        if archive > 0 {
            text.push_str(&format!(
                "\n{archive} require archive before removal (amber pennant)"
            ));
        }
        let mut top: Vec<_> = heap.sites.iter().collect();
        top.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.id.cmp(&b.id)));
        for site in top.into_iter().take(3) {
            text.push_str(&format!(
                "\n{} — {}",
                site.name,
                site.bytes
                    .map_or_else(|| "size unknown".into(), format_bytes)
            ));
        }
        text.push_str("\nClick to pin the summary");
        text
    }
}

fn paint_cleared(painter: &egui::Painter, f: &Cleared, now_s: f64) {
    for particle in break_particles(now_s - f.start_s, hash(HEAP_ID)) {
        paint_particle(painter, f.heap.impact(), f.heap.k.min(1.2), particle, 1.0);
    }
}

/// Local kick at contact, rapidly damping to rest; no camera or neighbouring heap motion.
pub(super) fn impact_shake(phase: f32) -> Vec2 {
    let Some(life) = super::hammer::impact_life(phase) else {
        return Vec2::ZERO;
    };
    let decay = (1.0 - life).powi(3);
    vec2(2.8 * (life * 25.0).cos(), -1.2 * (life * 19.0).cos()) * decay
}

/// Samples are in heap texels. No particle pool, RNG or frame-by-frame integration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Particle {
    pub offset: Vec2,
    pub size: f32,
    pub angle: f32,
    pub alpha: f32,
    pub kind: ParticleKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ParticleKind {
    Dust,
    Chip,
    Spark,
    Chunk,
}

fn variation(seed: u32, i: usize) -> f32 {
    let n = seed.wrapping_add((i as u32).wrapping_mul(0x9e37_79b9));
    let n = (n ^ (n >> 16)).wrapping_mul(0x85eb_ca6b);
    ((n ^ (n >> 13)) & 0xffff) as f32 / 65535.0
}

/// One bounded burst per stroke, starting exactly when the hammer contacts the heap.
pub(super) fn impact_particles(phase: f32, seed: u32) -> impl Iterator<Item = Particle> {
    debris(super::hammer::impact_life(phase).unwrap_or(-1.0), seed)
}

fn debris(life: f32, seed: u32) -> impl Iterator<Item = Particle> {
    (0..12).filter_map(move |i| {
        if !(0.0..1.0).contains(&life) {
            return None;
        }
        let r = variation(seed, i);
        let side = if i % 2 == 0 { -1.0 } else { 1.0 };
        let kind = if i < 3 {
            ParticleKind::Dust
        } else if i < 10 {
            ParticleKind::Chip
        } else {
            ParticleKind::Spark
        };
        let (speed, lift, size, alpha) = match kind {
            ParticleKind::Dust => (9.0 + r * 12.0, 3.0 + r * 5.0, 2.0 + life * 4.0, 0.35),
            ParticleKind::Spark => (16.0 + r * 18.0, 8.0 + r * 12.0, 0.7, 1.0),
            _ => (8.0 + r * 20.0, 10.0 + r * 10.0, 0.8 + r * 1.2, 1.0),
        };
        Some(Particle {
            offset: vec2(side * speed * life, -lift * life + 14.0 * life * life),
            size,
            angle: side * life * 5.0,
            alpha: alpha * (1.0 - life),
            kind,
        })
    })
}

/// A heap becomes nine solid chunks immediately, then scatters in arcs and fades.
pub(super) fn break_particles(age: f64, seed: u32) -> impl Iterator<Item = Particle> {
    let life = (age / BREAK_S) as f32;
    let chunks = (0..9).filter_map(move |i| {
        if !(0.0..1.0).contains(&life) {
            return None;
        }
        let r = variation(seed, i);
        let side = if i % 2 == 0 { -1.0 } else { 1.0 };
        let start = vec2((i as f32 - 4.0) * 2.6, (i % 3) as f32 * 3.0);
        let lift = 12.0 + r * 16.0;
        Some(Particle {
            offset: start
                + vec2(
                    side * (18.0 + r * 25.0) * life,
                    -4.0 * lift * life * (1.0 - life) + (12.0 - start.y) * life,
                ),
            size: 2.2 + r * 2.2,
            angle: side * (r + life * (4.0 + r * 4.0)),
            alpha: (1.0 - ((life - 0.45) / 0.55).max(0.0)).clamp(0.0, 1.0),
            kind: ParticleKind::Chunk,
        })
    });
    // Dust and smaller splinters dissipate before the large pieces finish their flight.
    let debris = debris((age / 0.65) as f32, seed);
    chunks.chain(debris)
}

fn paint_particle(painter: &egui::Painter, cut: Pos2, k: f32, p: Particle, tint: f32) {
    let at = cut + p.offset * k;
    let alpha = p.alpha * tint;
    let size = p.size * k;
    match p.kind {
        ParticleKind::Dust => {
            painter.rect_filled(
                Rect::from_center_size(at, vec2(size * 1.5, size)),
                0.0,
                rgb(0x9c8c75).gamma_multiply(alpha),
            );
        }
        ParticleKind::Spark => {
            let trail = vec2(-p.offset.x.signum() * 2.5, 1.5) * k;
            painter.line_segment(
                [at, at + trail],
                egui::Stroke::new(size, GOLD.gamma_multiply(alpha)),
            );
            painter.rect_filled(
                Rect::from_center_size(at, Vec2::splat(size)),
                0.0,
                STONE_LIGHT.gamma_multiply(alpha),
            );
        }
        ParticleKind::Chip | ParticleKind::Chunk => {
            let turn = egui::emath::Rot2::from_angle(p.angle);
            let points = [
                vec2(-1.0, 0.0),
                vec2(-0.6, -0.8),
                vec2(0.3, -1.0),
                vec2(1.0, -0.1),
                vec2(0.6, 0.7),
                vec2(-0.5, 0.6),
            ]
            .map(|v| at + turn * v * size);
            painter.add(egui::Shape::convex_polygon(
                points.to_vec(),
                STONE_DARK.gamma_multiply(alpha),
                egui::Stroke::NONE,
            ));
            painter.add(egui::Shape::convex_polygon(
                vec![points[0], points[1], points[2], at],
                STONE_LIGHT.gamma_multiply(alpha),
                egui::Stroke::NONE,
            ));
        }
    }
}

/// Soil, freshly fractured granite, snapped roots and discarded shoring. Variants share
/// their silhouette bounds so the worktree hit target and break origin remain stable.
pub(super) fn draw(c: &mut Canvas, health: u8, seed: u8) {
    let tier = seed.min(3);
    let shift = f32::from(tier);
    let earth = if tier >= 2 {
        rgb(0x51483f)
    } else {
        rgb(0x695442)
    };
    c.cut(
        pts(&[
            (1.0, 20.0),
            (4.0, 16.0),
            (8.0, 13.0),
            (13.0, 9.0),
            (19.0, 10.0),
            (25.0, 13.0),
            (30.0, 15.0),
            (35.0, 20.0),
            (31.0, 21.0),
            (5.0, 21.0),
        ]),
        earth,
    );
    c.paint(
        pts(&[
            (3.0, 20.0),
            (12.0, 15.0),
            (18.0, 14.0),
            (24.0, 18.0),
            (34.0, 20.0),
        ]),
        WOOD_DARK,
    );
    if tier >= 2 {
        // A splintered beam, with grain and a bent iron nail, partly buried by the rocks.
        c.cut(
            pts(&[
                (5.0, 10.0 + shift),
                (7.0, 8.0 + shift),
                (29.0, 17.0),
                (27.0, 18.0),
                (28.0, 20.0),
                (23.0, 17.0),
            ]),
            WOOD,
        );
        c.line((8.0, 10.0 + shift), (25.0, 17.0), 0.45, WOOD_LIGHT);
        c.line((25.0, 16.0), (25.0, 13.0), 0.55, INK);
        c.line((25.0, 13.0), (27.0, 12.0), 0.55, INK);
    }
    for (i, (x, y, r)) in [
        (12.0, 13.0, 5.0),
        (21.0, 11.0, 6.0),
        (27.0, 16.0, 4.0),
        (6.0, 18.0, 2.8),
        (16.0, 18.0, 3.4),
        (17.0, 7.0, 3.8),
        (25.0, 8.0, 3.0),
    ]
    .into_iter()
    .take(3 + usize::from(tier).min(2) + usize::from(tier == 3) * 2)
    .enumerate()
    {
        let x = x + if i % 2 == 0 {
            shift * 0.4
        } else {
            -shift * 0.3
        };
        let color = if tier >= 2 { STONE_DARK } else { STONE };
        c.cut(
            pts(&[
                (x - r, y),
                (x - r * 0.7, y - r * 0.7),
                (x + r * 0.2, y - r),
                (x + r, y - r * 0.2),
                (x + r * 0.65, y + r * 0.65),
                (x - r * 0.6, y + r * 0.5),
            ]),
            color,
        );
        c.paint(
            pts(&[
                (x - r, y),
                (x - r * 0.7, y - r * 0.7),
                (x + r * 0.2, y - r),
                (x, y),
            ]),
            if tier >= 2 { STONE } else { STONE_LIGHT },
        );
        c.paint(
            pts(&[
                (x, y),
                (x + r, y - r * 0.2),
                (x + r * 0.65, y + r * 0.65),
                (x - r * 0.6, y + r * 0.5),
            ]),
            STONE_DARK,
        );
        if i == 1 {
            c.line((x - 1.0, y - r * 0.6), (x + 1.0, y + 1.0), 0.45, INK);
        }
    }
    c.line((3.0, 19.0), (10.0, 16.0), 0.8, WOOD_DARK);
    c.line((8.0, 17.0), (7.0, 14.0), 0.6, WOOD_DARK);
    for (x, y) in [(11.0, 20.0), (30.0, 20.0), (32.0, 18.0), (19.0, 21.0)] {
        c.detail(x, y, 1.0, 0.8, STONE_LIGHT);
    }
    // Amber pennants mark stale work that must be archived before removal.
    if health != 2 {
        c.line((8.0, 14.0), (7.0, 2.0), 0.7, WOOD_DARK);
        c.cut(
            pts(&[(7.0, 2.0), (13.0, 3.0), (11.0, 5.0), (7.0, 5.0)]),
            if health == 0 { GOLD } else { rgb(0x7b7a67) },
        );
    }
}

#[cfg(test)]
mod animation_tests {
    use super::*;

    fn sites() -> Vec<Site> {
        (0..8)
            .map(|i| Site {
                id: i.to_string(),
                name: format!("worktree-{i}"),
                health: Health::Removable,
                bytes: Some(2 << 30),
            })
            .collect()
    }

    #[test]
    fn cleanup_shrinks_one_heap_without_restarting_the_workers_walk() {
        let scene = super::super::layout_tests::scene(&super::super::layout_tests::snapshot());
        let mut view = RubbleView::default();
        let mut job = CleanupJob {
            total: 8,
            current: Some("0".into()),
            ..Default::default()
        };
        view.set_stale(sites(), Some(job.clone()));
        let before = view.layout(&scene, 0.0, false, false).heap.unwrap();
        assert!(view.worker.frame.as_ref().unwrap().phase.is_none());
        view.layout(&scene, 0.5, false, false);
        assert!(view.worker.frame.as_ref().unwrap().phase.is_some());
        job.done = 4;
        job.cleared = (0..4).map(|i| i.to_string()).collect();
        job.current = Some("4".into());
        view.set_stale(sites(), Some(job));
        let after = view.layout(&scene, 0.6, false, false).heap.unwrap();
        assert_eq!(after.sites.len(), 4);
        assert_eq!(after.bytes, before.bytes / 2);
        assert!(after.k < before.k);
        assert_eq!(after.rect().left(), before.rect().left());
        assert!(view.worker.frame.as_ref().unwrap().phase.is_some());
        assert_eq!(view.burst_count(), 1);
        view.click(&after);
        assert!(view.pinned);
        view.click(&after);
        assert!(!view.pinned);
        view.layout(&scene, 0.7, false, true);
        assert_eq!(view.burst_count(), 0);
        assert!(!view.animating());
        let frame = view.worker.frame.as_ref().unwrap().clone();
        view.layout(&scene, 10.0, false, true);
        assert_eq!(frame.phase, Some(super::super::hammer::CONTACT));
        assert_eq!(frame.phase, view.worker.frame.as_ref().unwrap().phase);
        assert_eq!(frame.foot, view.worker.frame.as_ref().unwrap().foot);
    }

    #[test]
    fn cleanup_worker_keeps_clear_of_the_heap_and_portal_through_travel_and_swings() {
        let scene = super::super::layout_tests::scene(&super::super::layout_tests::snapshot());
        for (count, bytes) in [(1, 0), (8, 2 << 30), (80, 8 << 30)] {
            let sites: Vec<_> = (0..count)
                .map(|i| Site {
                    id: i.to_string(),
                    bytes: Some(bytes),
                    ..sites()[0].clone()
                })
                .collect();
            let mut view = RubbleView::default();
            view.set_stale(
                sites,
                Some(CleanupJob {
                    current: Some("0".into()),
                    ..Default::default()
                }),
            );
            for step in 0..100 {
                let heap = view
                    .layout(&scene, step as f64 * 0.01, false, false)
                    .heap
                    .unwrap();
                let frame = view.worker.frame.as_ref().unwrap();
                // Body width including the bandana and apron; the tool alone reaches the rock.
                let half = frame.height * 0.4;
                assert!(frame.foot.x + half < heap.rect().left());
                assert!(
                    frame.foot.x - half
                        > scene.user_portal().x + super::super::layout::PORTAL_W * scene.px / 2.0
                );
            }
        }
        let speedup = 0.65 / super::super::hammer::CYCLE_S;
        assert!((1.5..=2.0).contains(&speedup));
    }
}
