use super::*;
use crate::{
    agent_reports::{AskMeta, EnvoyAnswer, envoy::ask_report, envoy::items::STUCK_KEY},
    envoy::{
        drafts::{ReplyTo, RequestLink},
        requests::Turn,
    },
    model::{Node, NodeState},
    review::mark::Origin,
};
use serde_json::json;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const NOW: i64 = 30 * DAY;
const LIVE: Reporter = Reporter {
    live: Some(true),
    envoy: false,
};
const CLOSED: Reporter = Reporter {
    live: Some(false),
    envoy: false,
};
const UNKNOWN: Reporter = Reporter {
    live: None,
    envoy: false,
};
const ENVOY: Reporter = Reporter {
    live: Some(true),
    envoy: true,
};

#[derive(Default)]
struct World {
    dismissals: crate::attention::dismissals::Dismissals,
    drafts: Vec<Draft>,
    hidden: BTreeSet<String>,
    requests: Vec<Request>,
    dismissed: BTreeSet<String>,
    entries: Vec<Entry>,
    asks: EnvoyAsks,
    snapshot: ClanSnapshot,
    gates: Vec<Gate>,
}

impl World {
    fn summary(&self) -> NeedsSummary {
        collect(
            &NeedsInputs {
                dismissals: &self.dismissals,
                drafts: &self.drafts,
                hidden_drafts: &self.hidden,
                requests: &self.requests,
                dismissed_requests: &self.dismissed,
                reports: &self.entries,
                asks: &self.asks,
                snapshot: &self.snapshot,
                gates: self.gates.iter().collect(),
            },
            NOW,
        )
    }

    fn keys(&self) -> Vec<String> {
        self.summary().items.into_iter().map(|i| i.key).collect()
    }

    fn node(&mut self, handle: &str, kind: NodeKind, live: bool) {
        self.snapshot.nodes.push(Node {
            status_summary: None,
            mission: None,
            id: NodeId::terminal(handle),
            kind,
            label: handle.into(),
            terminal_handle: Some(handle.into()),
            live,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: None,
            worktree_path: None,
            branch: None,
            last_output_ms: None,
            preview: None,
            state: NodeState::Idle,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: None,
        });
        self.snapshot.add_king();
    }

    fn report(&mut self, report: Report) -> String {
        let id = report.id.clone();
        self.entries.push(Entry {
            node_id: report.node_id.clone(),
            handle: String::new(),
            label: report.label.clone(),
            slot: 0,
            queued_at_ms: report.at_ms,
            report: Some(report),
        });
        format!("report:{id}")
    }
}

fn draft(id: &str, created_ms: i64) -> Draft {
    let mut draft = Draft::reply(
        ReplyTo {
            conversation: "C123".into(),
            ts: "1.000001".into(),
        },
        None,
        format!("Hi Avery, {id} is ready.\n\nMore detail."),
        "Avery asked for the build status".into(),
        created_ms,
    );
    draft.id = id.into();
    draft
}

fn plain(kind: &str, handle: &str, at_ms: i64) -> Report {
    let mut args = json!({"kind": kind, "summary": format!("{kind} from {handle}")});
    if kind == "todo" {
        args["action"] = json!("gcloud auth login");
    }
    Report::new(
        &args,
        Origin {
            terminal_handle: Some(handle.into()),
            ..Default::default()
        },
        at_ms,
    )
    .unwrap()
}

fn ask(at_ms: i64) -> Report {
    ask_report(
        "Reply to Avery?",
        json!({"thread": "C123:1791300000.000001"}),
        at_ms,
    )
}

fn stuck(at_ms: i64) -> Report {
    let mut report = ask(at_ms);
    report.kind = "blocked".into();
    let item = report.envoy.as_mut().unwrap();
    item.kind = EnvoyItemKind::Stuck;
    item.key = STUCK_KEY.into();
    report
}

fn request(id: &str) -> Request {
    request_attention::fixture(id)
}

fn turn(status: Status, draft_id: Option<&str>) -> Turn {
    request_attention::fixture_turn(status, draft_id)
}

