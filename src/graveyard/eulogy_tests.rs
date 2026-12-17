//! Eulogies in temp dirs: the evidence, the cleaning, the states and reburial, with a stand-in
//! `claude` script and synthetic transcripts.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use serde_json::{Value, json};

use super::eulogy::{self, Alive, CALLS_FILE, CALLS_PER_HOUR, MAX_ATTEMPTS, NoCall, Spoken, Voice};
use super::tests::{Fixture, PANE, TOKEN, WT, cert, record, said, script, tool, user};
use super::*;

/// A stand-in for the Claude CLI: it saves its arguments and input next to itself, counts its
/// calls, then answers with `answer.json` and exits with the code in `status`.
struct FakeClaude {
    dir: tempfile::TempDir,
}

impl FakeClaude {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        script(
            dir.path(),
            "claude",
            "d=$(dirname \"$0\")\nprintf '%s\\n' \"$@\" > \"$d/args\"\necho >> \"$d/calls\"\n\
             cat > \"$d/stdin\"\ncat \"$d/answer.json\"\nexit \"$(cat \"$d/status\")\"\n",
        );
        let fake = Self { dir };
        fake.answer("Here lies Sir Testwell.\n\nHe fixed the login bug.");
        fake
    }

    fn answer(&self, text: &str) {
        let answer = json!({"is_error": false, "result": text, "total_cost_usd": 0.001});
        self.reply(answer, 0);
    }

    fn fail(&self) {
        self.reply(json!({"is_error": true, "result": "overloaded"}), 1);
    }

    fn reply(&self, answer: Value, status: i32) {
        fs::write(self.dir.path().join("answer.json"), answer.to_string()).unwrap();
        fs::write(self.dir.path().join("status"), status.to_string()).unwrap();
    }

    fn voice(&self, fx: &Fixture) -> Voice {
        Voice {
            claude: self.dir.path().join("claude"),
            home: fx.sources.data_dir.join("graveyard-eulogy"),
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

/// Buries a dwarf whose transcript holds `records`.
fn bury_records(fx: &Fixture, records: &[Value]) -> GhostRef {
    fx.transcript(WT, SESSION, records, tests::DIED - 1000);
    fx.map(&[(PANE, SESSION, "startup", 1000)]);
    fx.graveyard
        .bury(&cert(Agent::Claude), &fx.sources)
        .unwrap()
}

/// Buries a dwarf whose transcript holds a kickoff, a tool call and its output, a message
/// from the user with a token in it, and seven messages of its own.
fn buried(fx: &Fixture) -> GhostRef {
    bury_records(fx, &records())
}

fn records() -> Vec<Value> {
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
    records
}

/// Ghosts owed a eulogy now, whoever lives, whenever buried.
fn due(fx: &Fixture, since_ms: i64) -> Vec<String> {
    fx.graveyard
        .eulogies_due(10, Some(&Alive::default()), since_ms)
        .unwrap()
}

fn is_owed(fx: &Fixture, ghost_id: &str) -> bool {
    fx.graveyard
        .eulogy_owed(ghost_id, Some(&Alive::default()), i64::MIN)
        .unwrap()
}

/// Buries the dwarf again after a worktree removal, with nothing new.
fn rebury(fx: &Fixture) {
    let mut again = cert(Agent::Claude);
    again.cause = Cause::WorktreeRemoved;
    again.archive = Some("/archive/feature-x".into());
    again.died_at_ms = tests::DIED + 1000;
    fx.graveyard.bury(&again, &fx.sources).unwrap();
}

/// Buries the dwarf again after it said one more thing.
fn rebury_with_news(fx: &Fixture) {
    let mut records = records();
    records.push(said("2026-11-09T09:00:00Z", "One more thing."));
    fx.transcript(WT, SESSION, &records, tests::DIED - 500);
    let mut again = cert(Agent::Claude);
    again.died_at_ms = tests::DIED + 2000;
    fx.graveyard.bury(&again, &fx.sources).unwrap();
}

fn headline(fx: &Fixture) -> String {
    let filter = Filter {
        scope: super::Scope::Recent,
        query: None,
        repo: None,
        since_ms: None,
        cause: None,
        limit: 10,
    };
    fx.graveyard.lines(&filter).unwrap().remove(0).headline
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
    let ghost = bury_records(&fx, &records);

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
    let ghost = bury_records(
        &fx,
        &[
            user("2026-11-09T08:00:00Z", &dispatch),
            said("2026-11-09T08:05:00Z", "Done."),
        ],
    );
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
    assert_eq!(
        eulogy::clean("Here\u{202e}lies\u{200b} Bob\u{2066}.\u{600}\u{1d173}"),
        "Herelies Bob."
    );
}

#[test]
fn a_pending_ghost_whose_folder_is_gone_is_not_due() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    fs::remove_dir_all(&ghost.dir).unwrap();
    assert!(due(&fx, 0).is_empty());
}

#[test]
fn a_eulogy_goes_from_pending_to_written_through_the_sandboxed_call() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Pending);
    assert_eq!(due(&fx, 0), std::slice::from_ref(&ghost.ghost_id));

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
    assert!(due(&fx, 0).is_empty());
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
        // Pending, with the quill, while tries are left; failed once they run out.
        let state = if attempt < MAX_ATTEMPTS {
            EulogyState::Pending
        } else {
            EulogyState::Failed
        };
        let m = manifest(&fx, &ghost.ghost_id);
        assert_eq!((m.eulogy, m.eulogy_attempts), (state, attempt));
        assert_eq!(indexed(&fx, &ghost.ghost_id), state);
        let due = due(&fx, 0);
        assert_eq!(due.is_empty(), attempt == MAX_ATTEMPTS, "after {attempt}");
    }
    assert!(!ghost.dir.join("eulogy.md").exists());

    // Past its tries, a direct write still lands and becomes the headline.
    fake.answer("Here lies Sir Testwell, at last.");
    fx.graveyard
        .write_eulogy(&ghost.ghost_id, &fake.voice(&fx))
        .unwrap();
    assert_eq!(indexed(&fx, &ghost.ghost_id), EulogyState::Written);
    assert_eq!(headline(&fx), "Here lies Sir Testwell, at last.");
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
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Written);
    assert_eq!(
        fs::read_to_string(ghost.dir.join("eulogy.md")).unwrap(),
        "The eulogy.\n"
    );
    assert!(!is_owed(&fx, &ghost.ghost_id));
}

