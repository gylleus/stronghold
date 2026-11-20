//! One shared tools-and-gold cart in each occupied work tunnel.
mod activity;
pub(super) mod cargo;
pub use activity::{Activity, DURATION};

use super::{
    Placed,
    layout::{Scene, Spot, TunnelKey},
    sprites::Sprites,
};
use crate::{file_activity::Kind, model::NodeId};
use eframe::egui::{Color32, Painter, Pos2, Rect, Stroke, pos2, vec2};

pub const READ: Color32 = Color32::from_rgb(145, 192, 184);
pub const GOLD: Color32 = Color32::from_rgb(245, 198, 104);

pub fn room(scene: &Scene, id: &NodeId) -> Option<TunnelKey> {
    let mut dwarf = scene.dwarf(id)?;
    for _ in 0..8 {
        match &dwarf.spot {
            Spot::Landing(_) | Spot::Audience(_) => return Some(TunnelKey::AttentionQueue),
            Spot::Chamber(key, _) | Spot::Mouth(key, _) if *key != TunnelKey::RestingArea => {
                return Some(key.clone());
            }
            Spot::Trail(parent, _) => dwarf = scene.dwarf(parent)?,
            _ => return None,
        }
    }
    None
}

pub struct Cart {
    pub key: TunnelKey,
    pub bounds: Rect,
    pub chamber: Rect,
    pub scale: f32,
    pub compact: bool,
}

impl Cart {
    pub fn anchor(&self) -> Pos2 {
        self.bounds.center() - vec2(0.0, self.bounds.height() * 0.25)
    }
}

pub fn positions(scene: &Scene) -> Vec<Cart> {
    let mut out = Vec::new();
    for tunnel in &scene.tunnels {
        if tunnel.key == TunnelKey::RestingArea {
            continue;
        }
        let members: Vec<_> = scene
            .dwarves
            .iter()
            .filter(|d| room(scene, &d.id).as_ref() == Some(&tunnel.key))
            .collect();
        if members.is_empty() {
            continue;
        }
        let a = scene.cell();
        let row = tunnel.chamber.top() + 0.9 * a;
        let mut spans: Vec<_> = members
            .iter()
            .filter(|d| (d.pos.y - row).abs() < a * 0.6)
            .map(|d| (d.pos.x - d.size * 0.75, d.pos.x + d.size * 0.75))
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut left = tunnel.chamber.left() + 0.3 * a;
        let mut gap = (left, left);
        for (start, end) in spans.into_iter().chain(std::iter::once((
            tunnel.chamber.right() - 0.2 * a,
            tunnel.chamber.right(),
        ))) {
            if start - left > gap.1 - gap.0 {
                gap = (left, start);
            }
            left = left.max(end);
        }
        let scale = (scene.px.min(2.0)).min((gap.1 - gap.0).max(0.0) / 24.0);
        let compact = scale < 0.65;
        let (foot, scale) = if compact {
            // A tiny cart on the back-wall shelf, above heads, when no bay fits.
            (
                pos2(tunnel.chamber.center().x, tunnel.chamber.top() + 0.18 * a),
                (0.18 * a / 16.0).min(0.5),
            )
        } else {
            (pos2((gap.0 + gap.1) * 0.5, row + 0.5 * a), scale)
        };
        let size = vec2(22.0, 16.0) * scale;
        let bounds = Rect::from_min_size(foot - vec2(size.x / 2.0, size.y), size);
        out.push(Cart {
            key: tunnel.key.clone(),
            bounds,
            chamber: tunnel.chamber,
            scale,
            compact,
        });
    }
    out
}

pub fn paint_cart(p: &Painter, sprites: &Sprites, cart: &Cart) {
    let k = cart.scale;
    let foot = cart.bounds.center_bottom();
    let at = |x, y| foot + vec2(x, y) * k;
    // Tools rise out of the gold; wheels stay parked rather than idling.
    for (x, lean) in [(-5.0, -3.0), (0.0, 3.0)] {
        p.line_segment(
            [at(x, -6.0), at(x + lean, -15.0)],
            Stroke::new(k.max(0.5), Color32::from_rgb(137, 95, 52)),
        );
        p.line_segment(
            [at(x + lean - 3.0, -15.0), at(x + lean + 3.0, -15.0)],
            Stroke::new((2.0 * k).max(0.6), Color32::from_rgb(166, 177, 175)),
        );
    }
    sprites.cart(p, cart.bounds, k, true, true, 0.0, 1.0);
}