fn gate(id: &str) -> Gate {
    Gate {
        id: id.into(),
        run_id: "run-1".into(),
        task_id: "task-1".into(),
        question: "Blue or green?".into(),
        options: vec!["Blue".into(), "Green".into()],
        status: "pending".into(),
        resolution: None,
    }
}

#[test]
fn drafts_count_while_the_user_must_decide() {
    let mut w = World {
        drafts: vec![draft("pending", NOW - HOUR)],
        ..Default::default()
    };
    let item = &w.summary().items[0];
    assert_eq!(item.kind, NeedsKind::Draft);
    assert_eq!(item.group, Group::Envoy);
    assert_eq!(item.title, "Hi Avery, pending is ready.");
    assert_eq!(item.subtitle, "Reply");
    assert_eq!(item.target, NeedsTarget::EnvoyDraft("pending".into()));

    type Case = (&'static str, fn(&mut Draft));
    let waiting: [Case; 5] = [
        ("feedback", |d| d.feedback = Some("Shorter".into())),
        ("scheduled", |d| d.auto_at_ms = Some(NOW + MINUTE)),
        ("verifying", |d| {
            d.auto_reply = Some(serde_json::from_value(json!({"verifying": true})).unwrap())
        }),
        ("sent", |d| d.status = DraftStatus::Sent),
        ("declined", |d| d.status = DraftStatus::Rejected),
    ];
    for (name, change) in waiting {
        let mut d = draft(name, NOW - HOUR);
        change(&mut d);
        w.drafts = vec![d];
        assert!(w.keys().is_empty(), "{name}");
    }
}

#[test]
fn failed_sends_count_until_hidden() {
    let mut w = World::default();
    let mut failed = draft("failed", NOW - DAY);
    failed.status = DraftStatus::Failed;
    failed.error = Some("channel_not_found".into());
    w.drafts = vec![failed];
    let item = &w.summary().items[0];
    assert_eq!(item.kind, NeedsKind::FailedSend);
    assert_eq!(item.subtitle, "channel_not_found");
    w.hidden.insert("failed".into());
    assert!(w.keys().is_empty());
}

#[test]
fn envoy_asks_count_once_until_answered_whether_or_not_the_envoy_is_live() {
    let mut w = World::default();
    let key = w.report(ask(NOW - HOUR));
    assert_eq!(w.keys(), vec![key.clone()]);
    w.node("envoy", NodeKind::Envoy, true);
    let summary = w.summary();
    assert_eq!(summary.items.len(), 1, "not again as an Envoy question");
    assert_eq!(summary.items[0].kind, NeedsKind::Ask);
    assert_eq!(summary.items[0].subtitle, "Envoy question");
    assert!(matches!(&summary.items[0].target, NeedsTarget::EnvoyItem(k) if k.starts_with("C123")));

    let report = w.entries[0].report.as_mut().unwrap();
    report.node_id = "role:envoy".into();
    assert!(report_needs_karl(report, Reporter::default(), NOW));
    assert_eq!(archive_reason(report, CLOSED, NOW), None);
    assert_eq!(w.keys(), vec![key]);

    let report = w.entries[0].report.as_mut().unwrap();
    report.envoy.as_mut().unwrap().answer = Some(EnvoyAnswer {
        answer: "yes".into(),
        text: String::new(),
    });
    assert!(!report_needs_karl(report, Reporter::default(), NOW));
    assert_eq!(
        archive_reason(report, CLOSED, NOW),
        None,
        "the answer still awaits delivery"
    );
    assert!(w.keys().is_empty());
}

#[test]
fn ask_urgency_follows_severity_and_deadline() {
    let mut w = World::default();
    let report = ask(NOW - DAY);
    let id = report.id.clone();
    w.report(report);
    for (deadline, urgent, subtitle) in [
        (Some(NOW + 2 * HOUR), false, "Envoy question · due in 2h"),
        (Some(NOW + 30 * MINUTE), true, "Envoy question · due in 30m"),
        (Some(NOW - MINUTE), true, "Envoy question · overdue"),
    ] {
        w.asks.meta.insert(
            id.clone(),
            AskMeta {
                deadline_ms: deadline,
                ..AskMeta::at(NOW - DAY)
            },
        );
        let summary = w.summary();
        assert_eq!(summary.items[0].urgent, urgent, "{subtitle}");
        assert_eq!(summary.items[0].subtitle, subtitle);
        assert_eq!(summary.urgent, usize::from(urgent));
    }
    w.asks.meta.clear();
    w.entries[0]
        .report
        .as_mut()
        .unwrap()
        .envoy
        .as_mut()
        .unwrap()
        .severity = Severity::Urgent;
    assert!(w.summary().items[0].urgent);
}

#[test]
fn stuck_delivery_is_urgent_and_draft_items_are_not_counted_twice() {
    let mut w = World::default();
    let key = w.report(stuck(NOW - 10 * MINUTE));
    let mut mirror = ask(NOW - HOUR);
    mirror.envoy.as_mut().unwrap().kind = EnvoyItemKind::Draft;
    w.report(mirror);
    w.drafts = vec![draft("d", NOW - HOUR)];
    let summary = w.summary();
    assert_eq!(
        summary.items.iter().map(|i| &i.key).collect::<Vec<_>>(),
        vec![&key, &"draft:d".to_owned()]
    );
    assert!(summary.items[0].urgent);
    assert_eq!(
        summary.items[0].target,
        NeedsTarget::EnvoyItem(STUCK_KEY.into())
    );
    assert_eq!(summary.urgent, 1);
}

#[test]
fn the_envoys_own_reports_join_the_envoy_group_while_it_is_live() {
    let mut w = World::default();
    w.node("envoy", NodeKind::Envoy, true);
    let key = w.report(plain("blocked", "envoy", NOW - HOUR));
    let item = &w.summary().items[0];
    assert_eq!((item.group, item.kind), (Group::Envoy, NeedsKind::Blocked));
    assert_eq!(item.key, key);
    w.snapshot.nodes[0].live = false;
    assert!(w.keys().is_empty());
}

#[test]
fn requests_count_for_decisions_and_otherwise_through_their_drafts() {
    let mut w = World::default();
    let mut owned = request("needs-nothing");
    owned.turns = vec![turn(Status::Sent, Some("sent"))];
    let mut drafted = request("drafted");
    drafted.turns = vec![turn(Status::Drafted, Some("d1"))];
    drafted.status = Status::Drafted;
    let mut unowned = request("unowned");
    unowned.requester = None;
    let mut lost = request("lost");
    lost.turns = vec![turn(Status::Failed, None)];
    lost.status = Status::Failed;
    let mut orphaned = request("orphaned");
    orphaned.turns = vec![turn(Status::Drafted, Some("gone"))];
    orphaned.status = Status::Drafted;
    let mut dismissed = request("dismissed");
    dismissed.requester = None;
    w.requests = vec![owned, drafted, unowned, lost, orphaned, dismissed];
    w.dismissed.insert("dismissed".into());
    let mut d1 = draft("d1", NOW - HOUR);
    d1.request = Some(RequestLink {
        id: "drafted".into(),
        turn_id: 1,
        original_ask: "Review abc012".into(),
        requester: "Build dwarf".into(),
        why: "Unblock the release".into(),
        agent: true,
        karl_asked: None,
    });
    w.drafts = vec![d1.clone()];
    let summary = w.summary();
    let keys: BTreeSet<_> = summary.items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(
        keys,
        BTreeSet::from([
            "draft:d1",
            "request:unowned",
            "request:lost",
            "request:orphaned"
        ])
    );
    let draft = summary.find(&NeedsTarget::EnvoyDraft("d1".into())).unwrap();
    assert_eq!(draft.subtitle, "Reply");
    assert_eq!(
        draft.dwarf.as_ref().map(|(_, label)| label.as_str()),
        Some("build")
    );
    let subtitle = |key: &str| {
        summary
            .items
            .iter()
            .find(|i| i.key == key)
            .map(|i| i.subtitle.clone())
    };
    assert_eq!(
        subtitle("request:unowned").as_deref(),
        Some("choose Keep watching or Stop watching")
    );
    assert_eq!(
        subtitle("request:lost").as_deref(),
        Some("review the failed send")
    );
    assert_eq!(
        subtitle("request:orphaned").as_deref(),
        Some("review its draft")
    );

    // Scheduled for auto-send: neither the draft nor its request needs the user.
    w.drafts[0].auto_at_ms = Some(NOW + MINUTE);
    assert!(
        !w.keys()
            .iter()
            .any(|k| k.contains("drafted") || k == "draft:d1")
    );
}

#[test]
fn dwarf_reports_need_a_live_node_and_run_failures_age_out() {
    let mut w = World::default();
    w.node("live", NodeKind::Terminal, true);
    w.node("closed", NodeKind::Terminal, false);
    let question = w.report(plain("question", "live", NOW - HOUR));
    w.report(plain("question", "closed", NOW - HOUR));
    w.report(plain("done", "live", NOW - HOUR));
    let todo = w.report(plain("todo", "live", NOW - HOUR));
    let mut snoozed = plain("todo", "live", NOW - HOUR);
    snoozed.snoozed_until_ms = Some(NOW + HOUR);
    w.report(snoozed);
    let mut failures = Vec::new();
    for age in [2 * DAY, 3 * DAY, 4 * DAY] {
        let mut report = plain("blocked", "ignored", NOW - age);
        report.node_id = format!("run-failures:run-{age}");
        failures.push(w.report(report));
    }
    w.gates = vec![gate("g1")];
    let keys: BTreeSet<_> = w.keys().into_iter().collect();
    assert_eq!(
        keys,
        BTreeSet::from([
            question,
            todo,
            failures[0].clone(),
            "gate:run-1:g1".to_owned()
        ])
    );
    let closed = &w.entries[1].report.as_ref().unwrap();
    assert_eq!(
        archive_reason(closed, CLOSED, NOW),
        Some(ArchiveReason::Closed)
    );
    let summary = w.summary();
    let failure = summary.items.iter().find(|i| i.key == failures[0]).unwrap();
    assert_eq!(failure.target, NeedsTarget::Node(NodeId::king()));
    let gate = summary
        .items
        .iter()
        .find(|i| i.kind == NeedsKind::Gate)
        .unwrap();
    assert_eq!(gate.target, NeedsTarget::Gate(NodeId::king()));
    assert!(failure.subtitle.starts_with("Run failures · "));
}

#[test]
fn envoy_items_come_first_then_urgent_then_oldest() {
    let mut w = World::default();
    w.node("dwarf", NodeKind::Terminal, true);
    let old_dwarf = w.report(plain("blocked", "dwarf", NOW - 10 * DAY));
    w.gates = vec![gate("g1")];
    w.drafts = vec![draft("newer", NOW - HOUR), draft("older", NOW - 2 * HOUR)];
    let urgent = w.report(stuck(NOW - MINUTE));
    assert_eq!(
        w.keys(),
        vec![
            urgent,
            "draft:older".to_owned(),
            "draft:newer".to_owned(),
            old_dwarf,
            "gate:run-1:g1".to_owned(),
        ]
    );
}

fn run_failure(at_ms: i64) -> Report {
    let mut report = plain("blocked", "ignored", at_ms);
    report.node_id = "run-failures:run-1".into();
    report
}

#[test]
fn archive_reasons_hold_at_their_thresholds() {
    let reason = archive_reason;
    let done = |age| plain("done", "a", NOW - age);
    assert_eq!(
        reason(&done(HOUR), CLOSED, NOW),
        Some(ArchiveReason::Closed),
        "a closed dwarf's done report archives at once"
    );
    assert_eq!(
        reason(&plain("question", "a", NOW - MINUTE), CLOSED, NOW),
        Some(ArchiveReason::Closed)
    );
    assert_eq!(reason(&done(3 * DAY - 1), LIVE, NOW), None);
    assert_eq!(reason(&done(3 * DAY), LIVE, NOW), Some(ArchiveReason::Done));
    assert_eq!(reason(&run_failure(NOW - (3 * DAY - 1)), CLOSED, NOW), None);
    assert_eq!(
        reason(&run_failure(NOW - 3 * DAY), UNKNOWN, NOW),
        Some(ArchiveReason::RunFailure)
    );
    let envoy = plain("blocked", "envoy", NOW - (3 * DAY - 1));
    assert_eq!(reason(&envoy, ENVOY, NOW), None);
    assert!(report_needs_karl(&envoy, ENVOY, NOW));
    let envoy = plain("blocked", "envoy", NOW - 3 * DAY);
    assert_eq!(reason(&envoy, ENVOY, NOW), Some(ArchiveReason::EnvoyReport));
    assert!(!report_needs_karl(&envoy, ENVOY, NOW));
    assert_eq!(
        reason(&plain("question", "a", NOW - 9 * DAY), LIVE, NOW),
        None,
        "a live dwarf's question waits however old"
    );
    let mut snoozed = plain("todo", "a", NOW - 9 * DAY);
    snoozed.snoozed_until_ms = Some(NOW + HOUR);
    assert_eq!(reason(&snoozed, LIVE, NOW), None);
    assert_eq!(reason(&snoozed, CLOSED, NOW), Some(ArchiveReason::Closed));
    assert_eq!(
        reason(&plain("question", "a", NOW - 9 * DAY), UNKNOWN, NOW),
        None,
        "unknown liveness never reads as closed"
    );
    assert_eq!(
        reason(&done(3 * DAY), UNKNOWN, NOW),
        Some(ArchiveReason::Done)
    );
    for mut item in [ask(NOW - 9 * DAY), stuck(NOW - 9 * DAY)] {
        assert_eq!(reason(&item, CLOSED, NOW), None);
        item.acknowledged = true;
        assert_eq!(reason(&item, CLOSED, NOW), None);
    }
    let mut acknowledged = done(9 * DAY);
    acknowledged.acknowledged = true;
    assert_eq!(reason(&acknowledged, CLOSED, NOW), None);
}

#[test]
fn no_report_is_both_needed_and_archived() {
    let ages = [0, 3 * DAY - 1, 3 * DAY, 40 * DAY];
    let reporters = [
        LIVE,
        CLOSED,
        UNKNOWN,
        ENVOY,
        Reporter {
            live: Some(false),
            envoy: true,
        },
    ];
    for kind in ["done", "question", "blocked", "todo"] {
        for age in ages {
            for reporter in reporters {
                let mut reports = vec![plain(kind, "a", NOW - age), run_failure(NOW - age)];
                reports[1].kind = kind.into();
                let mut snoozed = plain(kind, "a", NOW - age);
                snoozed.snoozed_until_ms = Some(NOW + HOUR);
                reports.push(snoozed);
                for report in &reports {
                    assert!(
                        !(report_needs_karl(report, reporter, NOW)
                            && archive_reason(report, reporter, NOW).is_some()),
                        "{kind} {age} {reporter:?} {}",
                        report.node_id
                    );
                }
            }
        }
    }
}

#[test]
fn parked_dwarves_leave_the_needs_summary_but_stay_listed() {
    let mut w = World::default();
    w.node("parked", NodeKind::Terminal, true);
    w.node("awake", NodeKind::Terminal, true);
    let node = w.snapshot.nodes.iter_mut().find(|n| n.label == "parked");
    node.unwrap().parked_at_ms = Some(NOW - DAY);
    let parked = w.report(plain("question", "parked", NOW - HOUR));
    let awake = w.report(plain("question", "awake", NOW - HOUR));
    assert_eq!(w.keys(), vec![awake]);
    let report = w.entries[0].report.as_ref().unwrap();
    assert_eq!(format!("report:{}", report.id), parked);
    let reporter = Reporter::of(&w.snapshot, &report.node_id);
    assert_eq!(reporter, LIVE, "parking keeps the terminal live");
    assert_eq!(archive_reason(report, reporter, NOW), None);
}

#[test]
fn the_envoys_own_reports_stop_needing_the_user_after_three_days() {
    let mut w = World::default();
    w.node("envoy", NodeKind::Envoy, true);
    let fresh = w.report(plain("blocked", "envoy", NOW - (3 * DAY - MINUTE)));
    assert_eq!(w.keys(), vec![fresh]);
    w.entries[0].report.as_mut().unwrap().at_ms = NOW - 3 * DAY;
    assert!(w.keys().is_empty());
    let report = w.entries[0].report.as_ref().unwrap();
    assert_eq!(
        archive_reason(report, Reporter::of(&w.snapshot, &report.node_id), NOW),
        Some(ArchiveReason::EnvoyReport)
    );
}

#[test]
fn liveness_is_unknown_until_some_agent_is_live() {
    let mut w = World::default();
    w.node("gone", NodeKind::Terminal, false);
    assert_eq!(Reporter::of(&w.snapshot, "term:gone"), UNKNOWN);
    assert_eq!(Reporter::of(&ClanSnapshot::default(), "term:x"), UNKNOWN);
    w.node("here", NodeKind::Terminal, true);
    assert_eq!(Reporter::of(&w.snapshot, "term:gone"), CLOSED);
    assert_eq!(Reporter::of(&w.snapshot, "term:missing"), CLOSED);
    assert_eq!(Reporter::of(&w.snapshot, "term:here"), LIVE);
}

#[test]
fn an_unknown_archive_reason_reads_as_other() {
    let reason: ArchiveReason = serde_json::from_value(json!("from_a_newer_build")).unwrap();
    assert_eq!(reason, ArchiveReason::Other);
    assert_eq!(
        serde_json::to_value(ArchiveReason::EnvoyReport).unwrap(),
        json!("envoy_report")
    );
}

#[test]
fn dismiss_undo_restart_and_new_revisions_do_not_change_sources() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(crate::attention::dismissals::FILE);
    let mut w = World::default();
    w.node("worker", NodeKind::Terminal, true);
    w.drafts.push(draft("draft", NOW));
    w.report(ask(NOW));
    w.report(plain("question", "worker", NOW));
    w.gates.push(gate("gate"));
    let mut req = request("request");
    req.turns.push(turn(Status::Failed, None));
    w.requests.push(req);
    let before = serde_json::to_value((&w.drafts, &w.entries, &w.gates, &w.requests)).unwrap();
    let items = w.summary().items;
    assert!(items.len() >= 4);
    for item in &items {
        w.dismissals.dismiss(&path, item).unwrap();
    }
    assert!(w.summary().clone().visible().items.is_empty());
    assert!(w.summary().items.iter().all(|i| i.dismissed));
    w.dismissals = crate::attention::dismissals::Dismissals::load(&path).unwrap();
    (w.drafts, w.entries, w.gates, w.requests) = serde_json::from_value(before.clone()).unwrap();
    assert!(
        w.summary().visible().items.is_empty(),
        "restart keeps hiding"
    );
    for item in &items {
        w.dismissals.undo(&path, item).unwrap();
    }
    assert_eq!(w.summary().visible().items.len(), items.len());
    for item in &items {
        w.dismissals.dismiss(&path, item).unwrap();
    }
    assert_eq!(
        before,
        serde_json::to_value((&w.drafts, &w.entries, &w.gates, &w.requests)).unwrap()
    );
    let report = w.entries[1].report.clone().unwrap();
    crate::agent_reports::Store::open(&temp.path().join(crate::agent_reports::FILE))
        .unwrap()
        .accept(report)
        .unwrap();
    let queue = crate::attention::AttentionQueue::load(temp.path().join(crate::attention::FILE));
    let mut view = crate::control::view::StatusView {
        published_at_ms: NOW,
        ..Default::default()
    };
    view.set_attention_queue(&queue);
    assert!(
        view.attention_queue.reports[0]
            .report
            .as_ref()
            .unwrap()
            .dismissed
    );
    w.drafts[0].revision += 1;
    w.entries[0]
        .report
        .as_mut()
        .unwrap()
        .envoy
        .as_mut()
        .unwrap()
        .revision
        .push_str("new");
    w.entries[1].report.as_mut().unwrap().summary = "New question".into();
    w.gates[0].question = "A new decision?".into();
    w.requests[0].turns.push(turn(Status::Failed, None));
    assert_eq!(
        w.summary().visible().items.len(),
        items.len(),
        "new source content returns"
    );
}