#[test]
fn the_window_runs_from_the_latest_burial_not_the_death() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    let buried_at = manifest(&fx, &ghost.ghost_id).buried_at_ms;
    // It died days before it was buried: the burial counts.
    assert!(buried_at > tests::DIED);
    assert_eq!(due(&fx, buried_at), [ghost.ghost_id]);
    assert!(due(&fx, buried_at + 1).is_empty());
}

#[test]
fn a_try_that_cannot_be_counted_is_never_paid_for() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    // Nothing can be written to the ghost dir, so not even the try is counted.
    fs::set_permissions(&ghost.dir, fs::Permissions::from_mode(0o500)).unwrap();
    let ids = [ghost.ghost_id.clone()];
    for _ in 0..MAX_ATTEMPTS + 2 {
        embalm::eulogize(&fx.graveyard, &fake.voice(&fx), &ids);
    }
    fs::set_permissions(&ghost.dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(fake.calls(), 0);
    let m = manifest(&fx, &ghost.ghost_id);
    assert_eq!((m.eulogy, m.eulogy_attempts), (EulogyState::Pending, 0));
}

#[test]
fn a_batch_stops_at_its_first_failure() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ids: Vec<String> = (0..3).map(|n| bury_dwarf(&fx, n, tests::DIED)).collect();
    fake.fail();
    embalm::eulogize(&fx.graveyard, &fake.voice(&fx), &ids);
    assert_eq!(fake.calls(), 1);
    assert_eq!(manifest(&fx, &ids[1]).eulogy_attempts, 0);
}

