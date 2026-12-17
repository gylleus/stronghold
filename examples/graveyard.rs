//! Renders the graveyard on the surface and its window headless:
//! `cargo run --example graveyard -- OUT_DIR`.
//!
//! Writes the plot with stones in mixed states (dark and light, small and large holds, a
//! close-up and a hover card), the plot in holds with queues from 800 to 2400 wide, the
//! Graveyard window with a eulogy, a dead dwarf's ghost floating up to it, a risen dwarf
//! climbing out of its grave, and the window's summon plans. All data is synthetic: the window
//! reads a graveyard, session dirs and a git repo written to temp dirs, Orca is faked, and the
//! app's spawn is held so nothing is ever launched.
#[path = "support/headless.rs"]
mod headless;

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, Pos2, Rect, pos2, vec2};
use serde_json::json;
use stronghold::graveyard::summon::Env;
use stronghold::graveyard::watch::{Ending, Grave, Plot};
use stronghold::graveyard::{Agent, Cause, EulogyState, Graveyard, IndexEntry, Sources};
use stronghold::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState};
use stronghold::orca::AgentIdentity;
use stronghold::orca::spawn::Repo;
use stronghold::risen::RisenAgent;
use stronghold::ui::clan_view::ClanView;
use stronghold::ui::farm::FarmView;
use stronghold::ui::farm::layout::{FarmInput, layout};
use stronghold::ui::graveyard::{ActEnv, GraveyardModal, SummonSpawn};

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
        window(&gpu, &format!("{out}/window-{theme}.png"), dark, false);
        window(&gpu, &format!("{out}/catacombs-{theme}.png"), dark, true);
        // (name, size, dwarves at work, their repos, dwarves waiting)
        for (name, size, dwarves, repos, waiting) in [
            ("1100", [1100, 900], 20, 4, 2),
            ("1100-px3.5", [1100, 1000], 5, 1, 2),
            ("800", [800, 650], 8, 2, 5),
            ("2400", [2400, 1300], 20, 4, 2),
        ] {
            let path = format!("{out}/hold-{name}-{theme}.png");
            hold(&gpu, &path, dark, size, dwarves, repos, waiting);
        }
    }
    hover(&gpu, &format!("{out}/surface-hover.png"));
    art_variants(&gpu, &out);
    ghost(&gpu, &out);
    rising(&gpu, &out);
    summon(&gpu, &out);
}

/// Empty and full plots under the same art controls as the dwarves; verify a real click too.
fn art_variants(gpu: &headless::Gpu, out: &str) {
    use stronghold::ui::dwarf::cutout::Outline;
    use stronghold::ui::farm::art::ArtSettings;
    let size = [900, 560];
    for (name, count, outline, palette) in [
        ("empty", 0, Outline::Fine, ""),
        ("regular", 3, Outline::Regular, ""),
        ("bold-palette", 12, Outline::Bold, "endesga-32"),
    ] {
        let mut dead = plot();
        dead.graves.truncate(count);
        let expected = dead.graves.get(1).map(|g| g.entry.ghost_id.clone());
        let snapshot = clan();
        let rect = plot_rect(&snapshot, size);
        let px = rect.height() / 30.0;
        let at = pos2(
            rect.left() + (5.0 + 1.5 * 10.75) * px,
            rect.bottom() - 7.0 * px,
        );
        let mut farm = FarmView::new();
        farm.set_reduce_motion(true);
        farm.set_art(&ArtSettings {
            outline,
            palette: palette.into(),
            ..Default::default()
        });
        farm.set_graveyard(Arc::new(dead));
        let mut clan = ClanView::new();
        clan.sync(&snapshot);
        let ctx = context(true);
        let mut capture = headless::Capture::new(gpu, &ctx, size);
        for f in 0..12 {
            capture.frame(
                headless::input(size, 30.0 + f as f64 * 0.04, vec![]),
                |ui| {
                    farm.show(ui, &snapshot, &mut clan);
                },
            );
        }
        for pressed in [true, false] {
            let events = vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ];
            capture.frame(
                headless::input(size, if pressed { 31.0 } else { 31.1 }, events),
                |ui| {
                    let response = farm.show(ui, &snapshot, &mut clan);
                    if !pressed {
                        assert!(response.open_graveyard, "{name}: plot click");
                        assert_eq!(response.open_ghost, expected, "{name}: the clicked dwarf");
                        assert!(!response.clicked_empty);
                    }
                },
            );
        }
        for f in 0..4 {
            let events = if f == 0 {
                vec![
                    egui::Event::PointerMoved(rect.center()),
                    egui::Event::Zoom(3.2),
                ]
            } else {
                vec![]
            };
            capture.frame(
                headless::input(size, 32.0 + f as f64 * 0.04, events),
                |ui| {
                    farm.show(ui, &snapshot, &mut clan);
                },
            );
        }
        capture.save(&format!("{out}/surface-{name}.png"));
    }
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
        mission: None,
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

