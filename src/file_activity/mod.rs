//! Ephemeral file-tool activity. No paths or tool output reach the renderer.
mod completion;
mod literal;
mod parse;
mod shell;
mod watch;
pub use watch::Watch;
pub(crate) use watch::Worker;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::claude::{ClaudeData, SessionMatch};
use crate::model::NodeId;
use crate::orca::Terminal;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// The next tool or turn boundary ends the preceding cart stream.
    Stop,
    Read,
    Search,
    Write,
    Command {
        success: bool,
    },
}

impl Kind {
    pub fn is_command(self) -> bool {
        matches!(self, Self::Command { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub actor: String,
    pub owner: String,
    pub generation: String,
    pub path: PathBuf,
}

pub fn generation(t: &Terminal) -> String {
    format!("{:?}/{:?}", t.pty_id, t.incarnation_id)
}

impl Binding {
    pub fn current(&self, terminals: &[Terminal]) -> bool {
        terminals
            .iter()
            .any(|t| t.handle == self.owner && generation(t) == self.generation)
    }
}

/// Ambiguous sessions never lend another dwarf their animation.
pub fn bindings(data: &ClaudeData) -> Vec<Binding> {
    let mut out = Vec::new();
    for terminal in &data.identity_terminals {
        let binding = |actor: String, path: PathBuf| Binding {
            actor,
            path,
            owner: terminal.handle.clone(),
            generation: generation(terminal),
        };
        if let Some(SessionMatch::Unique(session)) = data.session_by_handle.get(&terminal.handle) {
            out.push(binding(
                terminal.handle.clone(),
                session.transcript_path.clone(),
            ));
            for child in data
                .subagents
                .get(&session.session_id)
                .into_iter()
                .flatten()
            {
                if !child.state.is_finished() {
                    out.push(binding(
                        NodeId::subagent(&session.session_id, &child.agent_id).0,
                        child.transcript_path.clone(),
                    ));
                }
            }
        }
        if let Some(session) = data
            .codex
            .get(&terminal.handle)
            .filter(|s| !s.rollout.ambiguous)
        {
            out.push(binding(
                terminal.handle.clone(),
                session.rollout.rollout.path.clone(),
            ));
        }
    }
    // Even nominally unique mappings must not duplicate a file under two actors.
    let mut counts = BTreeMap::new();
    for b in &out {
        *counts.entry(b.path.clone()).or_insert(0) += 1;
    }
    out.retain(|b| counts[&b.path] == 1);
    out.truncate(256);
    out
}

#[derive(Debug, Clone)]
pub struct Event {
    pub binding: Binding,
    pub kind: Kind,
    pub at_ms: i64,
}

/// Bounded mailbox: a write survives a burst of reads while the UI is busy.
#[derive(Clone, Default)]
pub struct Inbox(Arc<Mutex<BTreeMap<(String, bool), Event>>>);

impl Inbox {
    pub fn push(&self, event: Event) {
        let mut events = self.0.lock().unwrap();
        if let Some(old) = events.get_mut(&(event.binding.actor.clone(), event.kind.is_command())) {
            if old.binding != event.binding
                || event.at_ms - old.at_ms > 1500
                || event.kind.is_command()
                || event.kind == Kind::Stop
                || event.kind >= old.kind
            {
                *old = event;
            }
        } else if events.len() < 256 {
            events.insert(
                (event.binding.actor.clone(), event.kind.is_command()),
                event,
            );
        }
    }

    pub fn drain(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.lock().unwrap())
            .into_values()
            .collect()
    }
}

#[cfg(test)]
mod tests;
