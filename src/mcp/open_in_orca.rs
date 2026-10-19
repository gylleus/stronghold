//! Opens review material without requiring a dashboard mutation.

use serde_json::{Value, json};

use super::backend::Control;
use super::tools::ToolOutput;
use crate::actions::{Action, ActionExecutor, OrcaExecutor};
use crate::orca::review::{OpenRequest, OpenWhat, validate_url};
use crate::review::PrRef;

pub fn definition() -> Value {
    json!({
        "name": "open_in_orca",
        "description": "Open a dwarf’s uncommitted changes, PR changed-files page, or HTTP(S) link in its Orca worktree and focus its terminal. Diff uses git status, so committed-only work has no files. PR uses an explicit url or the terminal worktree’s linked PR; missing or ambiguous worktree associations fail. Runs Orca directly after resolving id through the read-only agent API.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "Agent node id, terminal handle or unique label" },
                "what": { "type": "string", "enum": ["diff", "pr", "url"] },
                "url": { "type": "string", "description": "Required for url, optional GitHub PR URL for pr" }
            },
            "required": ["id", "what"]
        },
        "annotations": { "title": "Review in Orca", "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true }
    })
}

fn parse(args: &Value) -> Result<(&str, OpenRequest), String> {
    let p = crate::control::protocol::Params::new(args);
    let id = p.required_str("id").map_err(|e| e.to_string())?;
    let what = p.required_str("what").map_err(|e| e.to_string())?;
    let url = p.str("url").map_err(|e| e.to_string())?;
    let mut pr = None;
    let what = match what {
        "diff" if url.is_none() => OpenWhat::Diff,
        "diff" => return Err("url is only supported for pr or url".into()),
        "pr" => {
            if let Some(url) = url {
                pr = Some(
                    PrRef::parse(&validate_url(url)?)
                        .ok_or("url must identify a GitHub pull request")?,
                );
            }
            OpenWhat::Pr
        }
        "url" => OpenWhat::Url(validate_url(url.ok_or("url is required")?)?),
        _ => return Err("what must be diff, pr or url".into()),
    };
    Ok((id, OpenRequest { what, pr }))
}

pub fn call(control: &mut dyn Control, name: &str, args: &Value) -> Option<ToolOutput> {
    (name == "open_in_orca").then(|| run(control, args, &OrcaExecutor::default()))
}

fn run(control: &mut dyn Control, args: &Value, executor: &impl ActionExecutor) -> ToolOutput {
    let result = (|| {
        let (id, request) = parse(args)?;
        let params = json!({ "id": id, "screen": false });
        let value = match control.call("agent", params.clone()) {
            Err(super::backend::CallError::NotRunning) => control.fallback()?.call("agent", params),
            result => result,
        }
        .map_err(|e| e.to_string())?;
        let agent = &value["agent"];
        if agent["kind"] == "subagent" || agent["live"] != true {
            return Err("Select a live dwarf with its own terminal".into());
        }
        let handle = agent["terminal_handle"]
            .as_str()
            .ok_or("Agent has no terminal")?;
        let note = executor
            .execute_noted(&Action::Review {
                handle: handle.into(),
                request,
            })?
            .unwrap_or_else(|| "Opened in Orca".into());
        Ok((note, handle.to_owned()))
    })();
    match result {
        Ok((text, handle)) => ToolOutput {
            structured: Some(json!({ "handle": handle, "message": text })),
            text,
            is_error: false,
        },
        Err(text) => ToolOutput {
            text,
            structured: None,
            is_error: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::backend::CallError;
    use std::sync::Mutex;

    #[test]
    fn validates_before_resolving_or_opening() {
        for args in [
            json!({"id":"x","what":"bogus"}),
            json!({"id":"x","what":"url"}),
            json!({"id":"x","what":"url","url":"file:///etc/passwd"}),
            json!({"id":"x","what":"pr","url":"https://example.com"}),
            json!({"id":"x","what":"diff","url":"https://example.com"}),
        ] {
            assert!(parse(&args).is_err(), "{args}");
        }
        assert_eq!(
            parse(&json!({"id":"x","what":"pr","url":"https://github.com/o/r/pull/4/files"}))
                .unwrap()
                .1
                .pr
                .unwrap()
                .number,
            4
        );
    }

    struct FakeControl;
    impl Control for FakeControl {
        fn call(&mut self, method: &str, params: Value) -> Result<Value, CallError> {
            assert_eq!(method, "agent");
            assert_eq!(params, json!({"id":"dwarf", "screen":false}));
            Ok(json!({"agent":{"kind":"worker", "live":true, "terminal_handle":"term_1"}}))
        }
    }
    #[derive(Default)]
    struct Executor(Mutex<Vec<Action>>);
    impl ActionExecutor for Executor {
        fn execute(&self, action: &Action) -> Result<(), String> {
            self.0.lock().unwrap().push(action.clone());
            Ok(())
        }
    }
    #[test]
    fn resolves_id_and_dispatches_shared_action() {
        let executor = Executor::default();
        let out = run(
            &mut FakeControl,
            &json!({"id":"dwarf","what":"diff"}),
            &executor,
        );
        assert!(!out.is_error, "{}", out.text);
        assert_eq!(
            *executor.0.lock().unwrap(),
            vec![Action::Review {
                handle: "term_1".into(),
                request: OpenRequest {
                    what: OpenWhat::Diff,
                    pr: None
                }
            }]
        );
    }
}
