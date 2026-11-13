//! The graveyard on the surface and its window, rendered headless (no window):
//! `cargo run --example graveyard -- OUT_DIR`.
//!
//! Writes the plot with stones in mixed states (dark and light, small and large holds, a
//! close-up and a hover card), the Graveyard window with a eulogy, a dead dwarf's ghost floating
//! up to it, and a risen dwarf climbing out of its grave. All data is synthetic, and the window
//! reads a graveyard written to a temp dir.
#[path = "support/headless.rs"]
mod headless;

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::sync::Arc;

use eframe::egui::{self, Pos2, Rect, pos2, vec2};
use serde_json::json;
use stronghold::graveyard::watch::{Ending, Grave, Plot};
use stronghold::graveyard::{Agent, Cause, EulogyState, IndexEntry};
use stronghold::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState};
use stronghold::orca::AgentIdentity;
use stronghold::risen::RisenAgent;
use stronghold::ui::clan_view::ClanView;
use stronghold::ui::farm::FarmView;
use stronghold::ui::farm::layout::{FarmInput, layout};
use stronghold::ui::graveyard::GraveyardModal;

const DAY: i64 = 86_400_000;
const EULOGY: &str = "Here lies Thrarik Flintbrow, who was sent to mend the demo app's login \
page and stayed until it held. He traced a session bug through three layers of middleware, \
found a cookie set twice, and fixed it with one careful line. He wrote the tests first, as a \
good dwarf should, and argued with the linter until it agreed with him. His pull request \
merged on a quiet Thursday, and he handed the follow-up to his clan before he was closed. He \
left one question open: whether the old login route can go. His last words: \"Gates green, \
the door is mended.\"";

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let gpu = headless::Gpu::new();
    for dark in [true, false] {
        let theme = if dark { "dark" } else { "light" };
        for (name, size) in [("small", [520, 380]), ("large", [1280, 800])] {
            surface(
                &gpu,
                &format!("{out}/surface-{name}-{theme}.png"),
                dark,
                size,
                None,
            );
        }
        surface(
            &gpu,
            &format!("{out}/surface-closeup-{theme}.png"),
            dark,
            [900, 560],
            Some(3.2),
        );
        window(&gpu, &format!("{out}/window-{theme}.png"), dark);
    }
    hover(&gpu, &format!("{out}/surface-hover.png"));
    cleanup(&gpu, &format!("{out}/cleanup-note.png"));
    ghost(&gpu, &out);
    rising(&gpu, &out);
}

fn context(dark: bool) -> egui::Context {
    let ctx = egui::Context::default();
    stronghold::ui::theme::install(&ctx);
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    ctx
}

