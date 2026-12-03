use super::*;
use crate::agent_reports::{ENVOY_FILE, EnvoyAnswer, FILE, envoy::EnvoyDraftItem};
use crate::envoy::channel::{EventKind, InboundEvent};
use crate::envoy::drafts::{Draft, ReplyTo};
use crate::wrap_up::DAY_MS;
use serde_json::json;

const ROOT: &str = "C123:1791300000.100000";

fn ask(question: &str, extra: serde_json::Value, at: i64, inbox: Option<&Inbox>) -> Report {
    let mut report = super::super::ask_report(question, extra, at);
    if let Some(inbox) = inbox {
        report.envoy.as_mut().unwrap().rekey(&inbox_roots(inbox));
    }
    report
}

fn thread_ask(question: &str, thread: &str, at: i64) -> Report {
    ask(question, json!({"thread": thread}), at, None)
}

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join(FILE)).unwrap();
    (dir, store)
}

fn open(store: &Store) -> Vec<&Report> {
    store.reports.iter().filter(|r| is_open_ask(r)).collect()
}

fn revision(report: &Report) -> String {
    report.envoy.as_ref().unwrap().revision.clone()
}

fn answer(store: &mut Store, report: &Report, now: i64) {
    store
        .queue_envoy_answer(
            &report.id,
            &revision(report),
            EnvoyAnswer {
                answer: "yes".into(),
                text: String::new(),
            },
            now,
        )
        .unwrap();
}

fn draft_item(id: &str, created_ms: i64) -> EnvoyDraftItem {
    EnvoyDraftItem {
        payload_ref: id.into(),
        revision: 0,
        destination: "C123".into(),
        first_line: "Draft".into(),
        created_ms,
    }
}

fn reply_inbox(reply_ts: &str) -> Inbox {
    let mut inbox = Inbox::default();
    inbox.insert(InboundEvent {
        channel_kind: "channel".into(),
        conversation: "C123".into(),
        ts: reply_ts.into(),
        thread_ts: Some("1791300000.100000".into()),
        user: "U2".into(),
        user_name: "Colleague".into(),
        text: "A reply".into(),
        kind: EventKind::ThreadReply,
        permalink: None,
        email: None,
    });
    inbox
}

#[test]
fn canonical_threads() {
    for (thread, expected) in [
        ("C123:1791300000.1", ROOT),
        ("C123:1791300000.100000", ROOT),
        ("C123:1791300000", "C123:1791300000.000000"),
        ("C123:1791300000.000001", "C123:1791300000.000001"),
    ] {
        assert_eq!(
            canonical_thread(thread, &no_roots).as_deref(),
            Some(expected)
        );
    }
    let inbox = reply_inbox("1791300050.000200");
    let roots = inbox_roots(&inbox);
    assert_eq!(
        canonical_thread("C123:1791300050.0002", &roots).as_deref(),
        Some(ROOT)
    );
    assert_eq!(
        canonical_thread("C999:1791300050.0002", &roots).as_deref(),
        Some("C999:1791300050.000200")
    );
}

#[test]
fn an_ask_in_the_same_thread_supersedes_the_open_one_under_every_ts_spelling() {
    for (first, second) in [
        ("C123:1791300000.100000", "C123:1791300000.100000"),
        ("C123:1791300000.100000", "C123:1791300000.1"),
        ("C123:1791300000.1", "C123:1791300000.100000"),
        ("C123:1791300000", "C123:1791300000.000000"),
    ] {
        let (_dir, mut store) = store();
        let mut old = thread_ask("Old?", first, 10);
        old.envoy.as_mut().unwrap().notification_id = Some(7);
        let (id, old_revision) = (old.id.clone(), revision(&old));
        store.upsert_envoy(old).unwrap();
        let (new, alerts) = store.upsert_envoy(thread_ask("New?", second, 20)).unwrap();
        assert_eq!(
            (new.id.as_str(), alerts.as_slice()),
            (id.as_str(), &[7][..])
        );
        assert_eq!(open(&store).len(), 1, "{first} {second}");
        assert_eq!(open(&store)[0].summary, "New?");
        let meta = store.asks.meta(open(&store)[0]);
        assert_eq!((meta.created_ms, meta.last_activity_ms), (10, 20));
        let [superseded] = &store.asks.expired[..] else {
            panic!("one superseded record")
        };
        assert_eq!(
            (
                superseded.reason,
                superseded.absorbed,
                superseded.expired_at_ms
            ),
            (ExpiryReason::Superseded, true, 20)
        );
        assert_eq!(superseded.report.summary, "Old?");
        assert!(
            store.restore(&id, &old_revision, 30).is_err(),
            "its id lives on in the open card"
        );
    }
    let (_dir, mut store) = store();
    store
        .accept(thread_ask("One?", "C123:1791300000.1", 1))
        .unwrap();
    store
        .accept(thread_ask("Other?", "C123:1791300000.000001", 2))
        .unwrap();
    assert_eq!(open(&store).len(), 2);
}

