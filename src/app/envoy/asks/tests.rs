use super::*;
use crate::agent_reports::envoy::ask_report;
use crate::envoy::channel::{EventKind, SendReceipt};
use crossbeam_channel::{Receiver, Sender};

const ROOT: &str = "1791300000.100000";
const THREAD: &str = "C123:1791300000.100000";
/// The ask, a minute after the thread's root.
const ASKED: i64 = 1_791_300_060_000;
const KARL: &str = "UKARL";
const MINUTE: i64 = 60_000;

fn message(ts: &str, user: &str, text: &str) -> InboundEvent {
    InboundEvent {
        channel_kind: "slack".into(),
        conversation: "C123".into(),
        ts: ts.into(),
        thread_ts: Some(ROOT.into()),
        user: user.into(),
        user_name: user.into(),
        text: text.into(),
        kind: EventKind::ThreadReply,
        permalink: None,
        email: None,
    }
}

fn sent(ts: &str, automatic: bool) -> Draft {
    let mut draft = Draft::reply(
        ReplyTo {
            conversation: "C123".into(),
            ts: ROOT.into(),
        },
        Some(ROOT.into()),
        "Answer".into(),
        "Asked".into(),
        0,
    );
    draft.status = DraftStatus::Sent;
    draft.automatic = automatic;
    draft.receipt = Some(SendReceipt {
        conversation: "C123".into(),
        ts: ts.into(),
    });
    draft
}

fn signed(text: &str) -> String {
    format!(
        "{text}\n{}",
        crate::envoy::message::Attribution::Automatic.footer()
    )
}

#[test]
fn only_the_users_own_reply_after_the_ask_counts() {
    let since = ASKED;
    let replied = |thread: &[InboundEvent], drafts: &[Draft]| replied(since, KARL, thread, drafts);
    let root = message(ROOT, "UASKER", "Can you check?");
    let after = "1791300120.000001";
    assert!(
        replied(&[root.clone(), message(after, "ukarl", "Done")], &[]),
        "member ids compare without case"
    );
    assert!(
        !replied(
            &[root.clone(), message("1791300030.000001", KARL, "Soon")],
            &[]
        ),
        "a reply before the ask"
    );
    assert!(!replied(
        &[root.clone(), message(after, "UOTHER", "Done")],
        &[]
    ));
    assert!(
        !super::replied(
            1_791_300_180_000,
            KARL,
            &[root.clone(), message(after, KARL, "Done")],
            &[]
        ),
        "a reply before the ask was restored"
    );
    let mut long = message(after, KARL, &"x".repeat(4_000));
    long.text.push_str(crate::envoy::slack::flatten::CUT);
    assert!(
        !replied(&[root.clone(), long], &[]),
        "a cut text may have lost its signature"
    );
    let auto = message(after, KARL, &signed("Checked: it shipped."));
    assert!(
        !replied(&[root.clone(), auto.clone()], &[sent(after, true)]),
        "an automatic reply posted as the user"
    );
    assert!(
        !replied(&[root.clone(), auto.clone()], &[]),
        "an agent posting as the user, or a send whose receipt hasn't landed"
    );
    assert!(
        replied(&[root.clone(), auto], &[sent(after, false)]),
        "a draft the user sent"
    );
    assert!(!super::replied(
        since,
        "",
        &[root, message(after, "", "x")],
        &[]
    ));
}

struct Rig {
    _dir: tempfile::TempDir,
    core: AppEnvoy,
    attention: AttentionQueue,
    commands: Receiver<Work>,
    updates: Sender<Update>,
}

impl Rig {
    fn new(asks: &[(&str, &str, i64)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join(crate::agent_reports::FILE)).unwrap();
        for (i, (question, thread, at)) in asks.iter().enumerate() {
            let mut report = ask_report(question, json!({"thread": thread}), *at);
            report.envoy.as_mut().unwrap().notification_id = Some(9 + i as u64);
            store.accept(report).unwrap();
        }
        drop(store);
        let mut core = AppEnvoy::load(dir.path().into());
        let (worker, commands, updates) = Worker::test_pair();
        core.worker = Some(worker);
        core.handle = Some("term_envoy".into());
        core.user_id = Some(KARL.into());
        let attention = AttentionQueue::load(dir.path().join(crate::attention::FILE));
        Self {
            _dir: dir,
            core,
            attention,
            commands,
            updates,
        }
    }

