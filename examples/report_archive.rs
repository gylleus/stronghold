//! Headless captures of the Reports window from fixtures; no window or app services:
//! `cargo run --example report_archive -- OUT_DIR`.

#[path = "support/headless.rs"]
mod headless;

use eframe::egui;
use serde_json::json;
use stronghold::{
    agent_reports::{EnvoyAsks, Report},
    attention::Entry,
    model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState},
    review::mark::Origin,
    ui,
};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

fn main() {
    let out = std::env::args().nth(1).expect("OUT_DIR");
    std::fs::create_dir_all(&out).unwrap();
    let data = tempfile::tempdir().unwrap();
    // SAFETY: no other thread has started yet.
    unsafe {
        std::env::set_var("STRONGHOLD_DATA_DIR", data.path());
        std::env::set_var("STRONGHOLD_SETTINGS", data.path().join("settings.json"));
    }
    stronghold::user::set(&stronghold::user::UserSettings {
        name: Some("Karl".into()),
    });
    let gpu = headless::Gpu::new();
    let now = stronghold::control::server::now_ms();
    let snapshot = clan(now);
    let entries = reports(now);
    let asks = EnvoyAsks::default();
    let restores = Default::default();
    for (theme, name) in [(egui::Theme::Dark, "dark"), (egui::Theme::Light, "light")] {
        for width in [1200, 740, 390] {
            let size = [width, 1000];
            for scene in ["window", "open", "end", "menu"] {
                let ctx = egui::Context::default();
                ui::theme::install(&ctx);
                ctx.set_theme(theme);
                let mut panel = ui::agent_reports::Panel::default();
                panel.open();
                let mut capture = headless::Capture::new(&gpu, &ctx, size);
                let mut draw = |ui: &mut egui::Ui| {
                    egui::CentralPanel::default().show(ui, |_| {});
                    panel.show(ui.ctx(), &entries, &asks, &restores, &snapshot, None);
                };
                for f in 0..4 {
                    capture.frame(
                        headless::input(size, 10.0 + f as f64 * 0.1, vec![]),
                        &mut draw,
                    );
                }
                let mut time = 100.0;
                match scene {
                    "window" => {}
                    "menu" => capture.click(&ui::icons::DOTS.to_string(), &mut draw),
                    _ => {
                        for fold in FOLDS {
                            while capture.find(fold, &mut draw).is_none_or(|p| p.y > 690.0) {
                                assert!(time < 140.0, "{fold} never scrolled into view");
                                scroll(&mut capture, size, &mut time, -80.0, &mut draw);
                            }
                            capture.click(fold, &mut draw);
                            time += 1.0;
                        }
                        if scene == "end" {
                            for _ in 0..30 {
                                scroll(&mut capture, size, &mut time, -200.0, &mut draw);
                            }
                        } else {
                            // Brings the first fold to the window's top, or as near as it goes.
                            let mut last = None;
                            loop {
                                let at = capture.find(FOLDS[0], &mut draw).map(|p| p.y);
                                if at.is_none_or(|y| y < 160.0) || at == last {
                                    break;
                                }
                                last = at;
                                scroll(&mut capture, size, &mut time, -40.0, &mut draw);
                            }
                        }
                    }
                }
                capture.idle(0.4, &mut draw);
                capture.save(&format!("{out}/reports-{scene}-{name}-{width}.png"));
            }
        }
    }
}

/// The folds a capture opens.
const FOLDS: &[&str] = &["FYI", "ARCHIVED"];

/// One wheel step of `delta` points over the window's list.
fn scroll(
    capture: &mut headless::Capture,
    size: [u32; 2],
    time: &mut f64,
    delta: f32,
    draw: impl FnMut(&mut egui::Ui),
) {
    let at = egui::pos2(size[0] as f32 - 200.0, 400.0);
    let events = vec![
        egui::Event::PointerMoved(at),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, delta),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        },
    ];
    *time += 0.1;
    capture.frame(headless::input(size, *time, events), draw);
}