#[test]
fn a_reply_ts_the_inbox_knows_supersedes_the_root_ask() {
    let (_dir, mut store) = store();
    store.accept(thread_ask("Root?", ROOT, 1)).unwrap();
    let inbox = reply_inbox("1791300050.000200");
    let reply = ask(
        "Reply?",
        json!({"thread": "C123:1791300050.0002"}),
        2,
        Some(&inbox),
    );
    store.upsert_envoy(reply).unwrap();
    let [card] = &open(&store)[..] else {
        panic!("one open ask")
    };
    assert_eq!(card.envoy.as_ref().unwrap().thread.as_deref(), Some(ROOT));
    assert_eq!(card.summary, "Reply?");
}

#[test]
fn key_and_replaces_supersede_asks_without_a_thread() {
    let (_dir, mut store) = store();
    let first = ask("Ship REQ-1?", json!({"key": "REQ-1"}), 1, None);
    let id = first.id.clone();
    store.accept(first).unwrap();
    store
        .accept(ask("Ship REQ-1 today?", json!({"key": "REQ-1"}), 2, None))
        .unwrap();
    store
        .accept(ask("Ship REQ-2?", json!({"key": "REQ-2"}), 3, None))
        .unwrap();
    assert_eq!(open(&store).len(), 2);
    let card = open(&store).into_iter().find(|r| r.id == id).unwrap();
    assert_eq!(
        (
            card.summary.as_str(),
            card.envoy.as_ref().unwrap().key.as_str()
        ),
        ("Ship REQ-1 today?", "key:REQ-1")
    );

    let loose = ask("Loose?", json!({}), 4, None);
    let loose_id = loose.id.clone();
    store.accept(loose).unwrap();
    assert_eq!(open(&store).len(), 3);
    let refused = store.upsert_ask(ask("Again?", json!({}), 5, None), Some("missing"), None);
    assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::InvalidInput);
    assert_eq!(open(&store).len(), 3);
    let (new, _) = store
        .upsert_ask(
            ask("Replacement?", json!({}), 6, None),
            Some(&loose_id),
            Some(99),
        )
        .unwrap();
    assert_eq!(new.id, loose_id);
    assert_eq!(open(&store).len(), 3);
    let meta = store.asks.meta(&new);
    assert_eq!(
        (meta.created_ms, meta.last_activity_ms, meta.deadline_ms),
        (4, 6, Some(99))
    );
    assert_eq!(store.asks.expired.len(), 2);
}

