use super::*;
use crate::agent_reports::{Store, envoy::ask_report};
use crate::attention::AttentionQueue;

const HOUR: i64 = 3_600_000;
/// 2026-11-09T00:00:00Z.
const DAY0: i64 = 1_794_182_400_000;
const DAY: i64 = 24 * HOUR;

fn date(text: &str) -> Date {
    text.parse().unwrap()
}

struct Rig {
    dir: tempfile::TempDir,
    core: AppEnvoy,
    attention: AttentionQueue,
}

impl Rig {
    fn new(open_ask: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        if open_ask {
            Store::open(&dir.path().join(crate::agent_reports::FILE))
                .unwrap()
                .accept(ask_report(
                    "Still needed?",
                    json!({"thread": "C123:1791300000.1"}),
                    DAY0 - DAY,
                ))
                .unwrap();
        }
        let mut core = AppEnvoy::load(dir.path().into());
        core.handle = Some("term_envoy".into());
        core.recheck.tz = TimeZone::UTC;
        core.recheck.session_ready = true;
        // Polled without a user id: no thread read can hold the recheck.
        core.replies.polled = true;
        let attention = AttentionQueue::load(dir.path().join(crate::attention::FILE));
        Self {
            dir,
            core,
            attention,
        }
    }

    fn due(&mut self, now: i64) -> bool {
        self.core.recheck_due(self.attention.ordered_entries(), now)
    }

    /// Types what is due; the recheck line, if that was it.
    fn type_next(&mut self, now: i64) -> Option<String> {
        let mut typed = None;
        self.core
            .type_next(self.attention.ordered_entries(), &[], now, |action| {
                if let Action::Send { input, .. } = &action {
                    typed = input.text.clone();
                }
                7
            });
        typed.filter(|_| self.core.recheck.forwarding.is_some())
    }

    fn typed(&mut self, ok: bool, now: i64) {
        let (id, _) = self.core.recheck.forwarding.expect("recheck typed");
        self.core.typed_done(
            &ActionResult {
                prompt_outcome: None,
                id,
                action: Action::Send {
                    handle: "term_envoy".into(),
                    input: TerminalInput::line("x"),
                },
                outcome: if ok { Ok(()) } else { Err("busy".into()) },
                note: None,
            },
            now,
            |_| {},
        );
    }

    fn saved(&self) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join(FILE)).ok()
    }
}

#[test]
fn the_slot_is_the_latest_local_hour_at_or_before_now() {
    let utc = TimeZone::UTC;
    assert_eq!(slot(DAY0 + 7 * HOUR - 1, &utc, 7), Some(date("2026-11-08")));
    assert_eq!(slot(DAY0 + 7 * HOUR, &utc, 7), Some(date("2026-11-09")));
    assert_eq!(slot(DAY0 + 23 * HOUR, &utc, 30), Some(date("2026-11-09")));
    let stockholm = TimeZone::get("Europe/Stockholm").unwrap();
    assert_eq!(
        slot(DAY0 + 6 * HOUR, &stockholm, 7),
        Some(date("2026-11-09")),
        "06:00Z is 07:00 in Stockholm"
    );
}

