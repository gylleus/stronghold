//! Burial, reburial, restore and retention in temp dirs, with synthetic transcripts.

use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::claude::sessions::encode_project_dir;

pub(super) const WT: &str = "/Users/test/orca/workspaces/app/feature-x";
pub(super) const PANE: &str = "tab-1:leaf-1";
pub(super) const OLD: &str = "aaaaaaaa-0000-4000-8000-000000000001";
pub(super) const NEW: &str = "bbbbbbbb-0000-4000-8000-000000000002";
/// 2026-11-10 12:00 UTC.
pub(super) const DIED: i64 = 1_794_312_000_000;
pub(super) const DAY: i64 = 24 * 60 * 60 * 1000;
pub(super) const TOKEN: &str = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";

pub(crate) struct Fixture {
    _tmp: TempDir,
    pub(crate) graveyard: Graveyard,
    pub(crate) sources: Sources,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let sources = Sources {
            claude_projects: base.join("claude/projects"),
            codex_sessions: base.join("codex/sessions"),
            data_dir: base.join("data"),
        };
        fs::create_dir_all(&sources.data_dir).unwrap();
        let graveyard = Graveyard::open_with_home(base.join("graveyard"), None).unwrap();
        Self {
            _tmp: tmp,
            graveyard,
            sources,
        }
    }

    fn plan(&self, cert: &DeathCertificate) -> Burial {
        let finding = capture::find(cert, &self.sources);
        self.graveyard.resolve(cert, finding).unwrap()
    }

    pub(super) fn transcript(
        &self,
        cwd: &str,
        id: &str,
        records: &[Value],
        mtime_ms: i64,
    ) -> PathBuf {
        let dir = self
            .sources
            .claude_projects
            .join(encode_project_dir(Path::new(cwd)));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{id}.jsonl"));
        write_lines(&path, records, mtime_ms);
        path
    }

    pub(super) fn map(&self, lines: &[(&str, &str, &str, i64)]) {
        let mut f = File::options()
            .create(true)
            .append(true)
            .open(self.sources.data_dir.join("session-map.jsonl"))
            .unwrap();
        for (pane, id, source, at) in lines {
            let line = json!({"paneKey": pane, "tabId": "tab-1", "worktreeId": "wt-1",
                "sessionId": id, "transcriptPath": "", "cwd": WT, "source": source, "at": at});
            writeln!(f, "{line}").unwrap();
        }
    }

    pub(super) fn rollout(&self, day: &str, id: &str, lines: &[Value], mtime_ms: i64) -> PathBuf {
        let dir = self.sources.codex_sessions.join(day);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("rollout-2026-11-10T09-00-00-{id}.jsonl"));
        write_lines(&path, lines, mtime_ms);
        path
    }
}

/// A fake CLI at `dir/name` running `body` under `sh`.
pub(super) fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

pub(super) fn write_lines(path: &Path, records: &[Value], mtime_ms: i64) {
    let mut f = File::create(path).unwrap();
    for r in records {
        writeln!(f, "{r}").unwrap();
    }
    f.set_modified(UNIX_EPOCH + Duration::from_millis(mtime_ms as u64))
        .unwrap();
}

pub(super) fn record(kind: &str, ts: &str, entrypoint: &str, message: Value) -> Value {
    json!({"type": kind, "timestamp": ts, "cwd": WT, "entrypoint": entrypoint,
        "version": "9.9.9", "sessionId": "x", "message": message})
}
pub(super) fn user(ts: &str, text: &str) -> Value {
    record("user", ts, "cli", json!({"role": "user", "content": text}))
}
pub(super) fn said(ts: &str, text: &str) -> Value {
    record(
        "assistant",
        ts,
        "cli",
        json!({"role": "assistant", "model": "test-model",
            "content": [{"type": "text", "text": text}]}),
    )
}
pub(super) fn tool(ts: &str, name: &str, input: Value) -> Value {
    record(
        "assistant",
        ts,
        "cli",
        json!({"role": "assistant", "content": [{"type": "tool_use", "name": name, "input": input}]}),
    )
}

pub(super) fn cert(agent: Agent) -> DeathCertificate {
    DeathCertificate {
        node_id: "term:t1".into(),
        handle: Some("t1".into()),
        label: "feature-x".into(),
        name: None,
        kind: None,
        agent,
        repo: Some("app".into()),
        worktree: Some(WT.into()),
        orca_worktree_id: Some("wt-1".into()),
        branch: Some("test/feature-x".into()),
        head: Some("abc1234".into()),
        run_id: None,
        task_id: None,
        dispatch_id: None,
        pane_key: Some(PANE.into()),
        session_ids: Vec::new(),
        cause: Cause::Closed,
        finish: None,
        last_status: None,
        archive: None,
        previous_ghost: None,
        note: None,
        died_at_ms: DIED,
    }
}