#[test]
fn existing_duplicates_collapse_once_as_successive_asks_would() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let inbox = reply_inbox("1791300050.000200");
    // Written by a build that kept thread spellings as typed and had no reply->root mapping.
    let mut legacy: Vec<Report> = [
        "C123:1791300000.1",
        "C123:1791300000.100000",
        "C123:1791300050.000200",
        "C123:1791300099.000001",
    ]
    .into_iter()
    .enumerate()
    .map(|(n, thread)| {
        let mut report = thread_ask(&format!("Ask {n}?"), ROOT, n as i64 + 1);
        let item = report.envoy.as_mut().unwrap();
        item.notification_id = Some(10 + n as u64);
        item.key = thread.into();
        item.thread = Some(thread.into());
        report
    })
    .collect();
    let mut draft_card = thread_ask("Draft card", ROOT, 9);
    let card_item = draft_card.envoy.as_mut().unwrap();
    card_item.kind = EnvoyItemKind::Draft;
    card_item.drafts = vec![draft_item("draft-1", 9)];
    legacy.push(draft_card);
    let first_id = legacy[0].id.clone();
    crate::envoy::inbox::save(&path.with_file_name(ENVOY_FILE), &legacy).unwrap();
    let mut store = Store::open(&path).unwrap();
    assert_eq!(open(&store).len(), 4, "open never rewrites keys");
    let alerts = store
        .sweep(20, 0, &inbox_roots(&inbox), &[])
        .unwrap()
        .unwrap();
    assert_eq!(alerts, [10, 11]);
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.reports.len(), 2, "the draft card joined the survivor");
    let card = store.reports.iter().find(|r| r.id == first_id).unwrap();
    assert_eq!(card.summary, "Ask 2?");
    let item = card.envoy.as_ref().unwrap();
    assert_eq!(
        (item.key.as_str(), item.notification_id, item.drafts.len()),
        (ROOT, Some(12), 1)
    );
    let meta = store.asks.meta(card);
    assert_eq!((meta.created_ms, meta.last_activity_ms), (1, 3));
    let superseded: Vec<_> = store
        .asks
        .expired
        .iter()
        .map(|e| (e.report.summary.as_str(), e.reason, e.absorbed))
        .collect();
    assert_eq!(
        superseded,
        [
            ("Ask 0?", ExpiryReason::Superseded, true),
            ("Ask 1?", ExpiryReason::Superseded, true)
        ]
    );
    assert_eq!(store.sweep(21, 0, &inbox_roots(&inbox), &[]).unwrap(), None);
}

#[test]
fn a_duplicate_with_a_queued_answer_waits_for_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let legacy: Vec<Report> = ["C123:1791300000.1", "C123:1791300000.100000"]
        .into_iter()
        .enumerate()
        .map(|(n, thread)| {
            let mut report = thread_ask(&format!("Ask {n}?"), ROOT, n as i64);
            let item = report.envoy.as_mut().unwrap();
            item.key = thread.into();
            item.thread = Some(thread.into());
            report
        })
        .collect();
    crate::envoy::inbox::save(&path.with_file_name(ENVOY_FILE), &legacy).unwrap();
    let mut store = Store::open(&path).unwrap();
    answer(&mut store, &legacy[0], 5);
    store.sweep(6, 0, &no_roots, &[]).unwrap();
    assert_eq!(open(&store).len(), 2);
    assert!(
        store.reports[0].envoy.as_ref().unwrap().answer.is_some(),
        "the answer the user queued survives"
    );
}

#[test]
fn deadline_expires_at_the_deadline_without_grace() {
    for (now, expired) in [(999, false), (1_000, true), (1_001, true)] {
        let (_dir, mut store) = store();
        let mut report = thread_ask("Before the call?", ROOT, 1);
        report.envoy.as_mut().unwrap().notification_id = Some(5);
        store.upsert_ask(report, None, Some(1_000)).unwrap();
        let swept = store.sweep(now, 3, &no_roots, &[]).unwrap();
        assert_eq!(swept, expired.then(|| vec![5]), "{now}");
        assert_eq!(open(&store).is_empty(), expired);
        if expired {
            let entry = &store.asks.expired[0];
            assert_eq!(
                (entry.reason, entry.expired_at_ms, entry.absorbed),
                (ExpiryReason::DeadlinePassed, now, false)
            );
        }
    }
}

