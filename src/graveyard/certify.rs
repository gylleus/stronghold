//! Death certificates: what Stronghold knows about a dwarf at the moment it dies, built cheaply
//! and synchronously (no file reads, no git) where it dies.

use super::manifest::{Agent, Cause, DeathCertificate, FinishInfo};
use crate::model::{ClanSnapshot, Node, NodeKind};
use crate::orca::AgentIdentity;

/// What is known about a node beyond the node itself.
#[derive(Debug, Clone, Default)]
pub struct Evidence {
    pub pane_key: Option<String>,
    pub orca_worktree_id: Option<String>,
    /// Sessions mapped to the node's terminal with certainty.
    pub session_ids: Vec<String>,
    /// The agent the mapped sessions belong to, when the node doesn't say.
    pub agent: Option<Agent>,
    pub finish: Option<FinishInfo>,
    pub died_at_ms: i64,
}

/// Dedicated sessions that are never buried: the Envoy, Inspector and Lorekeeper homes.
const HOMES: [&str; 3] = [
    crate::envoy::session::HOME,
    crate::inspector::session::HOME,
    crate::lorekeeper::session::HOME,
];

/// Whether `path` (a worktree, a cwd or a branch) is one of the dedicated homes.
pub(crate) fn is_home(path: &str) -> bool {
    // Orca appends -2, -3, … when it creates a replacement home. Hook records
    // can name a directory below it, with no Envoy node left to identify it.
    path.split('/').any(|part| {
        HOMES.contains(&part)
            || part.rsplit_once('-').is_some_and(|(base, n)| {
                HOMES.contains(&base) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
            })
    })
}

/// Whether `node` is never buried: subagents (they travel in their parent's soul), the King,
/// the Envoy and maintenance passes.
pub fn excluded(node: &Node) -> bool {
    matches!(
        node.kind,
        NodeKind::Subagent
            | NodeKind::King
            | NodeKind::Envoy
            | NodeKind::Inspector
            | NodeKind::Lorekeeper
    ) || node.worktree_path.as_deref().is_some_and(is_home)
        || node.branch.as_deref().is_some_and(is_home)
}

/// The certificate for `node` dying of `cause`, or `None` when it isn't a dwarf to bury: an
/// excluded kind or home, or a terminal with no agent and no mapped session.
pub fn certify(
    node: &Node,
    snapshot: &ClanSnapshot,
    cause: Cause,
    ev: Evidence,
) -> Option<DeathCertificate> {
    if excluded(node) {
        return None;
    }
    let agent = match &node.agent {
        Some(AgentIdentity::Claude) => Agent::Claude,
        Some(AgentIdentity::Codex) => Agent::Codex,
        _ => ev.agent?,
    };
    // A risen dwarf keeps its character name; otherwise burial finds it in the kickoff.
    let risen = snapshot.risen.get(&node.id);
    let name = risen.map(|r| r.name.clone()).filter(|n| !n.is_empty());
    Some(DeathCertificate {
        node_id: node.id.to_string(),
        handle: node.terminal_handle.clone(),
        label: node.label.clone(),
        name,
        kind: Some(node.kind),
        agent,
        repo: node
            .worktree_path
            .as_deref()
            .and_then(crate::model::repo_of),
        worktree: node.worktree_path.clone(),
        orca_worktree_id: ev.orca_worktree_id,
        branch: node.branch.clone(),
        head: None,
        run_id: node.run_id.clone(),
        task_id: node.task_id.clone(),
        dispatch_id: node.dispatch_id.clone(),
        pane_key: ev.pane_key,
        session_ids: ev.session_ids,
        cause,
        finish: ev.finish,
        last_status: node.status_summary.as_ref().map(|s| s.text.clone()),
        archive: None,
        previous_ghost: risen.map(|r| r.ghost_id.clone()).filter(|g| !g.is_empty()),
        note: None,
        died_at_ms: ev.died_at_ms,
    })
}