#[test]
fn missing_or_unwritable_dismissal_storage_does_not_hide_an_item() {
    let temp = tempfile::tempdir().unwrap();
    let mut dismissed = crate::attention::dismissals::Dismissals::default();
    let item = draft_item(&draft("d", NOW));
    assert!(dismissed.dismiss(temp.path(), &item).is_err());
    assert!(!dismissed.contains(&item));
}

#[test]
fn dwarf_destinations_prefer_live_then_grave_then_explain_missing() {
    use crate::attention::navigation::{Destination, destination};
    use crate::graveyard::{
        Agent, Cause, EulogyState, IndexEntry,
        watch::{Ending, Grave, Plot},
    };
    let mut w = World::default();
    w.node("worker", NodeKind::Terminal, true);
    let mut plot = Plot::default();
    plot.graves.push(Grave {
        entry: IndexEntry {
            archived_at_ms: None,
            stats: None,
            ghost_id: "grave-worker".into(),
            name: Some("Vigdis".into()),
            label: "worker".into(),
            repo: None,
            branch: None,
            died_at_ms: 10,
            cause: Cause::Closed,
            agent: Agent::Claude,
            dir: "grave-worker".into(),
            soul_kept: false,
            soul_bytes: 0,
            pinned: false,
            eulogy: EulogyState::Pending,
            summary: String::new(),
            node_id: "term:worker".into(),
            sessions: vec![],
            forgotten: false,
        },
        ending: Ending::Died(Cause::Closed),
        eulogy_line: None,
    });
    assert_eq!(
        destination(Some(&w.snapshot), &plot, "term:worker"),
        Destination::Live(NodeId::terminal("worker"))
    );
    w.snapshot.nodes[0].live = false;
    assert_eq!(
        destination(Some(&w.snapshot), &plot, "term:worker"),
        Destination::Grave("grave-worker".into())
    );
    assert_eq!(
        destination(Some(&w.snapshot), &plot, "Vigdis"),
        Destination::Grave("grave-worker".into())
    );
    assert_eq!(destination(None, &plot, "missing"), Destination::Missing);
}

