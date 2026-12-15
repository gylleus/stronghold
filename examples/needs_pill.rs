//! Headless captures of the needs-you pill, its popover and the floating approve panel over the
//! hold: `cargo run --example needs_pill -- --headless OUT_DIR`.
//!
//! Saves `OUT_DIR/<shot>-<width>-<dark|light>.png` for the top bar at 0, 3 and urgent, the open
//! popover and the panel on a held draft. In-memory fixtures only; no window, app or Orca call.

#[path = "support/headless.rs"]
mod headless;

use std::collections::BTreeSet;

use eframe::egui;
use serde_json::json;
use stronghold::{
    agent_reports::{EnvoyAsks, EnvoyItem, EnvoyItemKind, Report},
    ask::AskRequest,
    attention::{
        Entry,
        needs::{NeedsInputs, NeedsSummary, collect},
    },
    control::server::now_ms,
    envoy::{
        drafts::{Draft, DraftKind, ReplyTo, RequestLink},
        inbox::Inbox,
    },
    model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState, RunSummary},
    orca::{AgentIdentity, gates::Gate},
    review::mark::Origin,
    ui::{
        self, agent_reports::EnvoyReview, clan_view::ClanView, envoy::DraftsPanel, farm::FarmView,
        needs_panel::NeedsPanel,
    },
};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