fn node(handle: &str, label: &str, kind: NodeKind, parked: bool, now: i64) -> Node {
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
        agent: None,
        worktree_path: Some(format!(
            "/tmp/report-archive/orca/workspaces/demo-app/{handle}"
        )),
        branch: Some(format!("demo/{handle}")),
        last_output_ms: Some(now - 2 * MINUTE),
        preview: None,
        state: NodeState::Idle,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: parked.then_some(now - DAY),
    }
}

/// Live, parked and closed dwarves and the Envoy; the closed ones have no node.
fn clan(now: i64) -> ClanSnapshot {
    let mut snapshot = ClanSnapshot::default();
    for (handle, label, kind, parked) in [
        ("tax", "Dvalin Copperkey", NodeKind::Terminal, false),
        ("guides", "Orrin Pageforge", NodeKind::Terminal, false),
        ("login", "Thora Gatewright", NodeKind::Terminal, false),
        ("search", "Brokk Freshtally", NodeKind::Terminal, false),
        ("cache", "Sigurd Cachewright", NodeKind::Terminal, false),
        (
            "seasonal",
            "Regional seasonal recs",
            NodeKind::Terminal,
            true,
        ),
        ("envoy", "Envoy", NodeKind::Envoy, false),
    ] {
        snapshot.nodes.push(node(handle, label, kind, parked, now));
    }
    snapshot.built_at_ms = now;
    snapshot.add_king();
    snapshot
}

/// What needs Karl, recent and old done reports, closed dwarves' reports and run failures.
fn reports(now: i64) -> Vec<Entry> {
    [
        ("tax", "Dvalin Copperkey", json!({"kind": "question",
            "summary": "Tax rounding: round per line or per order? The old API rounds per line; the spec says per order."}), 50 * MINUTE),
        ("guides", "Orrin Pageforge", json!({"kind": "todo", "summary": "Log in to the docs host so I can preview the guide.",
            "action": "docs-cli login --profile demo", "action_type": "command"}), 25 * MINUTE),
        ("seasonal", "Regional seasonal recs", json!({"kind": "question",
            "summary": "Keep the regional split for the Nordics, or fold them into one market?"}), 2 * DAY),
        ("login", "Thora Gatewright", json!({"kind": "done",
            "summary": "Login fix merged: the session cookie was set twice. Tests green.",
            "url": "https://example.com/demo-app/pull/42"}), 3 * HOUR),
        ("search", "Brokk Freshtally", json!({"kind": "done",
            "summary": "Live recs measured for two merchants; both still at test volume."}), 2 * DAY),
        ("cache", "Sigurd Cachewright", json!({"kind": "done",
            "summary": "Cache warmer shipped; hit rate is back to 97%."}), 5 * DAY),
        ("mockups", "Gunnhild Sketchmark", json!({"kind": "question",
            "summary": "Which UI mockup option do you want to go with?"}), 7 * DAY),
        ("rebase", "Ivar Rebaseworth", json!({"kind": "done",
            "summary": "PR #12618 is rebased onto main and ready."}), 8 * DAY),
        ("envoy", "Envoy", json!({"kind": "blocked",
            "summary": "Relay relay-75 to \"Rec cards own-colourway entries\" expired before a reply."}), 4 * DAY),
    ]
    .into_iter()
    .map(|(handle, label, args, age)| {
        let origin = Origin {
            terminal_handle: Some(handle.into()),
            ..Default::default()
        };
        let mut report = Report::new(&args, origin, now - age).unwrap();
        report.label = label.into();
        entry(handle, report)
    })
    .chain([run_failure("run-a", "Fix checkout", now - 4 * DAY)])
    .collect()
}

fn run_failure(run: &str, objective: &str, at_ms: i64) -> Entry {
    let mut report = Report::new(
        &json!({"kind": "blocked", "summary": "2 failed, no retry: checkout e2e timed out twice"}),
        Origin {
            terminal_handle: Some("unused".into()),
            ..Default::default()
        },
        at_ms,
    )
    .unwrap();
    report.node_id = format!("run-failures:{run}");
    report.origin = Origin::default();
    report.label = objective.into();
    entry("", report)
}

fn entry(handle: &str, report: Report) -> Entry {
    Entry {
        node_id: report.node_id.clone(),
        handle: handle.into(),
        label: report.label.clone(),
        slot: 0,
        queued_at_ms: report.at_ms,
        report: Some(report),
    }
}
