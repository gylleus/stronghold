//! Eulogies in temp dirs: the evidence, the cleaning, the states and reburial, with a stand-in
//! `claude` script and synthetic transcripts.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use serde_json::json;

use super::eulogy::{self, MAX_ATTEMPTS, Voice};
use super::tests::{Fixture, PANE, TOKEN, WT, cert, record, said, tool, user};
use super::*;

/// A stand-in for the Claude CLI: it saves its arguments and input next to itself, counts its
/// calls, then answers with `answer.json` and exits with the code in `status`.
struct FakeClaude {
    dir: tempfile::TempDir,
}

impl FakeClaude {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("claude");
        fs::write(
            &script,
            "#!/bin/sh\nd=$(dirname \"$0\")\nprintf '%s\\n' \"$@\" > \"$d/args\"\necho >> \"$d/calls\"\n\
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
        self.reply(json!({"is_error": true, "result": "overloaded"}), 1);
    }

    fn reply(&self, answer: serde_json::Value, status: i32) {
        fs::write(self.dir.path().join("answer.json"), answer.to_string()).unwrap();
        fs::write(self.dir.path().join("status"), status.to_string()).unwrap();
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

    fn calls(&self) -> usize {
        fs::read_to_string(self.dir.path().join("calls")).map_or(0, |c| c.lines().count())
    }
}

const SESSION: &str = "cccccccc-0000-4000-8000-000000000003";

/// Buries a dwarf whose transcript holds a kickoff, a tool call and its output, a message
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
    let at = |text: &str| evidence.find(text).unwrap();
    assert!(at("Its epitaph") < at("Its kickoff"));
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
    assert_eq!(eulogy::clean("merged PR\t#123"), "merged PR #123");
}

#[test]
fn a_pending_ghost_whose_folder_is_gone_is_not_due() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    fs::remove_dir_all(&ghost.dir).unwrap();
    assert!(fx.graveyard.eulogies_due(10, 0).unwrap().is_empty());
}

#[test]
fn a_eulogy_goes_from_pending_to_written_through_the_sandboxed_call() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Pending);
    assert_eq!(
        fx.graveyard.eulogies_due(10, 0).unwrap(),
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
    assert!(fx.graveyard.eulogies_due(10, 0).unwrap().is_empty());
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
        let due = fx.graveyard.eulogies_due(10, 0).unwrap();
        assert_eq!(due.is_empty(), attempt == MAX_ATTEMPTS, "after {attempt}");
    }
    assert!(!ghost.dir.join("eulogy.md").exists());

    // Past its tries, a direct write still lands and becomes the headline.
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
fn a_missing_cli_spends_no_try() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    let voice = Voice {
        claude: None,
        home: fx.sources.data_dir.join("graveyard-eulogy"),
        deadline: Duration::from_secs(1),
    };
    assert!(fx.graveyard.write_eulogy(&ghost.ghost_id, &voice).is_err());
    let ids = [ghost.ghost_id.clone()];
    assert_eq!(
        embalm::eulogize(&fx.graveyard, &voice, &ids, &mut BTreeMap::new()),
        0
    );
    let m = manifest(&fx, &ghost.ghost_id);
    assert_eq!((m.eulogy, m.eulogy_attempts), (EulogyState::Pending, 0));
}

#[test]
fn a_failed_rewrite_leaves_a_written_eulogy_alone() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    fake.answer("The eulogy.");
    fx.graveyard
        .write_eulogy(&ghost.ghost_id, &fake.voice(&fx))
        .unwrap();
    fake.fail();
    assert!(
        fx.graveyard
            .write_eulogy(&ghost.ghost_id, &fake.voice(&fx))
            .is_err()
    );
    let m = manifest(&fx, &ghost.ghost_id);
    assert_eq!((m.eulogy, m.eulogy_attempts), (EulogyState::Written, 0));
    assert_eq!(
        fs::read_to_string(ghost.dir.join("eulogy.md")).unwrap(),
        "The eulogy.\n"
    );
    assert_eq!(fx.graveyard.eulogy_owed(&ghost.ghost_id), None);
}

#[test]
fn old_deaths_are_not_retried() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    assert_eq!(
        fx.graveyard.eulogies_due(10, tests::DIED).unwrap(),
        [ghost.ghost_id]
    );
    assert!(
        fx.graveyard
            .eulogies_due(10, tests::DIED + 1)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_eulogy_that_cannot_be_saved_stops_after_its_tries() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    // Haiku answers, but nothing can be written to the ghost dir, not even the failure.
    fs::set_permissions(&ghost.dir, fs::Permissions::from_mode(0o500)).unwrap();
    let ids = [ghost.ghost_id.clone()];
    let mut failures = BTreeMap::new();
    for _ in 0..MAX_ATTEMPTS + 2 {
        embalm::eulogize(&fx.graveyard, &fake.voice(&fx), &ids, &mut failures);
    }
    fs::set_permissions(&ghost.dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(fake.calls(), MAX_ATTEMPTS as usize);
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Pending);

    // Buried again, it gets fresh tries.
    rebury(&fx);
    embalm::eulogize(&fx.graveyard, &fake.voice(&fx), &ids, &mut failures);
    assert_eq!(fake.calls(), MAX_ATTEMPTS as usize + 1);
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Written);
}