    /// Asks the core for its next read; the item and thread ts it asked for.
    fn read(&mut self, now: i64) -> Option<(String, String)> {
        self.core
            .read_ask_threads(self.attention.ordered_entries(), now);
        self.commands.try_iter().find_map(|work| match work {
            Work::AskThread { item, thread } => Some((item, thread.split_once(':')?.1.to_owned())),
            _ => None,
        })
    }

    /// The worker's read of thread `ts`: its messages, and its root as Slack's `thread_ts` names it.
    fn answer(
        &mut self,
        item: &str,
        ts: &str,
        thread: Vec<InboundEvent>,
        now: i64,
    ) -> Option<Vec<u64>> {
        let root = thread
            .iter()
            .find(|e| e.ts == ts)
            .and_then(|e| e.thread_ts.clone())
            .unwrap_or_else(|| ts.to_owned());
        self.updates
            .send(Update::AskThread(ThreadRead {
                item: item.into(),
                thread: format!("C123:{ts}"),
                result: Ok((root, thread)),
            }))
            .unwrap();
        self.core.poll_updates();
        self.core
            .apply_thread_reads(&mut self.attention, now)
            .unwrap()
    }

    fn open(&self) -> Vec<Report> {
        open_asks(self.attention.ordered_entries())
            .cloned()
            .collect()
    }
}

#[test]
fn a_reply_by_the_user_expires_the_ask_and_retires_its_alert() {
    let mut rig = Rig::new(&[("Ship it?", THREAD, ASKED)]);
    let (item, ts) = rig.read(ASKED + MINUTE).unwrap();
    assert_eq!(ts, ROOT);
    let quiet = vec![message(ROOT, "UASKER", "Ship it?")];
    assert_eq!(rig.answer(&item, &ts, quiet, ASKED + MINUTE), None);
    assert_eq!(rig.open().len(), 1);
    rig.core.replies.due.insert(THREAD.into());
    let (item, ts) = rig.read(ASKED + 2 * MINUTE).unwrap();
    let replied = vec![
        message(ROOT, "UASKER", "Ship it?"),
        message("1791300150.000001", KARL, "Shipped"),
    ];
    assert_eq!(
        rig.answer(&item, &ts, replied, ASKED + 2 * MINUTE),
        Some(vec![9])
    );
    assert!(rig.open().is_empty());
    let expired = &rig.attention.expired()[0];
    assert_eq!(expired.report.id, item);
    assert_eq!(expired.reason, ExpiryReason::KarlReplied);
}

#[test]
fn a_reply_ts_ask_moves_to_its_root_and_folds_into_the_root_ask() {
    let reply = "1791300050.000200";
    let mut rig = Rig::new(&[
        ("First question", THREAD, ASKED),
        (
            "Rewritten question",
            &format!("C123:{reply}"),
            ASKED + MINUTE,
        ),
    ]);
    let first = rig
        .open()
        .into_iter()
        .find(|r| r.summary == "First question")
        .unwrap()
        .id;
    let mut asked = Vec::new();
    for at in [0, 2_000] {
        let (item, ts) = rig.read(ASKED + 2 * MINUTE + at).unwrap();
        let answer = vec![
            message(ROOT, "UASKER", "Root"),
            message(reply, "UASKER", "Follow-up"),
        ];
        let changed = rig.answer(&item, &ts, answer, ASKED + 2 * MINUTE + at);
        asked.push((ts, changed));
    }
    asked.sort();
    assert_eq!(asked[0], (ROOT.to_owned(), None));
    assert_eq!(
        asked[1],
        (reply.to_owned(), Some(vec![9])),
        "the replaced card's alert retires"
    );
    let open = rig.open();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].id, first, "the oldest ask's id survives");
    assert_eq!(open[0].summary, "Rewritten question");
    assert_eq!(
        open[0].envoy.as_ref().unwrap().thread.as_deref(),
        Some(THREAD)
    );
}

