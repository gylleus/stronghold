//! Wakes an idle dwarf whose mailbox has mail: one line at its empty prompt, to which the
//! prompt hook attaches the mail (or the dwarf calls `mailbox`). A working dwarf gets its mail
//! from its own hooks, so it is never typed at.

use super::{StrongholdApp, now_ms};
use crate::actions::Action;
use crate::envoy::EnvoyIdentity;
use crate::orca::TerminalInput;
use std::collections::HashMap;
use std::path::Path;
use std::time::SystemTime;

pub const WAKE: &str =
    "You have mail: it is attached to this prompt (if it isn't, call the mailbox tool).";
const POLL_MS: i64 = 5_000;
/// Mail the dwarf didn't take after a wake waits this long before the next one.
const REWAKE_MS: i64 = 10 * 60_000;
/// Wakes for the same mail before giving up: a dwarf with no hooks and no `mailbox` tool can't
/// take it, and every wake costs it a turn. New mail starts the count again.
const MAX_WAKES: u32 = 3;

#[derive(Default)]
pub(super) struct MailWake {
    next_poll_ms: i64,
    woken: HashMap<String, Woken>,
}

struct Woken {
    at_ms: i64,
    changed: Option<SystemTime>,
    times: u32,
}

/// A box with mail waiting, from its `.any` marker, and when the box last changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub handle: String,
    pub changed: Option<SystemTime>,
}

pub fn waiting(dir: &Path) -> Vec<Waiting> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            let handle = name.strip_suffix(".any")?;
            crate::mail::valid_name(handle).then(|| Waiting {
                handle: handle.to_owned(),
                changed: std::fs::metadata(dir.join(format!("{handle}.json")))
                    .and_then(|m| m.modified())
                    .ok(),
            })
        })
        .collect()
}

impl MailWake {
    /// The boxes to wake now, given which are `ready` for a typed line.
    fn due(&mut self, boxes: Vec<Waiting>, now: i64, ready: impl Fn(&str) -> bool) -> Vec<String> {
        self.woken
            .retain(|h, _| boxes.iter().any(|b| &b.handle == h));
        let mut due = Vec::new();
        for waiting in boxes {
            let times = match self.woken.get(&waiting.handle) {
                Some(w) if w.changed != waiting.changed => 0,
                Some(w) if w.times >= MAX_WAKES || now.saturating_sub(w.at_ms) < REWAKE_MS => {
                    continue;
                }
                Some(w) => w.times,
                None => 0,
            };
            if !ready(&waiting.handle) {
                continue;
            }
            self.woken.insert(
                waiting.handle.clone(),
                Woken {
                    at_ms: now,
                    changed: waiting.changed,
                    times: times + 1,
                },
            );
            due.push(waiting.handle);
        }
        due
    }
}

impl StrongholdApp {
    pub(super) fn poll_mail(&mut self) {
        let now = now_ms();
        if now < self.mail_wake.next_poll_ms {
            return;
        }
        self.mail_wake.next_poll_ms = now + POLL_MS;
        let Some(dir) = crate::mail::default_dir() else {
            return;
        };
        let boxes = waiting(&dir);
        let ready: Vec<String> = boxes
            .iter()
            .filter(|b| self.mail_wakeable(&b.handle))
            .map(|b| b.handle.clone())
            .collect();
        let due = self
            .mail_wake
            .due(boxes, now, |handle| ready.iter().any(|r| r == handle));
        for handle in due {
            log::info!("mail: waking {handle}");
            let agent = self
                .data
                .as_ref()
                .and_then(|d| d.terminal(&handle))
                .and_then(|t| t.agent_process.agent().cloned());
            self.actions.submit(Action::CheckedSend {
                handle,
                agent,
                inputs: vec![TerminalInput::line(WAKE)],
            });
        }
    }

    /// Idle at an empty prompt, not parked, and not the Envoy, whose own queue types its lines.
    fn mail_wakeable(&self, handle: &str) -> bool {
        if self.envoy_core.envoy_handle() == Some(handle) {
            return false;
        }
        let parked = self.snapshot.as_ref().is_some_and(|s| {
            s.nodes
                .iter()
                .any(|n| n.terminal_handle.as_deref() == Some(handle) && n.is_parked())
        });
        !parked
            && super::envoy::target_blocked(
                self.data.as_ref(),
                self.snapshot.as_ref(),
                handle,
                super::envoy::input_pending(
                    &self.input,
                    self.control.typing_pending(handle),
                    handle,
                ),
            )
            .is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn markers_name_the_boxes_with_mail() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["term_a.any", "term_a.json", "term_b.now", "bad name.any"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let boxes = waiting(dir.path());
        assert_eq!(boxes.len(), 1);
        assert_eq!(boxes[0].handle, "term_a");
        assert!(boxes[0].changed.is_some());
        assert!(waiting(&dir.path().join("missing")).is_empty());
    }

    fn boxes(handles: &[&str], changed: u64) -> Vec<Waiting> {
        handles
            .iter()
            .map(|h| Waiting {
                handle: (*h).into(),
                changed: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(changed)),
            })
            .collect()
    }

    #[test]
    fn a_box_is_woken_once_per_new_mail_and_retried_a_few_times() {
        let mut wake = MailWake::default();
        let both = || boxes(&["term_a", "term_b"], 1);
        assert_eq!(wake.due(both(), 0, |h| h == "term_a"), vec!["term_a"]);
        assert_eq!(wake.due(both(), 1_000, |_| true), vec!["term_b"]);
        assert!(wake.due(both(), 2_000, |_| true).is_empty());
        // Taken mail clears the box; new mail wakes it again at once.
        assert!(wake.due(vec![], 3_000, |_| true).is_empty());
        assert_eq!(
            wake.due(boxes(&["term_a"], 1), 4_000, |_| true),
            vec!["term_a"]
        );
        assert_eq!(
            wake.due(boxes(&["term_a"], 2), 5_000, |_| true),
            vec!["term_a"]
        );
        // Mail left untaken is retried until the wakes run out.
        let mut at = 5_000;
        for _ in 1..MAX_WAKES {
            at += REWAKE_MS;
            assert_eq!(
                wake.due(boxes(&["term_a"], 2), at, |_| true),
                vec!["term_a"]
            );
        }
        assert!(
            wake.due(boxes(&["term_a"], 2), at + REWAKE_MS, |_| true)
                .is_empty()
        );
        assert_eq!(
            wake.due(boxes(&["term_a"], 3), at + REWAKE_MS, |_| true),
            vec!["term_a"]
        );
    }
}