#[test]
fn a_reburial_with_news_gives_a_failed_eulogy_fresh_tries() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    fake.fail();
    for _ in 0..MAX_ATTEMPTS {
        let _ = fx.graveyard.write_eulogy(&ghost.ghost_id, &fake.voice(&fx));
    }
    assert!(!is_owed(&fx, &ghost.ghost_id));
    rebury_with_news(&fx);
    let m = manifest(&fx, &ghost.ghost_id);
    assert_eq!((m.eulogy, m.eulogy_attempts), (EulogyState::Pending, 0));
    assert!(is_owed(&fx, &ghost.ghost_id));
}

#[test]
fn a_eulogy_spoken_across_a_reburial_counts_only_for_the_same_context() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    let m = manifest(&fx, &ghost.ghost_id);
    let burial = m.reburied_at_ms.len();
    let spoken = |text: &str| {
        Ok(Spoken {
            text: text.into(),
            key: eulogy::context_key(&m),
        })
    };
    // Buried again with nothing new: the paid eulogy is kept.
    rebury(&fx);
    let recorded = fx
        .graveyard
        .record_eulogy(&ghost.ghost_id, burial, spoken("Kept."));
    assert_eq!(recorded.unwrap().as_deref(), Some("Kept."));
    let m2 = manifest(&fx, &ghost.ghost_id);
    assert_eq!(m2.eulogy_burial, Some(m2.reburied_at_ms.len()));

    // Buried again with news: that eulogy is for the burial before.
    rebury_with_news(&fx);
    let recorded = fx
        .graveyard
        .record_eulogy(&ghost.ghost_id, burial, spoken("Too old."));
    assert_eq!(recorded.unwrap(), None);
    let text = fs::read_to_string(ghost.dir.join("eulogy.md")).unwrap();
    assert_eq!(text, "Kept.\n");
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Pending);
}

#[test]
fn an_unchanged_reburial_after_failures_buys_no_more_tries() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    fake.fail();
    for _ in 0..MAX_ATTEMPTS {
        let _ = fx.graveyard.write_eulogy(&ghost.ghost_id, &fake.voice(&fx));
    }
    rebury(&fx);
    let m = manifest(&fx, &ghost.ghost_id);
    assert_eq!(m.eulogy_attempts, MAX_ATTEMPTS);
    assert!(!is_owed(&fx, &ghost.ghost_id));
    assert_eq!(indexed(&fx, &ghost.ghost_id), EulogyState::Failed);
    // News does.
    rebury_with_news(&fx);
    assert!(is_owed(&fx, &ghost.ghost_id));
}

#[test]
fn a_cli_burial_of_a_live_worktree_is_a_snapshot() {
    let fx = Fixture::new();
    fx.transcript(WT, SESSION, &records(), tests::DIED - 1000);
    fx.map(&[(PANE, SESSION, "startup", 1000)]);
    // What `graveyard bury --worktree` certifies: no terminal, only the worktree.
    let by_hand = DeathCertificate {
        node_id: format!("worktree:{WT}"),
        handle: None,
        cause: Cause::Manual,
        ..cert(Agent::Claude)
    };
    let ghost = fx.graveyard.bury(&by_hand, &fx.sources).unwrap();
    let owed = |alive: Alive| {
        fx.graveyard
            .eulogy_owed(&ghost.ghost_id, Some(&alive), i64::MIN)
            .unwrap()
    };
    let by_worktree = Alive {
        worktrees: [WT.to_owned()].into(),
        ..Alive::default()
    };
    let by_session = Alive {
        sessions: [SESSION.to_owned()].into(),
        ..Alive::default()
    };
    assert!(!owed(by_worktree));
    assert!(!owed(by_session));
    assert!(owed(Alive::default()));
}

