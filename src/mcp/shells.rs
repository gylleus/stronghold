//! Fresh process-verified shell inventory, independent of agent nodes.
use crate::mcp::tools::ToolOutput;
use crate::shells::{ShellIo, close};
use serde_json::{Value, json};

pub fn definition() -> Value {
    json!({"name":"clean_shells", "description":"List and close bare Orca shell panes in its worktrees. dry_run defaults true. Closing requires explicit handles from the dry run. Every pane is rechecked immediately: local foreground interactive shell, no child/background/stopped jobs, same PTY incarnation, and never parked or setup. Unknown process/parking state fails closed. Never closes sibling panes or worktrees.",
        "inputSchema":{"type":"object","properties":{"dry_run":{"type":"boolean","default":true},"handles":{"type":"array","items":{"type":"string"}}},"additionalProperties":false},
        "annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":false}})
}

pub fn inventory() -> Result<Value, String> {
    let shells = crate::orca::OrcaClient::new()
        .without_sender_identity()
        .scan()?;
    Ok(json!({"count":shells.len(),"shells":shells}))
}

pub fn call(name: &str, args: &Value) -> Option<ToolOutput> {
    (name == "clean_shells").then(|| {
        run(
            args,
            &mut crate::orca::OrcaClient::new().without_sender_identity(),
        )
        .unwrap_or_else(|text| ToolOutput {
            text,
            structured: None,
            is_error: true,
        })
    })
}

fn run(args: &Value, io: &mut dyn ShellIo) -> Result<ToolOutput, String> {
    let p = crate::control::protocol::Params::new(args);
    let dry = p.bool("dry_run").map_err(|e| e.message)?.unwrap_or(true);
    let handles = p
        .strings("handles")
        .map_err(|e| e.message)?
        .unwrap_or_default();
    if !dry && handles.is_empty() {
        return Err("dry_run=false requires explicit handles from a dry run".into());
    }
    let mut shells = io.scan()?;
    if !handles.is_empty() {
        shells.retain(|s| handles.contains(&s.handle));
    }
    if dry {
        let mut lines = vec![format!(
            "DRY RUN: {} bare shell panes; nothing closed.",
            shells.len()
        )];
        for s in &shells {
            lines.push(format!(
                "- {} | {} | shell PID {} | {}",
                s.handle, s.worktree, s.shell_pid, s.tty
            ));
        }
        return Ok(ToolOutput {
            text: lines.join("\n"),
            structured: Some(json!({"dry_run":true,"count":shells.len(),"shells":shells})),
            is_error: false,
        });
    }
    let missing: Vec<_> = handles
        .iter()
        .filter(|h| !shells.iter().any(|s| &s.handle == *h))
        .collect();
    let outcomes = close(io, &shells);
    let result = json!({"dry_run":false,"outcomes":outcomes,"kept":missing});
    Ok(ToolOutput {
        text: serde_json::to_string_pretty(&result).unwrap(),
        structured: Some(result),
        is_error: !missing.is_empty() || outcomes.iter().any(|o| !o.closed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake {
        scans: usize,
        closes: usize,
    }
    impl ShellIo for Fake {
        fn scan(&mut self) -> Result<Vec<crate::shells::Shell>, String> {
            self.scans += 1;
            Ok(vec![])
        }
        fn close_pane(&mut self, _: &str) -> Result<(), String> {
            self.closes += 1;
            Ok(())
        }
    }
    #[test]
    fn defaults_to_dry_run_and_requires_an_explicit_selection() {
        let mut io = Fake {
            scans: 0,
            closes: 0,
        };
        assert!(
            run(&json!({}), &mut io)
                .unwrap()
                .text
                .starts_with("DRY RUN")
        );
        assert!(run(&json!({"dry_run":false}), &mut io).is_err());
        assert!(run(&json!({"dry_run":"false"}), &mut io).is_err());
        assert_eq!(io.closes, 0);
    }
}
