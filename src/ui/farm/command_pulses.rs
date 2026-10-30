//! Completion-only, newest-outcome pulses shared by both views.
use super::{
    layout::{Dwarf, Scene, Spot, TunnelKey},
    particles::Ember,
};
use crate::model::NodeId;
use std::collections::BTreeMap;

pub(super) const DURATION: f64 = 0.4;
#[derive(Default)]
pub(super) struct Pulses {
    actors: BTreeMap<NodeId, Pulse>,
    last_frame: Option<f64>,
}
struct Pulse {
    start: Option<f64>,
    success: bool,
    pending: Option<(bool, f64)>,
}

impl Pulses {
    pub fn push(&mut self, id: NodeId, success: bool, now: f64) {
        if let Some(p) = self.actors.get_mut(&id) {
            if p.start.is_some_and(|start| now - start < DURATION) {
                p.success = success;
            } else {
                p.pending = Some((success, now));
            }
        } else if self.actors.len() < 256 {
            self.actors.insert(
                id,
                Pulse {
                    start: None,
                    success,
                    pending: Some((success, now)),
                },
            );
        }
    }
    pub fn tick(&mut self, now: f64, visible: impl Fn(&NodeId) -> bool) {
        if self
            .last_frame
            .is_some_and(|last| now - last > 0.5 || now < last)
        {
            self.actors.retain(|_, p| {
                if p.start.is_some_and(|start| now - start >= 1.0) {
                    p.start = None;
                }
                if p.pending.is_some_and(|(_, at)| now - at >= DURATION) {
                    p.pending = None;
                }
                p.start.is_some() || p.pending.is_some()
            });
        }
        self.last_frame = Some(now);
        self.actors.retain(|id, p| {
            if !visible(id) {
                return false;
            }
            if let Some((success, at)) = p.pending {
                if now - at > 1.0 {
                    p.pending = None;
                } else if p.start.is_none_or(|start| now - start >= 1.0) {
                    p.start = Some(now);
                    p.success = success;
                    p.pending = None;
                }
            }
            p.pending.is_some() || p.start.is_some_and(|start| now - start < 1.0)
        });
    }
    pub fn frame(&self, id: &NodeId, now: f64, still: bool) -> Option<Ember> {
        let p = self.actors.get(id)?;
        Ember::at(now - p.start?, p.success, still)
    }
    pub fn active(&self, now: f64) -> bool {
        self.actors
            .values()
            .any(|p| p.pending.is_some() || p.start.is_some_and(|s| now - s < DURATION))
    }
}

pub(super) fn eligible(scene: &Scene, dwarf: &Dwarf) -> bool {
    let mut current = dwarf;
    for _ in 0..8 {
        if current.alpha <= 0.5 {
            return false;
        }
        match &current.spot {
            Spot::Chamber(TunnelKey::RestingArea, _)
            | Spot::Mouth(TunnelKey::RestingArea, _)
            | Spot::Storage(_) => return false,
            Spot::Trail(parent, _) => {
                let Some(parent) = scene.dwarf(parent) else {
                    return false;
                };
                current = parent;
            }
            _ => return true,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id() -> NodeId {
        NodeId("dwarf".into())
    }
    #[test]
    fn burst_is_bounded_and_newest_outcome_wins_without_restarting() {
        let mut p = Pulses::default();
        p.push(id(), true, 0.0);
        p.tick(0.0, |_| true);
        p.push(id(), false, 0.1);
        p.tick(0.1, |_| true);
        assert_eq!(p.actors[&id()].start, Some(0.0));
        assert!(!p.actors[&id()].success);
        p.tick(0.5, |_| true);
        p.push(id(), true, 0.6);
        p.push(id(), false, 0.7);
        p.tick(0.8, |_| true);
        assert!(p.frame(&id(), 0.8, false).is_none());
        p.tick(1.0, |_| true);
        assert_eq!(p.actors[&id()].start, Some(1.0));
        assert!(!p.actors[&id()].success);
        p.tick(1.4, |_| true);
        assert!(p.frame(&id(), 1.401, false).is_none());
    }
    #[test]
    fn invisible_parked_or_hidden_views_do_not_replay() {
        let mut p = Pulses::default();
        p.push(id(), true, 0.0);
        p.tick(0.0, |_| false);
        p.tick(0.1, |_| true);
        assert!(p.frame(&id(), 0.1, false).is_none());
        p.push(id(), true, 0.2);
        p.tick(1.0, |_| true);
        assert!(!p.active(1.0));
        p.push(id(), true, 2.0);
        p.tick(2.0, |_| true);
        assert!(
            p.active(2.0),
            "a fresh completion after idle is not old history"
        );
        for i in 0..1000 {
            p.push(NodeId(i.to_string()), true, 1.1);
        }
        assert!(p.actors.len() <= 256);
    }
    #[test]
    fn idle_frames_do_not_reset_the_one_second_cooldown() {
        let mut p = Pulses::default();
        p.push(id(), true, 0.0);
        p.tick(0.0, |_| true);
        p.push(id(), false, 0.7);
        p.tick(0.7, |_| true);
        assert!(p.frame(&id(), 0.7, false).is_none());
        p.tick(1.0, |_| true);
        assert!(p.frame(&id(), 1.0, false).is_some());
    }
    #[test]
    fn surface_and_tunnel_are_eligible_but_resting_dwarves_are_not() {
        let snapshot = crate::ui::farm::layout_tests::snapshot();
        let mut scene = crate::ui::farm::layout_tests::scene(&snapshot);
        let mut dwarf = scene.dwarves[0].clone();
        dwarf.alpha = 1.0;
        dwarf.spot = Spot::Landing(0);
        assert!(eligible(&scene, &dwarf));
        dwarf.spot = Spot::Chamber(TunnelKey::Repo("any-repo".into()), 0);
        assert!(eligible(&scene, &dwarf));
        dwarf.spot = Spot::Chamber(TunnelKey::RestingArea, 0);
        assert!(!eligible(&scene, &dwarf));
        scene.dwarves.clear();
        dwarf.spot = Spot::Trail(NodeId("gone".into()), 0);
        assert!(!eligible(&scene, &dwarf));
    }
}