#[test]
fn an_unusable_call_log_refuses_the_call() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    let voice = fake.voice(&fx);
    fs::create_dir_all(&voice.home).unwrap();
    let log = voice.home.join(CALLS_FILE);
    // Corrupt: refused, and the history isn't overwritten.
    fs::write(&log, "not json").unwrap();
    let err = fx
        .graveyard
        .write_eulogy(&ghost.ghost_id, &voice)
        .unwrap_err();
    assert!(
        matches!(err.downcast_ref(), Some(NoCall::Log(_))),
        "{err:#}"
    );
    assert_eq!(fs::read_to_string(&log).unwrap(), "not json");
    // Unreadable: refused too.
    fs::write(&log, "[]").unwrap();
    fs::set_permissions(&log, fs::Permissions::from_mode(0o000)).unwrap();
    let err = fx
        .graveyard
        .write_eulogy(&ghost.ghost_id, &voice)
        .unwrap_err();
    fs::set_permissions(&log, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(
        matches!(err.downcast_ref(), Some(NoCall::Log(_))),
        "{err:#}"
    );
    assert_eq!(fake.calls(), 0);
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy_attempts, 0);
}

#[test]
fn a_call_log_that_cannot_be_written_ends_the_batch() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ids: Vec<String> = (0..3).map(|n| bury_dwarf(&fx, n, tests::DIED)).collect();
    let voice = fake.voice(&fx);
    fs::create_dir_all(&voice.home).unwrap();
    fs::write(voice.home.join(CALLS_FILE), "[]").unwrap();
    fs::write(voice.home.join("calls.lock"), "").unwrap();
    // The log reads, but no new one can be written next to it.
    fs::set_permissions(&voice.home, fs::Permissions::from_mode(0o500)).unwrap();
    embalm::eulogize(&fx.graveyard, &voice, &ids);
    fs::set_permissions(&voice.home, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(fake.calls(), 0);
    assert_eq!(manifest(&fx, &ids[1]).eulogy_attempts, 0, "the batch ended");
}

#[test]
fn without_a_cli_a_pending_eulogy_settles() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    fx.graveyard.settle_eulogy(&ghost.ghost_id).unwrap();
    assert_eq!(indexed(&fx, &ghost.ghost_id), EulogyState::Failed);
}

#[test]
fn the_sweep_settles_every_pending_ghost_past_its_limit() {
    let fx = Fixture::new();
    let now = crate::control::server::now_ms();
    let recent: Vec<String> = (0..2)
        .map(|n| bury_dwarf(&fx, n, tests::DIED + 10 + n as i64))
        .collect();
    let old: Vec<String> = (5..7)
        .map(|n| bury_dwarf(&fx, n, tests::DIED + n as i64 - 10))
        .collect();
    for id in &old {
        backdate(&fx, id, 31);
    }
    let since = now - 30 * tests::DAY;
    let due = fx
        .graveyard
        .eulogies_due(1, Some(&Alive::default()), since)
        .unwrap();
    assert_eq!(due, [recent[1].as_str()]);
    // The old ones, behind the limit, are settled: no quill.
    for id in &old {
        assert_eq!(indexed(&fx, id), EulogyState::Failed);
    }
    assert_eq!(
        indexed(&fx, &recent[0]),
        EulogyState::Pending,
        "owed, still waiting"
    );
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

/// Moves a ghost's burial `days` back.
fn backdate(fx: &Fixture, ghost_id: &str, days: i64) {
    let ghost = fx.graveyard.get(ghost_id).unwrap().unwrap();
    let mut m = ghost.manifest;
    m.buried_at_ms -= days * tests::DAY;
    let path = ghost.dir.join("manifest.json");
    fs::write(path, serde_json::to_vec_pretty(&m).unwrap()).unwrap();
}

#[test]
fn a_reconcile_tick_retries_a_few_recent_burials_newest_first() {
    let fx = Fixture::new();
    let now = crate::control::server::now_ms();
    let alive = Alive::default();
    let ids: Vec<String> = (0..4)
        .map(|n| bury_dwarf(&fx, n, tests::DIED + n as i64))
        .collect();
    let old = bury_dwarf(&fx, 9, tests::DIED + 9);
    backdate(&fx, &old, 31);

    assert!(embalm::owed(&fx.graveyard, &[], false, Some(&alive), now).is_empty());
    let retried = embalm::owed(&fx.graveyard, &[], true, Some(&alive), now);
    assert_eq!(retried, [ids[3].as_str(), &ids[2], &ids[1]]);
    let buried = [ids[0].clone(), old.clone()];
    let with_new = embalm::owed(&fx.graveyard, &buried, true, Some(&alive), now);
    assert_eq!(with_new, [ids[0].as_str(), &ids[3], &ids[2], &ids[1]]);
}

#[test]
fn unchanged_context_is_never_paid_for_twice() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    fake.answer("The eulogy.");
    fx.graveyard
        .write_eulogy(&ghost.ghost_id, &fake.voice(&fx))
        .unwrap();
    // A worktree removal after the close: the same transcript, death and reports.
    rebury(&fx);
    let now = crate::control::server::now_ms();
    let ids = [ghost.ghost_id.clone()];
    assert!(embalm::owed(&fx.graveyard, &ids, true, Some(&Alive::default()), now).is_empty());
    embalm::eulogize(&fx.graveyard, &fake.voice(&fx), &ids);
    assert_eq!(fake.calls(), 1);
    // Settled at once: no quill for a eulogy nobody is writing.
    assert_eq!(indexed(&fx, &ghost.ghost_id), EulogyState::Written);
    assert_eq!(headline(&fx), "The eulogy.");
}