#[test]
fn idle_asks_expire_after_the_setting_and_activity_resets_the_clock() {
    let tenth = DAY_MS / 10;
    for (now, idle_days, expired) in [
        (29 * tenth, 3, false),
        (3 * DAY_MS, 3, true),
        (30 * DAY_MS, 0, false),
    ] {
        let (_dir, mut store) = store();
        store.accept(thread_ask("Still needed?", ROOT, 0)).unwrap();
        store.sweep(now, idle_days, &no_roots, &[]).unwrap();
        assert_eq!(open(&store).is_empty(), expired, "{now} {idle_days}");
        if expired {
            assert_eq!(store.asks.expired[0].reason, ExpiryReason::Idle);
        }
    }
    // A colleague's message, a joining draft and a queued answer each count as activity.
    let (_dir, mut store) = store();
    store.accept(thread_ask("Still needed?", ROOT, 0)).unwrap();
    let elsewhere = [("C123:1791300099.000001".to_owned(), 2 * DAY_MS)];
    assert_eq!(store.sweep(DAY_MS, 3, &no_roots, &elsewhere).unwrap(), None);
    let reply = [(ROOT.to_owned(), 2 * DAY_MS)];
    assert_eq!(
        store.sweep(2 * DAY_MS, 3, &no_roots, &reply).unwrap(),
        Some(vec![])
    );
    let older = [(ROOT.to_owned(), DAY_MS)];
    assert_eq!(
        store.sweep(2 * DAY_MS, 3, &no_roots, &older).unwrap(),
        None,
        "never back"
    );
    assert_eq!(store.sweep(3 * DAY_MS, 3, &no_roots, &[]).unwrap(), None);
    let mut draft = Draft::reply(
        ReplyTo {
            conversation: "C123".into(),
            ts: "1791300000.1".into(),
        },
        None,
        "Draft".into(),
        "Requested".into(),
        4 * DAY_MS,
    );
    draft.id = "draft-1".into();
    store
        .reconcile_envoy_items(&super::super::items::DerivedItems::new(
            Some(&[draft]),
            None,
            4 * DAY_MS,
        ))
        .unwrap();
    let [card] = &open(&store)[..] else {
        panic!("the draft joins the ask card")
    };
    assert_eq!(store.asks.meta(card).last_activity_ms, 4 * DAY_MS);
    let card = (*card).clone();
    assert_eq!(
        store.sweep(7 * DAY_MS - 1, 3, &no_roots, &[]).unwrap(),
        None
    );
    answer(&mut store, &card, 5 * DAY_MS);
    assert_eq!(store.asks.meta(&card).last_activity_ms, 5 * DAY_MS);
}

#[test]
fn an_ask_with_a_queued_answer_never_expires() {
    let (_dir, mut store) = store();
    let report = thread_ask("Deploy?", ROOT, 0);
    store.upsert_ask(report.clone(), None, Some(10)).unwrap();
    answer(&mut store, &report, 5);
    assert_eq!(store.sweep(30 * DAY_MS, 1, &no_roots, &[]).unwrap(), None);
    assert_eq!(open(&store).len(), 1);
    assert!(
        store
            .expire(&report.id, ExpiryReason::Moot, None, 20)
            .is_err()
    );
}

#[test]
fn restore_keeps_the_id_and_the_card_drafts_and_does_not_re_expire() {
    let (_dir, mut store) = store();
    let mut report = thread_ask("Merge?", ROOT, 0);
    report.envoy.as_mut().unwrap().notification_id = Some(3);
    let (id, rev) = (report.id.clone(), revision(&report));
    store.upsert_ask(report, None, Some(DAY_MS)).unwrap();
    store.reports[0].envoy.as_mut().unwrap().drafts = vec![draft_item("draft-1", 0)];
    assert_eq!(
        store.sweep(DAY_MS, 3, &no_roots, &[]).unwrap(),
        Some(vec![3])
    );
    let [card] = &store.reports[..] else {
        panic!("the drafts stay as a card")
    };
    assert_eq!(
        (card.id.as_str(), card.envoy.as_ref().unwrap().kind),
        (id.as_str(), EnvoyItemKind::Draft)
    );
    assert!(open(&store).is_empty());

    store.restore(&id, &rev, 2 * DAY_MS).unwrap();
    let [card] = &store.reports[..] else {
        panic!("restore takes over the draft card")
    };
    let item = card.envoy.as_ref().unwrap();
    assert_eq!(
        (
            card.id.as_str(),
            item.kind,
            item.drafts.len(),
            card.summary.as_str()
        ),
        (id.as_str(), EnvoyItemKind::Ask, 1, "Merge?")
    );
    assert_eq!(
        store.asks.meta(card),
        AskMeta {
            created_ms: 0,
            last_activity_ms: 2 * DAY_MS,
            deadline_ms: None,
            restored_ms: Some(2 * DAY_MS)
        }
    );
    assert!(store.asks.expired.is_empty());
    assert_eq!(
        store.sweep(2 * DAY_MS + 1, 3, &no_roots, &[]).unwrap(),
        None
    );
    assert_eq!(
        store.sweep(5 * DAY_MS - 1, 3, &no_roots, &[]).unwrap(),
        None
    );
    assert!(
        store
            .sweep(5 * DAY_MS, 3, &no_roots, &[])
            .unwrap()
            .is_some()
    );
}