/// An older session ended by `/clear` and the newest one with subagent and tool-result files.
pub(super) fn two_claude_sessions(fx: &Fixture) {
    fx.transcript(
        WT,
        OLD,
        &[
            json!({"type": "mode", "sessionId": OLD}),
            user(
                "2026-11-09T08:00:00Z",
                "You are Sir Testwell, a dwarf in the clan.\nFix the login bug.",
            ),
            said("2026-11-09T08:05:00Z", "Looking."),
        ],
        DIED - 2 * DAY,
    );
    fx.transcript(
        WT,
        NEW,
        &[
            user(
                "2026-11-09T09:00:00Z",
                "<command-name>/clear</command-name>",
            ),
            user("2026-11-09T09:00:01Z", "Carry on with the login bug."),
            tool(
                "2026-11-09T09:10:00Z",
                "Bash",
                json!({"command": "bd update app-k3 --claim && gh pr view"}),
            ),
            tool(
                "2026-11-09T09:20:00Z",
                "mcp__ledger__write_note",
                json!({"title": "Login tokens expire early", "directory": "app"}),
            ),
            said(
                "2026-11-10T10:00:00Z",
                &format!("Opened https://github.com/acme/app/pull/42. Used {TOKEN} once."),
            ),
        ],
        DIED - DAY,
    );
    let dir = fx
        .sources
        .claude_projects
        .join(encode_project_dir(Path::new(WT)))
        .join(NEW);
    fs::create_dir_all(dir.join("subagents")).unwrap();
    fs::create_dir_all(dir.join("tool-results")).unwrap();
    fs::write(dir.join("subagents/agent-1.jsonl"), "{\"type\":\"user\"}\n").unwrap();
    fs::write(dir.join("tool-results/out.txt"), "x".repeat(5000)).unwrap();
    fx.map(&[
        (PANE, OLD, "startup", 1000),
        (PANE, NEW, "clear", 2000),
        (PANE, NEW, "resume", 3000),
        (
            "tab-9:leaf-9",
            "cccccccc-0000-4000-8000-000000000009",
            "startup",
            1500,
        ),
    ]);
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Every file under `dir`, relative path to bytes.
pub(super) fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for path in capture_files(dir) {
        out.push((
            path.strip_prefix(dir).unwrap().to_path_buf(),
            fs::read(&path).unwrap(),
        ));
    }
    out.sort();
    out
}
fn capture_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(capture_files(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn claude_soul_round_trips_through_restore() {
    let fx = Fixture::new();
    two_claude_sessions(&fx);
    let ghost = fx
        .graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();
    assert_eq!(ghost.ghost_id, format!("claude:{NEW}"));
    assert!(!ghost.reburied);
    let rel = ghost.dir.strip_prefix(fx.graveyard.root()).unwrap();
    assert!(rel.starts_with("2026/11"), "{rel:?}");
    assert!(
        rel.to_string_lossy().ends_with("-sir-testwell-bbbbbbbb"),
        "{rel:?}"
    );

    let stored = fx.graveyard.get(&ghost.ghost_id).unwrap().unwrap();
    let m = &stored.manifest;
    let roles: Vec<_> = m.sessions.iter().map(|s| (s.id.as_str(), s.role)).collect();
    assert_eq!(roles, [(NEW, Role::Main), (OLD, Role::Cleared)]);
    assert_eq!(m.sessions[0].companions.len(), 2);
    assert_eq!(m.name.as_deref(), Some("Sir Testwell"));
    assert_eq!(m.model.as_deref(), Some("test-model"));
    assert!(m.soul_kept && m.soul_bytes > 0);
    let encoded = encode_project_dir(Path::new(WT));
    assert_eq!(
        m.sessions[0].file.ghost_path,
        format!("soul/claude/{encoded}/{NEW}.jsonl.gz")
    );

    // Private on disk, and kept out of Spotlight.
    let root = fx.graveyard.root();
    assert_eq!(mode(root), 0o700);
    assert!(root.join(store::NEVER_INDEX).exists());
    assert_eq!(mode(&ghost.dir.join("manifest.json")), 0o600);
    assert_eq!(mode(&ghost.dir.join(&m.sessions[0].file.ghost_path)), 0o600);
    assert_eq!(
        fs::read_to_string(ghost.dir.join("stronghold/session-map.jsonl"))
            .unwrap()
            .lines()
            .count(),
        3
    );

    // Restore into an emptied projects root gives back identical bytes.
    let before = snapshot(&fx.sources.claude_projects);
    assert_eq!(before.len(), 4);
    fs::remove_dir_all(&fx.sources.claude_projects).unwrap();
    let restored = fx
        .graveyard
        .restore_soul(&ghost.ghost_id, &fx.sources)
        .unwrap();
    assert_eq!(restored.len(), 4);
    assert!(restored.iter().all(|r| r.outcome == Restore::Restored));
    assert_eq!(snapshot(&fx.sources.claude_projects), before);

    let again = fx
        .graveyard
        .restore_soul(&ghost.ghost_id, &fx.sources)
        .unwrap();
    assert!(again.iter().all(|r| r.outcome == Restore::AlreadyPresent));

    let live = fx
        .sources
        .claude_projects
        .join(&encoded)
        .join(format!("{OLD}.jsonl"));
    fs::write(&live, "moved on\n").unwrap();
    let conflict = fx
        .graveyard
        .restore_soul(&ghost.ghost_id, &fx.sources)
        .unwrap();
    let outcome = conflict.iter().find(|r| r.path == live).unwrap().outcome;
    assert_eq!(outcome, Restore::Conflict);
    assert_eq!(fs::read_to_string(&live).unwrap(), "moved on\n");
}

#[test]
fn epitaph_holds_the_facts_and_no_secrets() {
    let fx = Fixture::new();
    two_claude_sessions(&fx);
    let summaries = fx.sources.data_dir.join("status-summaries");
    fs::create_dir_all(&summaries).unwrap();
    fs::write(
        summaries.join("t1.json"),
        json!({"explicit": {"text": "Waiting on review", "updated_at_ms": 5, "source": "agent"},
            "automatic": {"text": "older", "updated_at_ms": 1, "source": "model"},
            "attempted_at_ms": 0, "fingerprint": ""})
        .to_string(),
    )
    .unwrap();
    let origin = crate::review::mark::Origin {
        terminal_handle: Some("t1".into()),
        ..Default::default()
    };
    let reports: Vec<_> = (1..=4)
        .map(|n| {
            crate::agent_reports::Report::new(
                &json!({"kind": "done", "summary": format!("Report {n}")}),
                origin.clone(),
                DIED - 10_000 + n,
            )
            .unwrap()
        })
        .collect();
    fs::write(
        fx.sources.data_dir.join(crate::agent_reports::FILE),
        serde_json::to_vec(&reports).unwrap(),
    )
    .unwrap();
    let mut c = cert(Agent::Claude);
    c.cause = Cause::Finished;
    c.finish = Some(FinishInfo {
        outcome: Some(crate::finish::FinishOutcome::Done),
        summary: format!("Fixed the login bug, rotated {TOKEN}"),
        pr_url: Some("https://github.com/acme/app/pull/42".into()),
    });
    let ghost = fx.graveyard.bury(&c, &fx.sources).unwrap();
    let text = fx.graveyard.get(&ghost.ghost_id).unwrap().unwrap().epitaph;

    for needle in [
        "# Sir Testwell",
        "**feature-x** · app · `test/feature-x` at `abc1234`",
        "Died: ",
        "(finished)",
        "## Kickoff",
        "> You are Sir Testwell, a dwarf in the clan.",
        "> Fix the login bug.",
        "Finished: Fixed the login bug, rotated ghp_ab***",
        "Last status: Waiting on review",
        "done: Report 2",
        "done: Report 4",
        "PRs: https://github.com/acme/app/pull/42",
        "Beads: app-k3",
        "Ledger notes: Login tokens expire early",
        "## Last words",
        "Used ghp_ab*** once.",
        &format!("cd {WT}\nclaude --resume {NEW} --fork-session"),
    ] {
        assert!(text.contains(needle), "missing {needle:?} in\n{text}");
    }
    assert!(!text.contains("Report 1"), "only the last three reports");
    assert!(!text.contains(TOKEN));
    let index = fs::read_to_string(fx.graveyard.root().join(store::INDEX_FILE)).unwrap();
    assert!(!index.contains(TOKEN));
    assert!(ghost.dir.join("stronghold/reports.json").exists());
    assert!(ghost.dir.join("stronghold/status-summary.json").exists());
    let m = fx.graveyard.get(&ghost.ghost_id).unwrap().unwrap().manifest;
    assert_eq!(epitaph::render(&m), text);
}

#[test]
fn sdk_helpers_are_left_out_of_the_worktree_fallback() {
    let fx = Fixture::new();
    fx.transcript(
        WT,
        OLD,
        &[user("2026-11-09T08:00:00Z", "Build the thing.")],
        DIED - DAY,
    );
    fx.transcript(
        WT,
        NEW,
        &[record(
            "user",
            "2026-11-10T08:00:00Z",
            "sdk-cli",
            json!({"role": "user", "content": "Name this branch"}),
        )],
        DIED,
    );
    let mut c = cert(Agent::Claude);
    c.pane_key = None;
    let burial = fx.plan(&c);
    let ids: Vec<_> = burial
        .found
        .iter()
        .map(|f| (f.id.as_str(), f.role))
        .collect();
    assert_eq!(ids, [(OLD, Role::Main)]);
}

pub(super) fn codex_meta(id: &str, forked_from: Option<&str>) -> Value {
    let mut payload = json!({"id": id, "session_id": id, "cwd": WT, "source": "cli",
        "cli_version": "0.0.1", "base_instructions": {"text": "x"}});
    if let Some(parent) = forked_from {
        payload["forked_from_id"] = json!(parent);
    }
    json!({"timestamp": "2026-11-10T09:00:00Z", "type": "session_meta", "payload": payload})
}
pub(super) fn codex_item(ts: &str, item: Value) -> Value {
    json!({"timestamp": ts, "type": "event_msg", "payload": {"type": "item_completed", "item": item}})
}

#[test]
fn codex_fork_brings_its_parent_to_its_exact_path() {
    let fx = Fixture::new();
    let parent = "01a1c000-0000-7000-8000-00000000000a";
    let child = "01a1c111-0000-7000-8000-00000000000b";
    let parent_path = fx.rollout(
        "2026/11/08",
        parent,
        &[
            codex_meta(parent, None),
            codex_item(
                "2026-11-08T09:00:01Z",
                json!({"type": "UserMessage", "content": [{"type": "text", "text": "Port the parser."}]}),
            ),
        ],
        DIED - 2 * DAY,
    );
    let child_path = fx.rollout(
        "2026/11/10",
        child,
        &[
            codex_meta(child, Some(parent)),
            json!({"timestamp": "2026-11-10T09:00:00Z", "type": "turn_context",
                "payload": {"model": "test-codex", "effort": "high"}}),
            codex_item(
                "2026-11-10T09:00:01Z",
                json!({"type": "UserMessage", "content": [{"type": "text", "text": "Finish the port."}]}),
            ),
            codex_item(
                "2026-11-10T09:30:00Z",
                json!({"type": "CommandExecution",
                    "command": ["/bin/zsh", "-lc", "bd close app-p1 --reason done"]}),
            ),
            codex_item(
                "2026-11-10T09:40:00Z",
                json!({"type": "McpToolCall", "server": "ledger", "tool": "write_note",
                    "arguments": {"title": "Parser quirks"}}),
            ),
            codex_item(
                "2026-11-10T10:00:00Z",
                json!({"type": "AgentMessage", "content": [{"type": "Text", "text": "Port done."}]}),
            ),
        ],
        DIED - DAY,
    );
    let mut c = cert(Agent::Codex);
    c.session_ids = vec![child.into()];
    let ghost = fx.graveyard.bury(&c, &fx.sources).unwrap();
    assert_eq!(ghost.ghost_id, format!("codex:{child}"));
    let stored = fx.graveyard.get(&ghost.ghost_id).unwrap().unwrap();
    let m = &stored.manifest;
    let sessions: Vec<_> = m
        .sessions
        .iter()
        .map(|s| (s.id.as_str(), s.role, s.file.original_path.clone()))
        .collect();
    assert_eq!(
        sessions,
        [
            (child, Role::Main, child_path.clone()),
            (parent, Role::Lineage, parent_path.clone()),
        ]
    );
    assert_eq!(m.sessions[0].forked_from.as_deref(), Some(parent));
    assert_eq!(
        m.sessions[0].file.ghost_path,
        format!("soul/codex/sessions/2026/11/10/rollout-2026-11-10T09-00-00-{child}.jsonl.gz")
    );
    assert_eq!(m.kickoff.as_deref(), Some("Finish the port."));
    assert_eq!(m.last_words.as_deref(), Some("Port done."));
    assert_eq!(m.links.beads, ["app-p1"]);
    assert_eq!(m.links.ledger_notes, ["Parser quirks"]);
    assert_eq!(m.model.as_deref(), Some("test-codex"));
    assert!(stored.epitaph.contains(&format!("codex fork {child}")));
    assert_eq!(fx.graveyard.list().unwrap()[0].sessions, [child]);

    let before = snapshot(&fx.sources.codex_sessions);
    fs::remove_dir_all(&fx.sources.codex_sessions).unwrap();
    let restored = fx
        .graveyard
        .restore_soul(&ghost.ghost_id, &fx.sources)
        .unwrap();
    assert_eq!(restored[0].path, parent_path, "lineage goes back first");
    assert_eq!(snapshot(&fx.sources.codex_sessions), before);
}

#[test]
fn a_risen_codex_fork_is_a_new_ghost() {
    let fx = Fixture::new();
    let original = "01a1c222-0000-7000-8000-00000000000c";
    let risen = "01a1c333-0000-7000-8000-00000000000d";
    fx.rollout(
        "2026/11/08",
        original,
        &[codex_meta(original, None)],
        DIED - 2 * DAY,
    );
    let mut c = cert(Agent::Codex);
    c.session_ids = vec![original.into()];
    fx.graveyard.bury(&c, &fx.sources).unwrap();

    fx.rollout(
        "2026/11/10",
        risen,
        &[codex_meta(risen, Some(original))],
        DIED,
    );
    // The cwd fallback finds both; the original is the fork's lineage.
    let mut c = cert(Agent::Codex);
    c.node_id = "term:t2".into();
    c.previous_ghost = Some(format!("codex:{original}"));
    let ghost = fx.graveyard.bury(&c, &fx.sources).unwrap();
    assert_eq!(ghost.ghost_id, format!("codex:{risen}"));
    assert_eq!(fx.graveyard.list().unwrap().len(), 2);
}

#[test]
fn burying_again_updates_the_same_ghost() {
    let fx = Fixture::new();
    fx.transcript(
        WT,
        OLD,
        &[user("2026-11-09T08:00:00Z", "Start.")],
        DIED - DAY,
    );
    fx.map(&[(PANE, OLD, "startup", 1000)]);
    let first = fx
        .graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();
    let buried_at = fx
        .graveyard
        .get(&first.ghost_id)
        .unwrap()
        .unwrap()
        .manifest
        .buried_at_ms;

    // The dwarf ran `/clear` and went on; then its worktree was removed.
    fx.transcript(WT, NEW, &[user("2026-11-10T08:00:00Z", "Again.")], DIED);
    fx.map(&[(PANE, NEW, "clear", 2000)]);
    let mut c = cert(Agent::Claude);
    c.cause = Cause::WorktreeRemoved;
    c.archive = Some("/archive/feature-x".into());
    c.died_at_ms = DIED + 1000;
    let second = fx.graveyard.bury(&c, &fx.sources).unwrap();

    assert_eq!(second.ghost_id, first.ghost_id);
    assert_eq!(second.dir, first.dir);
    assert!(second.reburied);
    let list = fx.graveyard.list().unwrap();
    assert_eq!(list.len(), 1);
    // The cleanup adds its archive; the dwarf still died when it was closed.
    assert_eq!(list[0].cause, Cause::Closed);
    let m = fx.graveyard.get(&first.ghost_id).unwrap().unwrap().manifest;
    assert_eq!(m.buried_at_ms, buried_at);
    assert_eq!(m.reburied_at_ms.len(), 1);
    assert_eq!(m.worktree.archive.as_deref(), Some("/archive/feature-x"));
    let roles: Vec<_> = m.sessions.iter().map(|s| (s.id.as_str(), s.role)).collect();
    assert_eq!(roles, [(NEW, Role::Main), (OLD, Role::Cleared)]);
    assert_eq!(m.kickoff.as_deref(), Some("Start."));

    // Claude swept the first transcript; the kickoff stays the dwarf's first one.
    let encoded = encode_project_dir(Path::new(WT));
    fs::remove_file(
        fx.sources
            .claude_projects
            .join(encoded)
            .join(format!("{OLD}.jsonl")),
    )
    .unwrap();
    c.cause = Cause::Aging;
    fx.graveyard.bury(&c, &fx.sources).unwrap();
    let m = fx.graveyard.get(&first.ghost_id).unwrap().unwrap().manifest;
    assert_eq!(m.kickoff.as_deref(), Some("Start."));
    assert_eq!(m.sessions.len(), 2, "the swept session's copy stays");
}

#[test]
fn a_dwarf_without_a_session_still_gets_a_ghost() {
    let fx = Fixture::new();
    let mut c = cert(Agent::Claude);
    c.node_id = "term:t9".into();
    let ghost = fx.graveyard.bury(&c, &fx.sources).unwrap();
    assert_eq!(ghost.ghost_id, format!("node:term:t9:{DIED}"));
    let stored = fx.graveyard.get(&ghost.ghost_id).unwrap().unwrap();
    assert!(stored.manifest.sessions.is_empty());
    assert!(!stored.manifest.soul_kept);
    assert!(!ghost.dir.join("soul").exists());
    assert!(stored.epitaph.contains("only come back by séance"));

    c.died_at_ms += DAY;
    c.cause = Cause::WorktreeRemoved;
    let again = fx.graveyard.bury(&c, &fx.sources).unwrap();
    assert_eq!(again.ghost_id, ghost.ghost_id);
    assert_eq!(fx.graveyard.list().unwrap().len(), 1);

    // Once a session turns up, the dwarf gets its own `<agent>:<main>` ghost.
    fx.transcript(WT, OLD, &[user("2026-11-09T08:00:00Z", "Found.")], DIED);
    let found = fx.graveyard.bury(&c, &fx.sources).unwrap();
    assert_eq!(found.ghost_id, format!("claude:{OLD}"));
}

#[test]
fn forgotten_ghosts_stay_forgotten_unless_buried_by_hand() {
    let fx = Fixture::new();
    fx.transcript(
        WT,
        OLD,
        &[user("2026-11-09T08:00:00Z", "Start.")],
        DIED - DAY,
    );
    fx.map(&[(PANE, OLD, "startup", 1000)]);
    let ghost = fx
        .graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();
    fx.graveyard.forget(&ghost.ghost_id, false).unwrap();
    assert!(fx.graveyard.list().unwrap().is_empty());
    assert!(!ghost.dir.exists());

    // After a `/clear` the main id is new, but the pane's earlier session gives it away.
    fx.transcript(WT, NEW, &[user("2026-11-10T08:00:00Z", "Again.")], DIED);
    fx.map(&[(PANE, NEW, "clear", 2000)]);
    let mut c = cert(Agent::Claude);
    c.cause = Cause::Vanished;
    let err = fx.graveyard.bury(&c, &fx.sources).unwrap_err();
    assert_eq!(
        err.downcast_ref::<Forgotten>().unwrap().ghost_id,
        ghost.ghost_id
    );

    // A sessionless burial of the same node is refused too.
    let mut bare = cert(Agent::Claude);
    bare.pane_key = None;
    bare.worktree = None;
    bare.cause = Cause::WorktreeRemoved;
    assert!(
        fx.graveyard
            .bury(&bare, &fx.sources)
            .unwrap_err()
            .is::<Forgotten>()
    );

    c.cause = Cause::Manual;
    let back = fx.graveyard.bury(&c, &fx.sources).unwrap();
    assert_eq!(back.ghost_id, ghost.ghost_id);
    assert_eq!(fx.graveyard.list().unwrap().len(), 1);

    fx.graveyard.forget(&back.ghost_id, true).unwrap();
    let kept = fx.graveyard.get(&back.ghost_id).unwrap().unwrap();
    assert!(!kept.manifest.soul_kept);
    assert!(!back.dir.join("soul").exists());
}

#[test]
fn pruning_by_age_then_by_cap_spares_pinned_ghosts() {
    let fx = Fixture::new();
    let now = DIED;
    let ages = [200, 190, 10, 1];
    let mut ids = Vec::new();
    for (n, age) in ages.iter().enumerate() {
        let wt = format!("{WT}-{n}");
        let id = format!("dddddddd-0000-4000-8000-00000000000{n}");
        let mut lines = vec![user("2026-11-01T08:00:00Z", "Work.")];
        lines.extend((0..50).map(|i| said("2026-11-01T09:00:00Z", &format!("step {n}-{i}"))));
        fx.transcript(&wt, &id, &lines, now - age * DAY);
        let mut c = cert(Agent::Claude);
        c.node_id = format!("term:p{n}");
        c.pane_key = None;
        c.worktree = Some(wt);
        c.died_at_ms = now - age * DAY;
        ids.push(fx.graveyard.bury(&c, &fx.sources).unwrap().ghost_id);
    }
    fx.graveyard.set_pinned(&ids[0], true).unwrap();
    let bytes = |id: &str| {
        let list = fx.graveyard.list().unwrap();
        list.iter().find(|e| e.ghost_id == id).unwrap().soul_bytes
    };
    let policy = RetentionPolicy {
        soul_cap_bytes: bytes(&ids[0]) + bytes(&ids[3]),
        ..RetentionPolicy::default()
    };
    let pruned = fx.graveyard.prune(now, &policy).unwrap();
    assert_eq!(pruned.ghosts, [ids[1].clone(), ids[2].clone()]);

    let list = fx.graveyard.list().unwrap();
    let kept: Vec<_> = list
        .iter()
        .filter(|e| e.soul_kept)
        .map(|e| e.ghost_id.clone())
        .collect();
    assert_eq!(kept, [ids[3].clone(), ids[0].clone()]);
    let ghost = fx.graveyard.get(&ids[1]).unwrap().unwrap();
    assert!(!ghost.dir.join("soul").exists());
    assert!(ghost.dir.join("manifest.json").exists());
    assert!(ghost.epitaph.contains("séance"));
    assert!(fx.graveyard.restore_soul(&ids[1], &fx.sources).is_err());
    assert!(fx.graveyard.prune(now, &policy).unwrap().ghosts.is_empty());
}

#[test]
fn cloud_synced_roots_are_refused() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let cloud = home.join("Library/CloudStorage/Box-Test/ghosts");
    fs::create_dir_all(&cloud).unwrap();
    fs::create_dir_all(home.join("Documents/agents")).unwrap();
    let link = home.join("Documents/agents/graveyard");
    std::os::unix::fs::symlink(&cloud, &link).unwrap();

    let refused = |root: PathBuf| Graveyard::open_with_home(root, Some(&home)).is_err();
    assert!(refused(link.clone()));
    assert!(refused(link.join("not/yet")));
    assert!(refused(
        home.join("Library/Mobile Documents/com~apple~CloudDocs/g")
    ));
    assert!(!refused(home.join("Documents/agents/elsewhere")));
}

#[test]
fn ghosts_with_the_same_folder_name_get_their_own_folder() {
    let fx = Fixture::new();
    let mut dirs = Vec::new();
    for (n, id) in [
        "eeeeeeee-0000-4000-8000-000000000001",
        "eeeeeeee-1111-4000-8000-000000000002",
    ]
    .iter()
    .enumerate()
    {
        let wt = format!("{WT}-{n}");
        fx.transcript(&wt, id, &[user("2026-11-09T08:00:00Z", "Go.")], DIED);
        let mut c = cert(Agent::Claude);
        c.node_id = format!("term:s{n}");
        c.pane_key = None;
        c.worktree = Some(wt);
        dirs.push(fx.graveyard.bury(&c, &fx.sources).unwrap().dir);
    }
    assert_ne!(dirs[0], dirs[1]);
    assert!(dirs[1].to_string_lossy().ends_with("-eeeeeeee-2"));
}

#[test]
fn a_torn_index_line_hides_nothing_else() {
    let fx = Fixture::new();
    fx.transcript(WT, OLD, &[user("2026-11-09T08:00:00Z", "Start.")], DIED);
    let mut c = cert(Agent::Claude);
    c.pane_key = None;
    let ghost = fx.graveyard.bury(&c, &fx.sources).unwrap();
    let index = fx.graveyard.root().join(store::INDEX_FILE);
    File::options()
        .append(true)
        .open(&index)
        .unwrap()
        .write_all(b"{\"ghost_id\":")
        .unwrap();
    fx.graveyard.set_pinned(&ghost.ghost_id, true).unwrap();
    let list = fx.graveyard.list().unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].pinned);
}

