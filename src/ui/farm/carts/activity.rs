use super::super::layout::TunnelKey;
use super::cargo::Cargo;
use crate::{file_activity::Kind, model::NodeId};
use std::collections::{BTreeMap, VecDeque};

pub const DURATION: f64 = 0.65;

struct Pending {
    kind: Kind,
    at: f64,
    marked: bool,
}

pub struct Flight {
    pub actor: NodeId,
    pub tunnel: TunnelKey,
    pub kind: Kind,
    pub start: f64,
    pub cargo: Cargo,
}

pub struct Mark {
    pub actor: NodeId,
    pub start: f64,
    pub until: f64,
}

/// One limiter for both views; changing cameras never replays an operation.
#[derive(Default)]
pub struct Activity {
    pending: BTreeMap<NodeId, Pending>,
    pub flights: Vec<Flight>,
    pub writes: BTreeMap<TunnelKey, Mark>,
    history: VecDeque<(NodeId, TunnelKey, f64)>,
    last_frame: Option<f64>,
    sequence: u64,
    streams: BTreeMap<NodeId, (Kind, f64)>,
}

impl Activity {
    pub fn push(&mut self, actor: NodeId, kind: Kind, now: f64) {
        if kind == Kind::Stop {
            self.streams.remove(&actor);
            self.pending.remove(&actor);
            self.flights.retain(|f| f.actor != actor);
            self.writes.retain(|_, mark| mark.actor != actor);
            return;
        }
        if self.streams.contains_key(&actor) || self.streams.len() < 256 {
            self.streams.insert(actor.clone(), (kind, now));
        }
        self.enqueue(actor, kind, now);
    }

    fn enqueue(&mut self, actor: NodeId, kind: Kind, now: f64) {
        if let Some(p) = self.pending.get_mut(&actor) {
            if now - p.at > 1.5 {
                *p = Pending {
                    kind,
                    at: now,
                    marked: false,
                };
            } else if kind > p.kind {
                p.kind = kind;
                p.marked = false;
            }
        } else if self.pending.len() < 256 {
            self.pending.insert(
                actor,
                Pending {
                    kind,
                    at: now,
                    marked: false,
                },
            );
        }
    }