#[test]
fn restore_refuses_a_thread_with_a_newer_open_ask_in_any_spelling() {
    let (_dir, mut store) = store();
    let mut old = thread_ask("Old?", ROOT, 0);
    // Saved by a build that kept the typed spelling.
    old.envoy.as_mut().unwrap().key = "C123:1791300000.1".into();
    old.envoy.as_mut().unwrap().thread = Some("C123:1791300000.1".into());
    let (id, rev) = (old.id.clone(), revision(&old));
    store.reports.push(old);
    store.expire(&id, ExpiryReason::Idle, None, 1).unwrap();
    store.accept(thread_ask("Newer?", ROOT, 2)).unwrap();
    assert!(store.restore(&id, &rev, 3).is_err());
    assert_eq!(open(&store).len(), 1);
}

#[test]
fn entries_sharing_an_id_are_addressed_by_revision() {
    let (_dir, mut store) = store();
    let first = thread_ask("First?", ROOT, 0);
    let (id, first_rev) = (first.id.clone(), revision(&first));
    store.accept(first).unwrap();
    store.reports[0].envoy.as_mut().unwrap().drafts = vec![draft_item("draft-1", 0)];
    store.expire(&id, ExpiryReason::Idle, None, 1).unwrap();
    // The next ask in the thread takes over the draft card and so the id.
    let second = thread_ask("Second?", ROOT, 2);
    let second_rev = revision(&second);
    let (second, _) = store.upsert_envoy(second).unwrap();
    assert_eq!(second.id, id);
    store
        .expire(
            &id,
            ExpiryReason::Superseded,
            Some("newer thread".into()),
            3,
        )
        .unwrap();
    assert_eq!(store.asks.expired.len(), 2);
    assert!(
        store.asks.expired.iter().all(|e| !e.absorbed),
        "an explicit superseded close stays restorable"
    );
    store.restore(&id, &second_rev, 4).unwrap();
    assert_eq!(open(&store)[0].summary, "Second?");
    assert_eq!(store.asks.expired[0].revision(), first_rev);
    assert!(store.restore(&id, &first_rev, 5).is_err(), "thread taken");
    assert!(!store.dismiss(&id, &second_rev).unwrap());
    assert!(store.dismiss(&id, &first_rev).unwrap());
    assert!(store.asks.expired.is_empty());
}

#[test]
fn expire_and_dismiss_through_the_api() {
    let (_dir, mut store) = store();
    let report = thread_ask("Lunch?", ROOT, 0);
    let (id, rev) = (report.id.clone(), revision(&report));
    store.accept(report).unwrap();
    assert!(
        store
            .expire("missing", ExpiryReason::Moot, None, 1)
            .is_err()
    );
    let alert = store
        .expire(&id, ExpiryReason::Answered, Some("settled".into()), 1)
        .unwrap();
    assert_eq!(alert, None);
    assert!(open(&store).is_empty());
    assert!(store.asks.meta.is_empty(), "meta leaves with the ask");
    assert_eq!(store.asks.expired[0].note.as_deref(), Some("settled"));
    assert!(store.dismiss(&id, &rev).unwrap());
    assert!(!store.dismiss(&id, &rev).unwrap());
    assert!(store.restore(&id, &rev, 2).is_err());
}

