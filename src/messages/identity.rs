//! A node id names one terminal, never a worktree or a display name.
//! Self-links track verified sessions. Cross-terminal links come
//! from recovery, resurrection, or a Claude hook confirming a resume.
use super::*;
use crate::{orca::Terminal, recovery, risen};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub old: String,
    pub new: String,
    pub old_session: Option<String>,
    pub new_session: Option<String>,
    pub at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hook: Option<Hook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replaced_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Hook {
    pane: String,
    incarnation: String,
    started: i64,
}

#[derive(PartialEq)]
pub(super) struct Live {
    pub node: String,
    pub session: Option<String>,
    started: Option<i64>,
    hook: Option<Hook>,
}

impl Live {
    pub fn from_terminal(t: &Terminal, session: Option<String>) -> Self {
        // Fleet.sessions includes Claude only with a pane-confirmed transcript.
        let hook = (|| {
            if t.effective_identity() != Some(&crate::orca::AgentIdentity::Claude) {
                return None;
            }
            Some(Hook {
                pane: crate::claude::HookMappings::pane_key(t)?,
                incarnation: t.incarnation_id.clone()?,
                started: t.agent_started_ms?,
            })
        })();
        Self {
            node: format!("term:{}", t.handle),
            session,
            started: t.agent_started_ms,
            hook,
        }
    }
}

impl Snapshot {
    /// Last known node, including a terminal that has since closed.
    pub fn latest(&self, dwarf: &str) -> String {
        let mut node = dwarf;
        for _ in 0..self.links.len() {
            let Some(link) = self
                .links
                .iter()
                .filter(|l| l.old == node && l.new != node)
                .max_by_key(|l| l.at_ms)
            else {
                break;
            };
            node = &link.new;
        }
        node.to_owned()
    }
    /// Shared lookup for Messages and cards. Absence isn't permission to
    /// choose another terminal in the same repo.
    pub fn current_terminal<'a>(
        &self,
        dwarf: &str,
        terminals: &'a [Terminal],
    ) -> Option<&'a Terminal> {
        let node = self.latest(dwarf);
        let handle = node.strip_prefix("term:")?;
        terminals.iter().find(|t| t.handle == handle)
    }
    /// Restarting the CLI in place can start a different dwarf. A fresh
    /// conversation is addressable, but it never inherits the old outbox.
    pub(super) fn replaced(&self, node: &str, m: &Message) -> bool {
        let addressed = m
            .reply_to
            .as_deref()
            .and_then(|id| self.message(id))
            .unwrap_or(m);
        // A held comment hasn't selected a CLI yet. Once reserved, the
        // comment and replies to it belong to that same conversation.
        if addressed.kind == "comment" && addressed.to.is_empty() {
            return false;
        }
        let since = self
            .comment_reserved_at
            .get(&addressed.id)
            .copied()
            .unwrap_or(addressed.at_ms);
        self.links
            .iter()
            .any(|l| l.replaced_at.is_some_and(|at| since < at) && self.latest(&l.new) == node)
    }
    pub fn session(&self, node: &str) -> Option<&str> {
        self.links.iter().rev().find_map(|l| {
            if l.new == node && l.new_session.is_some() {
                l.new_session.as_deref()
            } else if l.old == node {
                l.old_session.as_deref()
            } else {
                None
            }
        })
    }
}
impl Write<'_> {
    fn link(&mut self, old: &str, new: &str, session: Option<&str>, at_ms: i64) -> io::Result<()> {
        if old.is_empty()
            || new.is_empty()
            || (old == new && self.view.session(new).is_some())
            || self.view.links.iter().any(|l| l.old == old && l.new == new)
            || (old != new && self.view.latest(new) == old)
        {
            return Ok(());
        }
        let old_session = self.view.session(old).map(str::to_owned);
        if session.is_some() && old_session.is_some() && old_session.as_deref() != session {
            return Ok(());
        }
        self.push(Record::Link(Link {
            old: old.into(),
            new: new.into(),
            old_session: old_session.or_else(|| session.map(str::to_owned)),
            new_session: session
                .or_else(|| self.view.session(new))
                .map(str::to_owned),
            at_ms,
            hook: None,
            replaced_at: None,
        }))
    }
}

