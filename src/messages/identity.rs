//! A node id names one terminal, never a worktree or a display name.
//! A self-link pins its first verified session. Cross-terminal links come
//! from recovery, resurrection, or the same unique session resuming.
use super::*;
use crate::{orca::Terminal, recovery, risen};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub old: String,
    pub new: String,
    pub old_session: Option<String>,
    pub new_session: Option<String>,
    pub at_ms: i64,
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
    pub fn session(&self, node: &str) -> Option<&str> {
        self.links.iter().find_map(|l| {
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
    pub(super) fn reconcile(
        &self,
        live: &[(String, Option<String>)],
        now: i64,
    ) -> io::Result<(Vec<String>, Snapshot)> {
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
            for (node, id) in live {
                let Some(session) = id.as_deref() else {
                    continue;
                };
                if live.iter().filter(|(_, other)| other == id).count() != 1
                    || w.view.session(node).is_some()
                {
                    continue;
                }
                let resumed = w
                    .view
                    .links
                    .iter()
                    .rev()
                    .find(|l| {
                        l.new_session == *id
                            && w.view.latest(&l.new) == l.new
                            && !live.iter().any(|(n, _)| n == &l.new)
                    })
                    .map(|l| l.new.clone());
                w.link(resumed.as_deref().unwrap_or(node), node, Some(session), now)?;
            }
            Ok((lost, std::mem::take(&mut w.view)))
        })
    }
}