#[test]
fn expired_entries_drop_after_thirty_days() {
    let (_dir, mut store) = store();
    store.accept(thread_ask("Old?", ROOT, 0)).unwrap();
    let id = store.reports[0].id.clone();
    store.expire(&id, ExpiryReason::Idle, None, 10).unwrap();
    assert_eq!(
        store
            .sweep(10 + EXPIRED_KEPT_MS - 1, 0, &no_roots, &[])
            .unwrap(),
        None
    );
    assert_eq!(store.asks.expired.len(), 1);
    assert_eq!(
        store
            .sweep(10 + EXPIRED_KEPT_MS, 0, &no_roots, &[])
            .unwrap(),
        Some(vec![])
    );
    assert!(store.asks.expired.is_empty());
}

#[test]
fn an_old_writer_round_trip_keeps_expired_items_and_meta() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let kept = thread_ask("Kept?", ROOT, 1);
    let gone = thread_ask("Gone?", "C123:1791300099.000001", 2);
    let (kept_id, gone_id) = (kept.id.clone(), gone.id.clone());
    {
        let mut store = Store::open(&path).unwrap();
        store.upsert_ask(kept, None, Some(DAY_MS)).unwrap();
        store.accept(gone).unwrap();
        store.expire(&gone_id, ExpiryReason::Idle, None, 3).unwrap();
    }
    // An older `stronghold mcp` knows only the two report files: it reads both, adds its
    // report and writes both back.
    let items_path = path.with_file_name(ENVOY_FILE);
    let items: Vec<serde_json::Value> = crate::envoy::inbox::load(&items_path).unwrap();
    let mut plain: Vec<serde_json::Value> = crate::envoy::inbox::load(&path).unwrap();
    plain.push(
        json!({"id": "plain", "at_ms": 4, "kind": "done", "summary": "Finished",
        "url": null, "origin": {"terminal_handle": "worker"}, "node_id": "term:worker",
        "label": "Dwarf", "acknowledged": false}),
    );
    crate::envoy::inbox::save(&items_path, &items).unwrap();
    crate::envoy::inbox::save(&path, &plain).unwrap();

    let store = Store::open(&path).unwrap();
    assert_eq!(store.reports.len(), 2);
    assert!(store.reports.iter().all(|r| r.id != gone_id));
    assert_eq!(store.asks.expired[0].report.id, gone_id);
    let kept = store.reports.iter().find(|r| r.id == kept_id).unwrap();
    assert_eq!(store.asks.meta(kept).deadline_ms, Some(DAY_MS));
    let plain = store.reports.iter().find(|r| r.id == "plain").unwrap();
    assert_eq!(store.asks.meta(plain), AskMeta::at(4));
}

#[test]
fn a_save_that_leaves_asks_alone_leaves_their_file_alone() {
    let (dir, mut store) = store();
    store.accept(thread_ask("Kept?", ROOT, 1)).unwrap();
    drop(store);
    let file = dir.path().join(ASKS_FILE);
    // A newer build's field must survive this build's plain report writes.
    let mut saved: serde_json::Value = crate::envoy::inbox::load(&file).unwrap();
    saved["later"] = json!(true);
    crate::envoy::inbox::save(&file, &saved).unwrap();
    let mut store = Store::open(&dir.path().join(FILE)).unwrap();
    store
        .accept(
            Report::new(
                &json!({"kind": "done", "summary": "Done"}),
                crate::review::mark::Origin {
                    terminal_handle: Some("worker".into()),
                    ..Default::default()
                },
                2,
            )
            .unwrap(),
        )
        .unwrap();
    drop(store);
    let saved: serde_json::Value = crate::envoy::inbox::load(&file).unwrap();
    assert_eq!(saved["later"], json!(true));
}