fn node(name: &str, kind: NodeKind, state: NodeState) -> Node {
    Node {
        status_summary: None,
        id: NodeId::terminal(name),
        kind,
        label: name.into(),
        terminal_handle: Some(name.into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: (kind != NodeKind::King).then_some(AgentIdentity::Claude),
        worktree_path: Some(format!("/tmp/graveyard-fixture/demo-app/{name}")),
        branch: None,
        last_output_ms: None,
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
    snapshot
        .nodes
        .push(node("king", NodeKind::King, NodeState::Idle));
    for (name, state) in [
        ("login-fix", NodeState::Working),
        ("cart-rework", NodeState::Working),
        ("docs-pass", NodeState::Idle),
        ("flaky-test", NodeState::NeedsInput),
        ("search-index", NodeState::Working),
    ] {
        snapshot.nodes.push(node(name, NodeKind::Terminal, state));
    }
    snapshot
}

/// A dead dwarf: `age` days dead, with its eulogy written unless `pending`.
fn grave(n: usize, name: &str, age_ms: i64, ending: Ending) -> Grave {
    let now = stronghold::control::server::now_ms();
    let repo = if n.is_multiple_of(3) {
        "demo-web"
    } else {
        "demo-app"
    };
    Grave {
        entry: IndexEntry {
            ghost_id: format!("claude:ghost-{n}"),
            name: Some(name.into()),
            label: format!("task-{n}"),
            repo: Some(repo.into()),
            branch: Some(format!("demo/task-{n}")),
            died_at_ms: now - age_ms,
            cause: match ending {
                Ending::Closed => Cause::Closed,
                Ending::Vanished => Cause::Vanished,
                Ending::WorktreeRemoved => Cause::WorktreeRemoved,
                _ => Cause::Finished,
            },
            agent: Agent::Claude,
            dir: format!("2026/11/2026-11-10-ghost-{n}"),
            soul_kept: true,
            soul_bytes: 150_000,
            pinned: false,
            eulogy: EulogyState::Written,
            summary: format!("Finished task {n} and handed it over."),
            node_id: format!("term:dead-{n}"),
            sessions: Vec::new(),
            forgotten: false,
        },
        ending,
        eulogy_line: Some(format!("Here lies {name}, who finished task {n}.")),
    }
}

/// Ten dead: the newest fresh with its eulogy being written, one pinned, one risen.
fn plot() -> Plot {
    let names = [
        "Grimdok Coalbeard",
        "Thrarik Flintbrow",
        "Brombar Ironfoot",
        "Gorri Deephelm",
        "Kordal Anvilfist",
        "Hornar Stonebelly",
        "Dunmund Emberpick",
        "Ulfrik Gritshield",
        "Barek Alebrow",
        "Torgar Copperdelve",
    ];
    let endings = [
        Ending::Finished,
        Ending::HandedOver,
        Ending::Closed,
        Ending::Vanished,
        Ending::WorktreeRemoved,
    ];
    let mut graves: Vec<Grave> = names
        .iter()
        .enumerate()
        .map(|(i, name)| grave(i, name, 3 * 3_600_000 + i as i64 * DAY, endings[i % 5]))
        .collect();
    graves[0].entry.eulogy = EulogyState::Pending;
    graves[0].eulogy_line = None;
    graves[1].entry.died_at_ms -= 3 * 3_600_000 - DAY / 2;
    graves[2].entry.pinned = true;
    graves[5].entry.pinned = true;
    Plot { graves }
}

/// The ghost of `graves[3]` was summoned back as a terminal still in the clan.
fn risen(snapshot: &mut ClanSnapshot, plot: &Plot, slot: usize, name: &str, at_ms: i64) {
    let grave = &plot.graves[slot];
    let id = NodeId::terminal(name);
    snapshot.risen.insert(
        id.clone(),
        RisenAgent {
            node_id: id.to_string(),
            handle: name.into(),
            ghost_id: grave.entry.ghost_id.clone(),
            original_node_id: grave.entry.node_id.clone(),
            name: grave.name().into(),
            label: name.into(),
            risen_at_ms: at_ms,
            died_at_ms: grave.entry.died_at_ms,
            marked_at_ms: at_ms,
        },
    );
}

fn plot_rect(snapshot: &ClanSnapshot, size: [u32; 2]) -> Rect {
    let scene = layout(
        &FarmInput {
            snapshot,
            attention: &[],
            hidden: &BTreeSet::new(),
            pr_ready: &HashSet::new(),
            building: &HashSet::new(),
            now_ms: 0,
        },
        Rect::from_min_size(Pos2::ZERO, vec2(size[0] as f32, size[1] as f32)),
    );
    scene.graveyard.unwrap()
}

/// The hold with the graveyard on its surface; `zoom` pinches in on the plot.
fn surface(gpu: &headless::Gpu, path: &str, dark: bool, size: [u32; 2], zoom: Option<f32>) {
    let plot = plot();
    let mut snapshot = clan();
    snapshot
        .nodes
        .push(node("risen-one", NodeKind::Terminal, NodeState::Working));
    risen(
        &mut snapshot,
        &plot,
        3,
        "risen-one",
        stronghold::control::server::now_ms() - 10 * 60_000,
    );
    let mut farm = FarmView::new();
    farm.set_reduce_motion(false);
    farm.set_graveyard(Arc::new(plot));
    let mut clan = ClanView::new();
    clan.sync(&snapshot);
    let ctx = context(dark);
    let at = plot_rect(&snapshot, size).center();
    let frames = (0..12).map(|f| {
        let events = match (f, zoom) {
            (3, Some(z)) => vec![egui::Event::PointerMoved(at), egui::Event::Zoom(z)],
            _ => vec![egui::Event::PointerMoved(pos2(
                size[0] as f32 - 4.0,
                size[1] as f32 - 4.0,
            ))],
        };
        headless::input(size, 30.0 + f as f64 * 0.04, events)
    });
    gpu.capture(&ctx, size, frames, path, |ui| {
        farm.show(ui, &snapshot, &mut clan);
    });
    println!("{path}");
}

/// A stone's hover card.
fn hover(gpu: &headless::Gpu, path: &str) {
    let size = [900, 560];
    let plot = plot();
    let snapshot = clan();
    let rect = plot_rect(&snapshot, size);
    let mut farm = FarmView::new();
    farm.set_reduce_motion(false);
    farm.set_graveyard(Arc::new(plot));
    let mut clan = ClanView::new();
    clan.sync(&snapshot);
    let ctx = context(true);
    // Over the second stone; tooltips need the pointer to rest a moment.
    let px = rect.height() / 30.0;
    let at = pos2(
        rect.left() + (5.0 + 1.5 * 10.75) * px,
        rect.bottom() - 6.0 * px,
    );
    let frames = (0..40).map(|f| {
        let events = if f == 0 {
            vec![egui::Event::PointerMoved(at)]
        } else {
            vec![]
        };
        headless::input(size, 40.0 + f as f64 * 0.05, events)
    });
    gpu.capture(&ctx, size, frames, path, |ui| {
        farm.show(ui, &snapshot, &mut clan);
    });
    println!("{path}");
}

/// The worktree cleanup review: each worktree it removes says its souls will be buried.
fn cleanup(gpu: &headless::Gpu, path: &str) {
    use stronghold::worktrees::{Plan, PlanEntry, Verdict};
    let entry = |name: &str, remove: bool, reason: &str| PlanEntry {
        unlisted: false,
        wrap_up: Default::default(),
        id: format!("demo-app::{name}"),
        name: name.into(),
        repo: "demo-app".into(),
        path: format!("/tmp/graveyard-fixture/demo-app/{name}"),
        branch: Some(format!("demo/{name}")),
        bytes: Some(3 << 30),
        build: Vec::new(),
        verdict: Verdict {
            remove,
            reasons: vec![reason.into()],
            ..Verdict::default()
        },
    };
    let plan = Plan {
        entries: vec![
            entry("login-fix", true, "everything is in origin/main"),
            entry("cart-rework", true, "merged as PR #42"),
            entry("docs-pass", false, "live terminal: docs-pass"),
        ],
        orphans: Vec::new(),
        evaluated_at_ms: 0,
    };
    let ctx = context(true);
    let mut panel = stronghold::ui::worktrees::WorktreePanel::new(&ctx);
    panel.show_plan(plan);
    let size = [900, 420];
    let frames = (0..4).map(|f| headless::input(size, 1.0 + f as f64 * 0.05, vec![]));
    gpu.capture(&ctx, size, frames, path, |ui| {
        panel.show(ui);
    });
    println!("{path}");
}

/// Writes one synthetic ghost (manifest and eulogy) the window can read.
fn write_ghost(root: &Path, grave: &Grave) {
    let e = &grave.entry;
    let dir = root.join(&e.dir);
    std::fs::create_dir_all(&dir).unwrap();
    let born = jiff::Timestamp::from_millisecond(e.died_at_ms - 2 * DAY - 5 * 3_600_000).unwrap();
    let manifest = json!({
        "schema": 1, "ghost_id": e.ghost_id, "name": e.name, "label": e.label,
        "agent": "claude", "repo": e.repo,
        "worktree": {"path": "/tmp/graveyard-fixture/demo-app/task-0", "branch": e.branch},
        "orca": {"node_id": e.node_id},
        "links": {"prs": ["https://example.com/demo-app/pull/42"], "beads": ["demo-12"],
                  "ledger_notes": ["Session cookie was set twice"]},
        "death": {"at_ms": e.died_at_ms, "cause": "finished",
                  "finish": {"outcome": "handed_over", "summary": "PR merged; follow-up handed to the clan."}},
        "kickoff": "You are Thrarik Flintbrow, a dwarf in the clan.\n\nMend the demo app's login page.",
        "sessions": [{"agent": "claude", "id": "s-1", "role": "main", "original_path": "/tmp/x",
                      "ghost_path": "soul/x.jsonl.gz", "bytes": 1, "sha256": "0", "modified_ms": 0,
                      "first_ts": born.to_string()}],
        "soul_kept": true, "soul_bytes": 150000, "eulogy": "written", "summary": e.summary,
        "buried_at_ms": e.died_at_ms, "captured_by": "example",
    });
    std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("eulogy.md"), EULOGY).unwrap();
    let mut line = serde_json::to_value(e).unwrap();
    line["eulogy"] = json!("written");
    std::fs::write(root.join("index.jsonl"), format!("{line}\n")).unwrap();
}

/// The Graveyard window at a synthetic dwarf with its eulogy.
fn window(gpu: &headless::Gpu, path: &str, dark: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut plot = plot();
    plot.graves[1].entry.eulogy = EulogyState::Written;
    write_ghost(&root, &plot.graves[1]);
    let ghost = plot.graves[1].entry.ghost_id.clone();
    let mut modal = GraveyardModal::new(Some(root));
    modal.request(Some(ghost));
    let ctx = context(dark);
    let size = [1100, 720];
    let mut capture = headless::Capture::new(gpu, &ctx, size);
    for f in 0..30 {
        capture.frame(headless::input(size, 1.0 + f as f64 * 0.05, vec![]), |ui| {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, ui.visuals().panel_fill);
            modal.show_modal(ui.ctx(), &plot);
        });
        // Let the window's reader thread answer.
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    capture.save(path);
    println!("{path}");
}

/// A dwarf in the clan is closed: three frames of its ghost floating up, then its stone rising.
fn ghost(gpu: &headless::Gpu, out: &str) {
    let size = [1000, 700];
    let mut snapshot = clan();
    let mut farm = FarmView::new();
    farm.set_reduce_motion(false);
    farm.set_graveyard(Arc::new(plot()));
    let mut clan = ClanView::new();
    clan.sync(&snapshot);
    let ctx = context(true);
    let mut capture = headless::Capture::new(gpu, &ctx, size);
    let mut t = 50.0;
    let mut step =
        |capture: &mut headless::Capture, snapshot: &ClanSnapshot, clan: &mut ClanView, dt: f64| {
            t += dt;
            capture.frame(headless::input(size, t, vec![]), |ui| {
                farm.show(ui, snapshot, clan);
            });
        };
    for _ in 0..20 {
        step(&mut capture, &snapshot, &mut clan, 0.05);
    }
    snapshot.nodes.retain(|n| n.label != "search-index");
    clan.sync(&snapshot);
    let shots = [(0.45, "a"), (1.3, "b"), (2.2, "c"), (4.4, "d-stone-up")];
    let mut elapsed = 0.0;
    for (at, name) in shots {
        while elapsed + 0.05 <= at {
            step(&mut capture, &snapshot, &mut clan, 0.05);
            elapsed += 0.05;
        }
        let path = format!("{out}/ghost-{name}.png");
        capture.save(&path);
        println!("{path}");
    }
    ghost_arrival(gpu, out);
}

/// The end of the same flight, close up on the surface: the ghost comes over the roofs, sinks
/// into its grave, and the new stone rises.
fn ghost_arrival(gpu: &headless::Gpu, out: &str) {
    let size = [900, 560];
    let mut snapshot = clan();
    let rect = plot_rect(&snapshot, size);
    let mut farm = FarmView::new();
    farm.set_reduce_motion(false);
    farm.set_graveyard(Arc::new(plot()));
    let mut clan = ClanView::new();
    clan.sync(&snapshot);
    let ctx = context(true);
    let mut capture = headless::Capture::new(gpu, &ctx, size);
    let mut t = 90.0;
    let zoom_at = rect.left_top();
    for f in 0..20 {
        t += 0.05;
        let events = match f {
            3 => vec![egui::Event::PointerMoved(zoom_at), egui::Event::Zoom(2.0)],
            5 => vec![egui::Event::PointerGone],
            _ => vec![],
        };
        capture.frame(headless::input(size, t, events), |ui| {
            farm.show(ui, &snapshot, &mut clan);
        });
    }
    snapshot.nodes.retain(|n| n.label != "flaky-test");
    clan.sync(&snapshot);
    let shots = [
        (0.5, "f-0.5s"),
        (1.0, "g-1.0s"),
        (1.5, "h-1.5s"),
        (1.9, "i-1.9s"),
        (2.3, "j-2.3s"),
        (2.8, "k-2.8s"),
        (3.6, "l-3.6s"),
    ];
    let mut elapsed = 0.0;
    for (at, name) in shots {
        while elapsed + 0.05 <= at {
            t += 0.05;
            elapsed += 0.05;
            capture.frame(headless::input(size, t, vec![]), |ui| {
                farm.show(ui, &snapshot, &mut clan);
            });
        }
        let path = format!("{out}/ghost-{name}.png");
        capture.save(&path);
        println!("{path}");
    }
}

/// A ghost is summoned back: its stone cracks, earth bursts out, and the zombie climbs out and
/// walks down into the hold.
fn rising(gpu: &headless::Gpu, out: &str) {
    let size = [900, 560];
    let plot = plot();
    let mut snapshot = clan();
    let rect = plot_rect(&snapshot, size);
    let mut farm = FarmView::new();
    farm.set_reduce_motion(false);
    farm.set_graveyard(Arc::new(plot.clone()));
    let mut clan = ClanView::new();
    clan.sync(&snapshot);
    let ctx = context(true);
    let mut capture = headless::Capture::new(gpu, &ctx, size);
    let mut t = 70.0;
    let zoom_at = rect.center() + vec2(60.0, 40.0);
    for f in 0..20 {
        t += 0.05;
        let events = if f == 3 {
            vec![egui::Event::PointerMoved(zoom_at), egui::Event::Zoom(2.2)]
        } else {
            vec![]
        };
        capture.frame(headless::input(size, t, events), |ui| {
            farm.show(ui, &snapshot, &mut clan);
        });
    }
    snapshot
        .nodes
        .push(node("risen-one", NodeKind::Terminal, NodeState::Working));
    risen(
        &mut snapshot,
        &plot,
        4,
        "risen-one",
        stronghold::control::server::now_ms(),
    );
    clan.sync(&snapshot);
    let shots = [(0.35, "a"), (0.85, "b"), (1.5, "c"), (3.0, "d-walking")];
    let mut elapsed = 0.0;
    for (at, name) in shots {
        while elapsed + 0.05 <= at {
            t += 0.05;
            elapsed += 0.05;
            capture.frame(headless::input(size, t, vec![]), |ui| {
                farm.show(ui, &snapshot, &mut clan);
            });
        }
        let path = format!("{out}/rising-{name}.png");
        capture.save(&path);
        println!("{path}");
    }
}
