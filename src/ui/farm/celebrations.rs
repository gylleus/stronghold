//! Blue gems for shipped PRs, separate from the Treasury's spend. A brief delivery
//! and a hat-tip farewell share the hold's dwarf art and death-frame timing.
use super::{
    Figures,
    art::{self, DwarfLayer, PosedFigure},
    death::{self, Body},
    layout::{Scene, Spot},
    motion,
};
use crate::{
    model::NodeId,
    ui::dwarf::{self, Action, Look, Role},
};
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, vec2};

const DELIVERY_S: f64 = 2.4;

pub(super) struct Delivery {
    pub id: Option<NodeId>,
    pub body: Option<Body>,
    pub from_spot: Option<Spot>,
    pub start_s: f64,
    pub still: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Farewell {
    pub body: Body,
    pub start_s: f64,
    pub still: bool,
}

impl Farewell {
    pub fn duration(&self) -> f64 {
        if self.still {
            death::STILL_FADE_S
        } else {
            death::REST_S + death::FALL_S + death::FADE_S
        }
    }

    fn frame(&self, rect: Rect, now: f64) -> Option<(Pos2, f32, f32)> {
        let t = now - self.start_s;
        if !(0.0..self.duration()).contains(&t) {
            return None;
        }
        let from = motion::from_unit(self.body.at, rect);
        if self.still {
            return Some((
                from,
                self.body.alpha * (1.0 - (t / self.duration()) as f32),
                0.0,
            ));
        }
        let walk = ((t - death::REST_S) / death::FALL_S).clamp(0.0, 1.0) as f32;
        let fade = ((t - death::REST_S - death::FALL_S) / death::FADE_S).clamp(0.0, 1.0) as f32;
        let tip = if t < death::REST_S {
            (std::f64::consts::PI * t / death::REST_S).sin() as f32
        } else {
            0.0
        };
        Some((
            from + vec2(self.body.size * 1.8 * walk, 0.0),
            self.body.alpha * (1.0 - fade),
            tip,
        ))
    }
}

pub(super) struct Wrap {
    pub confirmed: bool,
    pub body: Option<Body>,
}

#[derive(Default)]
pub(super) struct Celebrations {
    pub weekly: usize,
    pub deliveries: Vec<Delivery>,
    pub farewells: Vec<Farewell>,
    pub wrapping: std::collections::HashMap<NodeId, Wrap>,
    pub departed: std::collections::HashSet<NodeId>,
}

impl Celebrations {
    pub fn tick(&mut self, now: f64, away: bool) {
        self.deliveries
            .retain(|d| !away && now - d.start_s < DELIVERY_S);
        self.farewells
            .retain(|f| !away && now - f.start_s < f.duration());
    }

    pub fn hides(&self, id: &NodeId) -> bool {
        self.departed.contains(id)
            || self
                .deliveries
                .iter()
                .any(|d| !d.still && d.id.as_ref() == Some(id) && d.body.is_some())
    }

    pub fn animating(&self) -> bool {
        !self.deliveries.is_empty() || !self.farewells.is_empty()
    }