    pub fn tick(&mut self, now: f64, room: impl Fn(&NodeId) -> Option<TunnelKey>) {
        if self
            .last_frame
            .is_some_and(|last| now - last > 1.5 || now < last)
        {
            self.flights.clear();
            self.writes.clear();
            self.history.clear();
            self.streams.retain(|_, (_, at)| now - *at < 0.75);
            self.pending.retain(|_, p| now - p.at < 0.75);
        }
        self.last_frame = Some(now);
        self.streams
            .retain(|id, (_, at)| now - *at < 30.0 && room(id).is_some());
        let ready: Vec<_> = self
            .streams
            .iter()
            .filter(|(id, _)| {
                !self.pending.contains_key(*id)
                    && !self.flights.iter().any(|f| &f.actor == *id)
                    && !self
                        .history
                        .iter()
                        .any(|(actor, _, at)| actor == *id && now - at < 1.0)
            })
            .map(|(id, (kind, _))| (id.clone(), *kind))
            .collect();
        for (id, kind) in ready {
            self.enqueue(id, kind, now - 0.201);
        }
        self.pending
            .retain(|id, p| now - p.at <= 1.5 && room(id).is_some());
        self.flights
            .retain(|f| now - f.start < DURATION && room(&f.actor).as_ref() == Some(&f.tunnel));
        self.writes
            .retain(|key, mark| now < mark.until && room(&mark.actor).as_ref() == Some(key));
        self.history.retain(|(_, _, at)| now - at < 1.0);
        // A write always has a stationary cue, even when travel is saturated.
        for (id, p) in &mut self.pending {
            if p.kind == Kind::Write
                && !p.marked
                && let Some(key) = room(id)
            {
                self.writes
                    .entry(key)
                    .and_modify(|m| {
                        m.until = (now + 0.8).min(m.start + 1.2);
                        m.actor = id.clone();
                    })
                    .or_insert(Mark {
                        actor: id.clone(),
                        start: now,
                        until: now + 0.8,
                    });
                p.marked = true;
            }
        }
        let mut ready: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, p)| now - p.at >= 0.2)
            .map(|(id, p)| (id.clone(), p.kind, p.at))
            .collect();
        ready.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.total_cmp(&b.2)).then(a.0.cmp(&b.0)));
        for (id, kind, at) in ready {
            let Some(key) = room(&id) else { continue };
            if now - at > 0.75 {
                self.pending.remove(&id);
                continue;
            }
            if self.history.len() >= 6 || self.flights.len() >= 4 {
                break;
            }
            if self.history.iter().any(|(actor, _, _)| actor == &id)
                || self
                    .history
                    .iter()
                    .filter(|(_, tunnel, _)| tunnel == &key)
                    .count()
                    >= 2
                || self.flights.iter().any(|f| f.tunnel == key)
            {
                continue;
            }
            log::debug!(target: "stronghold::activity", "admitted actor={} kind={kind:?}", id.0);
            self.pending.remove(&id);
            self.history.push_back((id.clone(), key.clone(), now));
            self.flights.push(Flight {
                actor: id,
                tunnel: key,
                kind,
                start: now,
                cargo: Cargo::for_event(kind, self.sequence),
            });
            self.sequence = self.sequence.wrapping_add(1);
        }
    }

    pub fn streams(&self) -> impl Iterator<Item = (&NodeId, Kind)> {
        self.streams
            .iter()
            .take(4)
            .map(|(id, (kind, _))| (id, *kind))
    }

    pub fn active(&self) -> bool {
        !self.streams.is_empty()
            || !self.pending.is_empty()
            || !self.flights.is_empty()
            || !self.writes.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(n: usize) -> NodeId {
        NodeId(n.to_string())
    }
    fn room(_: &NodeId) -> Option<TunnelKey> {
        Some(TunnelKey::Repo("myrstack".into()))
    }

    #[test]
    fn stream_repeats_until_next_tool_and_never_replays_after_hiding() {
        let mut a = Activity::default();
        a.push(id(0), Kind::Read, 0.0);
        a.tick(0.2, room);
        assert_eq!(a.flights.len(), 1);
        a.tick(0.9, room);
        a.tick(1.21, room);
        assert_eq!(a.flights.len(), 1);
        assert!(a.flights[0].start >= 1.0);
        a.push(id(0), Kind::Stop, 1.3);
        a.tick(1.4, room);
        assert!(!a.active());
        a.push(id(0), Kind::Write, 2.0);
        a.tick(2.1, room);
        a.tick(4.0, room);
        assert!(!a.active());
    }

    #[test]
    fn grep_storm_coalesces_and_a_write_wins_without_waiting_for_a_route() {
        let mut a = Activity::default();
        for _ in 0..1000 {
            a.push(id(0), Kind::Search, 0.0);
        }
        a.push(id(0), Kind::Write, 0.01);
        a.tick(0.01, room);
        assert_eq!(a.pending.len(), 1);
        assert_eq!(a.writes.len(), 1);
        assert!(a.flights.is_empty());
        a.tick(0.21, room);
        assert_eq!(a.flights.len(), 1);
        assert_eq!(a.flights[0].kind, Kind::Write);
    }

    #[test]
    fn every_dwarf_shares_one_room_route_and_writes_survive_its_limit() {
        let mut a = Activity::default();
        for n in 0..20 {
            a.push(id(n), Kind::Read, 0.0);
        }
        a.tick(0.2, room);
        assert_eq!(a.flights.len(), 1);
        a.push(id(3), Kind::Write, 0.21);
        a.tick(0.21, room);
        assert_eq!(a.writes.len(), 1);
        assert_eq!(a.flights.len(), 1);
        a.tick(1.1, room);
        assert!(a.flights.is_empty(), "stale queued reads do not play later");
    }

    #[test]
    fn global_concurrency_rate_and_actor_limits_are_bounded() {
        let mut a = Activity::default();
        let room = |id: &NodeId| Some(TunnelKey::Repo(id.0.clone()));
        for step in 0..200 {
            let now = step as f64 / 100.0;
            for n in 0..1000 {
                a.push(id(n), Kind::Read, now);
            }
            a.tick(now, room);
            assert!(a.pending.len() <= 256);
            assert!(a.flights.len() <= 4);
            assert!(a.history.len() <= 6);
            let unique: std::collections::BTreeSet<_> =
                a.history.iter().map(|(id, _, _)| id).collect();
            assert_eq!(unique.len(), a.history.len());
        }
    }

    #[test]
    fn removal_room_change_and_hidden_time_discard_effects() {
        let mut a = Activity::default();
        a.push(id(0), Kind::Write, 0.0);
        a.tick(0.21, room);
        a.tick(0.3, |_| None);
        assert!(!a.active());
        a.push(id(0), Kind::Write, 0.4);
        a.tick(0.61, room);
        a.tick(5.0, room);
        assert!(!a.active());
    }
}