#[test]
fn a_guessed_session_never_ties_a_dwarf_to_another_ghost() {
    let fx = Fixture::new();
    fx.transcript(
        WT,
        OLD,
        &[user("2026-11-09T08:00:00Z", "First dwarf.")],
        DIED - DAY,
    );
    fx.map(&[(PANE, OLD, "startup", 1000)]);
    let first = fx
        .graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();

    // A second dwarf in the same worktree, with no session-map line: the worktree fallback
    // also finds the first dwarf's transcript.
    fx.transcript(
        WT,
        NEW,
        &[user("2026-11-10T08:00:00Z", "Second dwarf.")],
        DIED,
    );
    let mut second = cert(Agent::Claude);
    second.node_id = "term:t2".into();
    second.handle = Some("t2".into());
    second.pane_key = None;
    second.cause = Cause::Vanished;
    let ghost = fx.graveyard.bury(&second, &fx.sources).unwrap();
    assert_eq!(ghost.ghost_id, format!("claude:{NEW}"));
    let m = fx.graveyard.get(&ghost.ghost_id).unwrap().unwrap().manifest;
    let ids: Vec<_> = m.sessions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [NEW]);
    assert!(
        m.warnings.iter().any(|w| w.contains(OLD)),
        "{:?}",
        m.warnings
    );
    assert_eq!(fx.graveyard.list().unwrap().len(), 2);

    // Forgetting the first dwarf doesn't block the second one's burials.
    fx.graveyard.forget(&first.ghost_id, false).unwrap();
    let again = fx.graveyard.bury(&second, &fx.sources).unwrap();
    assert_eq!(again.ghost_id, ghost.ghost_id);
    assert!(again.reburied);
}