#[test]
fn living_dwarves_are_not_eulogized() {
    let fx = Fixture::new();
    fx.transcript(WT, SESSION, &records(), tests::DIED - 1000);
    fx.map(&[(PANE, SESSION, "startup", 1000)]);
    let snapshot = DeathCertificate {
        cause: Cause::Snapshot,
        ..cert(Agent::Claude)
    };
    let ghost = fx.graveyard.bury(&snapshot, &fx.sources).unwrap();
    let alive = Alive {
        nodes: ["term:t1".to_owned()].into(),
        ..Alive::default()
    };
    let owed = |alive: Option<&Alive>| {
        fx.graveyard
            .eulogy_owed(&ghost.ghost_id, alive, i64::MIN)
            .unwrap()
    };
    // Unknown while the terminal list isn't current: left pending, not settled.
    assert!(!owed(None));
    assert_eq!(indexed(&fx, &ghost.ghost_id), EulogyState::Pending);
    assert!(!owed(Some(&alive)), "a parked dwarf's snapshot");
    // Settled: no eulogy, so failed, and no quill.
    assert_eq!(indexed(&fx, &ghost.ghost_id), EulogyState::Failed);
    // Its dwarf gone, the snapshot is owed after all.
    assert!(owed(Some(&Alive::default())));

    // Buried by hand while it lives; once it is gone, it is owed.
    let manual = DeathCertificate {
        cause: Cause::Manual,
        died_at_ms: tests::DIED + 1000,
        ..cert(Agent::Claude)
    };
    fx.graveyard.bury(&manual, &fx.sources).unwrap();
    assert!(!owed(Some(&alive)));
    assert!(owed(Some(&Alive::default())));
}

#[test]
fn the_hourly_limit_holds_across_restarts() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    let voice = fake.voice(&fx);
    let now = crate::control::server::now_ms();
    fs::create_dir_all(&voice.home).unwrap();
    let spent = vec![now - 1000; CALLS_PER_HOUR];
    fs::write(
        voice.home.join(CALLS_FILE),
        serde_json::to_vec(&spent).unwrap(),
    )
    .unwrap();

    let err = fx
        .graveyard
        .write_eulogy(&ghost.ghost_id, &voice)
        .unwrap_err();
    assert!(
        matches!(err.downcast_ref(), Some(NoCall::Capped)),
        "{err:#}"
    );
    assert_eq!(fake.calls(), 0);
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy_attempts, 0);

    // Calls over an hour old don't count, nor calls from the future (the clock went back).
    let old: Vec<i64> = (0..CALLS_PER_HOUR as i64)
        .map(|n| match n % 2 {
            0 => now - 2 * 60 * 60 * 1000,
            _ => now + 2 * 60 * 60 * 1000,
        })
        .collect();
    fs::write(
        voice.home.join(CALLS_FILE),
        serde_json::to_vec(&old).unwrap(),
    )
    .unwrap();
    fx.graveyard.write_eulogy(&ghost.ghost_id, &voice).unwrap();
    assert_eq!(fake.calls(), 1);
}

