//! Eulogies in temp dirs: the evidence, the cleaning, the states and reburial, with a stand-in
//! `claude` script and synthetic transcripts.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use serde_json::json;

use super::eulogy::{self, MAX_ATTEMPTS, Voice};
use super::tests::{Fixture, PANE, TOKEN, WT, cert, record, said, tool, user};
use super::*;

/// A stand-in for the Claude CLI: it saves its arguments and input next to itself, then answers
/// with `answer.json` and exits with the code in `status`.
struct FakeClaude {
    dir: tempfile::TempDir,
}

impl FakeClaude {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("claude");
        fs::write(
            &script,
            "#!/bin/sh\nd=$(dirname \"$0\")\nprintf '%s\\n' \"$@\" > \"$d/args\"\n\
             cat > \"$d/stdin\"\ncat \"$d/answer.json\"\nexit \"$(cat \"$d/status\")\"\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let fake = Self { dir };
        fake.answer("Here lies Sir Testwell.\n\nHe fixed the login bug.");
        fake
    }

    fn answer(&self, text: &str) {
        let answer = json!({"type": "result", "is_error": false, "result": text,
            "total_cost_usd": 0.001});
        fs::write(self.dir.path().join("answer.json"), answer.to_string()).unwrap();
        fs::write(self.dir.path().join("status"), "0").unwrap();
    }

    fn fail(&self) {
        let answer = json!({"type": "result", "is_error": true, "result": "overloaded"});
        fs::write(self.dir.path().join("answer.json"), answer.to_string()).unwrap();
        fs::write(self.dir.path().join("status"), "1").unwrap();
    }

    fn voice(&self, fx: &Fixture) -> Voice {
        Voice {
            claude: Some(self.dir.path().join("claude")),
            home: fx.sources.data_dir.join("graveyard-eulogy"),
            deadline: Duration::from_secs(20),
        }
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.dir.path().join(name)).unwrap()
    }
}

const SESSION: &str = "cccccccc-0000-4000-8000-000000000003";

/// Buries a dwarf whose transcript holds a kickoff, tool calls and their output, a message
/// from the user with a token in it, and seven messages of its own.
fn buried(fx: &Fixture) -> GhostRef {
    let mut records = vec![
        user(
            "2026-11-09T08:00:00Z",
            "You are Sir Testwell, a dwarf in the clan.\nFix the login bug.",
        ),
        tool(
            "2026-11-09T08:01:00Z",
            "Bash",
            json!({"command": "cat TOOL-INPUT"}),
        ),
        record(
            "user",
            "2026-11-09T08:01:01Z",
            "cli",
            json!({"role": "user", "content": [{"type": "tool_result",
                "content": format!("TOOL-OUTPUT {TOKEN}")}]}),
        ),
        user(
            "2026-11-09T08:02:00Z",
            &format!("From the user: use the token {TOKEN} for the API."),
        ),
    ];
    for n in 1..=7 {
        records.push(said(
            &format!("2026-11-09T08:1{n}:00Z"),
            &format!("Progress note number-{n}."),
        ));
    }
    fx.transcript(WT, SESSION, &records, tests::DIED - 1000);
    fx.map(&[(PANE, SESSION, "startup", 1000)]);
    fx.graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap()
}

fn manifest(fx: &Fixture, ghost_id: &str) -> Manifest {
    fx.graveyard.get(ghost_id).unwrap().unwrap().manifest
}

fn indexed(fx: &Fixture, ghost_id: &str) -> EulogyState {
    let entries = fx.graveyard.list().unwrap();
    entries
        .iter()
        .find(|e| e.ghost_id == ghost_id)
        .unwrap()
        .eulogy
}

#[test]
fn the_evidence_keeps_what_was_said_and_drops_tool_output_and_secrets() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    let evidence = fx.graveyard.eulogy_evidence(&ghost.ghost_id).unwrap();

    assert!(evidence.contains("You are Sir Testwell, a dwarf in the clan."));
    assert!(evidence.contains("From the user: use the token"));
    for n in 3..=7 {
        assert!(evidence.contains(&format!("number-{n}.")), "{evidence}");
    }
    assert!(
        !evidence.contains("number-2."),
        "only the last five messages"
    );
    assert!(!evidence.contains("TOOL-INPUT"));
    assert!(!evidence.contains("TOOL-OUTPUT"));
    assert!(!evidence.contains(TOKEN));
    assert!(!evidence.contains("How to summon"));
    // The epitaph's facts lead; the transcript's kickoff replaces the epitaph's quote.
    assert!(evidence.contains("Its epitaph"));
    assert_eq!(evidence.matches("Fix the login bug.").count(), 1);
}