#[test]
fn prune_goes_on_past_a_ghost_deleted_by_hand() {
    let fx = Fixture::new();
    let mut ids = Vec::new();
    for n in 0..2 {
        let wt = format!("{WT}-{n}");
        let id = format!("ffffffff-0000-4000-8000-00000000000{n}");
        fx.transcript(&wt, &id, &[user("2026-01-01T08:00:00Z", "Old work.")], DIED);
        let mut c = cert(Agent::Claude);
        c.node_id = format!("term:q{n}");
        c.pane_key = None;
        c.worktree = Some(wt);
        c.died_at_ms = DIED - (300 - n) * DAY;
        ids.push(fx.graveyard.bury(&c, &fx.sources).unwrap());
    }
    fs::remove_dir_all(&ids[0].dir).unwrap();
    assert!(fx.graveyard.get(&ids[0].ghost_id).unwrap().is_none());
    let pruned = fx
        .graveyard
        .prune(DIED, &RetentionPolicy::default())
        .unwrap();
    assert_eq!(
        pruned.ghosts,
        [ids[0].ghost_id.clone(), ids[1].ghost_id.clone()]
    );
    assert!(pruned.failed.is_empty());
    assert!(fx.graveyard.list().unwrap().iter().all(|e| !e.soul_kept));
    fx.graveyard.forget(&ids[0].ghost_id, false).unwrap();
    assert_eq!(fx.graveyard.list().unwrap().len(), 1);
}