#[test]
fn each_thread_is_read_at_most_every_half_hour_unless_it_moves() {
    let mut rig = Rig::new(&[
        ("One?", THREAD, ASKED),
        ("Two?", "C123:1791300001.000001", ASKED),
    ]);
    let start = ASKED + MINUTE;
    let (a, a_ts) = rig.read(start).unwrap();
    assert_eq!(rig.read(start + 1_000), None, "one read at a time");
    rig.answer(&a, &a_ts, Vec::new(), start + 1_000);
    assert_eq!(
        rig.read(start + READ_SPACING_MS - 1),
        None,
        "reads are spaced"
    );
    let (b, b_ts) = rig.read(start + READ_SPACING_MS).unwrap();
    assert_ne!(a, b);
    rig.answer(&b, &b_ts, Vec::new(), start + READ_SPACING_MS);
    for at in (3_000..20 * MINUTE).step_by(7_000) {
        assert_eq!(
            rig.read(start + at),
            None,
            "nothing is due within half an hour"
        );
    }
    // An inbox event in a's thread makes it due at once.
    let mut event = message("1791300400.000001", "UASKER", "Any news?");
    event.thread_ts = Some(a_ts.clone());
    let mut inbox = rig.core.inbox().clone();
    inbox.insert(event.clone());
    rig.core.merge_polled(inbox, vec![event]);
    let at = start + 20 * MINUTE;
    assert_eq!(
        rig.read(at).map(|r| r.0),
        Some(a.clone()),
        "an event in the thread"
    );
    rig.answer(&a, &a_ts, Vec::new(), at);
    assert_eq!(rig.read(at + READ_SPACING_MS), None);
    assert_eq!(
        rig.read(start + READ_SPACING_MS + READ_EVERY_MS)
            .map(|r| r.0),
        Some(b),
        "half an hour after its last read"
    );
}

#[test]
fn reads_wait_for_a_live_envoy_and_the_users_id() {
    let mut rig = Rig::new(&[("One?", THREAD, ASKED)]);
    rig.core.handle = None;
    assert_eq!(rig.read(ASKED), None);
    rig.core.handle = Some("term_envoy".into());
    rig.core.user_id = Some(String::new());
    assert_eq!(rig.read(ASKED), None);
    rig.core.user_id = Some(KARL.into());
    assert!(rig.read(ASKED).is_some());
}

#[test]
fn asks_list_close_and_show_expired_with_reason_and_note() {
    let mut rig = Rig::new(&[("Ship it?", THREAD, ASKED)]);
    let now = ASKED + 2 * 3_600_000;
    let listed = rig.core.list_asks(&json!({}), now).unwrap();
    let ask = &listed["asks"][0];
    assert_eq!(listed["asks"].as_array().unwrap().len(), 1);
    assert_eq!(ask["question"], "Ship it?");
    assert_eq!(ask["thread"], THREAD);
    assert_eq!(ask["age"], "age 2h");
    assert!(listed.get("expired").is_none());
    let id = ask["item_id"].as_str().unwrap().to_owned();
    let (closed, alert) = rig
        .core
        .close_ask(
            &json!({"item_id": id, "reason": "answered", "note": " Answered in the thread "}),
            &mut rig.attention,
            now,
        )
        .unwrap();
    assert_eq!(closed["reason"], "answered");
    assert_eq!(alert, Some(9));
    assert!(rig.open().is_empty(), "the attention list drops it at once");
    let listed = rig
        .core
        .list_asks(&json!({"include_expired": true}), now)
        .unwrap();
    assert!(listed["asks"].as_array().unwrap().is_empty());
    let expired = &listed["expired"][0];
    assert_eq!(expired["item_id"], id);
    assert_eq!(expired["reason"], "answered");
    assert_eq!(expired["note"], "Answered in the thread");
    assert_eq!(expired["restorable"], true);
    assert!(
        rig.core
            .close_ask(
                &json!({"item_id": id, "reason": "moot"}),
                &mut rig.attention,
                now
            )
            .unwrap_err()
            .contains("No open Envoy ask")
    );
}

#[test]
fn closing_a_listed_revision_refuses_a_newer_question() {
    let mut rig = Rig::new(&[("Ship it?", THREAD, ASKED)]);
    let listed = rig.core.list_asks(&json!({}), ASKED).unwrap();
    let (id, revision) = (
        &listed["asks"][0]["item_id"],
        &listed["asks"][0]["revision"],
    );
    let stale = json!({"item_id": id, "revision": "older", "reason": "moot"});
    assert!(
        rig.core
            .close_ask(&stale, &mut rig.attention, ASKED)
            .unwrap_err()
            .contains("changed since you listed it")
    );
    let current = json!({"item_id": id, "revision": revision, "reason": "moot"});
    assert!(
        rig.core
            .close_ask(&current, &mut rig.attention, ASKED)
            .is_ok()
    );
}

fn refused(rig: &mut Rig, args: Value) -> String {
    rig.core
        .close_ask(&args, &mut rig.attention, ASKED)
        .map(|_| ())
        .unwrap_err()
}