#[test]
fn the_evidence_respects_its_cap_keeping_the_newest_messages() {
    let fx = Fixture::new();
    let mut records = vec![user(
        "2026-11-09T08:00:00Z",
        &format!(
            "You are Sir Testwell, a dwarf in the clan. {}",
            "k".repeat(50_000)
        ),
    )];
    for n in 0..300 {
        records.push(user(
            &format!("2026-11-09T09:{:02}:{:02}Z", n / 60, n % 60),
            &format!("message-{n:03} {}", "m".repeat(3_000)),
        ));
    }
    records.push(said("2026-11-09T10:00:00Z", "The last words."));
    fx.transcript(WT, SESSION, &records, tests::DIED - 1000);
    fx.map(&[(PANE, SESSION, "startup", 1000)]);
    let ghost = fx
        .graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();

    let evidence = fx.graveyard.eulogy_evidence(&ghost.ghost_id).unwrap();
    assert!(evidence.chars().count() <= 60_000, "{}", evidence.len());
    assert!(evidence.contains("message-299"), "the newest message stays");
    assert!(!evidence.contains("message-000"), "the oldest goes first");
    assert!(evidence.contains("The last words."));
    assert!(!evidence.contains(&"k".repeat(4_001)), "the kickoff is cut");
    assert!(evidence.contains("You are Sir Testwell"), "its start stays");
}

#[test]
fn a_long_message_keeps_its_start_and_its_end() {
    let fx = Fixture::new();
    let dispatch = format!(
        "You are a dispatched worker. {}\n=== TASK ===\nYou are Sir Testwell, a dwarf. Fix the login bug.",
        "boilerplate ".repeat(2_000)
    );
    fx.transcript(
        WT,
        SESSION,
        &[
            user("2026-11-09T08:00:00Z", &dispatch),
            said("2026-11-09T08:05:00Z", "Done."),
        ],
        tests::DIED - 1000,
    );
    fx.map(&[(PANE, SESSION, "startup", 1000)]);
    let ghost = fx
        .graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap();
    let evidence = fx.graveyard.eulogy_evidence(&ghost.ghost_id).unwrap();
    assert!(evidence.contains("You are a dispatched worker."));
    assert!(evidence.contains("=== TASK ===\nYou are Sir Testwell, a dwarf. Fix the login bug."));
}

#[test]
fn spoken_text_is_scrubbed_stripped_and_capped() {
    let text = eulogy::clean(&format!(
        "# Here lies Bob\u{1b}[31m\n\n\n\nHe kept {TOKEN} safe.\u{7}\n"
    ));
    assert!(!text.contains(TOKEN));
    assert!(!text.contains('\u{1b}') && !text.contains('\u{7}'));
    assert!(text.starts_with("Here lies Bob"), "{text:?}");
    assert!(!text.contains("\n\n\n"));
    assert!(eulogy::clean(&"word ".repeat(2_000)).chars().count() <= 1_500);
    assert_eq!(eulogy::clean("#123 was merged."), "#123 was merged.");
}

#[test]
fn a_pending_ghost_whose_folder_is_gone_is_not_due() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    fs::remove_dir_all(&ghost.dir).unwrap();
    assert!(fx.graveyard.eulogies_due(10).unwrap().is_empty());
}

#[test]
fn a_eulogy_goes_from_pending_to_written_through_the_sandboxed_call() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Pending);
    assert_eq!(
        fx.graveyard.eulogies_due(10).unwrap(),
        std::slice::from_ref(&ghost.ghost_id)
    );

    let text = fx
        .graveyard
        .write_eulogy(&ghost.ghost_id, &fake.voice(&fx))
        .unwrap()
        .unwrap();
    assert!(text.starts_with("Here lies Sir Testwell."));
    let path = ghost.dir.join("eulogy.md");
    assert_eq!(fs::read_to_string(&path).unwrap(), format!("{text}\n"));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Written);
    assert_eq!(indexed(&fx, &ghost.ghost_id), EulogyState::Written);
    assert!(fx.graveyard.eulogies_due(10).unwrap().is_empty());
    let detail = fx.graveyard.detail(&ghost.ghost_id).unwrap();
    assert_eq!(detail.eulogy.as_deref(), Some(text.as_str()));

    // The call is the sandboxed Haiku one, and it read the evidence on stdin.
    let args = fake.read("args");
    for expected in [
        "-p\n",
        "--no-session-persistence\n",
        "--disable-slash-commands\n",
        "--tools\n\n",
        "--strict-mcp-config\n",
        "--model\nhaiku\n",
        "--effort\nlow\n",
        "--max-turns\n1\n",
        "--max-budget-usd\n0.05\n",
        "--output-format\njson\n",
    ] {
        assert!(args.contains(expected), "{expected:?} in {args}");
    }
    assert_eq!(
        fake.read("stdin"),
        fx.graveyard.eulogy_evidence(&ghost.ghost_id).unwrap()
    );
}