/// A dead dwarf, `age_ms` dead, with its eulogy written.
fn grave(n: usize, name: &str, age_ms: i64, ending: Ending) -> Grave {
    let now = stronghold::control::server::now_ms();
    let repo = if n.is_multiple_of(3) {
        "demo-web"
    } else {
        "demo-app"
    };
    Grave {
        entry: IndexEntry {
            archived_at_ms: None,
            stats: None,
            ghost_id: format!("claude:ghost-{n}"),
            name: Some(name.into()),
            label: format!("task-{n}"),
            repo: Some(repo.into()),
            branch: Some(format!("demo/task-{n}")),
            died_at_ms: now - age_ms,
            cause: match ending {
                Ending::Died(cause) => cause,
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

/// Ten dead: the two newest fresh, the newest with its eulogy pending, two pinned.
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
        Ending::Died(Cause::Finished),
        Ending::HandedOver,
        Ending::Died(Cause::Closed),
        Ending::Died(Cause::Vanished),
        Ending::Died(Cause::WorktreeRemoved),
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
    Plot {
        archive: vec![],
        graves,
        queued: Vec::new(),
    }
}

/// Marks the ghost in `slot` as summoned back as terminal `name`.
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

/// A hold `size` big with the Envoy live, `dwarves` at work across `repos`, `waiting` in the
/// queue and three dead.
fn hold(
    gpu: &headless::Gpu,
    path: &str,
    dark: bool,
    size: [u32; 2],
    dwarves: usize,
    repos: usize,
    waiting: usize,
) {
    let mut snapshot = ClanSnapshot::default();
    snapshot
        .nodes
        .push(node("king", NodeKind::King, NodeState::Idle));
    snapshot
        .nodes
        .push(node("envoy", NodeKind::Envoy, NodeState::Idle));
    for i in 0..dwarves {
        let mut dwarf = node(
            &format!("dwarf-{i}"),
            NodeKind::Terminal,
            NodeState::Working,
        );
        dwarf.worktree_path = Some(format!(
            "/tmp/graveyard-fixture/orca/workspaces/repo-{}/dwarf-{i}",
            i % repos
        ));
        snapshot.nodes.push(dwarf);
    }
    for i in 0..waiting {
        snapshot.nodes.push(node(
            &format!("waiting-{i}"),
            NodeKind::Terminal,
            NodeState::NeedsInput,
        ));
    }
    let mut dead = plot();
    dead.graves.truncate(3);
    let mut farm = FarmView::new();
    farm.set_reduce_motion(false);
    farm.set_graveyard(Arc::new(dead));
    let mut clan = ClanView::new();
    clan.sync(&snapshot);
    let ctx = context(dark);
    let frames = (0..12).map(|f| headless::input(size, 30.0 + f as f64 * 0.04, vec![]));
    gpu.capture(&ctx, size, frames, path, |ui| {
        farm.show(ui, &snapshot, &mut clan);
    });
    println!("{path}");
}

/// Writes one synthetic ghost (manifest and eulogy) the window can read. One whose soul isn't
/// kept also carries an earlier rising, so its summon plan has a warning.
fn write_ghost(root: &Path, grave: &Grave) {
    let pruned = !grave.entry.soul_kept;
    let e = &grave.entry;
    let dir = root.join(&e.dir);
    std::fs::create_dir_all(&dir).unwrap();
    let born = jiff::Timestamp::from_millisecond(e.died_at_ms - 2 * DAY - 5 * 3_600_000).unwrap();
    let manifest = json!({
        "archived_at_ms": e.archived_at_ms, "stats": e.stats, "model": "claude-opus-5-5",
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
        "soul_kept": !pruned, "soul_bytes": if pruned { 0 } else { 150000 }, "eulogy": "written",
        "summary": e.summary, "buried_at_ms": e.died_at_ms, "captured_by": "example",
        "risings": if pruned {
            json!([{"at_ms": e.died_at_ms + DAY, "mode": "resurrect", "node_id": "term:risen-once"}])
        } else {
            json!([])
        },
    });
    std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join(stronghold::graveyard::watch::EULOGY_FILE), EULOGY).unwrap();
    let mut line = serde_json::to_value(e).unwrap();
    line["eulogy"] = json!("written");
    std::fs::write(root.join("index.jsonl"), format!("{line}\n")).unwrap();
}

/// The Graveyard window at a synthetic dwarf with its eulogy, and in the dark with its Consult
/// box open.
fn window(gpu: &headless::Gpu, path: &str, dark: bool, archive: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut plot = plot();
    let start = if archive { 1 } else { 2 };
    plot.archive = plot.graves.drain(start..start + 6).collect();
    for grave in &mut plot.archive {
        let e = &mut grave.entry;
        e.died_at_ms -= 16 * DAY;
        e.archived_at_ms = Some(e.died_at_ms + 14 * DAY);
        e.pinned = false;
        e.soul_kept = false;
        e.soul_bytes = 0;
        e.stats = Some(stronghold::graveyard::ArchiveStats {
            tokens: Some(stronghold::claude::TokenCounts {
                output: 89_000,
                ..Default::default()
            }),
            estimated_usd_micros: Some(14_000_000),
            tool_calls: Some(212),
        });
    }
    let selected = if archive {
        &plot.archive[0]
    } else {
        &plot.graves[1]
    };
    write_ghost(&root, selected);
    let ghost = selected.entry.ghost_id.clone();
    let shown = Arc::new(plot.clone());
    let mut modal = GraveyardModal::new(Some(root.clone()), acting(&root, None, None));
    modal.request(Some(ghost));
    let ctx = context(dark);
    let mut capture = headless::Capture::new(gpu, &ctx, [1100, 720]);
    let mut draw = window_frame(&mut modal, &shown);
    // Lets the window's reader thread answer.
    capture.idle(1.5, &mut draw);
    capture.shot(path);
    if dark && !archive {
        capture.click("Consult…", &mut draw);
        capture.idle(0.2, &mut draw);
        capture.shot(&path.replace(".png", "-consult.png"));
    }
}

/// The Graveyard window over a plain panel.
fn window_frame<'a>(
    modal: &'a mut GraveyardModal,
    shown: &'a Arc<Plot>,
) -> impl FnMut(&mut egui::Ui) + 'a {
    move |ui| {
        ui.painter()
            .rect_filled(ui.max_rect(), 0.0, ui.visuals().panel_fill);
        modal.show_modal(ui.ctx(), shown);
    }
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

/// The window's acts against scratch session dirs under `base`, Orca faked with `repo`.
fn acting(base: &Path, repo: Option<Repo>, spawn: Option<SummonSpawn>) -> ActEnv {
    ActEnv {
        sources: Sources::under(base).unwrap(),
        env: Arc::new(DemoEnv { repo }),
        spawn,
    }
}

/// Orca, `gh` and `bd` as a summon sees them: at most one repo, nobody at work, PRs merged and
/// beads closed.
struct DemoEnv {
    repo: Option<Repo>,
}

impl Env for DemoEnv {
    fn repos(&self) -> Result<Vec<Repo>, String> {
        Ok(self.repo.clone().into_iter().collect())
    }
    fn who_works_in(&self, _path: &str) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn pr_state(&self, _url: &str, _deadline: Instant) -> Option<String> {
        Some("MERGED".into())
    }
    fn bead_status(&self, _id: &str, _dir: &str, _deadline: Instant) -> Option<String> {
        Some("closed".into())
    }
    fn now_ms(&self) -> i64 {
        stronghold::control::server::now_ms()
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "demo")
        .env("GIT_AUTHOR_EMAIL", "demo@example.com")
        .env("GIT_COMMITTER_NAME", "demo")
        .env("GIT_COMMITTER_EMAIL", "demo@example.com")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A scratch `demo-app` repo whose dwarf worked in `login-fix` on `demo/login-fix`, one commit
/// behind main; the dwarf's session transcript; and its ghost buried in a scratch graveyard.
/// Returns the graveyard root, the repo as Orca lists it and the ghost's grave.
fn bury_demo(base: &Path) -> (PathBuf, Repo, Grave) {
    let main = base.join("demo-app");
    std::fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q", "-b", "main"]);
    std::fs::write(main.join("README.md"), "demo").unwrap();
    git(&main, &["add", "."]);
    git(&main, &["commit", "-q", "-m", "first"]);
    let wt = base.join("login-fix");
    let wt_str = wt.to_string_lossy().into_owned();
    git(
        &main,
        &["worktree", "add", "-q", "-b", "demo/login-fix", &wt_str],
    );
    let head = git(&wt, &["rev-parse", "--short", "HEAD"]);
    std::fs::write(main.join("CHANGELOG.md"), "later").unwrap();
    git(&main, &["add", "."]);
    git(&main, &["commit", "-q", "-m", "second"]);

    let sources = Sources::under(base).unwrap();
    let session = "cccccccc-0000-4000-8000-000000000003";
    let dir = sources
        .claude_projects
        .join(stronghold::claude::sessions::encode_project_dir(&wt));
    std::fs::create_dir_all(&dir).unwrap();
    let line = |kind: &str, ts: &str, message: serde_json::Value| {
        json!({"type": kind, "timestamp": ts, "cwd": wt_str, "entrypoint": "cli",
            "version": "9.9.9", "sessionId": session, "message": message})
        .to_string()
    };
    let transcript = [
        line(
            "user",
            "2026-11-12T09:00:00Z",
            json!({"role": "user", "content": "You are Thrarik Flintbrow, a dwarf in the clan.\n\nMend the demo app's login page."}),
        ),
        line(
            "assistant",
            "2026-11-12T15:00:00Z",
            json!({"role": "assistant", "model": "demo-model",
                "content": [{"type": "text", "text": "Gates green, the door is mended."}]}),
        ),
    ];
    std::fs::write(
        dir.join(format!("{session}.jsonl")),
        transcript.join("\n") + "\n",
    )
    .unwrap();

    let repo = Repo {
        id: "repo-demo".into(),
        path: main.to_string_lossy().into_owned(),
        display_name: Some("demo-app".into()),
        ..Repo::default()
    };
    let cert = serde_json::from_value(json!({
        "node_id": "term:login-fix", "handle": "login-fix", "label": "login-fix",
        "name": "Thrarik Flintbrow", "agent": "claude", "repo": "demo-app", "worktree": wt_str,
        "orca_worktree_id": format!("{}::{wt_str}", repo.id), "branch": "demo/login-fix",
        "head": head, "session_ids": [session], "cause": "closed",
        "died_at_ms": stronghold::control::server::now_ms() - 3 * 3_600_000,
    }))
    .unwrap();
    let root = base.join("graveyard");
    let graveyard = Graveyard::open(&root).unwrap();
    graveyard.bury(&cert, &sources).unwrap();
    let mut entry = graveyard.list().unwrap().remove(0);
    std::fs::write(
        root.join(&entry.dir)
            .join(stronghold::graveyard::watch::EULOGY_FILE),
        EULOGY,
    )
    .unwrap();
    entry.eulogy = EulogyState::Written;
    let grave = Grave {
        entry,
        ending: Ending::Died(Cause::Closed),
        eulogy_line: None,
    };
    (root, repo, grave)
}

/// The window's summons: a Resurrect plan made with a request (dark), the same plan being
/// carried out while the app holds the spawn (dark), and a blocked plan with a warning (light).
fn summon(gpu: &headless::Gpu, out: &str) {
    let size = [1100, 720];
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (root, repo, grave) = bury_demo(&base);
    let ghost = grave.entry.ghost_id.clone();
    let shown = Arc::new(Plot {
        archive: vec![],
        graves: vec![grave],
        queued: Vec::new(),
    });
    // The app's spawn, held until the running shot is saved: nothing is launched.
    let (hold, held) = crossbeam_channel::bounded::<()>(0);
    let spawn: SummonSpawn = Arc::new(move |_launch| {
        let _ = held.recv();
        Err(stronghold::control::ControlError::failed(
            "held by the example",
        ))
    });
    let mut modal = GraveyardModal::new(
        Some(root.clone()),
        acting(&base, Some(repo.clone()), Some(spawn)),
    );
    modal.request(Some(ghost));
    let ctx = context(true);
    let mut capture = headless::Capture::new(gpu, &ctx, size);
    let mut draw = window_frame(&mut modal, &shown);
    capture.idle(0.5, &mut draw);
    capture.click("Resurrect…", &mut draw);
    let confirm = "Resurrect Thrarik Flintbrow";
    capture.wait_for(confirm, 30, &mut draw);
    // Let the plan finish scrolling before clicking its request field.
    capture.idle(0.5, &mut draw);
    capture.click(
        "Optional: what it should do first. Without one it reports where it left off and waits.",
        &mut draw,
    );
    capture.type_text("Finish the login fix and open the PR.", &mut draw);
    capture.click("Update the plan", &mut draw);
    capture.wait_for(confirm, 30, &mut draw);
    // The new plan scrolls into view.
    capture.idle(0.3, &mut draw);
    capture.shot(&format!("{out}/window-summon-plan-dark.png"));
    capture.click(confirm, &mut draw);
    capture.wait_for(
        "Summoning… restoring its soul, then starting it in a new terminal.",
        30,
        &mut draw,
    );
    capture.shot(&format!("{out}/window-summon-running-dark.png"));
    drop(hold);

    // A pruned soul blocks Resurrect; its earlier rising adds a warning.
    let blocked = base.join("blocked");
    let mut plot = plot();
    plot.graves[1].entry.eulogy = EulogyState::Written;
    plot.graves[1].entry.soul_kept = false;
    write_ghost(&blocked, &plot.graves[1]);
    let ghost = plot.graves[1].entry.ghost_id.clone();
    let shown = Arc::new(plot);
    let mut modal = GraveyardModal::new(Some(blocked.clone()), acting(&blocked, Some(repo), None));
    modal.request(Some(ghost));
    let ctx = context(false);
    let mut capture = headless::Capture::new(gpu, &ctx, size);
    let mut draw = window_frame(&mut modal, &shown);
    capture.idle(0.5, &mut draw);
    capture.click("Resurrect…", &mut draw);
    capture.wait_for(
        "Can't summon: its soul was pruned; summon it by séance",
        30,
        &mut draw,
    );
    capture.idle(0.3, &mut draw);
    capture.shot(&format!("{out}/window-summon-blocked-light.png"));
}