fn rebury(fx: &Fixture) {
    let mut again = cert(Agent::Claude);
    again.cause = Cause::WorktreeRemoved;
    again.archive = Some("/archive/feature-x".into());
    again.died_at_ms = tests::DIED + 1000;
    fx.graveyard.bury(&again, &fx.sources).unwrap();
}

#[test]
fn a_reburial_gives_a_failed_eulogy_fresh_tries() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    fake.fail();
    for _ in 0..MAX_ATTEMPTS {
        let _ = fx.graveyard.write_eulogy(&ghost.ghost_id, &fake.voice(&fx));
    }
    assert_eq!(fx.graveyard.eulogy_owed(&ghost.ghost_id), None);
    rebury(&fx);
    let m = manifest(&fx, &ghost.ghost_id);
    assert_eq!((m.eulogy, m.eulogy_attempts), (EulogyState::Pending, 0));
    assert_eq!(fx.graveyard.eulogy_owed(&ghost.ghost_id), Some(1));
}

#[test]
fn a_eulogy_spoken_before_a_reburial_is_not_recorded() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    let burials = manifest(&fx, &ghost.ghost_id).reburied_at_ms;
    rebury(&fx);
    let recorded = fx
        .graveyard
        .record_eulogy(&ghost.ghost_id, &burials, Ok("Too old.".into()))
        .unwrap();
    assert_eq!(recorded, None);
    assert!(!ghost.dir.join("eulogy.md").exists());
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Pending);
}

#[test]
fn an_error_flag_an_exit_code_or_an_empty_answer_each_fail() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    for (answer, status) in [
        (json!({"is_error": true, "result": "Here lies Bob."}), 0),
        (json!({"is_error": false, "result": "Here lies Bob."}), 1),
        (json!({"is_error": false, "result": "  \n "}), 0),
    ] {
        fake.reply(answer.clone(), status);
        let result = fx.graveyard.write_eulogy(&ghost.ghost_id, &fake.voice(&fx));
        assert!(result.is_err(), "{answer} with exit {status}");
    }
    assert!(!ghost.dir.join("eulogy.md").exists());
}

/// Buries dwarf `n`, which died at `died_at_ms`, in its own pane and session.
fn bury_dwarf(fx: &Fixture, n: usize, died_at_ms: i64) -> String {
    let session = format!("dddddddd-0000-4000-8000-{n:012}");
    let pane = format!("tab-1:leaf-{}", n + 10);
    fx.transcript(
        WT,
        &session,
        &[
            user(
                "2026-11-09T08:00:00Z",
                &format!("You are dwarf {n}, a dwarf."),
            ),
            said("2026-11-09T08:05:00Z", "Done."),
        ],
        tests::DIED - 1000,
    );
    fx.map(&[(&pane, &session, "startup", 1000)]);
    let c = DeathCertificate {
        node_id: format!("term:d{n}"),
        handle: Some(format!("d{n}")),
        pane_key: Some(pane),
        died_at_ms,
        ..cert(Agent::Claude)
    };
    fx.graveyard.bury(&c, &fx.sources).unwrap().ghost_id
}

#[test]
fn a_reconcile_tick_retries_a_few_recent_deaths_newest_first() {
    let fx = Fixture::new();
    let now = tests::DIED + tests::DAY;
    let ids: Vec<String> = (0..4)
        .map(|n| bury_dwarf(&fx, n, tests::DIED + n as i64))
        .collect();
    let old = bury_dwarf(&fx, 9, now - 31 * tests::DAY);

    assert!(embalm::owed(&fx.graveyard, &[], false, now).is_empty());
    let retried = embalm::owed(&fx.graveyard, &[], true, now);
    assert_eq!(retried, [ids[3].as_str(), &ids[2], &ids[1]]);
    let with_new = embalm::owed(&fx.graveyard, std::slice::from_ref(&old), true, now);
    assert_eq!(with_new, [old.as_str(), &ids[3], &ids[2], &ids[1]]);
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
            .eulogies_due(10, 0)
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
fn the_embalmer_hands_what_it_buries_to_the_eulogist() {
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
        now_ms: tests::DIED + embalm::GRACE_MS,
    });
    let ghost_id = format!("claude:{SESSION}");
    assert_eq!(report.buried, std::slice::from_ref(&ghost_id));
    assert_eq!(report.eulogies, std::slice::from_ref(&ghost_id));

    // What the eulogist does with them; asked twice, it speaks once.
    let voice = fake.voice(&fx);
    let mut failures = BTreeMap::new();
    let written = embalm::eulogize(&fx.graveyard, &voice, &report.eulogies, &mut failures);
    assert_eq!(written, 1);
    assert_eq!(
        embalm::eulogize(&fx.graveyard, &voice, &report.eulogies, &mut failures),
        0
    );
    assert_eq!(fake.calls(), 1);
    assert_eq!(indexed(&fx, &ghost_id), EulogyState::Written);
    assert!(
        fake.read("stdin")
            .contains("You are Sir Testwell, a dwarf.")
    );
}