#[test]
fn a_failing_eulogy_is_retried_until_its_tries_run_out() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    fake.fail();
    for attempt in 1..=MAX_ATTEMPTS {
        let err = fx
            .graveyard
            .write_eulogy(&ghost.ghost_id, &fake.voice(&fx))
            .unwrap_err();
        assert!(format!("{err:#}").contains("overloaded"), "{err:#}");
        let m = manifest(&fx, &ghost.ghost_id);
        assert_eq!(m.eulogy, EulogyState::Failed);
        assert_eq!(m.eulogy_attempts, attempt);
        assert_eq!(indexed(&fx, &ghost.ghost_id), EulogyState::Failed);
        let due = fx.graveyard.eulogies_due(10).unwrap();
        assert_eq!(due.is_empty(), attempt == MAX_ATTEMPTS, "after {attempt}");
    }
    assert!(!ghost.dir.join("eulogy.md").exists());

    // The command still writes one by hand, and the headstone shows it.
    fake.answer("Here lies Sir Testwell, at last.");
    fx.graveyard
        .write_eulogy(&ghost.ghost_id, &fake.voice(&fx))
        .unwrap();
    assert_eq!(indexed(&fx, &ghost.ghost_id), EulogyState::Written);
    let lines = fx
        .graveyard
        .lines(&Filter {
            query: None,
            repo: None,
            since_ms: None,
            cause: None,
            limit: 10,
        })
        .unwrap();
    assert_eq!(lines[0].headline, "Here lies Sir Testwell, at last.");
}

#[test]
fn a_missing_cli_counts_as_a_failed_try() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    let voice = Voice {
        claude: None,
        home: fx.sources.data_dir.join("graveyard-eulogy"),
        deadline: Duration::from_secs(1),
    };
    assert!(fx.graveyard.write_eulogy(&ghost.ghost_id, &voice).is_err());
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy_attempts, 1);
}

#[test]
fn a_reburial_rewrites_the_eulogy_and_keeps_the_old_one() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    fake.answer("The first eulogy.");
    fx.graveyard
        .write_eulogy(&ghost.ghost_id, &fake.voice(&fx))
        .unwrap();

    let mut again = cert(Agent::Claude);
    again.cause = Cause::WorktreeRemoved;
    again.archive = Some("/archive/feature-x".into());
    again.died_at_ms = tests::DIED + 1000;
    fx.graveyard.bury(&again, &fx.sources).unwrap();
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Pending);
    assert!(
        fx.graveyard
            .eulogies_due(10)
            .unwrap()
            .contains(&ghost.ghost_id)
    );

    fake.answer("The second eulogy.");
    fx.graveyard
        .write_eulogy(&ghost.ghost_id, &fake.voice(&fx))
        .unwrap();
    let read = |name: &str| fs::read_to_string(ghost.dir.join(name)).unwrap();
    assert_eq!(read("eulogy.md"), "The second eulogy.\n");
    assert_eq!(read("eulogy-1.md"), "The first eulogy.\n");
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Written);
}

#[test]
fn the_embalmer_writes_the_eulogy_of_what_it_buries() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    fx.transcript(
        WT,
        SESSION,
        &[
            user("2026-11-09T08:00:00Z", "You are Sir Testwell, a dwarf."),
            said("2026-11-09T08:05:00Z", "Done."),
        ],
        tests::DIED - 1000,
    );
    fx.map(&[(PANE, SESSION, "startup", 1000)]);
    let queue = queue::Queue::in_dir(&fx.sources.data_dir);
    queue
        .push(vec![queue::Entry::new(cert(Agent::Claude), tests::DIED)])
        .unwrap();
    let report = embalm::run(&embalm::Job {
        data_dir: fx.sources.data_dir.clone(),
        root: Some(fx.graveyard.root().to_path_buf()),
        sources: fx.sources.clone(),
        inputs: reconcile::Inputs::default(),
        voice: Some(fake.voice(&fx)),
        now_ms: tests::DIED + embalm::GRACE_MS,
    });
    assert_eq!(report.buried, [format!("claude:{SESSION}")]);
    assert_eq!(report.eulogies, 1);
    let ghost_id = format!("claude:{SESSION}");
    assert_eq!(indexed(&fx, &ghost_id), EulogyState::Written);
    assert!(
        fake.read("stdin")
            .contains("You are Sir Testwell, a dwarf.")
    );
}