pub fn paint(
    p: &Painter,
    sprites: &Sprites,
    scene: &Scene,
    placed: &[Placed],
    activity: &Activity,
    now: f64,
    still: bool,
) {
    // A report can keep an actively working dwarf in the surface queue. Use
    // local cargo there; do not draw a route through unrelated rooms.
    for (dwarf, at) in scene
        .dwarves
        .iter()
        .zip(placed)
        .filter(|(d, _)| room(scene, &d.id) == Some(TunnelKey::AttentionQueue))
    {
        let center = at.pos - vec2(0.0, dwarf.size * 0.1);
        if !p.clip_rect().contains(center) {
            continue;
        }
        if still {
            if let Some((_, kind)) = activity.streams().find(|(id, _)| **id == dwarf.id) {
                cargo::Cargo::for_event(kind, 0).paint(p, center + vec2(8.0, 0.0), 8.0, 0.7);
            }
        } else if let Some(f) = activity.flights.iter().find(|f| f.actor == dwarf.id) {
            let age = ((now - f.start) / DURATION).clamp(0.0, 1.0) as f32;
            for (phase, alpha) in stream_parcels(age) {
                let phase = if f.kind == Kind::Write {
                    phase
                } else {
                    1.0 - phase
                };
                f.cargo
                    .paint(p, center + vec2(5.0 + phase * 12.0, -3.0), 8.0, alpha * 0.8);
            }
            log::trace!(target: "stronghold::activity", "drawn actor={} kind={:?} surface=true still=false", dwarf.id.0, f.kind);
        }
    }
    for cart in positions(scene) {
        let p = crate::ui::farm::zoom::clipped(p, scene.rect, cart.chamber);
        paint_cart(&p, sprites, &cart);
        if still {
            for (id, kind) in activity
                .streams()
                .filter(|(id, _)| room(scene, id).as_ref() == Some(&cart.key))
            {
                let Some((dwarf, at)) = scene.dwarves.iter().zip(placed).find(|(d, _)| &d.id == id)
                else {
                    continue;
                };
                if !cart.chamber.contains(at.pos) {
                    continue;
                }
                cargo::Cargo::for_event(kind, 0).paint(
                    &p,
                    at.pos - vec2(0.0, dwarf.size * 0.1),
                    9.0,
                    0.75,
                );
                if kind == Kind::Write {
                    glint(&p, cart.anchor(), 3.0, GOLD.gamma_multiply(0.65));
                } else {
                    p.rect_filled(
                        Rect::from_center_size(cart.anchor(), vec2(3.0, 1.5)),
                        0.0,
                        READ.gamma_multiply(0.65),
                    );
                }
            }
            continue;
        }
        if let Some(mark) = activity.writes.get(&cart.key) {
            let fade = ((mark.until - now) / 0.25).clamp(0.0, 1.0) as f32;
            glint(
                &p,
                cart.anchor(),
                (4.0 * cart.scale).max(2.5),
                GOLD.gamma_multiply(fade),
            );
        }
        for f in activity.flights.iter().filter(|f| f.tunnel == cart.key) {
            let Some(dwarf) = scene.dwarf(&f.actor) else {
                continue;
            };
            let actor = scene
                .dwarves
                .iter()
                .position(|d| d.id == f.actor)
                .and_then(|i| placed.get(i))
                .map_or(dwarf.pos, |d| d.pos);
            if !cart.chamber.contains(actor) {
                continue;
            }
            log::trace!(target: "stronghold::activity", "drawn actor={} kind={:?} still={still} compact={}", f.actor.0, f.kind, cart.compact);
            let actor = actor - vec2(0.0, dwarf.size * 0.1);
            let age = ((now - f.start) / DURATION).clamp(0.0, 1.0) as f32;
            let color = if f.kind == Kind::Write {
                GOLD
            } else {
                READ.gamma_multiply(0.7)
            };
            let color = color.gamma_multiply(((1.0 - age) / 0.28).min(1.0));
            if cart.compact || actor.distance(cart.anchor()) < 12.0 {
                f.cargo.paint(
                    &p,
                    actor,
                    if cart.compact { 7.0 } else { 10.0 },
                    ((1.0 - age) / 0.28).min(1.0),
                );
                p.rect_filled(
                    Rect::from_center_size(cart.anchor(), vec2(3.0, 1.5)),
                    0.0,
                    color,
                );
            } else {
                let (from, to) = if f.kind == Kind::Write {
                    (actor, cart.anchor())
                } else {
                    (cart.anchor(), actor)
                };
                for (phase, alpha) in stream_parcels(age) {
                    let head = from.lerp(to, phase)
                        - vec2(
                            0.0,
                            (std::f32::consts::PI * phase).sin() * 5.0 * cart.scale.min(1.5),
                        );
                    f.cargo
                        .paint(&p, head, (scene.px * 7.0).clamp(8.0, 13.0), alpha);
                }
                if f.kind == Kind::Search {
                    let y = cart.bounds.top() + cart.bounds.height() * age;
                    p.line_segment(
                        [pos2(cart.bounds.left(), y), pos2(cart.bounds.right(), y)],
                        Stroke::new(1.0, color.gamma_multiply(0.5)),
                    );
                }
            }
        }
    }
}