#[test]
fn an_ask_both_open_and_expired_after_a_crash_opens_as_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let report = thread_ask("Crash?", ROOT, 1);
    let id = report.id.clone();
    {
        let mut store = Store::open(&path).unwrap();
        store.accept(report.clone()).unwrap();
        store.expire(&id, ExpiryReason::Idle, None, 2).unwrap();
    }
    // The second write (the report files) never happened.
    crate::envoy::inbox::save(&path.with_file_name(ENVOY_FILE), &vec![report]).unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(open(&store).len(), 1);
    assert!(store.asks.expired.is_empty());
}

#[test]
fn closed_items_leave_no_meta_behind() {
    let (dir, mut store) = store();
    let report = thread_ask("Close me?", ROOT, 1);
    let (id, rev) = (report.id.clone(), revision(&report));
    store.accept(report).unwrap();
    store.close_envoy_item(&id, &rev).unwrap();
    store
        .accept(thread_ask("Other?", "C123:1791300099.000001", 2))
        .unwrap();
    drop(store);
    let saved: serde_json::Value = crate::envoy::inbox::load(&dir.path().join(ASKS_FILE)).unwrap();
    assert!(saved["meta"].get(&id).is_none());
}

#[test]
fn unknown_expiry_reasons_from_a_newer_build_still_load() {
    let reason: ExpiryReason = serde_json::from_value(json!("someday_new")).unwrap();
    assert_eq!(reason, ExpiryReason::Other);
}

#[test]
fn folding_keeps_every_cards_drafts() {
    let (_dir, mut store) = store();
    let mut first = thread_ask("First?", ROOT, 1);
    first.envoy.as_mut().unwrap().drafts = vec![draft_item("draft-1", 1)];
    let first_id = first.id.clone();
    store.reports.push(first);
    let mut card = thread_ask("Draft card", ROOT, 2);
    card.envoy.as_mut().unwrap().kind = EnvoyItemKind::Draft;
    card.envoy.as_mut().unwrap().drafts = vec![draft_item("draft-2", 2)];
    store.reports.push(card);
    let (new, _) = store.upsert_envoy(thread_ask("Latest?", ROOT, 3)).unwrap();
    assert_eq!(new.id, first_id);
    let drafts: Vec<_> = new
        .envoy
        .unwrap()
        .drafts
        .into_iter()
        .map(|d| d.payload_ref)
        .collect();
    assert_eq!(drafts, ["draft-1", "draft-2"]);
    assert_eq!(store.reports.len(), 1);
}

#[test]
fn an_acknowledged_ask_leaves_no_deadline_on_its_draft_card() {
    let (_dir, mut store) = store();
    let report = thread_ask("Before noon?", ROOT, 1);
    let (id, rev) = (report.id.clone(), revision(&report));
    store.upsert_ask(report, None, Some(5)).unwrap();
    store.reports[0].envoy.as_mut().unwrap().drafts = vec![draft_item("draft-1", 1)];
    store.close_envoy_item(&id, &rev).unwrap();
    let card = &store.reports[0];
    assert_eq!(card.envoy.as_ref().unwrap().kind, EnvoyItemKind::Draft);
    assert_eq!(store.asks.meta(card), AskMeta::at(card.at_ms));
}

#[test]
fn every_change_in_one_store_reaches_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let report = thread_ask("Brief?", ROOT, 1);
    let (id, rev) = (report.id.clone(), revision(&report));
    let mut store = Store::open(&path).unwrap();
    store.accept(report).unwrap();
    store.expire(&id, ExpiryReason::Idle, None, 2).unwrap();
    // Back to the state read at open, after two writes that differed from it.
    store.dismiss(&id, &rev).unwrap();
    drop(store);
    assert!(Store::open(&path).unwrap().asks.expired.is_empty());
}

#[test]
fn a_crash_mid_expire_reopens_with_the_asks_meta() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let report = thread_ask("Due?", ROOT, 1);
    let id = report.id.clone();
    {
        let mut store = Store::open(&path).unwrap();
        store.upsert_ask(report.clone(), None, Some(50)).unwrap();
        store.expire(&id, ExpiryReason::Idle, None, 2).unwrap();
    }
    crate::envoy::inbox::save(&path.with_file_name(ENVOY_FILE), &vec![report]).unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.asks.meta(&store.reports[0]).deadline_ms, Some(50));
}
