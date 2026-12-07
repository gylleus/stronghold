//! Run-scoped decisions. Orca requires the run's coordinator identity for mutations.

use super::client::parse_result;
use super::{BROADCAST_SENDER, OrcaClient, OrcaError, OutgoingMessage, Run, Terminal};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    pub id: String,
    pub run_id: String,
    pub task_id: String,
    pub question: String,
    #[serde(default, deserialize_with = "super::types::json_string_list")]
    pub options: Vec<String>,
    pub status: String,
    pub resolution: Option<String>,
}

impl Gate {
    pub fn pending(&self) -> bool {
        self.status == "pending"
    }
}

#[derive(Deserialize)]
struct GateList {
    gates: Vec<Gate>,
}
#[derive(Deserialize)]
struct GateResult {
    gate: Gate,
}

pub fn gate_list_args(run_id: &str) -> Vec<String> {
    vec![
        "orchestration".into(),
        "gate-list".into(),
        "--full".into(),
        format!("--run={run_id}"),
        "--status=pending".into(),
    ]
}

pub fn gate_resolve_args(gate_id: &str, resolution: &str, coordinator: &str) -> Vec<String> {
    vec![
        "orchestration".into(),
        "gate-resolve".into(),
        "--full".into(),
        format!("--id={gate_id}"),
        format!("--resolution={resolution}"),
        format!("--from={coordinator}"),
    ]
}

pub fn parse_gate_list(stdout: &[u8]) -> Result<Vec<Gate>, OrcaError> {
    parse_result::<GateList>(stdout).map(|r| r.gates)
}
pub fn parse_gate_resolve(stdout: &[u8]) -> Result<Gate, OrcaError> {
    parse_result::<GateResult>(stdout).map(|r| r.gate)
}

/// A committed decision may still need its coordinator message delivered.
#[derive(Debug, Clone, Serialize)]
pub struct ResolvedGate {
    pub gate: Gate,
    pub coordinator_message_error: Option<String>,
}

pub const NO_COORDINATOR: &str = "Run coordinator is unavailable; decision is read-only.";

/// Only the recorded coordinator can authorize a mutation; inferred roles are display-only.
pub fn live_coordinator<'a>(
    runs: &'a [Run],
    terminals: &[Terminal],
    run_id: &str,
) -> Option<&'a str> {
    let handle = runs
        .iter()
        .find(|r| r.id == run_id)?
        .coordinator_handle
        .as_deref()?;
    terminals
        .iter()
        .any(|t| t.handle == handle && t.connected && !t.orphaned)
        .then_some(handle)
}

pub fn resolution_message(gate: &Gate, resolution: &str, coordinator: &str) -> OutgoingMessage {
    let text = format!(
        "King: {} resolved gate {} on task {}: {}",
        crate::user::name(),
        gate.id,
        gate.task_id,
        resolution
    );
    OutgoingMessage {
        subject: text
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(160)
            .collect(),
        body: Some(text),
        to: Some(coordinator.into()),
        run: Some(gate.run_id.clone()),
        from: Some(BROADCAST_SENDER.into()),
        message_type: Some("status".into()),
        task_id: Some(gate.task_id.clone()),
        ..Default::default()
    }
}

impl OrcaClient {
    /// Named runs are readable without a terminal binding.
    pub fn gate_list(&self, run_id: &str) -> Result<Vec<Gate>, OrcaError> {
        self.call::<GateList, _>(&gate_list_args(run_id))
            .map(|r| r.gates)
    }