fn glint(p: &Painter, center: Pos2, size: f32, color: Color32) {
    p.line_segment(
        [center - vec2(size, 0.0), center + vec2(size, 0.0)],
        Stroke::new(1.5, color),
    );
    p.line_segment(
        [center - vec2(0.0, size), center + vec2(0.0, size)],
        Stroke::new(1.5, color),
    );
    p.circle_filled(center + vec2(size * 1.8, -size), 1.5, color);
}

/// Three small parcels share one admitted route, in both renderers.
pub(super) fn stream_parcels(age: f32) -> impl Iterator<Item = (f32, f32)> {
    [0.0, 0.18, 0.36].into_iter().filter_map(move |delay| {
        let phase = (age - delay) / 0.64;
        (0.0..1.0)
            .contains(&phase)
            .then_some((phase, ((1.0 - phase) / 0.25).min(1.0)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::farm::{
        layout::{FarmInput, layout},
        layout_tests::snapshot,
    };
    #[test]
    fn surface_stream_ends_when_a_dwarf_returns_to_its_tunnel() {
        let mut scene = crate::ui::farm::layout_tests::scene(&snapshot());
        let id = scene.dwarves[0].id.clone();
        scene.dwarves[0].spot = Spot::Landing(0);
        let mut activity = Activity::default();
        activity.push(id.clone(), crate::file_activity::Kind::Read, 0.0);
        activity.tick(0.2, |id| room(&scene, id));
        assert_eq!(activity.flights.len(), 1);
        assert_eq!(activity.flights[0].tunnel, TunnelKey::AttentionQueue);
        scene.dwarves[0].spot = Spot::Chamber(TunnelKey::RestingArea, 0);
        activity.tick(0.3, |id| room(&scene, id));
        assert!(!activity.active());
    }
    #[test]
    fn one_cart_per_occupied_tunnel_fits_small_and_large_panes() {
        let snapshot = snapshot();
        for width in [320.0, 600.0, 1280.0, 2400.0] {
            let scene = layout(
                &FarmInput {
                    snapshot: &snapshot,
                    attention: &[],
                    hidden: &Default::default(),
                    pr_ready: &Default::default(),
                    building: &Default::default(),
                    now_ms: 0,
                },
                Rect::from_min_size(Pos2::ZERO, vec2(width, 800.0)),
            );
            let carts = positions(&scene);
            let unique: std::collections::BTreeSet<_> = carts.iter().map(|c| &c.key).collect();
            assert_eq!(unique.len(), carts.len());
            assert!(!carts.is_empty());
            for cart in carts {
                assert!(
                    cart.chamber.contains_rect(cart.bounds),
                    "{width}: {:?} outside {:?}",
                    cart.bounds,
                    cart.chamber
                );
                assert_ne!(cart.key, TunnelKey::RestingArea);
                assert!(cart.scale > 0.0);
            }
        }
    }
}