impl Store {
    pub(crate) fn risen(&self, entry: &risen::RisenAgent) -> io::Result<()> {
        self.write(|w| {
            w.link(
                &entry.original_node_id,
                &entry.node_id,
                None,
                entry.risen_at_ms,
            )
        })
    }
    /// Also import pre-upgrade risings and recoveries. A new session on the
    /// same handle alone is never evidence of a resurrection.
    pub(super) fn reconcile(&self, live: &[Live], now: i64) -> io::Result<(Vec<String>, Snapshot)> {
        let fallen = recovery::store::Store::new(&self.dir)
            .fallen()
            .map_err(io::Error::other)?;
        let risen = risen::Risings::load(self.dir.join(risen::FILE));
        let mut lost = Vec::new();
        self.write(|w| {
            for entry in risen.entries() {
                w.link(
                    &entry.original_node_id,
                    &entry.node_id,
                    None,
                    entry.risen_at_ms,
                )?;
            }
            for f in fallen.values() {
                let old = &f.row.dwarf.node_id;
                if let Some(h) = &f.raised_as {
                    w.link(
                        old,
                        &format!("term:{h}"),
                        f.row.session(),
                        f.settled_at_ms.unwrap_or(f.at_ms),
                    )?;
                } else if matches!(
                    f.status,
                    recovery::Status::Pending | recovery::Status::Attempted
                ) {
                    lost.push(old.clone());
                    if f.row.session().is_some() {
                        w.link(old, old, f.row.session(), f.at_ms)?;
                    }
                }
            }
            for entry in live {
                let node = &entry.node;
                let Some(session) = entry.session.as_deref() else {
                    continue;
                };
                if live
                    .iter()
                    .filter(|other| other.session == entry.session)
                    .count()
                    != 1
                {
                    continue;
                }
                let previous = w.view.session(node);
                let prior = w.view.links.iter().rev().find(|l| l.new == *node);
                let changed = previous.is_some_and(|old| old != session);
                let same_cli = entry.hook.is_some() && prior.is_some_and(|l| l.hook == entry.hook);
                if changed && !same_cli {
                    // Only a proven new process can replace a pinned session.
                    let Some(start) = entry
                        .started
                        .filter(|at| prior.is_some_and(|l| *at > l.at_ms))
                    else {
                        continue;
                    };
                    w.push(Record::Link(Link {
                        old: node.clone(),
                        new: node.clone(),
                        old_session: previous.map(str::to_owned),
                        new_session: entry.session.clone(),
                        at_ms: now,
                        hook: entry.hook.clone(),
                        replaced_at: Some(start),
                    }))?;
                    continue;
                }
                if let Some(hook) = &entry.hook {
                    if previous == Some(session) && same_cli {
                        continue;
                    }
                    if previous.is_none() {
                        let resumed = w
                            .view
                            .links
                            .iter()
                            .rev()
                            .find(|l| {
                                l.hook.is_some()
                                    && l.new_session == entry.session
                                    && w.view.session(&l.new) == Some(session)
                                    && w.view.latest(&l.new) == l.new
                                    && !live.iter().any(|other| other.node == l.new)
                            })
                            .map(|l| l.new.clone());
                        if let Some(old) = resumed {
                            w.link(&old, node, Some(session), now)?;
                        }
                    }
                    w.push(Record::Link(Link {
                        old: node.clone(),
                        new: node.clone(),
                        old_session: w.view.session(node).map(str::to_owned),
                        new_session: Some(session.to_owned()),
                        at_ms: now,
                        hook: Some(hook.clone()),
                        replaced_at: None,
                    }))?;
                } else if previous.is_none() {
                    w.link(node, node, Some(session), now)?;
                }
            }
            Ok((lost, std::mem::take(&mut w.view)))
        })
    }
}