#[test]
fn a_folder_left_by_a_failed_burial_is_reused() {
    let fx = Fixture::new();
    fx.transcript(WT, OLD, &[user("2026-11-09T08:00:00Z", "Go.")], DIED);
    let mut c = cert(Agent::Claude);
    c.pane_key = None;
    let planned = fx.graveyard.root().join(fx.plan(&c).rel_dir);
    fs::create_dir_all(planned.join("soul")).unwrap();
    let ghost = fx.graveyard.bury(&c, &fx.sources).unwrap();
    assert_eq!(ghost.dir, planned);
}

#[test]
fn reburial_copies_only_what_changed() {
    let fx = Fixture::new();
    two_claude_sessions(&fx);
    let ghost = fx
        .graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();
    let copy_of = |id: &str| {
        let m = fx.graveyard.get(&ghost.ghost_id).unwrap().unwrap().manifest;
        let s = m.sessions.iter().find(|s| s.id == id).unwrap().clone();
        let path = ghost.dir.join(&s.file.ghost_path);
        (
            s.file.sha256,
            fs::metadata(path).unwrap().modified().unwrap(),
        )
    };
    let (old_sha, old_copied) = copy_of(OLD);
    let (new_sha, _) = copy_of(NEW);

    let encoded = encode_project_dir(Path::new(WT));
    let live = fx
        .sources
        .claude_projects
        .join(encoded)
        .join(format!("{NEW}.jsonl"));
    let mut f = File::options().append(true).open(&live).unwrap();
    writeln!(f, "{}", said("2026-11-10T11:00:00Z", "One more thing.")).unwrap();
    drop(f);
    std::thread::sleep(Duration::from_millis(20));
    fx.graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();

    assert_eq!(copy_of(OLD), (old_sha, old_copied), "unchanged: copy kept");
    assert_ne!(copy_of(NEW).0, new_sha, "grown: copied again");
}

