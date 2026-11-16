//! Saved Orca commands: list without mutation, launch shells in new tabs and agents via spawn.

use serde_json::{Value, json};

use super::{Control, tools::ToolOutput};
use crate::control::protocol::Params;
use crate::orca::{
    OrcaClient,
    quick_commands::{self, Launch},
};
use crate::spawn::catalog::Catalog;

pub fn definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "quick_commands", "title": "Orca Quick Commands",
            "description": "List saved Orca Quick Commands, optionally filtered by repo id, name or path (including global commands). Unsupported agents are listed with disabled_reason. Add or edit commands in Orca's terminal Quick Commands menu; Stronghold only reads them.",
            "inputSchema": {"type": "object", "properties": {"repo": {"type": "string"}}},
            "annotations": {"readOnlyHint": true, "idempotentHint": true}
        }),
        json!({
            "name": "run_quick_command", "title": "Run Orca Quick Command",
            "description": "Launch a saved command by id or exact label on an existing worktree. Confirm with {user} first unless the King is in auto mode. Shell commands execute in a NEW Orca terminal tab, even if the saved appendEnter is false; never in an agent's terminal. Agent prompts start a new Claude or Codex dwarf through spawn_session's path. After an interrupted call, list_agents before retrying. A repo-scoped command must match the worktree's repo. Prefer id for duplicate labels; id wins if both are supplied.",
            "inputSchema": {"type": "object", "properties": {
                "id": {"type": "string"}, "label": {"type": "string"},
                "worktree": {"type": "string", "description": "Worktree id, path, <repo>/<name> or name. Names match folder, branch, branch without owner/, then display name (exact then case-insensitive). A resolved repo prefix limits the search to that repo; the first matching tier must be unique."}
            }, "required": ["worktree"], "anyOf": [{"required": ["id"]}, {"required": ["label"]}]},
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "idempotentHint": false}
        }),
    ]
}

pub fn call(control: &mut dyn Control, name: &str, args: &Value) -> Option<ToolOutput> {
    if !matches!(name, "quick_commands" | "run_quick_command") {
        return None;
    }
    Some(
        call_inner(control, name, args).unwrap_or_else(|text| ToolOutput {
            text,
            structured: None,
            is_error: true,
        }),
    )
}

