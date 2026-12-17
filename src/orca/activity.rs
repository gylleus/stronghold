//! Codex can redraw a pet every second while idle. Orca's terminal clock counts those
//! bytes, but its agent clock follows the CLI's actual state reports (OSC 7501).

use super::{AgentIdentity, OrcaClient, Terminal, Timestamp};
use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexActivity {
    Working(i64),
    Idle(i64),
    NeedsInput(i64),
}

impl Terminal {
    pub fn codex_activity(&self) -> Option<CodexActivity> {
        if self.effective_identity() != Some(&AgentIdentity::Codex) {
            return None;
        }
        self.codex_report.or(self.codex_rollout)
    }

    /// Last meaningful activity. Keep lastOutputAt intact for raw PTY diagnostics.
    pub fn activity_ms(&self) -> Option<i64> {
        match self.codex_activity() {
            Some(
                CodexActivity::Working(t) | CodexActivity::Idle(t) | CodexActivity::NeedsInput(t),
            ) => Some(t),
            None => self.last_output_at.as_ref()?.epoch_ms(),
        }
    }

    pub fn codex_working(&self) -> bool {
        matches!(self.codex_activity(), Some(CodexActivity::Working(_)))
    }
}

#[derive(Deserialize)]
struct AgentList {
    agents: Vec<Report>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    kind: Option<String>,
    agent: Option<String>,
    pane_key: Option<String>,
    worktree_id: Option<String>,
    state: Option<String>,
    updated_at: Option<Timestamp>,
}

impl AgentList {
    fn apply(&self, terminals: &mut [Terminal]) {
        for t in terminals {
            // Chats and sleeping agents can also appear in this list. Never guess by
            // worktree alone, or inherit another pane's state in a split workspace.
            let (Some(key), Some(wt)) = (crate::claude::HookMappings::pane_key(t), &t.worktree_id)
            else {
                continue;
            };
            let mut reports = self.agents.iter().filter(|r| {
                r.kind.as_deref() == Some("terminal")
                    && r.agent.as_deref() == Some("codex")
                    && r.pane_key.as_ref() == Some(&key)
                    && r.worktree_id.as_ref() == Some(wt)
            });
            let Some(r) = reports.next() else { continue };
            if reports.next().is_some() {
                continue;
            }
            let Some(at) = r.updated_at.as_ref().and_then(Timestamp::epoch_ms) else {
                continue;
            };
            t.codex_report = match r.state.as_deref() {
                Some("working") => Some(CodexActivity::Working(at)),
                Some("waiting" | "blocked") => Some(CodexActivity::NeedsInput(at)),
                // "done" ends a turn. Only dispatch evidence ends a worker's job.
                Some("done") => Some(CodexActivity::Idle(at)),
                _ => None,
            };
        }
    }
}

impl OrcaClient {
    /// One optional batch per terminal poll. Missing reports and older Orca versions
    /// fall back to the existing session scan, without failing the terminal list.
    pub(crate) fn load_codex_reports(&self, terminals: &mut [Terminal]) {
        if terminals
            .iter()
            .any(|t| t.connected && t.effective_identity() == Some(&AgentIdentity::Codex))
            && let Ok(list) = self
                .clone()
                .timeout(Duration::from_secs(2))
                .call::<AgentList, _>(&["agent", "list"])
        {
            list.apply(terminals);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clan::ClanData;
    use crate::model::{ClanSnapshot, NodeId, NodeState, StateInputs, derive_state};
    use crate::poller::{TerminalActivity, prompt_sample_candidates};
    use serde_json::json;

    const NOW: i64 = 1_797_500_000_000;
    const OLD: i64 = NOW - 3_600_000;

    fn terminal(leaf: &str, screen: &str, output: i64) -> Terminal {
        serde_json::from_value(json!({
            "handle":leaf, "agentIdentity":"codex", "worktreeId":"wt", "tabId":"tab",
            "leafId":leaf, "connected":true, "lastOutputAt":output, "preview":screen
        }))
        .unwrap()
    }

    fn report(leaf: &str, state: &str) -> serde_json::Value {
        json!({"kind":"terminal", "agent":"codex", "paneKey":format!("tab:{leaf}"),
            "worktreeId":"wt", "updatedAt":OLD, "state":state})
    }

    #[test]
    fn codex_pane_reports_beat_pet_frames_and_silent_tools() {
        let idle = include_str!("../../tests/fixtures/screens/codex_idle_0178.txt");
        let busy = include_str!("../../tests/fixtures/screens/codex_working_0178.txt");
        let older = include_str!("../../tests/fixtures/screens/codex_idle.txt");
        let mut data = ClanData {
            terminals: vec![
                terminal("idle", idle, NOW),
                terminal("busy", busy, OLD),
                terminal("older", older, OLD),
                terminal("ask", idle, NOW),
            ],
            ..Default::default()
        };
        let list: AgentList = serde_json::from_value(json!({"agents":[
            report("busy","working"),report("idle","done"),report("older","done"),
            report("ask","blocked")
        ]}))
        .unwrap();
        list.apply(&mut data.terminals);
        let snapshot = ClanSnapshot::build(&data, NOW);
        for (leaf, expected) in [
            ("idle", NodeState::Idle),
            ("busy", NodeState::Working),
            ("older", NodeState::Idle),
            ("ask", NodeState::NeedsInput),
        ] {
            let node = snapshot.node(&NodeId::terminal(leaf)).unwrap();
            assert_eq!(node.state, expected, "{leaf}");
            assert_eq!(node.last_output_ms, Some(OLD));
        }
        let idle = &data.terminals[0];
        assert_eq!(TerminalActivity::of(idle).last_output_ms, Some(OLD));
        assert!(
            prompt_sample_candidates(&data.terminals, NOW, Duration::from_secs(20)).contains(&idle)
        );
        let mut inputs = StateInputs::new(Some(&data.terminals[1]), None, NOW);
        inputs.stalled = true;
        assert_eq!(derive_state(&inputs), NodeState::Working);
        inputs.needs_input = Some(true);
        assert_eq!(derive_state(&inputs), NodeState::NeedsInput);
    }

    #[test]
    fn codex_reports_never_cross_panes_providers_or_ambiguous_sessions() {
        let mut t = terminal("a", "", NOW);
        let mut other = report("a", "done");
        other["worktreeId"] = json!("other");
        for rows in [
            vec![other],
            vec![report("b", "done")],
            vec![report("a", "done"), report("a", "working")],
        ] {
            let list: AgentList = serde_json::from_value(json!({"agents":rows})).unwrap();
            list.apply(std::slice::from_mut(&mut t));
            assert_eq!(t.codex_activity(), None);
        }
        t.agent_identity = Some(AgentIdentity::Claude);
        t.codex_report = Some(CodexActivity::Idle(OLD));
        assert_eq!(t.activity_ms(), Some(NOW));
        assert_eq!(
            derive_state(&StateInputs::new(Some(&t), None, NOW)),
            NodeState::Working
        );
    }
}