#[test]
fn a_card_owner_leads_to_its_terminal_then_its_name_then_its_grave() {
    use crate::attention::navigation::{Destination, owner_destination};
    use crate::graveyard::{
        Agent, Cause, EulogyState, IndexEntry,
        watch::{Ending, Grave, Plot},
    };
    let grave = |id: &str, name: &str, node: &str, died: i64| Grave {
        entry: IndexEntry {
            archived_at_ms: None,
            stats: None,
            ghost_id: id.into(),
            name: Some(name.into()),
            label: name.into(),
            repo: None,
            branch: None,
            died_at_ms: died,
            cause: Cause::Closed,
            agent: Agent::Claude,
            dir: id.into(),
            soul_kept: false,
            soul_bytes: 0,
            pinned: false,
            eulogy: EulogyState::Pending,
            summary: String::new(),
            node_id: node.into(),
            sessions: vec![],
            forgotten: false,
        },
        ending: Ending::Died(Cause::Closed),
        eulogy_line: None,
    };
    let mut w = World::default();
    w.node("old", NodeKind::Terminal, true);
    w.snapshot.nodes[0].label = "Ulf".into();
    let mut plot = Plot::default();
    // An older Ulf died in another terminal; its grave is newer than the one at "old".
    plot.graves.push(grave("grave-old", "Ulf", "term:old", 10));
    plot.graves
        .push(grave("grave-other", "Ulf", "term:other", 20));
    let ulf =
        |plot: &Plot, w: &World| owner_destination(Some(&w.snapshot), plot, "Ulf", Some("old"));
    assert_eq!(ulf(&plot, &w), Destination::Live(NodeId::terminal("old")));
    // Raised in a new terminal: found by name.
    w.snapshot.nodes[0].live = false;
    w.node("new", NodeKind::Terminal, true);
    w.snapshot.nodes[1].label = "Ulf".into();
    assert_eq!(ulf(&plot, &w), Destination::Live(NodeId::terminal("new")));
    // Dead: its own grave, by terminal, before a newer one with the same name.
    w.snapshot.nodes[1].live = false;
    assert_eq!(ulf(&plot, &w), Destination::Grave("grave-old".into()));
    let no_terminal = owner_destination(Some(&w.snapshot), &plot, "Ulf", None);
    assert_eq!(no_terminal, Destination::Grave("grave-other".into()));
    let nobody = owner_destination(Some(&w.snapshot), &plot, "Bob", Some("gone"));
    assert_eq!(nobody, Destination::Missing);
}