fn call_inner(control: &mut dyn Control, name: &str, args: &Value) -> Result<ToolOutput, String> {
    let p = Params::new(args);
    let param = |key| p.str(key).map_err(|e| e.message);
    let client = OrcaClient::new().without_sender_identity();
    if name == "quick_commands" {
        let repo = param("repo")?;
        let mut commands = quick_commands::load()?;
        if let Some(key) = repo {
            let catalog = Catalog::fetch(&client)?;
            let repo = catalog
                .find_repo(key)
                .ok_or_else(|| format!("No Orca repo {key:?}"))?;
            commands.retain(|c| c.applies_to(Some(&repo.id)));
        }
        let entries: Vec<_> = commands
            .iter()
            .map(|c| {
                let mut v = serde_json::to_value(c).expect("QuickCommand serializes");
                v["disabled_reason"] = json!(c.disabled_reason());
                v
            })
            .collect();
        let text = if entries.is_empty() {
            quick_commands::EMPTY_HINT.to_owned()
        } else {
            commands
                .iter()
                .map(|c| {
                    format!(
                        "{}: {}{}",
                        c.id,
                        c.label,
                        c.disabled_reason()
                            .map(|r| format!(" — {r}"))
                            .unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        return Ok(ToolOutput {
            text,
            structured: Some(
                json!({"commands": entries, "empty_hint": quick_commands::EMPTY_HINT}),
            ),
            is_error: false,
        });
    }
    let id = param("id")?;
    let label = param("label")?;
    if id.is_none() && label.is_none() {
        return Err("Give id or label".into());
    }
    let worktree = p.required_str("worktree").map_err(|e| e.message)?;
    let commands = quick_commands::load()?;
    let catalog = Catalog::fetch(&client)?;
    execute(
        control,
        &client,
        quick_commands::prepare(&commands, id, label, worktree, &catalog)?,
    )
}

fn execute(
    control: &mut dyn Control,
    client: &OrcaClient,
    launch: Launch,
) -> Result<ToolOutput, String> {
    let (text, result) = match launch {
        Launch::Terminal { args } => {
            let result = client.call_value(&args).map_err(|e| e.to_string())?;
            (
                "Opened Quick Command in a new Orca terminal tab.".to_owned(),
                result,
            )
        }
        Launch::Agent(args) => {
            let params = args.to_params();
            let mut result = control
                .call("spawn", params.clone())
                .map_err(|e| e.to_string())?;
            result["spawn_args"] = params;
            (super::tools::spawn_text(&args, &result), result)
        }
    };
    Ok(ToolOutput {
        text,
        structured: Some(result),
        is_error: false,
    })
}

/// Only agent-prompt launches participate in interrupted-spawn recovery.
pub(super) fn spawn_record(output: &ToolOutput) -> Option<(Value, Value)> {
    if output.is_error {
        return None;
    }
    let result = output.structured.as_ref()?;
    Some((result.get("spawn_args")?.clone(), result.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::CallError;
    use crate::spawn::{Agent, SpawnArgs};

    #[test]
    fn terminal_launch_creates_a_new_tab_without_control_sends() {
        use std::os::unix::fs::PermissionsExt;
        struct NoControl;
        impl Control for NoControl {
            fn call(&mut self, _: &str, _: Value) -> Result<Value, CallError> {
                panic!("shell launch must not send to an agent")
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("orca");
        let fixture = include_str!("../../tests/fixtures/orca/quick-command-created.json");
        std::fs::write(&exe, format!("#!/bin/sh\n[ \"$1\" = terminal ] && [ \"$2\" = create ] && [ \"$3\" = '--worktree=id:repo-a::/scratch/wt' ] && [ \"$4\" = '--command=echo hello' ] && [ \"$5\" = '--title=Hello' ] && [ \"$6\" = --json ] || exit 1\ncat <<'JSON'\n{fixture}\nJSON\n")).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let launch = Launch::Terminal {
            args: crate::orca::spawn::terminal_create_args(
                "repo-a::/scratch/wt",
                "echo hello",
                Some("Hello"),
            ),
        };
        let result = execute(&mut NoControl, &OrcaClient::with_binary(&exe), launch).unwrap();
        assert_eq!(
            result.structured.as_ref().unwrap()["terminal"]["handle"],
            "term_quick"
        );
        assert!(spawn_record(&result).is_none());
    }

    #[test]
    fn agent_uses_spawn_control_and_records_inner_arguments() {
        struct Fake {
            calls: Vec<(String, Value)>,
            verified: bool,
        }
        impl Control for Fake {
            fn call(&mut self, method: &str, params: Value) -> Result<Value, CallError> {
                self.calls.push((method.into(), params));
                Ok(
                    json!({"handle":"term_new", "worktree_path":"/scratch/wt", "verified":self.verified, "notes":["Prompt blocked by a modal"]}),
                )
            }
        }
        let mut fake = Fake {
            calls: vec![],
            verified: true,
        };
        let args = SpawnArgs {
            agent: Some(Agent::Codex),
            prompt: "Review this".into(),
            worktree: Some("id:r::/scratch/wt".into()),
            ..Default::default()
        };
        let output = execute(
            &mut fake,
            &OrcaClient::new(),
            Launch::Agent(Box::new(args.clone())),
        )
        .unwrap();
        assert_eq!(fake.calls, vec![("spawn".into(), args.to_params())]);
        let (params, result) = spawn_record(&output).unwrap();
        let interrupted =
            crate::spawn::interrupted::InterruptedSpawn::new("cancelled", 0, &params, &result);
        assert_eq!(interrupted.prompt, "Review this");
        assert_eq!(interrupted.mode, "worktree");
        assert_eq!(interrupted.handle.as_deref(), Some("term_new"));
        fake.verified = false;
        let unverified =
            execute(&mut fake, &OrcaClient::new(), Launch::Agent(Box::new(args))).unwrap();
        assert!(unverified.text.contains("term_new"));
        assert!(unverified.text.contains("Prompt blocked by a modal"));
        assert!(
            unverified
                .text
                .contains("Could not confirm the prompt started")
        );
        let shell = ToolOutput {
            structured: Some(json!({"terminal":{"handle":"shell"}})),
            ..output
        };
        assert!(spawn_record(&shell).is_none());
    }
}