    /// Uses a fresh run coordinator and removes the launching terminal identity.
    pub fn resolve_gate(&self, gate: &Gate, resolution: &str) -> Result<ResolvedGate, String> {
        if resolution.trim().is_empty() {
            return Err("Resolution must not be empty".into());
        }
        let client = self.clone().without_sender_identity();
        let runs = client.run_list().map_err(|e| e.to_string())?;
        let terminals = client.terminal_list().map_err(|e| e.to_string())?;
        let coordinator =
            live_coordinator(&runs, &terminals.terminals, &gate.run_id).ok_or(NO_COORDINATOR)?;
        let resolved = client
            .call::<GateResult, _>(&gate_resolve_args(&gate.id, resolution, coordinator))
            .map_err(|e| e.to_string())?
            .gate;
        let coordinator_message_error = client
            .orchestration_send(&resolution_message(&resolved, resolution, coordinator))
            .err()
            .map(|e| e.to_string());
        Ok(ResolvedGate {
            gate: resolved,
            coordinator_message_error,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captured_gate_contract() {
        let gates =
            parse_gate_list(include_bytes!("../../tests/fixtures/orca/gate_list.json")).unwrap();
        assert!(gates[0].pending());
        assert_eq!(gates[0].options, ["Blue", "Green"]);
        let gate = parse_gate_resolve(include_bytes!(
            "../../tests/fixtures/orca/gate_resolve.json"
        ))
        .unwrap();
        assert_eq!(gate.status, "resolved");
        assert_eq!(gate.resolution.as_deref(), Some("Verified"));
        let tasks = super::super::commands::parse_task_list(include_bytes!(
            "../../tests/fixtures/orca/gate_tasks.json"
        ))
        .unwrap();
        assert_eq!(tasks[0].status, super::super::TaskStatus::Blocked);
    }
    #[test]
    fn explicit_scope_and_literal_resolution() {
        assert_eq!(
            gate_list_args("run_1"),
            [
                "orchestration",
                "gate-list",
                "--full",
                "--run=run_1",
                "--status=pending",
            ]
        );
        assert_eq!(
            gate_resolve_args("gate_1", "--choice=two\nthree", "term_1"),
            [
                "orchestration",
                "gate-resolve",
                "--full",
                "--id=gate_1",
                "--resolution=--choice=two\nthree",
                "--from=term_1",
            ]
        );
    }

    fn fake_resolver(
        live: bool,
        resolve_ok: bool,
        send_ok: bool,
    ) -> (tempfile::TempDir, OrcaClient, Gate) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let mut gate = parse_gate_list(include_bytes!("../../tests/fixtures/orca/gate_list.json"))
            .unwrap()
            .remove(0);
        gate.status = "resolved".into();
        gate.resolution = Some("Blue".into());
        let fixtures = [
            (
                "run-list",
                serde_json::json!({"ok":true,"result":{"runs":[{"id":gate.run_id,"coordinator_handle":"coord"}]}}),
            ),
            (
                "list",
                serde_json::json!({"ok":true,"result":{"terminals":[{"handle":"coord","connected":live}]}}),
            ),
            (
                "gate-resolve",
                if resolve_ok {
                    serde_json::json!({"ok":true,"result":{"gate":gate}})
                } else {
                    serde_json::json!({"ok":false,"error":{"code":"refused","message":"no"}})
                },
            ),
            (
                "send",
                if send_ok {
                    serde_json::json!({"ok":true,"result":{"message":{"id":"sent"}}})
                } else {
                    serde_json::json!({"ok":false,"error":{"code":"offline","message":"bus down"}})
                },
            ),
        ];
        for (name, value) in fixtures {
            std::fs::write(dir.path().join(format!("{name}.json")), value.to_string()).unwrap();
        }
        let script = dir.path().join("orca");
        std::fs::write(&script, format!("#!/bin/sh\ncd '{}'\nprintf '%s %s\\n' \"$1\" \"$2\" >> calls\nprintf '%s\\n' \"$@\" >> args\ncat \"$2.json\"\n", dir.path().display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        (dir, OrcaClient::with_binary(script), gate)
    }

    #[test]
    fn resolution_notifies_only_after_commit_and_reports_delivery_failure() {
        let (dir, client, gate) = fake_resolver(true, true, true);
        let result = client.resolve_gate(&gate, "Blue").unwrap();
        assert!(result.coordinator_message_error.is_none());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("calls")).unwrap(),
            "orchestration run-list\nterminal list\norchestration gate-resolve\norchestration send\n"
        );
        let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
        assert!(args.contains("--from=king"));
        assert!(args.contains(&format!(
            "King: Karl resolved gate {} on task {}: Blue",
            gate.id, gate.task_id
        )));
        let (_dir, client, gate) = fake_resolver(true, true, false);
        assert!(
            client
                .resolve_gate(&gate, "Blue")
                .unwrap()
                .coordinator_message_error
                .is_some()
        );
    }

    #[test]
    fn dead_coordinator_and_failed_resolution_never_send() {
        for (live, resolve_ok) in [(false, true), (true, false)] {
            let (dir, client, gate) = fake_resolver(live, resolve_ok, true);
            assert!(client.resolve_gate(&gate, "Blue").is_err());
            let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
            assert!(!calls.contains("orchestration send"));
            if !live {
                assert!(!calls.contains("gate-resolve"));
            }
        }
    }
}