#[test]
fn a_manifest_from_a_newer_build_survives_reburial() {
    let fx = Fixture::new();
    two_claude_sessions(&fx);
    let ghost = fx
        .graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();
    fx.graveyard.set_pinned(&ghost.ghost_id, true).unwrap();
    // A newer build wrote a cause this one doesn't know.
    let manifest = ghost.dir.join("manifest.json");
    let text = fs::read_to_string(&manifest)
        .unwrap()
        .replace("\"closed\"", "\"exhumed\"");
    fs::write(&manifest, text).unwrap();
    // Claude swept the older transcript meanwhile.
    let encoded = encode_project_dir(Path::new(WT));
    let old = fx
        .sources
        .claude_projects
        .join(&encoded)
        .join(format!("{OLD}.jsonl"));
    fs::remove_file(old).unwrap();

    let mut c = cert(Agent::Claude);
    c.cause = Cause::WorktreeRemoved;
    let again = fx.graveyard.bury(&c, &fx.sources).unwrap();
    assert!(again.reburied);
    let m = fx.graveyard.get(&ghost.ghost_id).unwrap().unwrap().manifest;
    assert!(m.pinned);
    let ids: Vec<_> = m.sessions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [NEW, OLD]);
    assert!(
        ghost
            .dir
            .join(format!("soul/claude/{encoded}/{OLD}.jsonl.gz"))
            .exists()
    );
    assert_eq!(m.death.cause, Cause::WorktreeRemoved);
}

