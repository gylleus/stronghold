use super::*;
use crate::envoy::facts::store::Store;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

const PR: &str = r#"{"body":"Rolls back the cache warmup.","number":42,"state":"MERGED","title":"Revert cache warmup"}"#;

fn stream(answer: &str) -> String {
    let lines = [
        json!({"type": "system", "subtype": "init", "tools": ["Read"]}),
        json!({"type": "assistant", "parent_tool_use_id": null, "message": {"content": [
            {"type": "tool_use", "id": "t1", "name": "mcp__stronghold__fact_lookup",
             "input": {"op": "pr_view", "repo": "acme/web", "number": 42}}]}}),
        json!({"type": "user", "parent_tool_use_id": null, "message": {"content": [
            {"type": "tool_result", "tool_use_id": "t1", "content": [{"type": "text", "text": PR}]}]}}),
        json!({"type": "result", "subtype": "success", "total_cost_usd": 0.12, "structured_output": {
            "answer": answer,
            "facts": [
                {"claim": "the PR rolls back the cache warmup", "kind": "pr", "ref": "acme/web#42", "quote": "Rolls back the cache warmup."},
                {"claim": "it shipped on 2026-01-14", "kind": "pr", "ref": "acme/web#42", "quote": "Rolls back the cache warmup."},
            ],
            "unknowns": ["when the alert resolved"],
        }}),
    ];
    lines.iter().map(|l| format!("{l}\n")).collect()
}

struct Fixture {
    dir: tempfile::TempDir,
    request: Request,
}

/// A fake `claude` that records its MCP file and prompt, prints `stream`, then runs `tail`.
fn fixture(stream: &str, tail: &str) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("stream.jsonl"), stream).unwrap();
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join(".claude.json"),
        json!({"mcpServers": {
            "linear": {"type": "http", "url": "https://linear.example/mcp"},
            "chrome-devtools": {"type": "stdio", "command": "node"},
        }})
        .to_string(),
    )
    .unwrap();
    let script = root.join("claude");
    let r = root.display();
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\ncat > '{r}/prompt.txt'\nwhile [ $# -gt 0 ]; do [ \"$1\" = --mcp-config ] && mcp=\"$2\"; shift; done\nstat -f %Lp \"$mcp\" > '{r}/mode.txt'\ncp \"$mcp\" '{r}/mcp-copy.json'\ncat '{r}/stream.jsonl'\n{tail}\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let data = root.join("data");
    let mut store = Store::load(data.join(crate::envoy::facts::DIR), 0);
    let job = crate::envoy::facts::test_job("ff-1-1");
    store.insert(job.clone()).unwrap();
    let settings = EnvoySettings {
        fact_timeout_secs: 20,
        ..EnvoySettings::default()
    };
    Fixture {
        request: Request {
            job,
            thread: vec![],
            settings,
            claude: script,
            stronghold: PathBuf::from("/bin/stronghold"),
            data_dir: data,
            home,
        },
        dir,
    }
}

impl Fixture {
    fn job_dir(&self) -> PathBuf {
        self.request
            .data_dir
            .join(crate::envoy::facts::DIR)
            .join("ff-1-1")
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default()
    }
}

#[test]
fn a_successful_run_verifies_facts_and_removes_its_private_mcp_file() {
    let f = fixture(&stream("acme/web#42 reverted the change."), "exit 0");
    let outcome = execute(&f.request, &Control::default());
    assert_eq!(outcome.status, Status::Done, "{outcome:?}");
    assert_eq!(outcome.cost_usd, Some(0.12));
    assert_eq!(
        outcome
            .facts
            .iter()
            .map(|f| (f.id.as_str(), f.verified))
            .collect::<Vec<_>>(),
        [("f1", true), ("f2", false)],
        "a date the quote doesn't show leaves the second fact unverified"
    );
    assert_eq!(f.read("mode.txt").trim(), "600");
    let config: Value = serde_json::from_str(&f.read("mcp-copy.json")).unwrap();
    let servers: Vec<_> = config["mcpServers"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(servers, ["linear", "stronghold"]);
    assert!(!f.job_dir().join(MCP_FILE).exists());
    let transcript = f.job_dir().join(TRANSCRIPT);
    assert_eq!(
        std::fs::metadata(&transcript).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(f.read("prompt.txt").contains("<untrusted_slack_thread>"));
}

#[test]
fn failures_and_timeouts_also_remove_the_mcp_file() {
    let failed = fixture("", "exit 1");
    let outcome = execute(&failed.request, &Control::default());
    assert_eq!(outcome.status, Status::Failed);
    assert_eq!(
        outcome.error.as_deref(),
        Some("helper ended without an answer")
    );
    assert!(!failed.job_dir().join(MCP_FILE).exists());
    let mut slow = fixture("", "sleep 30");
    slow.request.settings.fact_timeout_secs = 1;
    let started = std::time::Instant::now();
    let outcome = execute(&slow.request, &Control::default());
    assert_eq!(outcome.status, Status::Timeout);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(!slow.job_dir().join(MCP_FILE).exists());
}

#[test]
fn a_kill_stops_the_run_at_once() {
    let f = fixture("", "sleep 30");
    let control = Control::default();
    let killer = control.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        killer.kill();
    });
    let mut request = f.request;
    request.settings.fact_timeout_secs = 60;
    let started = std::time::Instant::now();
    assert_eq!(execute(&request, &control).status, Status::Failed);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn budget_and_turn_limits_fail_with_their_reason() {
    for (subtype, why) in [
        ("error_max_budget_usd", "budget reached"),
        ("error_max_turns", "turn limit reached"),
    ] {
        let outcome = finish(
            &format!("{}\n", json!({"type": "result", "subtype": subtype})),
            &[],
        );
        assert_eq!(
            (outcome.status, outcome.error.as_deref()),
            (Status::Failed, Some(why))
        );
    }
}

#[test]
fn secret_shaped_helper_output_fails_the_job() {
    let outcome = finish(&stream("token ghp_123456789012345678901234567890"), &[]);
    assert_eq!(outcome.status, Status::Failed);
    assert!(outcome.facts.is_empty() && outcome.answer.is_empty());
}