#[test]
fn closing_refuses_bad_reasons_long_notes_other_items_and_queued_answers() {
    let mut rig = Rig::new(&[("Ship it?", THREAD, ASKED)]);
    let id = rig.open()[0].id.clone();
    assert!(
        refused(&mut rig, json!({"item_id": id, "reason": "idle"}))
            .contains("answered, moot or superseded")
    );
    assert!(
        refused(
            &mut rig,
            json!({"item_id": id, "reason": "moot", "note": "x".repeat(301)})
        )
        .contains("300")
    );
    assert!(refused(&mut rig, json!({"reason": "moot"})).contains("item_id"));
    let path = rig.core.answers.path.clone();
    let mut store = Store::open(&path).unwrap();
    let report = Report::new(
        &json!({"kind": "question", "summary": "Plain report"}),
        crate::review::mark::Origin {
            terminal_handle: Some("term_agent".into()),
            ..Default::default()
        },
        ASKED,
    )
    .unwrap();
    let plain = report.id.clone();
    store.accept(report).unwrap();
    let revision = store.reports[0].envoy.as_ref().unwrap().revision.clone();
    store
        .queue_envoy_answer(
            &id,
            &revision,
            crate::agent_reports::EnvoyAnswer {
                answer: "yes".into(),
                text: String::new(),
            },
            ASKED,
        )
        .unwrap();
    drop(store);
    rig.attention.reload_reports().unwrap();
    assert!(
        refused(&mut rig, json!({"item_id": plain, "reason": "moot"}))
            .contains("No open Envoy ask")
    );
    assert!(
        refused(&mut rig, json!({"item_id": id, "reason": "moot"}))
            .contains("waiting for delivery")
    );
    assert_eq!(rig.open().len(), 1);
}

#[test]
fn thread_reads_are_limited_to_asks_threads() {
    let rig = Rig::new(&[("Ship it?", THREAD, ASKED)]);
    let call = |thread: &str| {
        let (reply, rx) = Reply::pair();
        rig.core
            .envoy_thread(&json!({"thread": thread}), &rig.attention, reply);
        (
            rx.try_recv().ok(),
            rig.commands.try_iter().collect::<Vec<_>>(),
        )
    };
    for bad in ["C123", "C123:soon", "nope:1791300000.1"] {
        let (result, work) = call(bad);
        assert!(result.unwrap().is_err(), "{bad}");
        assert!(work.is_empty());
    }
    let (result, work) = call("C999:1791300000.100000");
    assert!(
        result
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("Not an ask's thread"),
        "a thread no ask names"
    );
    assert!(work.is_empty());
    let (result, work) = call("C123:1791300000.1");
    assert!(result.is_none(), "the worker answers");
    assert!(matches!(
        work.as_slice(),
        [Work::ThreadAt { conversation, ts, .. }] if conversation == "C123" && ts == ROOT
    ));
}

#[test]
fn a_reply_from_the_users_mail_address_expires_an_ask_on_a_mail_thread() {
    let thread = format!("gmail_18c0a0:{ROOT}");
    let mut rig = Rig::new(&[("Answer Avery?", &thread, ASKED)]);
    rig.core.inbox.gmail.address = "karl@example.com".into();
    let (item, ts) = rig.read(ASKED + MINUTE).unwrap();
    assert_eq!(ts, ROOT);
    let mail = |ts: &str, user: &str| InboundEvent {
        channel_kind: "gmail".into(),
        conversation: "gmail_18c0a0".into(),
        kind: EventKind::Email,
        ..message(ts, user, "Thanks, sent it over")
    };
    let read = |thread_messages| {
        Update::AskThread(ThreadRead {
            item: item.clone(),
            thread: thread.clone(),
            result: Ok((ROOT.into(), thread_messages)),
        })
    };
    let after = "1791300150.000001";
    rig.updates
        .send(read(vec![
            mail(ROOT, "avery@example.org"),
            mail(after, KARL),
        ]))
        .unwrap();
    rig.core.poll_updates();
    assert_eq!(
        rig.core
            .apply_thread_reads(&mut rig.attention, ASKED + 2 * MINUTE)
            .unwrap(),
        None,
        "the Slack id is no one in a mail thread"
    );
    rig.updates
        .send(read(vec![
            mail(ROOT, "avery@example.org"),
            mail(after, "karl@example.com"),
        ]))
        .unwrap();
    rig.core.poll_updates();
    assert_eq!(
        rig.core
            .apply_thread_reads(&mut rig.attention, ASKED + 2 * MINUTE)
            .unwrap(),
        Some(vec![9])
    );
    assert_eq!(rig.attention.expired()[0].reason, ExpiryReason::KarlReplied);
}