#[test]
fn a_corrupt_manifest_stops_a_reburial_instead_of_resetting_the_ghost() {
    let fx = Fixture::new();
    two_claude_sessions(&fx);
    let ghost = fx
        .graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();
    let manifest = ghost.dir.join("manifest.json");
    fs::write(&manifest, "{torn").unwrap();
    assert!(
        fx.graveyard
            .bury(&cert(Agent::Claude), &fx.sources)
            .is_err()
    );
    assert_eq!(fs::read_to_string(&manifest).unwrap(), "{torn");
    assert!(fx.graveyard.forget(&ghost.ghost_id, false).is_err());
    assert!(
        ghost.dir.exists(),
        "nothing is deleted on a manifest it can't read"
    );
}

#[test]
fn sessions_all_buried_elsewhere_make_no_empty_ghost() {
    let fx = Fixture::new();
    fx.transcript(
        WT,
        OLD,
        &[user("2026-11-09T08:00:00Z", "First dwarf.")],
        DIED - DAY,
    );
    fx.map(&[(PANE, OLD, "startup", 1000)]);
    let first = fx
        .graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();
    // As `stronghold graveyard bury --worktree` does: no pane, no ids, a worktree node.
    let mut c = cert(Agent::Claude);
    c.node_id = format!("worktree:{WT}");
    c.handle = None;
    c.pane_key = None;
    c.cause = Cause::Manual;
    for _ in 0..2 {
        let err = fx.graveyard.bury(&c, &fx.sources).unwrap_err();
        assert_eq!(
            err.downcast_ref::<AlreadyBuried>().unwrap().ghost_id,
            first.ghost_id
        );
        c.died_at_ms += 60_000;
    }
    assert_eq!(fx.graveyard.list().unwrap().len(), 1);
}

#[test]
fn restore_never_writes_through_a_symlink() {
    let fx = Fixture::new();
    two_claude_sessions(&fx);
    let ghost = fx
        .graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();
    let dir = fx
        .sources
        .claude_projects
        .join(encode_project_dir(Path::new(WT)));
    let old = dir.join(format!("{OLD}.jsonl"));
    fs::remove_file(&old).unwrap();
    // A symlink where an old build put its temp file, and a dangling one at a target.
    let victim = fx.sources.data_dir.join("victim.txt");
    fs::write(&victim, "precious\n").unwrap();
    let tmp_name = dir.join(format!(".{OLD}.jsonl.tmp-{}", std::process::id()));
    std::os::unix::fs::symlink(&victim, tmp_name).unwrap();
    let tool_result = dir.join(NEW).join("tool-results/out.txt");
    fs::remove_file(&tool_result).unwrap();
    std::os::unix::fs::symlink(dir.join("nowhere"), &tool_result).unwrap();

    let restored = fx
        .graveyard
        .restore_soul(&ghost.ghost_id, &fx.sources)
        .unwrap();
    let outcome = |path: &Path| restored.iter().find(|r| r.path == path).unwrap().outcome;
    assert_eq!(outcome(&old), Restore::Restored);
    assert_eq!(outcome(&tool_result), Restore::Conflict);
    assert_eq!(fs::read_to_string(&victim).unwrap(), "precious\n");
    assert!(fs::symlink_metadata(&tool_result).unwrap().is_symlink());
}

