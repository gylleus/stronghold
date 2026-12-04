//! Accepted terminal relays are durable before the tool replies and before typing begins.
use super::*;
use crate::envoy::relay::{RELAY_TTL_MS, RelayStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Waiting,
    Ready,
    Gone,
}

impl AppEnvoy {
    pub(super) fn save_relays(&mut self) {
        self.relay_dirty = match self.relays.save(&self.relay_path) {
            Ok(()) => false,
            Err(error) => {
                self.error = Some(format!("Cannot save relay queue: {error}"));
                true
            }
        };
    }

    pub(super) fn recover_relays(&mut self, now: i64) {
        let interrupted: Vec<_> = self
            .relays
            .records()
            .iter()
            .filter(|r| r.status == RelayStatus::Delivering)
            .map(|r| r.id.clone())
            .collect();
        for id in &interrupted {
            self.relays.set_status(
                id,
                RelayStatus::Expired,
                now,
                Some("app restarted during delivery; delivery uncertain, not replayed".into()),
            );
        }
        if !interrupted.is_empty() {
            self.save_relays();
        }
    }

    pub(super) fn relay_notices_due(&self) -> bool {
        self.relays.records().iter().any(|r| r.notice_pending())
    }

    pub(super) fn relay_done(&mut self, result: &ActionResult, now: i64) -> Option<AgentMessage> {
        let (id, message) = self.relay_actions.remove(&result.id)?;
        let (status, reason) = match &result.outcome {
            Ok(()) => (RelayStatus::Delivered, None),
            Err(_) => (
                RelayStatus::Expired,
                Some("terminal send failed; delivery uncertain, not replayed".into()),
            ),
        };
        self.relays.set_status(&id, status, now, reason);
        self.save_relays();
        result.outcome.is_ok().then_some(message)
    }

    fn drain_relays(
        &mut self,
        now: i64,
        mut target: impl FnMut(&str, i64) -> Target,
        mut submit: impl FnMut(Action) -> ActionId,
    ) {
        if self.relay_dirty {
            self.save_relays();
            if self.relay_dirty {
                return;
            }
        }
        let queued: Vec<_> = self
            .relays
            .records()
            .iter()
            .filter(|r| r.status == RelayStatus::Queued)
            .cloned()
            .collect();
        let mut blocked: HashSet<_> = self
            .relay_actions
            .values()
            .map(|(_, m)| m.to.clone())
            .collect();
        for record in queued {
            let handle = &record.request.to;
            // A successful terminal poll begun after the previous send lets the prompt settle.
            let after = self
                .relays
                .records()
                .iter()
                .filter(|r| r.request.to == *handle)
                .filter_map(|r| r.completed_at_ms.map(|at| at.saturating_add(2_000)))
                .max()
                .unwrap_or(record.at_ms);
            let state = target(handle, after);
            let reason = if now.saturating_sub(record.at_ms) >= RELAY_TTL_MS {
                Some("24-hour relay TTL elapsed")
            } else if state == Target::Gone {
                Some("target terminal closed or gone")
            } else {
                None
            };
            if let Some(reason) = reason {
                self.relays
                    .set_status(&record.id, RelayStatus::Expired, now, Some(reason.into()));
                self.save_relays();
                if self.relay_dirty {
                    return;
                }
                continue;
            }
            if !blocked.insert(handle.clone()) || state != Target::Ready || self.settings.dry_run {
                continue;
            }
            let mut next = self.relays.clone();
            next.set_status(&record.id, RelayStatus::Delivering, now, None);
            if let Err(error) = next.save(&self.relay_path) {
                self.error = Some(format!("Cannot begin relay delivery: {error}"));
                return;
            }
            self.relays = next;
            let id = submit(Action::Send {
                handle: handle.clone(),
                input: TerminalInput::line(record.request.text()),
            });
            self.relay_actions.insert(
                id,
                (
                    record.id,
                    AgentMessage::new(
                        self.handle.as_deref().unwrap_or("envoy"),
                        handle,
                        MessageKind::Relay,
                    ),
                ),
            );
        }
    }
}

fn relay_target(
    data: Option<&crate::clan::ClanData>,
    snapshot: Option<&crate::model::ClanSnapshot>,
    handle: &str,
    after: i64,
    pending: bool,
) -> Target {
    let Some(data) = data
        .filter(|d| d.failed_polls == 0 && d.terminals_polled_at_ms.is_some_and(|at| at > after))
    else {
        return Target::Waiting;
    };
    if data.terminal(handle).is_none() {
        return Target::Gone;
    }
    if snapshot.is_some_and(|s| {
        s.nodes
            .iter()
            .any(|n| n.terminal_handle.as_deref() == Some(handle) && n.is_parked())
    }) {
        return Target::Waiting;
    }
    if target_blocked(Some(data), snapshot, handle, pending).is_none() {
        Target::Ready
    } else {
        Target::Waiting
    }
}

impl StrongholdApp {
    pub(super) fn forward_relays(&mut self) {
        let data = self.data.as_ref();
        let snapshot = self.snapshot.as_ref();
        let input = &self.input;
        let control = &self.control;
        let gateway = &self.envoy_core.gateway_actions;
        let actions = &mut self.actions;
        // Readiness and submission share the UI thread with other composer writers.
        let mut pending: HashSet<_> = gateway
            .values()
            .filter_map(|a| match a {
                GatewayAction::Reply { target, .. } | GatewayAction::TaskOutcome { target, .. } => {
                    Some(target.clone())
                }
                _ => None,
            })
            .collect();
        if let Some(handle) = &self.envoy_core.handle
            && (self.envoy_core.typing()
                || self.envoy_core.resetting.is_some()
                || self.envoy_core.answers.busy())
        {
            pending.insert(handle.clone());
        }
        self.envoy_core.drain_relays(
            now_ms(),
            |handle, after| {
                relay_target(
                    data,
                    snapshot,
                    handle,
                    after,
                    input_pending(input, control.typing_pending(handle), handle)
                        || pending.contains(handle),
                )
            },
            |action| actions.submit(action),
        );
    }
}

#[cfg(test)]
mod tests;