#[test]
fn the_recheck_is_typed_once_a_day_from_the_hour() {
    let mut rig = Rig::new(true);
    rig.core.recheck.last_slot = Some(date("2026-11-08"));
    assert!(!rig.due(DAY0 + 7 * HOUR - 1), "not before the hour");
    assert_eq!(rig.type_next(DAY0 + 7 * HOUR - 1), None);
    assert!(rig.due(DAY0 + 7 * HOUR));
    let line = rig.type_next(DAY0 + 7 * HOUR).unwrap();
    assert!(line.starts_with("Envoy recheck: 1 open ask. "), "{line}");
    assert!(line.contains("envoy_asks") && line.contains("envoy_close_ask"));
    assert!(!rig.due(DAY0 + 7 * HOUR), "typing");
    rig.typed(true, DAY0 + 7 * HOUR);
    assert_eq!(
        rig.saved().as_deref(),
        Some(r#"{"last_slot":"2026-11-09"}"#)
    );
    for at in [
        DAY0 + 7 * HOUR + 1,
        DAY0 + 23 * HOUR,
        DAY0 + DAY + 7 * HOUR - 1,
    ] {
        assert!(!rig.due(at), "{at}");
        assert_eq!(rig.type_next(at), None);
    }
    assert!(rig.due(DAY0 + DAY + 7 * HOUR), "the next day's hour");
}

#[test]
fn a_day_with_no_open_ask_is_done_without_typing() {
    let mut rig = Rig::new(false);
    assert!(!rig.due(DAY0 + 8 * HOUR));
    assert_eq!(rig.type_next(DAY0 + 8 * HOUR), None);
    assert_eq!(
        rig.saved().as_deref(),
        Some(r#"{"last_slot":"2026-11-09"}"#)
    );
}

#[test]
fn a_closed_gate_or_failed_typing_defers_without_marking_the_day() {
    let mut rig = Rig::new(true);
    rig.core.recheck.last_slot = Some(date("2026-11-08"));
    let now = DAY0 + 8 * HOUR;
    rig.core.handle = None;
    assert_eq!(rig.type_next(now), None, "no live Envoy");
    rig.core.handle = Some("term_envoy".into());
    rig.core.forward_after_ms = now + 1;
    assert_eq!(rig.type_next(now), None, "held after a reset or failure");
    rig.core.forward_after_ms = 0;
    rig.core.feedback_forwarding = Some((3, "draft".into(), 1));
    assert_eq!(rig.type_next(now), None, "another line in flight");
    rig.core.feedback_forwarding = None;
    assert!(rig.due(now), "still due");
    assert_eq!(rig.saved(), None);
    rig.type_next(now).unwrap();
    rig.typed(false, now);
    assert_eq!(rig.saved(), None);
    assert!(!rig.due(now + 59_999), "retries after a minute");
    assert!(rig.due(now + 60_000));
}

#[test]
fn a_missed_day_runs_at_the_next_chance_and_the_setting_turns_it_off() {
    let mut rig = Rig::new(true);
    rig.core.recheck.last_slot = Some(date("2026-11-07"));
    let early = DAY0 + 5 * HOUR;
    assert!(rig.due(early), "the 8th's recheck was missed");
    rig.type_next(early).unwrap();
    rig.typed(true, early);
    assert_eq!(rig.core.recheck.last_slot, Some(date("2026-11-08")));
    assert!(!rig.due(early + HOUR));
    assert!(rig.due(DAY0 + 7 * HOUR), "today's recheck still runs");
    rig.core.settings.ask_recheck = false;
    assert!(!rig.due(DAY0 + 7 * HOUR));
    rig.core.settings.ask_recheck = true;
    rig.core.recheck.last_slot = None;
    assert!(
        rig.due(DAY0 + HOUR),
        "a first start runs at the first chance"
    );
}

#[test]
fn the_recheck_waits_for_a_session_with_the_tools_and_the_first_reads() {
    let mut rig = Rig::new(true);
    rig.core.recheck.last_slot = Some(date("2026-11-08"));
    let now = DAY0 + 8 * HOUR;
    rig.core.recheck.session_ready = false;
    assert!(!rig.due(now), "an Envoy launched before the ask tools");
    rig.core.recheck.session_ready = true;
    rig.core.replies.polled = false;
    assert!(!rig.due(now), "the user's id may still come");
    rig.core.user_id = Some("UKARL".into());
    let (worker, commands, updates) = Worker::test_pair();
    rig.core.worker = Some(worker);
    assert!(!rig.due(now), "the ask's thread is not read yet");
    rig.core
        .read_ask_threads(rig.attention.ordered_entries(), now);
    let Some(Work::AskThread { item, thread }) = commands.try_iter().next() else {
        panic!("a thread read");
    };
    assert!(!rig.due(now), "the read is running");
    let root = thread.split_once(':').unwrap().1.to_owned();
    updates
        .send(Update::AskThread(crate::envoy::worker::ThreadRead {
            item,
            thread,
            result: Ok((root, Vec::new())),
        }))
        .unwrap();
    rig.core.poll_updates();
    assert!(!rig.due(now), "the read waits to be applied");
    rig.core
        .apply_thread_reads(&mut rig.attention, now)
        .unwrap();
    assert!(rig.due(now));
}