fn node(handle: &str, label: &str, kind: NodeKind, state: NodeState) -> Node {
    Node {
        status_summary: None,
        mission: None,
        id: NodeId::terminal(handle),
        kind,
        label: label.into(),
        terminal_handle: Some(handle.into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: Some(AgentIdentity::Claude),
        worktree_path: Some(format!("/tmp/needs-pill/{handle}")),
        branch: None,
        last_output_ms: Some(now_ms() - 2 * MINUTE),
        preview: None,
        state,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    }
}

fn clan() -> ClanSnapshot {
    let mut snapshot = ClanSnapshot::default();
    for (handle, label, kind, state) in [
        ("envoy", "Envoy", NodeKind::Envoy, NodeState::Idle),
        (
            "coord",
            "Master Tallyhorn",
            NodeKind::Coordinator,
            NodeState::Working,
        ),
        (
            "w-tax",
            "Dvalin Copperkey",
            NodeKind::Terminal,
            NodeState::NeedsInput,
        ),
        (
            "w-cart",
            "Brokk Ironvein",
            NodeKind::Terminal,
            NodeState::Working,
        ),
        (
            "guides",
            "Orrin Pageforge",
            NodeKind::Terminal,
            NodeState::Idle,
        ),
    ] {
        snapshot.nodes.push(node(handle, label, kind, state));
    }
    snapshot.nodes.push(node(
        "tarn",
        "Tarn Gistforge",
        NodeKind::Terminal,
        NodeState::Idle,
    ));
    snapshot.runs = vec![RunSummary {
        id: "run-checkout".into(),
        objective: Some("Revamp the checkout API".into()),
        coordinator: Some(NodeId::terminal("coord")),
        task_counts: None,
    }];
    snapshot.add_king();
    snapshot
}

/// What needs the user in each shot.
struct Fixtures {
    drafts: Vec<Draft>,
    entries: Vec<Entry>,
    gates: Vec<Gate>,
}

fn held_draft(now: i64) -> Draft {
    let mut draft = Draft::reply(
        ReplyTo {
            conversation: "C123".into(),
            ts: "1790000000.000001".into(),
        },
        None,
        "Hi Avery! The release notes are in the shared folder, and the build passed all checks. \
         I'll send you the preview link once it's live on staging."
            .into(),
        "Avery asked where the release notes are and whether the build passed.".into(),
        now - HOUR,
    );
    draft.id = "envoy-draft-1".into();
    draft.request = Some(RequestLink {
        id: "envoy-request-1".into(),
        turn_id: 1,
        original_ask: "Tell Avery the notes are ready and the build is green.".into(),
        requester: "Tarn Gistforge".into(),
        why: "Avery is waiting on the release".into(),
        agent: true,
        karl_asked: None,
    });
    draft.hold = Some("the Envoy did not request auto-send".into());
    draft
}

fn entry(report: Report) -> Entry {
    Entry {
        node_id: report.node_id.clone(),
        handle: String::new(),
        label: report.label.clone(),
        slot: 0,
        queued_at_ms: report.at_ms,
        report: Some(report),
    }
}

fn plain(kind: &str, handle: &str, label: &str, summary: &str, at: i64) -> Report {
    let mut report = Report::new(
        &json!({"kind": kind, "summary": summary}),
        Origin {
            terminal_handle: Some(handle.into()),
            ..Default::default()
        },
        at,
    )
    .unwrap();
    report.label = label.into();
    report
}

fn envoy_item(kind: EnvoyItemKind, summary: &str, at: i64) -> Report {
    let ask = AskRequest::from_params(&json!({
        "question": summary,
        "thread": "C123:1790000000.000002",
        "origin": {"terminal_handle": "envoy"},
    }))
    .unwrap();
    let mut report = plain("question", "envoy", "Envoy", summary, at);
    let mut item = EnvoyItem::ask(&ask, report.id.clone());
    if kind == EnvoyItemKind::Stuck {
        item.kind = kind;
        item.key = "envoy:stuck".into();
        item.severity = stronghold::notify::Severity::Urgent;
        report.kind = "blocked".into();
    }
    report.envoy = Some(item);
    report
}

fn fixtures(shot: &str) -> Fixtures {
    let now = now_ms();
    let mut f = Fixtures {
        drafts: Vec::new(),
        entries: Vec::new(),
        gates: Vec::new(),
    };
    if shot == "bar-0" {
        return f;
    }
    f.drafts.push(held_draft(now));
    f.entries.push(entry(envoy_item(
        EnvoyItemKind::Ask,
        "Should I tell Avery the release moved to Friday?",
        now - 21 * HOUR,
    )));
    f.entries.push(entry(plain(
        "question",
        "w-tax",
        "Dvalin Copperkey",
        "Tax rounding: round per line or per order? The old API rounds per line.",
        now - 4 * HOUR,
    )));
    if shot == "bar-3" || shot == "panel" {
        return f;
    }
    f.entries.push(entry(envoy_item(
        EnvoyItemKind::Stuck,
        "3 Slack events waiting because the Envoy is busy",
        now - 12 * MINUTE,
    )));
    if shot == "bar-urgent" {
        return f;
    }
    let mut outgoing = held_draft(now);
    outgoing.id = "envoy-draft-2".into();
    outgoing.kind = DraftKind::Outgoing;
    outgoing.request = None;
    outgoing.text = "Heads-up: the staging deploy is paused until the migration lands.".into();
    outgoing.created_ms = now - 2 * HOUR;
    f.drafts.push(outgoing);
    f.entries.push(entry(plain(
        "blocked",
        "envoy",
        "Envoy",
        "Relay to the build agent is out of date: the correction was rate-limited.",
        now - 27 * HOUR,
    )));
    f.gates.push(Gate {
        id: "gate-colour".into(),
        run_id: "run-checkout".into(),
        task_id: "task-1".into(),
        question: "Blue or green for the checkout button?".into(),
        options: vec!["Blue".into(), "Green".into()],
        status: "pending".into(),
        resolution: None,
    });
    f
}

fn summary(f: &Fixtures, snapshot: &ClanSnapshot) -> NeedsSummary {
    let empty = BTreeSet::new();
    collect(
        &NeedsInputs {
            dismissals: &Default::default(),
            drafts: &f.drafts,
            hidden_drafts: &empty,
            requests: &[],
            dismissed_requests: &empty,
            reports: &f.entries,
            asks: &EnvoyAsks::default(),
            snapshot,
            gates: f.gates.iter().collect(),
        },
        now_ms(),
    )
}

/// The app's top bar, with the pill in its needs-you slot.
fn top_bar(ui: &mut egui::Ui, summary: &NeedsSummary) {
    ui::top_bar::panel().show(ui, |ui| {
        ui::top_bar::top_bar(ui, &ui::top_bar::TopBar::default(), summary);
    });
}

fn shoot(gpu: &headless::Gpu, out: &str, shot: &str, width: u32, dark: bool) {
    let ctx = egui::Context::default();
    ui::theme::install(&ctx);
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let snapshot = clan();
    let f = fixtures(shot);
    let mut summary = summary(&f, &snapshot);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(stronghold::attention::dismissals::FILE);
    let mut dismissals = stronghold::attention::dismissals::Dismissals::default();
    let mut undo = None;
    if matches!(shot, "dismissed" | "undone") {
        let item = summary.items[0].clone();
        dismissals.dismiss(&path, &item).unwrap();
        for i in &mut summary.items {
            i.dismissed = dismissals.contains(i);
        }
        undo = Some(item);
    }
    let all = summary.clone();
    summary = summary.visible();
    let mut farm = FarmView::new();
    farm.set_reduce_motion(false);
    let mut clan_view = ClanView::new();
    clan_view.sync(&snapshot);
    let mut drafts_panel = DraftsPanel::default();
    let mut panel = NeedsPanel::default();
    if shot == "panel" {
        panel.open_at("draft:envoy-draft-1");
    }
    let inbox = Inbox::default();
    let asks = EnvoyAsks::default();
    let size = [width, if width == 390 { 844 } else { 800 }];
    let mut capture = headless::Capture::new(gpu, &ctx, size);
    let label = ui::needs_pill::label(summary.items.len(), summary.urgent);
    let mut draw = |ui: &mut egui::Ui| {
        top_bar(ui, &summary);
        if let Some(item) = &undo {
            let (restore, _) = ui::needs_panel::undo_notice(ui.ctx());
            if restore {
                dismissals.undo(&path, item).unwrap();
                summary = all.clone();
                for i in &mut summary.items {
                    i.dismissed = dismissals.contains(i);
                }
                summary = summary.clone().visible();
                undo = None;
            }
        }
        egui::CentralPanel::default().show(ui, |ui| farm.show(ui, &snapshot, &mut clan_view));
        panel.show(
            ui.ctx(),
            &summary,
            EnvoyReview {
                panel: &mut drafts_panel,
                drafts: &f.drafts,
                inbox: &inbox,
                dry_run: false,
            },
            &f.entries,
            &asks,
            &snapshot,
            None,
        );
    };
    capture.idle(1.0, &mut draw);
    if shot == "popover" {
        capture.click(&label, &mut draw);
        capture.idle(0.5, &mut draw);
    }
    if shot == "undone" {
        capture.click("Undo", &mut draw);
        capture.idle(0.5, &mut draw);
    }
    let theme = if dark { "dark" } else { "light" };
    capture.shot(&format!("{out}/{shot}-{width}-{theme}.png"));
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args
        .iter()
        .position(|a| a == "--headless")
        .and_then(|i| args.get(i + 1))
        .expect("usage: needs_pill --headless OUT_DIR");
    let only = args
        .iter()
        .position(|a| a == "--only")
        .and_then(|i| args.get(i + 1));
    std::fs::create_dir_all(out).unwrap();
    let gpu = headless::Gpu::new();
    for dark in [true, false] {
        for width in [1200, 740, 390] {
            for shot in [
                "bar-0",
                "bar-3",
                "bar-urgent",
                "popover",
                "panel",
                "dismissed",
                "undone",
            ] {
                if only.is_none_or(|only| only == shot) {
                    shoot(&gpu, out, shot, width, dark);
                }
            }
        }
    }
}