    pub fn paint(&self, painter: &egui::Painter, figures: &mut Figures, scene: &Scene, now: f64) {
        let a = scene.cell();
        let shelf = scene.throne_hall.left_top() + vec2(0.65 * a, 0.4 * a);
        let pending = self
            .deliveries
            .iter()
            .filter(|d| !d.still && now - d.start_s < DELIVERY_S * 0.65)
            .count();
        let count = self.weekly.saturating_sub(pending);
        painter.rect_filled(
            Rect::from_center_size(shelf, vec2(a * 1.2, scene.px * 3.0)),
            0.0,
            Color32::from_rgb(91, 83, 105),
        );
        for i in 0..count.min(8) {
            gem(
                painter,
                shelf + vec2((i as f32 - 3.5) * a * 0.14, -scene.px * 5.0),
                scene.px * 3.0,
            );
        }
        painter.text(
            shelf + vec2(0.0, a * 0.13),
            egui::Align2::CENTER_TOP,
            format!("{} shipped\nthis week", self.weekly),
            egui::FontId::proportional((scene.px * 5.0).max(9.0)),
            Color32::from_rgb(180, 209, 226),
        );
        for (i, delivery) in self.deliveries.iter().enumerate() {
            if delivery.still {
                continue;
            }
            let t = ((now - delivery.start_s) / DELIVERY_S).clamp(0.0, 1.0) as f32;
            let from = delivery.body.map_or(shelf + vec2(a * 1.5, a * 0.4), |b| {
                motion::from_unit(b.at, scene.rect)
            });
            let to = shelf + vec2(a * 0.1, a * 0.15);
            let home = delivery
                .id
                .as_ref()
                .and_then(|id| scene.dwarf(id))
                .map_or(from, |d| d.pos);
            let origin = delivery.from_spot.as_ref().unwrap_or(&Spot::King);
            let (path, progress) = if t < 0.65 {
                (
                    motion::route(from, to, origin, &Spot::King, scene),
                    t / 0.65,
                )
            } else {
                let spot = delivery
                    .id
                    .as_ref()
                    .and_then(|id| scene.dwarf(id))
                    .map_or(origin, |d| &d.spot);
                (
                    motion::route(to, home, &Spot::King, spot, scene),
                    (t - 0.65) / 0.35,
                )
            };
            let (at, heading) = motion::along(&path, progress);
            let facing_right = heading.x >= 0.0;
            let alpha = if delivery.body.is_none() {
                ((1.0 - t) / 0.12).min(1.0)
            } else {
                1.0
            };
            let size = delivery.body.map_or(a * 0.7, |b| b.size);
            let seed = delivery.body.map_or(16, |b| b.seed);
            let mut look = look(delivery.body, seed);
            look.tool = dwarf::Tool::None;
            let mut pose = dwarf::pose(
                if heading.y.abs() > heading.x.abs() {
                    Action::Climb
                } else {
                    Action::Walk
                },
                now,
            );
            pose.stowed = true;
            if t < 0.65 {
                pose.arm = 1.3;
                pose.back_arm = 1.2;
            }
            draw(
                painter,
                figures,
                scene,
                &format!("ship {i}"),
                look,
                pose,
                at,
                size,
                facing_right,
                alpha,
            );
            if t < 0.65 {
                gem(
                    painter,
                    at + vec2(
                        size * 0.25 * if facing_right { 1.0 } else { -1.0 },
                        -size * 0.05,
                    ),
                    scene.px * 4.0,
                );
            }
        }
        for (i, farewell) in self.farewells.iter().enumerate() {
            let Some((at, alpha, tip)) = farewell.frame(scene.rect, now) else {
                continue;
            };
            let mut pose = dwarf::pose(
                if farewell.still || now - farewell.start_s < death::REST_S {
                    Action::Still
                } else {
                    Action::Walk
                },
                now,
            );
            pose.stowed = true;
            pose.hat_tip = tip;
            if tip > 0.0 {
                pose.arm = 2.6;
                pose.head = 0.12 * tip;
            }
            draw(
                painter,
                figures,
                scene,
                &format!("farewell {i}"),
                look(Some(farewell.body), farewell.body.seed),
                pose,
                at,
                farewell.body.size,
                if farewell.still {
                    farewell.body.facing_right
                } else {
                    true
                },
                alpha,
            );
        }
    }
}

fn look(body: Option<Body>, seed: u64) -> Look {
    let role = match body.map(|b| b.kind) {
        Some(crate::model::NodeKind::Coordinator | crate::model::NodeKind::Attendant) => {
            Role::Foreman
        }
        _ => Role::Miner,
    };
    let mut look = Look::for_role(role, seed);
    if let Some(body) = body {
        art::dress(&mut look, body.coat);
    }
    look
}

#[allow(clippy::too_many_arguments)]
fn draw(
    painter: &egui::Painter,
    figures: &mut Figures,
    scene: &Scene,
    key: &str,
    look: Look,
    pose: dwarf::Pose,
    at: Pos2,
    size: f32,
    facing_right: bool,
    alpha: f32,
) {
    figures.dwarves.paint_posed(
        painter,
        figures.art,
        &PosedFigure {
            key,
            look: &look,
            pose: &pose,
            foot: at + vec2(0.0, size * 0.5),
            height: size,
            facing_right,
            alpha,
            layer: DwarfLayer::Body,
        },
        scene.px,
    );
}

fn gem(painter: &egui::Painter, at: Pos2, r: f32) {
    painter.add(egui::Shape::convex_polygon(
        vec![
            at + vec2(0.0, -r),
            at + vec2(r, 0.0),
            at + vec2(0.0, r),
            at + vec2(-r, 0.0),
        ],
        Color32::from_rgb(80, 184, 232),
        Stroke::new(1.0, Color32::from_rgb(33, 69, 96)),
    ));
    painter.line_segment(
        [at + vec2(-r * 0.5, 0.0), at + vec2(0.0, -r * 0.5)],
        Stroke::new(1.0, Color32::from_rgb(195, 239, 255)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;
    #[test]
    fn accepted_wrap_replaces_the_fall_and_cancel_restores_it() {
        use super::super::{FarmView, layout_tests};
        use crate::ui::clan_view::ClanView;
        for cancel in [false, true] {
            let ctx = egui::Context::default();
            let mut snapshot = layout_tests::snapshot();
            let mut clan = ClanView::new();
            let mut farm = FarmView::new();
            farm.set_reduce_motion(false);
            let target = layout_tests::id("loose");
            for step in 0..3 {
                if step == 2 {
                    farm.prepare_wrap_up(target.clone());
                    farm.confirm_wrap_up(&target);
                    if cancel {
                        farm.cancel_wrap_up(&target);
                    }
                    snapshot.nodes.retain(|n| n.id != target);
                }
                clan.sync(&snapshot);
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1280.0, 800.0))),
                        time: Some(step as f64 * 0.1),
                        ..Default::default()
                    },
                    |ui| {
                        farm.show(ui, &snapshot, &mut clan);
                    },
                );
                output.textures_delta.clear();
            }
            assert_eq!(farm.falls.len(), usize::from(cancel));
            assert_eq!(farm.celebrations.farewells.len(), usize::from(!cancel));
        }
    }

    #[test]
    fn wrap_waits_for_success_then_hides_the_finished_history_node() {
        use super::super::{FarmView, layout_tests};
        use crate::ui::clan_view::ClanView;
        let ctx = egui::Context::default();
        let mut snapshot = layout_tests::snapshot();
        let mut clan = ClanView::new();
        let mut farm = FarmView::new();
        farm.set_reduce_motion(false);
        let target = layout_tests::id("loose");
        for step in 0..5 {
            if step == 2 {
                farm.prepare_wrap_up(target.clone());
                let node = snapshot.nodes.iter_mut().find(|n| n.id == target).unwrap();
                node.live = false;
                node.released_at_ms = Some(1);
            }
            if step == 3 {
                farm.confirm_wrap_up(&target);
            }
            if step == 4 {
                snapshot.nodes.retain(|n| n.id != target);
            }
            clan.sync(&snapshot);
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1280.0, 800.0))),
                    time: Some(step as f64 * 0.1),
                    ..Default::default()
                },
                |ui| {
                    farm.show(ui, &snapshot, &mut clan);
                },
            );
            output.textures_delta.clear();
            assert!(farm.falls.is_empty());
            assert_eq!(farm.celebrations.farewells.len(), usize::from(step >= 3));
            if step == 3 {
                assert!(farm.celebrations.hides(&target));
            }
        }
    }

    #[test]
    fn missing_dwarf_gets_a_standin_and_batches_use_one_carrier() {
        let mut farm = super::super::FarmView::new();
        farm.set_reduce_motion(false);
        farm.celebrate_merge(Some(NodeId::terminal("gone")), 10.0);
        farm.celebrate_merge(None, 10.1);
        assert_eq!(farm.celebrations.deliveries.len(), 1);
        assert!(farm.celebrations.deliveries[0].body.is_none());
        farm.celebrations.tick(13.0, false);
        assert!(!farm.celebrations.animating());
        farm.set_reduce_motion(true);
        farm.celebrate_merge(None, 14.0);
        assert!(farm.celebrations.deliveries[0].still);
    }

    fn farewell(still: bool) -> Farewell {
        Farewell {
            body: Body {
                kind: crate::model::NodeKind::Terminal,
                at: pos2(0.5, 0.5),
                size: 30.0,
                facing_right: false,
                coat: super::super::sprites::Coat::Plain,
                alpha: 1.0,
                seed: 1,
            },
            start_s: 10.0,
            still,
        }
    }
    #[test]
    fn farewell_tips_then_walks_without_falling() {
        let f = farewell(false);
        let rect = Rect::from_min_max(Pos2::ZERO, pos2(500.0, 300.0));
        let (tip, _, hat) = f.frame(rect, 10.125).unwrap();
        let (walk, _, _) = f.frame(rect, 10.8).unwrap();
        assert!(hat > 0.9 && walk.x > tip.x);
        assert_eq!(walk.y, tip.y);
        assert!(f.frame(rect, 10.0 + f.duration()).is_none());
    }
    #[test]
    fn reduced_motion_only_fades() {
        let f = farewell(true);
        let rect = Rect::from_min_max(Pos2::ZERO, pos2(500.0, 300.0));
        let (a, aa, hat) = f.frame(rect, 10.1).unwrap();
        let (b, ba, _) = f.frame(rect, 10.4).unwrap();
        assert_eq!(a, b);
        assert_eq!(hat, 0.0);
        assert!(ba < aa);
    }
}