#[test]
fn icloud_documents_and_dot_dot_roots_are_refused() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    fs::create_dir_all(home.join("Documents/agents")).unwrap();
    let refused = |root: PathBuf| Graveyard::open_with_home(root, Some(&home)).is_err();
    assert!(!refused(home.join("Documents/agents/graveyard")));
    assert!(refused(home.join("Documents/agents/../agents/graveyard")));

    // With iCloud "Desktop & Documents" on, ~/Documents stays a real folder.
    fs::create_dir_all(home.join("Library/Mobile Documents/com~apple~CloudDocs/Documents"))
        .unwrap();
    assert!(refused(home.join("Documents/agents/graveyard")));
    assert!(!refused(home.join("Desktop/graveyard")));
    assert!(!refused(home.join("graveyard")));
}

#[test]
fn index_dirs_are_checked_before_anything_is_deleted() {
    let fx = Fixture::new();
    fx.transcript(WT, OLD, &[user("2026-11-09T08:00:00Z", "Start.")], DIED);
    let mut c = cert(Agent::Claude);
    c.pane_key = None;
    let ghost = fx.graveyard.bury(&c, &fx.sources).unwrap();
    let entry = fx.graveyard.list().unwrap().remove(0);

    // An index line pointing at the root itself, or at another ghost's folder.
    let index = store::Index::new(fx.graveyard.root());
    index
        .append(&IndexEntry {
            ghost_id: "claude:odd".into(),
            dir: "2026".into(),
            ..entry.clone()
        })
        .unwrap();
    index
        .append(&IndexEntry {
            ghost_id: "claude:imposter".into(),
            ..entry
        })
        .unwrap();
    assert!(fx.graveyard.forget("claude:odd", false).is_err());
    assert!(fx.graveyard.forget("claude:imposter", false).is_err());
    assert!(ghost.dir.join("manifest.json").exists());
}

#[test]
fn a_folder_the_index_still_names_is_never_reused() {
    let fx = Fixture::new();
    let ids = [
        "eeeeeeee-0000-4000-8000-000000000001",
        "eeeeeeee-1111-4000-8000-000000000002",
    ];
    let mut dirs = Vec::new();
    for (n, id) in ids.iter().enumerate() {
        let wt = format!("{WT}-{n}");
        fx.transcript(&wt, id, &[user("2026-11-09T08:00:00Z", "Go.")], DIED);
        let mut c = cert(Agent::Claude);
        c.node_id = format!("term:s{n}");
        c.pane_key = None;
        c.worktree = Some(wt);
        let ghost = fx.graveyard.bury(&c, &fx.sources).unwrap();
        // The first ghost's folder is deleted by hand; its index line remains.
        fs::remove_dir_all(&ghost.dir).unwrap();
        dirs.push(ghost.dir);
    }
    assert_ne!(dirs[0], dirs[1]);
}

#[test]
fn skipped_sessions_leave_a_warning() {
    let fx = Fixture::new();
    let real = fx.transcript(WT, OLD, &[user("2026-11-09T08:00:00Z", "Go.")], DIED);
    let link = real.with_file_name(format!("{NEW}.jsonl"));
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let mut c = cert(Agent::Claude);
    c.pane_key = None;
    c.session_ids = vec![NEW.into(), OLD.into()];
    let burial = fx.plan(&c);
    assert!(
        burial
            .warnings
            .iter()
            .any(|w| w.contains("not a plain file"))
    );

    let broken = "01a1c444-0000-7000-8000-00000000000e";
    fx.rollout("2026/11/10", broken, &[json!({"type": "event_msg"})], DIED);
    let mut c = cert(Agent::Codex);
    c.session_ids = vec![broken.into()];
    let burial = fx.plan(&c);
    assert!(burial.found.is_empty());
    assert!(
        burial
            .warnings
            .iter()
            .any(|w| w.contains("not a readable rollout"))
    );
}

#[test]
fn pinned_souls_neither_count_toward_the_cap_nor_get_pruned() {
    let fx = Fixture::new();
    let mut ids = Vec::new();
    for (n, age) in [1, 2].iter().enumerate() {
        let wt = format!("{WT}-{n}");
        let id = format!("cccccccc-0000-4000-8000-00000000000{n}");
        fx.transcript(&wt, &id, &[user("2026-11-01T08:00:00Z", "Work.")], DIED);
        let mut c = cert(Agent::Claude);
        c.node_id = format!("term:r{n}");
        c.pane_key = None;
        c.worktree = Some(wt);
        c.died_at_ms = DIED - age * DAY;
        ids.push(fx.graveyard.bury(&c, &fx.sources).unwrap().ghost_id);
    }
    fx.graveyard.set_pinned(&ids[0], true).unwrap();
    let recent = fx.graveyard.list().unwrap()[1].soul_bytes;
    let policy = |cap| RetentionPolicy {
        soul_cap_bytes: cap,
        ..RetentionPolicy::default()
    };
    // Counting the pinned soul would break the cap; the unpinned one alone fits.
    assert!(
        fx.graveyard
            .prune(DIED, &policy(recent))
            .unwrap()
            .ghosts
            .is_empty()
    );
    let pruned = fx.graveyard.prune(DIED, &policy(recent - 1)).unwrap();
    assert_eq!(pruned.ghosts, [ids[1].clone()]);
}

#[test]
fn values_from_a_newer_build_still_parse() {
    let cert: DeathCertificate = serde_json::from_value(json!({
        "node_id": "term:t1", "label": "x", "kind": "Necromancer", "agent": "gemini",
        "cause": "exhumed", "died_at_ms": 1,
        "finish": {"outcome": "resurrected", "summary": "Rose again."},
    }))
    .unwrap();
    assert_eq!(cert.kind, None);
    assert_eq!(cert.agent, Agent::Unknown);
    assert_eq!(cert.cause, Cause::Unknown);
    assert_eq!(cert.finish.unwrap().outcome, None);
    let role: Role = serde_json::from_value(json!("reincarnated")).unwrap();
    assert_eq!(role, Role::Earlier);
    let eulogy: EulogyState = serde_json::from_value(json!("sung")).unwrap();
    assert_eq!(eulogy, EulogyState::Pending);
}