#[test]
fn one_ghosts_own_failure_skips_only_that_ghost() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    let ids = ["claude:no-such-ghost".to_owned(), ghost.ghost_id.clone()];
    embalm::eulogize(&fx.graveyard, &fake.voice(&fx), &ids);
    assert_eq!(fake.calls(), 1);
    assert_eq!(indexed(&fx, &ghost.ghost_id), EulogyState::Written);
}

#[test]
fn an_old_eulogy_stays_shown_through_failed_rewrites() {
    let fx = Fixture::new();
    let fake = FakeClaude::new();
    let ghost = buried(&fx);
    fake.answer("The first eulogy.");
    fx.graveyard
        .write_eulogy(&ghost.ghost_id, &fake.voice(&fx))
        .unwrap();
    rebury_with_news(&fx);
    fake.fail();
    for _ in 0..MAX_ATTEMPTS {
        let _ = fx.graveyard.write_eulogy(&ghost.ghost_id, &fake.voice(&fx));
        assert_eq!(headline(&fx), "The first eulogy.");
    }
    // Out of tries: settled as written, since the old one stands.
    assert!(due(&fx, 0).is_empty());
    assert_eq!(indexed(&fx, &ghost.ghost_id), EulogyState::Written);
    let detail = fx.graveyard.detail(&ghost.ghost_id).unwrap();
    assert_eq!(detail.eulogy.as_deref(), Some("The first eulogy."));
}

#[test]
fn the_last_words_survive_a_full_input() {
    let fx = Fixture::new();
    let ghost = buried(&fx);
    let mut m = manifest(&fx, &ghost.ghost_id);
    m.label = "l".repeat(20_000);
    m.death.last_status = Some("s".repeat(20_000));
    m.links.prs = (0..2_000)
        .map(|n| format!("https://github.com/acme/app/pull/{n}"))
        .collect();
    m.reports = (0..20)
        .map(|n| manifest::ReportLine {
            at_ms: tests::DIED + n,
            kind: "done".into(),
            summary: "r".repeat(2_000),
            url: None,
        })
        .collect();
    let evidence = eulogy::evidence(&ghost.dir, &m);
    assert!(evidence.chars().count() <= 60_000, "{}", evidence.len());
    assert!(
        evidence.contains("Progress note number-7."),
        "the last words"
    );
    assert!(evidence.contains("You are Sir Testwell"), "the kickoff");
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

    rebury_with_news(&fx);
    assert_eq!(manifest(&fx, &ghost.ghost_id).eulogy, EulogyState::Pending);
    assert_eq!(headline(&fx), "The first eulogy.", "shown while rewritten");
    assert!(due(&fx, 0).contains(&ghost.ghost_id));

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
    // The certificate is queued, not buried: the job buries it.
    let queue = queue::Queue::in_dir(&fx.sources.data_dir);
    queue
        .push(vec![queue::Entry::new(cert(Agent::Claude), tests::DIED)])
        .unwrap();
    let report = embalm::run(&embalm::Job {
        data_dir: fx.sources.data_dir.clone(),
        root: Some(fx.graveyard.root().to_path_buf()),
        sources: fx.sources.clone(),
        // A stale terminal list doesn't hold up a closed dwarf's eulogy.
        inputs: reconcile::Inputs::default(),
        now_ms: tests::DIED + embalm::GRACE_MS,
    });
    let ghost_id = format!("claude:{SESSION}");
    assert_eq!(report.buried, std::slice::from_ref(&ghost_id));
    assert_eq!(report.eulogies, std::slice::from_ref(&ghost_id));

    // What the eulogist does with them; asked twice, it speaks once.
    let voice = fake.voice(&fx);
    embalm::eulogize(&fx.graveyard, &voice, &report.eulogies);
    embalm::eulogize(&fx.graveyard, &voice, &report.eulogies);
    assert_eq!(fake.calls(), 1);
    assert_eq!(indexed(&fx, &ghost_id), EulogyState::Written);
    assert!(
        fake.read("stdin")
            .contains("You are Sir Testwell, a dwarf.")
    );
}
