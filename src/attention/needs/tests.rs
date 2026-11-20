use super::*;
use crate::{
    agent_reports::{AskMeta, EnvoyAnswer, envoy::ask_report},
    envoy::{
        drafts::{ReplyTo, RequestLink},
        requests::{Requester, Turn},
    },
    model::{Node, NodeState},
    review::mark::Origin,
};
use serde_json::json;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const NOW: i64 = 30 * DAY;

#[derive(Default)]
struct World {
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
    Request {
        id: id.into(),
        to: "Release review".into(),
        requester: Some(
            Requester::from_origin(Origin {
                terminal_handle: Some("build".into()),
                ..Default::default()
            })
            .unwrap(),
        ),
        binding_approved: true,
        binding_sequence: 0,
        binding_proposal: None,
        turns: vec![],
        thread: None,
        status: Status::Sent,
        settled: false,
        adopted_ms: None,
        reply_after_us: None,
        orphan_kept: false,
        close_requested: false,
        deliveries: vec![],
    }
}

fn turn(status: Status, draft_id: Option<&str>) -> Turn {
    Turn {
        id: 1,
        ask: "Review abc012".into(),
        karl_asked: None,
        why: "Unblock the release".into(),
        urgency: "normal".into(),
        expect_reply: true,
        created_ms: NOW - HOUR,
        status,
        draft_id: draft_id.map(Into::into),
        forwarded: false,
        dry_run: false,
        error: None,
    }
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
    assert_eq!(item.subtitle, "Reply · from the Envoy");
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
    assert!(report_needs_karl(report, false, NOW));
    assert!(!report_archivable(report, false, NOW));
    assert_eq!(w.keys(), vec![key]);

    let report = w.entries[0].report.as_mut().unwrap();
    report.envoy.as_mut().unwrap().answer = Some(EnvoyAnswer {
        answer: "yes".into(),
        text: String::new(),
    });
    assert!(!report_needs_karl(report, false, NOW));
    assert!(
        !report_archivable(report, false, NOW),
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
    let mut dismissed = request("dismissed");
    dismissed.requester = None;
    w.requests = vec![owned, drafted, unowned, lost, dismissed];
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
        BTreeSet::from(["draft:d1", "request:unowned", "request:lost"])
    );
    let draft = summary.find(&NeedsTarget::EnvoyDraft("d1".into())).unwrap();
    assert_eq!(draft.subtitle, "Reply · asked by Build dwarf");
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

    // Scheduled for auto-send: its request waits too.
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
    assert!(report_archivable(closed, false, NOW));
    let summary = w.summary();
    let failure = summary.items.iter().find(|i| i.key == failures[0]).unwrap();
    assert_eq!(failure.target, NeedsTarget::Node(NodeId::king()));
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
