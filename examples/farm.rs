//! `--file-activity read|search|write --rubble-shot` captures real cart events.
//! `--parcel-index 0|1|2` captures successive cargo variants.
//! Add `--cart-3d` to capture the shared cart inside a tunnel.
//! The farm on a synthetic clan of 6 runs, loose terminals and subagents (about 30
//! agents), one of each state, to check how it looks.
//!
//! `cargo run --example farm [--light] [--hammer] [--heaps N] [--shot out.png]`.
//! `--receipt-at-ms 31` freezes a receipt mid-shake; `--reduced-motion` shows its flash.
//! E sends from the Envoy, D wobbles the hold for a new draft/arrival.
//! `--envoy-punch-at-ms 24` freezes that wobble for a reproducible native capture.
//! `--envoy-send --shot out.png` captures the outgoing beam and camera wobble.
//! `--spend-output N` previews the daily gold pile with synthetic usage.
//! `--hover X,Y` holds a synthetic pointer for tooltip screenshots.
//! `--ship-it` captures the gem shelf, a delivery and a wrap-up farewell.
//! `--gold-rain` adds output every three seconds in the Treasury's spend tooltip.
//! `--outline fine|regular|bold` chooses ink width.
//! `--scrying` shows the working rune priest; `--stopped` darkens the rune stone.
//! `--bridge-down` and `--approval` show the Envoy receiver health; `--parked` parks three
//! terminals in the resting area; `--parked-count N` sets an exact sleeping crowd.
//! `--resting-collapsed` previews the compact sleeping-count chip.
//! `--surface-shot` starts at a fixed courtyard camera for surface layout comparisons.
//! `--3d` walks inside the hold; its shots include a chamber, ladder and lower floor.
//! `--scale N` sets UI pixels per point for native DPI checks.
//! `--dwarves N` keeps only the first N agents.
//! `--workspace-counts 1,3,9` previews uneven workspace groups; `--size 600x800` resizes the view.
//! `--lorekeeper` adds the librarian; `--lorekeeper-activity reading|writing|idle`
//! selects its activity.
//! `--inspector` shows the idle patrol; `--inspector-target NODE_ID` previews a live visit.
//! `--audience N` puts N working dwarves in saved Audience slots for layout captures.
//! `--taskmasters` shows coordinators in every state, plus a parked coordinator and attendant.
//! `--rubble-shot --heaps N --heap-mib M` captures exactly N stale worktrees, each M MiB.
//! Add `--cleanup-shot` to capture halfway through a synthetic cleanup.
//! The surface carries worktree rubble: the
//! agents' own and a few with nobody in them, or `--heaps N` of them; `--hammer` runs the worktree
//! cleanup's hammer on one. Every few seconds one worker
//! flips between working and waiting on the user, so dwarves walk; B broadcasts, S asks for a status
//! report, N hatches a new worker, M sends a burst of messages between dwarves, T toggles the
//! King thinking, R delivers a message to the Envoy (it casts) and X closes a worktree (its heap
//! bursts). With `--shot`, it saves a
//! screenshot once settled and another while a worker walks, a new one emerges, a broadcast
//! ripples and messages fly (`-walk`), plus rubble burst (`-break`) and cleared
//! (`-cleared`) frames, then exits. With `--hammer`, the first shot shows the demolition dwarf.
//! K closes a synthetic dwarf with the King's tool throw; `--king-throw --shot out.png`
//! captures its flight and impact.
//! `--voice-shots --shot out.png` captures idle, dwarf recording, King recording and release.
//! Add `--focus-run run0` to check off-screen recipients through the hold camera.
//! `--pixels farm|HEIGHT` and `--palette NAME` select dwarf rendering.
//! `--import SLUG_OR_URL_OR_HEX` imports a real palette; `--palette-editor` shows the Art controls.

use std::collections::HashSet;
use std::time::{Duration, Instant};

#[path = "support/parkour.rs"]
mod parkour;

#[path = "support/file_activity_proposal.rs"]
mod file_activity_proposal;

use eframe::egui;
use stronghold::ledger::{Entry, Shelf};
use stronghold::model::{
    ClanSnapshot, Edge, EdgeKind, Node, NodeId, NodeKind, NodeState, RunSummary, TaskCounts,
};
use stronghold::orca::AgentIdentity;
use stronghold::orca::spawn::Worktree;
use stronghold::traffic::{AgentMessage, MessageKind};
use stronghold::ui::clan_view::ClanView;
use stronghold::ui::envoy_receipt::ReceiptCue;
use stronghold::ui::farm::art::{ArtSettings, Pixels};
use stronghold::ui::farm::rubble;
use stronghold::ui::farm::{FarmView, Pulse};
use stronghold::ui::worktrees::WorktreePanel;
use stronghold::worktrees::SweepMarker;

const WINDOW: [f32; 2] = [1280.0, 800.0];
const FLIP_EVERY: Duration = Duration::from_secs(3);

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shot = args
        .iter()
        .position(|a| a == "--shot")
        .and_then(|i| args.get(i + 1).cloned());
    let light = args.iter().any(|a| a == "--light");
    let scrying = args.iter().any(|a| a == "--scrying");
    let health = if args.iter().any(|a| a == "--stopped") {
        stronghold::envoy::EnvoyHealth::Stopped
    } else if args.iter().any(|a| a == "--bridge-down") {
        stronghold::envoy::EnvoyHealth::BridgeDown
    } else if args.iter().any(|a| a == "--approval") {
        stronghold::envoy::EnvoyHealth::AwaitingApproval
    } else {
        stronghold::envoy::EnvoyHealth::Listening
    };
    let receipt_at_ms = args.iter().position(|a| a == "--receipt-at-ms").map(|i| {
        args[i + 1]
            .parse::<i64>()
            .expect("receipt age in milliseconds")
    });
    let reduced_motion = args.iter().any(|a| a == "--reduced-motion");
    let heaps = args
        .iter()
        .position(|a| a == "--heaps")
        .map(|i| args[i + 1].parse::<usize>().expect("a number of heaps"));
    let hammer = args.iter().any(|a| a == "--hammer").then(sweep_marker);
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1).cloned())
    };
    let audience_count = value("--audience")
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let heap_bytes = value("--heap-mib").map(|v| v.parse::<u64>().expect("MiB") * 1024 * 1024);
    let parked = value("--parked-count")
        .map(|n| n.parse::<usize>().expect("a number of parked dwarves"))
        .unwrap_or_else(|| {
            if args.iter().any(|a| a == "--parked") {
                3
            } else {
                0
            }
        });
    let mut art = ArtSettings {
        pixels: match value("--pixels").as_deref() {
            None => Pixels::Farm,
            Some("farm") => Pixels::Farm,
            Some(h) => Pixels::Height(h.parse().expect("--pixels farm or a height")),
        },
        palette: value("--palette").unwrap_or_default(),
        outline: match value("--outline").as_deref() {
            None | Some("fine") => stronghold::ui::dwarf::cutout::Outline::Fine,
            Some("regular") => stronghold::ui::dwarf::cutout::Outline::Regular,
            Some("bold") => stronghold::ui::dwarf::cutout::Outline::Bold,
            _ => panic!("--outline fine, regular or bold"),
        },
    };
    let palette_cache = tempfile::tempdir().expect("preview palette cache");
    let palette_path = palette_cache.path().join("palettes.json");
    if let Some(input) = value("--import") {
        use stronghold::ui::dwarf::palettes::{self, Input, Library};
        let input = Input::parse(&input).expect("palette input");
        let mut library = Library::default();
        let palette = library.cached(&input).unwrap_or_else(|| match input {
            Input::Lospec(slug) => palettes::fetch(&slug).expect("Lospec import"),
            Input::Colors(_) => unreachable!(),
        });
        art.palette = palette.selection();
        println!(
            "Imported {} ({} colours) from {}",
            palette.name,
            palette.colors.len(),
            palette.source
        );
        library.insert(palette);
        library.save(&palette_path).expect("palette cache");
    }
    let palette_editor = args
        .iter()
        .any(|a| a == "--palette-editor")
        .then(|| stronghold::ui::settings::art::PaletteEditor::load(Some(palette_path)));
    let librarian_activity = value("--lorekeeper-activity");
    let inspector_target = value("--inspector-target");
    let inspector_enabled = args.iter().any(|a| a == "--inspector") || inspector_target.is_some();
    let dwarves = args
        .iter()
        .position(|a| a == "--dwarves")
        .map(|i| args[i + 1].parse::<usize>().expect("a number of dwarves"));
    let envoy_punch_at_s = value("--envoy-punch-at-ms")
        .map(|ms| ms.parse::<f64>().expect("punch age in milliseconds") / 1000.0);
    let focus_run = value("--focus-run");
    let file_activity = value("--file-activity");
    let activity_age = value("--activity-age-ms").map_or(
        if file_activity
            .as_ref()
            .is_some_and(|s| s.starts_with("command-"))
        {
            0.12
        } else {
            0.4
        },
        |s| s.parse::<f64>().expect("activity age") / 1000.0,
    );
    let parcel_index =
        value("--parcel-index").map_or(0, |s| s.parse::<usize>().expect("parcel index"));
    let workspace_counts = value("--workspace-counts");
    let window = value("--size").map_or(WINDOW, |size| {
        let (w, h) = size.split_once('x').expect("--size WIDTHxHEIGHT");
        [
            w.parse().expect("window width"),
            h.parse().expect("window height"),
        ]
    });
    let pixels_per_point = value("--scale").map(|v| v.parse::<f32>().expect("pixels per point"));
    eframe::run_native(
        "farm",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_app_id(format!("stronghold-farm-{}x{}", window[0], window[1]))
                .with_inner_size(window),
            persist_window: false,
            persistence_path: Some(palette_cache.path().join("farm.ron")),
            ..Default::default()
        },
        Box::new(move |cc| {
            stronghold::ui::theme::install(&cc.egui_ctx);
            if let Some(scale) = pixels_per_point {
                cc.egui_ctx.set_pixels_per_point(scale);
            }
            cc.egui_ctx.set_theme(if light {
                egui::Theme::Light
            } else {
                egui::Theme::Dark
            });
            let mut snapshot = if let Some(counts) = workspace_counts {
                workspace_clan(&counts)
            } else {
                clan()
            };
            snapshot.inspector_enabled = inspector_enabled;
            if let Some(target) = inspector_target {
                snapshot.inspector_target = Some(NodeId(target));
                snapshot.nodes.push(node(
                    "Inspector",
                    NodeKind::Inspector,
                    None,
                    NodeState::Working,
                    "stronghold",
                ));
            }
            if args.iter().any(|a| a == "--lorekeeper") {
                let mut librarian = node(
                    "Lorekeeper",
                    NodeKind::Lorekeeper,
                    None,
                    NodeState::Working,
                    "stronghold",
                );
                librarian.agent = Some(AgentIdentity::Claude);
                if librarian_activity.as_deref() == Some("idle") {
                    librarian.state = NodeState::Idle;
                }
                use stronghold::traffic::ledger::lorekeeper::{Activity, RecentActivity};
                let activity = match librarian_activity.as_deref() {
                    None | Some("reading") => Some(Activity::Reading),
                    Some("writing") => Some(Activity::Writing),
                    Some("idle") => None,
                    _ => panic!("--lorekeeper-activity reading|writing|idle"),
                };
                snapshot.lorekeeper_activity = activity.map(|activity| RecentActivity {
                    activity,
                    at_ms: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as i64,
                });
                snapshot.nodes.push(librarian);
            }
            if args.iter().any(|a| a == "--taskmasters") {
                taskmasters(&mut snapshot);
            }
            if let Some(n) = dwarves {
                keep_dwarves(&mut snapshot, n);
            }
            if parked > 0 {
                for i in 0..parked {
                    let name = format!("sleeper-{}", i + 1);
                    let mut n = node(
                        &name,
                        NodeKind::Terminal,
                        None,
                        NodeState::Idle,
                        "stronghold",
                    );
                    n.parked_at_ms = Some(1);
                    snapshot.nodes.push(n);
                }
            }
            snapshot
                .nodes
                .iter_mut()
                .find(|n| n.kind == NodeKind::Envoy)
                .unwrap()
                .label = format!("Envoy · {}", health.label());
            if scrying {
                snapshot
                    .nodes
                    .iter_mut()
                    .find(|n| n.kind == NodeKind::Envoy)
                    .unwrap()
                    .state = NodeState::Working;
            }
            file_activity_proposal::fixture(&mut snapshot);
            if args.iter().any(|a| a == "--command-surface")
                && let Some(n) = snapshot
                    .nodes
                    .iter_mut()
                    .find(|n| n.kind == NodeKind::Worker)
            {
                n.state = NodeState::NeedsInput;
            }
            let mut clan = ClanView::new();
            clan.sync(&snapshot);
            clan.set_pr_ready(HashSet::from([
                id("run0-w1"),
                id("run2-w2"),
                id("run4-w0"),
                id("run5-w5"),
            ]));
            clan.set_selected(Some(&id("run2-coord")));
            if let Some(run) = &focus_run {
                clan.focus_run(run);
            }
            let hammer = hammer.map(|data| (WorktreePanel::new(&cc.egui_ctx), data));
            let worktrees = worktrees(&snapshot, heaps);
            let audience: Vec<_> = snapshot
                .nodes
                .iter()
                .filter(|n| {
                    matches!(n.kind, NodeKind::Worker | NodeKind::Terminal)
                        && n.state == NodeState::Working
                })
                .take(audience_count)
                .enumerate()
                .map(|(i, n)| stronghold::attention::Entry {
                    node_id: n.id.to_string(),
                    handle: n.terminal_handle.clone().unwrap_or_default(),
                    label: n.label.clone(),
                    slot: (i + 1) as u8,
                    queued_at_ms: 1,
                    report: None,
                })
                .collect();
            Ok(Box::new(Demo {
                snapshot,
                clan,
                farm: {
                    // As in the app with the King's chat showing.
                    let mut farm = FarmView::new();
                    farm.three_d.set_render_state(cc.wgpu_render_state.clone());
                    farm.three_d.enabled = args.iter().any(|a| {
                        a == "--3d"
                            || a == "--surface-shot"
                            || a == "--parkour"
                            || a == "--scramble"
                            || a == "--cart-3d"
                    });
                    if args.iter().any(|a| a == "--cart-3d") {
                        farm.three_d.camera.position = [-6.0, 1.55 - 4.8, 7.0];
                        farm.three_d.camera.look_yaw = if file_activity
                            .as_deref()
                            .is_some_and(|kind| kind.starts_with("command-"))
                        {
                            2.2
                        } else {
                            2.65
                        };
                        farm.three_d.camera.look_pitch = 0.08;
                    }
                    if args.iter().any(|a| a == "--surface-shot") {
                        farm.three_d.camera.position = [-9.0, 6.35, 9.0];
                        farm.three_d.camera.look_yaw = 0.0;
                        farm.three_d.camera.look_pitch = -0.12;
                    }
                    if args.iter().any(|a| a == "--scramble") {
                        farm.three_d
                            .start_course(stronghold::ui::farm::three_d::parkour::Course::Scramble);
                    }
                    if args.iter().any(|a| a == "--parkour") {
                        farm.three_d.start_parkour();
                    }
                    if let Some(output) = args
                        .iter()
                        .position(|s| s == "--spend-output")
                        .and_then(|i| args.get(i + 1))
                        .and_then(|s| s.parse::<u64>().ok())
                    {
                        let counts = stronghold::claude::TokenCounts {
                            input: 1234,
                            output,
                            cache_read: output * 20,
                            cache_creation: output / 2,
                        };
                        let day = stronghold::spend::Day {
                            tokens: counts,
                            providers: [("Claude".into(), counts)].into(),
                            models: [("Claude / claude-opus-5-5".into(), counts)].into(),
                            agents: [("Claude:demo".into(), counts)].into(),
                            ..Default::default()
                        };
                        farm.spend = std::sync::Arc::new(
                            stronghold::spend::Snapshot {
                                days: [(stronghold::spend::today(), day)].into(),
                                names: [("Claude:demo".into(), "Demo dwarf".into())].into(),
                                ..Default::default()
                            }
                            .with_estimates(),
                        );
                    }
                    if args.iter().any(|a| a == "--resting-collapsed") {
                        farm.toggle_resting_area();
                    }
                    farm.set_attention(&audience);
                    farm.set_art(&art);
                    farm.set_reduce_motion(reduced_motion);
                    farm.set_king_focused(true);
                    farm.set_envoy_health(health);
                    if envoy_punch_at_s.is_some() {
                        farm.envoy_activity(false, 0.0);
                    }
                    if health == stronghold::envoy::EnvoyHealth::AwaitingApproval {
                        farm.set_envoy_pending(2);
                    }
                    farm
                },
                art,
                palette_editor,
                _palette_cache: palette_cache,
                scramble_survey: (args.iter().any(|a| a == "--scramble") && shot.is_some())
                    .then(parkour::Survey::default),
                parkour_pilot: (args.iter().any(|a| a == "--parkour") && shot.is_some())
                    .then(parkour::Pilot::default),
                shot,
                ship_it: args.iter().any(|a| a == "--ship-it"),
                voice_shots: args.iter().any(|a| a == "--voice-shots"),
                gold_rain: args.iter().any(|a| a == "--gold-rain"),
                hover: args.windows(2).find(|w| w[0] == "--hover").map(|w| {
                    let (x, y) = w[1].split_once(',').expect("--hover X,Y");
                    egui::pos2(x.parse().expect("hover x"), y.parse().expect("hover y"))
                }),
                gold_tick: 0,
                three_d_shots: args.iter().any(|a| a == "--3d"),
                climb_key: 0,
                talking: None,
                demo_draft: String::new(),
                king_throw: args.iter().any(|a| a == "--king-throw"),
                envoy_send: args.iter().any(|a| a == "--envoy-send"),
                envoy_punch_at_s,
                captures: Vec::new(),
                receipt_at_ms,
                received: None,
                reduced_motion,
                started: Instant::now(),
                flipped_at: Instant::now(),
                stage: 0,
                thinking: false,
                hammer,
                worktrees,
                rubble_shot: args.iter().any(|a| a == "--rubble-shot"),
                file_activity,
                activity_age,
                file_sent: 0,
                file_sent_at: None,
                parcel_index,
                cleanup_shot: args.iter().any(|a| a == "--cleanup-shot"),
                heap_bytes,
            }))
        }),
    )
}

struct Demo {
    art: ArtSettings,
    palette_editor: Option<stronghold::ui::settings::art::PaletteEditor>,
    _palette_cache: tempfile::TempDir,
    snapshot: ClanSnapshot,
    clan: ClanView,
    farm: FarmView,
    shot: Option<String>,
    parkour_pilot: Option<parkour::Pilot>,
    scramble_survey: Option<parkour::Survey>,
    gold_rain: bool,
    hover: Option<egui::Pos2>,
    gold_tick: u64,
    three_d_shots: bool,
    climb_key: u8,
    talking: Option<NodeId>,
    demo_draft: String,
    king_throw: bool,
    envoy_send: bool,
    envoy_punch_at_s: Option<f64>,
    voice_shots: bool,
    ship_it: bool,
    /// Encode after capturing all frames so PNG compression cannot skip short effects.
    captures: Vec<(std::sync::Arc<egui::ColorImage>, &'static str)>,
    receipt_at_ms: Option<i64>,
    /// When R last delivered a message to the Envoy.
    received: Option<Instant>,
    reduced_motion: bool,
    started: Instant,
    flipped_at: Instant,
    thinking: bool,
    /// Alternating screenshot requests and captures: settled, break, walk, cleared.
    stage: u8,
    /// The cleanup panel running the hammer, and the temporary data dir holding its marker.
    hammer: Option<(WorktreePanel, tempfile::TempDir)>,
    rubble_shot: bool,
    file_activity: Option<String>,
    activity_age: f64,
    file_sent: usize,
    file_sent_at: Option<f64>,
    parcel_index: usize,
    cleanup_shot: bool,
    heap_bytes: Option<u64>,
    /// Synthetic stale worktrees.
    worktrees: Vec<Worktree>,
}

/// Worktrees for the coordinators' and loose terminals' own, then empty ones up to `count`
/// (four empty ones by default).
fn worktrees(snapshot: &ClanSnapshot, count: Option<usize>) -> Vec<Worktree> {
    let mut out: Vec<Worktree> = snapshot
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, NodeKind::Coordinator | NodeKind::Terminal))
        .filter_map(|n| n.worktree_path.clone())
        .map(|path| worktree(&path))
        .collect();
    if count.is_some() {
        out.clear();
    }
    let count = count.unwrap_or(out.len() + 4);
    for i in 0..count.saturating_sub(out.len()) {
        let name = if i == 0 {
            STALE[0].to_string()
        } else {
            format!("{}-{i}", STALE[i % STALE.len()])
        };
        out.push(worktree(&format!("/x/orca/workspaces/stronghold/{name}")));
    }
    for (i, tree) in out.iter_mut().enumerate() {
        tree.created_at = Some(i as i64);
    }
    if let Some(i) = out
        .iter()
        .position(|w| w.path.ends_with("graph-trackpad-pan"))
    {
        out[i].display_name = Some("graph-trackpad-pan".into());
    }
    out
}

/// Synthetic planner verdicts; production uses the real cleanup evaluation.
fn stale_plan(trees: &[Worktree], bytes: Option<u64>) -> stronghold::worktrees::Plan {
    use stronghold::worktrees::{Plan, PlanEntry, Verdict};
    Plan {
        entries: trees
            .iter()
            .enumerate()
            .map(|(i, w)| PlanEntry {
                id: w.id.clone(),
                name: w.name().into(),
                path: w.path.clone(),
                bytes,
                verdict: Verdict {
                    remove: i % 3 != 2,
                    archivable: i % 3 == 2,
                    ..Verdict::default()
                },
                ..PlanEntry::default()
            })
            .collect(),
        ..Plan::default()
    }
}

/// Names for worktrees nobody works in any more.
const STALE: [&str; 6] = [
    "graph-trackpad-pan",
    "farm-view",
    "recs-pool-dedupe",
    "docs-recs-custom-css",
    "serving-field",
    "rperf",
];

fn worktree(path: &str) -> Worktree {
    let name = path.rsplit('/').next().unwrap_or(path);
    Worktree {
        id: format!("stronghold::{name}"),
        path: path.into(),
        branch: Some(format!("refs/heads/karl/{name}")),
        ..Worktree::default()
    }
}

/// A running sweep's marker in a temporary data dir, as when the King runs `clean_worktrees`.
fn sweep_marker() -> tempfile::TempDir {
    let data = tempfile::tempdir().expect("temp dir");
    // SAFETY: set before any thread starts.
    unsafe { std::env::set_var("STRONGHOLD_DATA_DIR", data.path()) };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let marker = SweepMarker {
        owner_pid: Some(std::process::id()),
        lease: "example".into(),
        phase: None,
        started_at_ms: now_ms,
        updated_at_ms: now_ms + 3_600_000,
        total: 4,
        done: 1,
        current: Some("graph-trackpad-pan".into()),
        current_id: Some("stronghold::graph-trackpad-pan".into()),
    };
    std::fs::write(
        stronghold::worktrees::default_marker_path(),
        serde_json::to_vec(&marker).unwrap(),
    )
    .unwrap();
    data
}

impl Demo {
    fn throw_tool(&mut self, now_s: f64) {
        let Some(target) = self
            .snapshot
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Terminal)
            .map(|n| n.id.clone())
        else {
            return;
        };
        self.farm
            .prepare_king_close(std::iter::once(target.clone()), now_s);
        self.snapshot.nodes.retain(|n| n.id != target);
        self.snapshot.add_king();
        self.clan.sync(&self.snapshot);
        self.flipped_at = Instant::now();
    }

    /// A new worker in run 2, emerging from the King.
    fn hatch(&mut self) {
        let n = self.snapshot.nodes.len();
        let mut worker = node(
            &format!("new-{n}"),
            NodeKind::Worker,
            Some("run2"),
            NodeState::Working,
            "stronghold",
        );
        worker.label = "Fresh hatchling".into();
        self.snapshot.nodes.push(worker);
        self.clan.sync(&self.snapshot);
    }

    /// One message of each kind, plus a repeat that joins its envelope.
    fn mail(&mut self, now_s: f64) {
        for (from, to, kind) in [
            ("ledger", "run1-coord", MessageKind::Ledger),
            ("run0-w1", "ledger", MessageKind::Ledger),
            ("run0-w1", "run0-coord", MessageKind::MergeReady),
            ("run2-w2", "run2-coord", MessageKind::Ask),
            ("run2-w2", "run2-coord", MessageKind::Ask),
            ("king", "run1-coord", MessageKind::Instruction),
            ("karl", "king", MessageKind::Instruction),
            ("slack", "shop-1", MessageKind::Relay),
            ("slack", "envoy", MessageKind::Relay),
            ("envoy", "slack", MessageKind::Message),
            ("king", "run3-w1", MessageKind::Nudge),
            ("shop-2", "karl", MessageKind::Status),
            ("run4-coord", "run5-coord", MessageKind::Message),
        ] {
            let message = AgentMessage::new(from, to, kind);
            if let Some(flight) = message.resolve(&self.snapshot) {
                self.farm.message(flight, now_s, self.reduced_motion);
                if from == "envoy" {
                    self.farm.envoy_activity(true, now_s);
                }
            }
        }
    }

    /// Closes the hammer's target (or newest worktree): its heap bursts.
    fn clear_heap(&mut self) {
        let target = self
            .hammer
            .as_ref()
            .and_then(|(panel, _)| panel.cleanup_job())
            .and_then(|job| job.current);
        if let Some(index) = target.and_then(|id| self.worktrees.iter().position(|w| w.id == id)) {
            self.worktrees.remove(index);
        } else {
            self.worktrees.pop();
        }
    }

    fn flip(&mut self) {
        let node = self
            .snapshot
            .nodes
            .iter_mut()
            .find(|n| n.id == id("run0-w0"))
            .expect("flipping worker");
        node.state = match node.state {
            NodeState::Working => NodeState::NeedsInput,
            _ => NodeState::Working,
        };
        self.clan.sync(&self.snapshot);
        self.flipped_at = Instant::now();
    }

    fn save_shot(&self, image: &egui::ColorImage, suffix: &str) {
        let Some(path) = &self.shot else { return };
        let path = if suffix.is_empty() {
            path.clone()
        } else {
            format!("{}-{suffix}.png", path.trim_end_matches(".png"))
        };
        let [w, h] = image.size;
        let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
        image::save_buffer(&path, &bytes, w as u32, h as u32, image::ColorType::Rgba8)
            .expect("save screenshot");
        println!("saved {path}");
    }
}

impl eframe::App for Demo {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Some(at) = self.hover {
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::PointerMoved(_) | egui::Event::PointerGone
                )
            });
            if _ctx.input(|i| i.pointer.hover_pos()) != Some(at) {
                input.events.push(egui::Event::PointerMoved(at));
            }
        }
        if let Some(pilot) = &mut self.parkour_pilot {
            pilot.input(_ctx, input, &mut self.farm.three_d);
            return;
        }
        if self.three_d_shots && self.shot.is_some() {
            // Exercise the real ladder key path in the screenshot fixture. Other
            // captures set camera positions to show different parts of the hold.
            input.focused = true;
            if self.stage == 20 && self.climb_key < 2 {
                let at = input
                    .screen_rect
                    .unwrap_or(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600.0, 800.0),
                    ))
                    .center();
                input.events.push(egui::Event::PointerMoved(at));
                input.events.push(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: self.climb_key == 0,
                    modifiers: egui::Modifiers::NONE,
                });
                self.climb_key += 1;
            }
            if self.stage == 22 && self.climb_key == 0 {
                input
                    .events
                    .push(egui::Event::MouseMoved(egui::vec2(120.0, -20.0)));
                self.climb_key = 1;
            }
            if matches!(self.stage, 6 | 12 | 16 | 18 | 24) && self.climb_key < 2 {
                let key = match self.stage {
                    12 => egui::Key::Q,
                    18 => egui::Key::Space,
                    24 => egui::Key::Escape,
                    _ => egui::Key::E,
                };
                input.events.push(egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: self.climb_key == 0,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
                self.climb_key += 1;
            }
        }
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if self.shot.is_some()
            && let Some(render) = frame.wgpu_render_state()
        {
            let _ = render.device.poll(eframe::wgpu::PollType::Poll);
        }
        if self.gold_rain {
            let tick = ((self.started.elapsed().as_secs_f64() + 2.2) / 3.0) as u64;
            if tick > self.gold_tick {
                self.gold_tick = tick;
                let spend = std::sync::Arc::make_mut(&mut self.farm.spend);
                let day = spend.days.entry(stronghold::spend::today()).or_default();
                day.tokens.output += 5_000;
                day.providers.entry("Claude".into()).or_default().output += 5_000;
                day.models
                    .entry("Claude / claude-opus-5-5".into())
                    .or_default()
                    .output += 5_000;
                day.agents.entry("Claude:demo".into()).or_default().output += 5_000;
                *spend = std::mem::take(spend).with_estimates();
            }
        }
        // Freeze only 3D effects for the impact capture; egui's clock stays monotonic.
        self.farm.three_d.animation_time =
            (self.three_d_shots && self.shot.is_some() && matches!(self.stage, 14 | 15))
                .then_some(0.13846154);
        if self.ship_it && self.shot.is_some() {
            // Capture known animation frames even when concurrent builds slow rendering.
            let time = match self.stage {
                0..=2 => 10.0,
                3 | 4 => 10.125,
                5 => 10.8,
                _ => 13.0,
            };
            ui.ctx().input_mut(|i| {
                i.time = time;
                i.pointer = Default::default();
            });
        }
        if let Some(time) = self.envoy_punch_at_s {
            // Freeze egui animation time; screenshot scheduling still uses wall time.
            ui.ctx().input_mut(|i| i.time = time);
        }
        if self.shot.is_some() && self.file_activity.is_some() {
            // Keep lighting identical across outcome captures as well as holding
            // the requested activity frame during native GPU readback.
            let time = self.file_sent_at.map_or(10.0, |at| {
                if self.file_sent > self.parcel_index {
                    at + self.activity_age
                } else {
                    at + self.started.elapsed().as_secs_f64()
                }
            });
            ui.ctx().input_mut(|i| i.time = time);
        }
        if self.envoy_send && self.stage == 0 && self.started.elapsed() >= Duration::from_secs(1) {
            self.farm.envoy_activity(true, ui.input(|i| i.time) - 0.08);
        }
        if self.voice_shots {
            let target = match self.stage {
                2 | 3 => Some(id("run2-coord")),
                4 | 5 => Some(NodeId::king()),
                _ => None,
            };
            self.farm.set_voice_target(target, ui.input(|i| i.time));
        }
        let receipt = self
            .receipt_at_ms
            .or_else(|| self.received.map(|at| at.elapsed().as_millis() as i64))
            .map_or_else(ReceiptCue::default, |elapsed| {
                ReceiptCue::at(Some(0), elapsed, self.reduced_motion)
            });
        self.farm.set_envoy_receipt(receipt);
        self.farm.set_ledger(demo_ledger());
        if self.ship_it {
            self.farm
                .set_weekly_shipments(if self.stage < 2 { 5 } else { 6 });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let hammer = self.hammer.as_mut().and_then(|(panel, _)| {
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as i64);
                    panel.tick(None, now_ms);
                    panel.cleanup_job()
                });
                let hammer = if self.cleanup_shot {
                    let done = if self.started.elapsed() >= Duration::from_millis(600) {
                        self.worktrees.len() / 2
                    } else {
                        0
                    };
                    Some(rubble::CleanupJob {
                        total: self.worktrees.len(),
                        done,
                        current: self.worktrees.get(done).map(|w| w.id.clone()),
                        cleared: self
                            .worktrees
                            .iter()
                            .take(done)
                            .map(|w| w.id.clone())
                            .collect(),
                    })
                } else {
                    hammer
                };
                self.farm.set_rubble(
                    rubble::sites(
                        &self.worktrees,
                        &self.snapshot.nodes,
                        Some(&stale_plan(&self.worktrees, self.heap_bytes)),
                    ),
                    hammer,
                );
                let proposal_rect = ui.available_rect_before_wrap();
                if self.file_sent <= self.parcel_index
                    && self
                        .file_sent_at
                        .map_or(self.started.elapsed() >= Duration::from_millis(800), |at| {
                            ui.input(|i| i.time) - at >= 1.4
                        })
                    && let Some(kind) = &self.file_activity
                {
                    let kind = match kind.as_str() {
                        "read" => stronghold::file_activity::Kind::Read,
                        "search" => stronghold::file_activity::Kind::Search,
                        "write" => stronghold::file_activity::Kind::Write,
                        "command-success" => {
                            stronghold::file_activity::Kind::Command { success: true }
                        }
                        "command-failure" => {
                            stronghold::file_activity::Kind::Command { success: false }
                        }
                        _ => panic!(
                            "--file-activity read|search|write|command-success|command-failure"
                        ),
                    };
                    if let Some(node) = self
                        .snapshot
                        .nodes
                        .iter()
                        .find(|n| n.kind == NodeKind::Worker)
                    {
                        self.farm
                            .file_activity(node.id.clone(), kind, ui.input(|i| i.time));
                    }
                    self.file_sent += 1;
                    self.file_sent_at = Some(ui.input(|i| i.time));
                }
                let response = self.farm.show(ui, &self.snapshot, &mut self.clan);
                file_activity_proposal::paint(ui, proposal_rect, &self.snapshot, &self.clan);
                if let Some(id) = &response.clicked {
                    self.clan.click_node(id, false);
                }
                if let Some(id) = response.talk_requested {
                    self.clan.set_selected(Some(&id));
                    self.talking = Some(id);
                }
            });
        if let Some(id) = &self.talking {
            let mut open = true;
            egui::Window::new("Conversation preview").open(&mut open).default_width(420.0).show(ui.ctx(),|ui| {
                let node=self.snapshot.node(id);
                ui.heading(node.map_or(id.as_str(),|n|n.label.as_str()));
                ui.label("This is a synthetic demo dwarf. In Stronghold, E opens this agent’s live chat.");
                ui.separator();
                ui.add(egui::TextEdit::multiline(&mut self.demo_draft).hint_text("Chat input preview").desired_rows(4));
            });
            if !open {
                self.talking = None;
            }
        }
        if let Some(editor) = &mut self.palette_editor {
            egui::Window::new("Settings · Art")
                .fixed_pos(egui::pos2(16.0, 16.0))
                .default_width(550.0)
                .show(ui.ctx(), |ui| {
                    if let Some(art) = editor.section(ui, &self.art) {
                        self.art = art;
                        self.farm.set_art(&self.art);
                    }
                });
        }
        self.farm.three_d.finish_frame(ui.ctx());
        if let Some(survey) = &mut self.scramble_survey {
            survey.capture(
                ui.ctx(),
                self.shot.as_deref().unwrap(),
                &mut self.farm.three_d,
            );
            return;
        }
        if let Some(pilot) = &mut self.parkour_pilot {
            pilot.capture(ui.ctx(), self.shot.as_deref().unwrap(), &self.farm.three_d);
            return;
        }
        if self.shot.is_none() {
            if self.flipped_at.elapsed() >= FLIP_EVERY {
                self.flip();
            }
            if ui.input(|i| i.key_pressed(egui::Key::K)) {
                self.throw_tool(ui.input(|i| i.time));
            }
            if !self.farm.three_d.walk_input_active(ui.ctx())
                && ui.input(|i| i.key_pressed(egui::Key::E))
            {
                self.farm.envoy_activity(true, ui.input(|i| i.time));
            }
            if !self.farm.three_d.walk_input_active(ui.ctx())
                && ui.input(|i| i.key_pressed(egui::Key::D))
            {
                self.farm.envoy_activity(false, ui.input(|i| i.time));
            }
            if ui.input(|i| i.key_pressed(egui::Key::R)) {
                self.received = Some(Instant::now());
                let flight = AgentMessage::new("slack", "envoy", MessageKind::Relay)
                    .resolve(&self.snapshot)
                    .expect("the Envoy in the clan");
                self.farm
                    .message(flight, ui.input(|i| i.time), self.reduced_motion);
            }
            let (b, st, n, t, m, x) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::B),
                    i.key_pressed(egui::Key::S),
                    i.key_pressed(egui::Key::N),
                    i.key_pressed(egui::Key::T),
                    i.key_pressed(egui::Key::M),
                    i.key_pressed(egui::Key::X),
                )
            });
            if x {
                self.clear_heap();
            }
            if m {
                self.mail(ui.input(|i| i.time));
            }
            if t {
                self.thinking = !self.thinking;
                self.farm.set_king_busy(self.thinking);
            }
            if b {
                self.farm.pulse(Pulse::Broadcast);
            }
            if st && !self.farm.three_d.walk_input_active(ui.ctx()) {
                self.farm.pulse(Pulse::StatusReport);
            }
            if n {
                self.hatch();
            }
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            return;
        }
        ui.ctx().request_repaint_after(Duration::from_millis(30));
        let image = ui.ctx().input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot {
                    image, user_data, ..
                } if user_data
                    .data
                    .as_ref()
                    .and_then(|data| data.downcast_ref::<u8>())
                    == Some(&self.stage) =>
                {
                    Some(image.clone())
                }
                _ => None,
            })
        });
        let captured = image.is_some();
        if self.three_d_shots {
            let suffixes = [
                "", "chamber", "ladder", "below", "2d", "returned", "surface", "cave", "talk",
                "jump", "captured", "look", "free",
            ];
            assert!(
                self.stage != 18 || self.flipped_at.elapsed() < Duration::from_secs(5),
                "native Space key did not jump"
            );
            let climbing = matches!(self.stage, 6 | 12);
            let landed = (if self.stage == 12 {
                self.farm.three_d.camera.position[1] > 6.3
            } else {
                self.farm.three_d.camera.position[1] < -3.2
            }) && self.farm.three_d.camera.position[2] > -0.61
                && self.farm.three_d.camera.look_yaw > 3.0;
            assert!(
                !climbing || self.flipped_at.elapsed() < Duration::from_secs(12) || landed,
                "native ladder key did not reach the lower landing"
            );
            if self.stage.is_multiple_of(2)
                && (if self.stage == 18 {
                    self.farm.three_d.camera.position[1] > 2.15
                } else {
                    self.flipped_at.elapsed() >= Duration::from_millis(650)
                })
                && (!climbing || landed)
            {
                self.stage += 1;
            } else if let Some(image) = image {
                let index = self.stage as usize / 2;
                self.captures.push((image, suffixes[index]));
                let camera = &mut self.farm.three_d.camera;
                match index {
                    0 => {
                        camera.position = [-7.0, 1.55, 12.0];
                        camera.look_yaw = 0.6;
                        camera.look_pitch = 0.08;
                    }
                    1 => {
                        camera.position = [1.0, 1.55, -0.6];
                        camera.look_yaw = 0.0;
                        camera.look_pitch = 0.25;
                    }
                    2 => {
                        stronghold::ui::keys::focus_hold(ui.ctx());
                    }
                    3 => {
                        self.farm.three_d.enabled = false;
                    }
                    4 => {
                        self.farm.three_d.enabled = true;
                    }
                    5 => {
                        camera.position = [1.0, 1.55, -0.6];
                        camera.look_yaw = 0.0;
                        camera.look_pitch = -0.2;
                        self.climb_key = 0;
                        stronghold::ui::keys::focus_hold(ui.ctx());
                    }
                    6 => {
                        camera.position = [-7.0, 1.55 - 4.8, 12.0];
                        camera.look_yaw = 0.6;
                        camera.look_pitch = 0.08;
                    }
                    7 => {
                        camera.position = [-11.6, 1.55 - 4.8, 8.8];
                        camera.look_yaw = 0.0;
                        camera.look_pitch = 0.2;
                        self.climb_key = 0;
                        stronghold::ui::keys::focus_hold(ui.ctx());
                    }
                    8 => {
                        assert!(
                            self.talking.is_some(),
                            "E must open a nearby dwarf conversation"
                        );
                        self.talking = None;
                        camera.position = [1.0, 1.55, 3.0];
                        camera.look_yaw = std::f32::consts::PI;
                        camera.look_pitch = 0.0;
                        self.climb_key = 0;
                        stronghold::ui::keys::focus_hold(ui.ctx());
                    }
                    9 => {
                        camera.look_yaw = std::f32::consts::PI;
                        camera.look_pitch = 0.0;
                        self.climb_key = 0;
                    }
                    10 => {
                        assert!(
                            self.farm.three_d.mouse_captured(),
                            "click must capture cursor"
                        );
                        self.climb_key = 0;
                    }
                    11 => {
                        assert!(
                            self.farm.three_d.camera.look_yaw < 2.8,
                            "raw mouse motion must turn without dragging"
                        );
                        self.climb_key = 0;
                    }
                    12 => assert!(
                        !self.farm.three_d.mouse_captured(),
                        "Escape must release cursor"
                    ),
                    _ => {}
                }
                self.stage += 1;
                self.flipped_at = Instant::now();
                if index + 1 == suffixes.len() {
                    for (image, suffix) in &self.captures {
                        self.save_shot(image, suffix);
                    }
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            if self.stage % 2 == 1 && !captured {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
                        self.stage,
                    )));
            }
            return;
        }
        if self.voice_shots {
            if self.stage.is_multiple_of(2)
                && self.flipped_at.elapsed() >= Duration::from_millis(600)
            {
                self.stage += 1;
            } else if let Some(image) = image {
                let suffix = match self.stage {
                    1 => "before",
                    3 => "dwarf",
                    5 => "king",
                    _ => "stopped",
                };
                self.captures.push((image, suffix));
                self.stage += 1;
                self.flipped_at = Instant::now();
                if self.stage == 8 {
                    for (image, suffix) in &self.captures {
                        self.save_shot(image, suffix);
                    }
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            if self.stage % 2 == 1 && !captured {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
                        self.stage,
                    )));
            }
            return;
        }
        match self.stage {
            0 if if self.file_activity.is_some() {
                self.file_sent > self.parcel_index
                    && self
                        .file_sent_at
                        .is_some_and(|at| ui.input(|i| i.time) - at + 1e-6 >= self.activity_age)
            } else {
                self.started.elapsed() >= Duration::from_millis(1200)
            } =>
            {
                self.stage = 1;
            }
            1 => {
                if let Some(image) = image {
                    if self.rubble_shot {
                        self.save_shot(&image, "");
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        return;
                    }
                    self.captures.push((image, ""));
                    if self.ship_it {
                        let target = self
                            .snapshot
                            .nodes
                            .iter()
                            .find(|n| n.kind == NodeKind::Terminal)
                            .map(|n| n.id.clone());
                        self.farm
                            .celebrate_merge(target.clone(), ui.input(|i| i.time));
                        if let Some(leaving) = self
                            .snapshot
                            .nodes
                            .iter()
                            .find(|n| n.kind == NodeKind::Worker && Some(&n.id) != target.as_ref())
                            .map(|n| n.id.clone())
                        {
                            self.farm.prepare_wrap_up(leaving.clone());
                            self.farm.confirm_wrap_up(&leaving);
                            self.snapshot.nodes.retain(|n| n.id != leaving);
                            self.clan.sync(&self.snapshot);
                        }
                        self.flipped_at = Instant::now();
                    } else if self.king_throw {
                        self.throw_tool(ui.input(|i| i.time));
                    } else {
                        self.flip();
                        self.hatch();
                        self.farm.pulse(Pulse::Broadcast);
                        self.mail(ui.input(|i| i.time));
                        self.clear_heap();
                    }
                    self.hammer = None;
                    self.stage = 2;
                }
            }
            2 if self.flipped_at.elapsed() >= Duration::from_millis(180) => {
                self.stage = 3;
            }
            3 => {
                if let Some(image) = image {
                    self.captures
                        .push((image, if self.king_throw { "flight" } else { "break" }));
                    self.stage = 4;
                }
            }
            4 if self.flipped_at.elapsed()
                >= Duration::from_millis(if self.king_throw { 570 } else { 700 }) =>
            {
                self.stage = 5;
            }
            5 => {
                if let Some(image) = image {
                    self.captures
                        .push((image, if self.king_throw { "impact" } else { "walk" }));
                    self.stage = 6;
                }
            }
            6 if self.flipped_at.elapsed()
                >= Duration::from_millis(if self.ship_it { 2700 } else { 1500 }) =>
            {
                self.stage = 7;
            }
            7 => {
                if let Some(image) = image {
                    self.captures.push((image, "cleared"));
                    for (image, suffix) in &self.captures {
                        self.save_shot(image, suffix);
                    }
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            _ => {}
        }
        // Keep requesting until the renderer replies; stage tags discard late captures.
        if self.stage % 2 == 1 && !captured {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
                    self.stage,
                )));
        }
    }
}

/// Task display names, as coordinators give them.
const TASKS: [&str; 12] = [
    "Layout tests",
    "Sprite layer",
    "Repaint budget",
    "Cache warmup",
    "Fix flaky poller test",
    "Rerank eval harness",
    "Migrate invoices table",
    "Docs: install guide",
    "Retry checkout calls",
    "Index rebuild",
    "Remove dead flags",
    "Bump egui to 0.36",
];

fn id(s: &str) -> NodeId {
    NodeId(s.to_string())
}

fn node(name: &str, kind: NodeKind, run: Option<&str>, state: NodeState, repo: &str) -> Node {
    Node {
        status_summary: None,
        mission: None,
        id: id(name),
        kind,
        label: name.to_string(),
        terminal_handle: None,
        live: true,
        run_id: run.map(str::to_string),
        task_id: None,
        dispatch_id: None,
        agent: if matches!(kind, NodeKind::King | NodeKind::Envoy) {
            None
        } else if stronghold::ui::dwarf::seed_of(name).is_multiple_of(2) {
            Some(AgentIdentity::Claude)
        } else {
            Some(AgentIdentity::Codex)
        },
        worktree_path: Some(format!("/x/orca/workspaces/{repo}/{name}")),
        branch: None,
        last_output_ms: None,
        preview: Some(format!("{name} preview line")),
        state,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    }
}

/// Keeps the Envoy, the King and the first `n` other agents of `s`.
fn keep_dwarves(s: &mut ClanSnapshot, n: usize) {
    let mut kept = 0;
    s.nodes.retain(|node| {
        if matches!(
            node.kind,
            NodeKind::King | NodeKind::Envoy | NodeKind::Lorekeeper
        ) {
            return true;
        }
        kept += 1;
        kept <= n
    });
    let ids: HashSet<NodeId> = s.nodes.iter().map(|n| n.id.clone()).collect();
    s.edges
        .retain(|e| ids.contains(&e.from) && ids.contains(&e.to));
}

fn taskmasters(s: &mut ClanSnapshot) {
    let states = [
        NodeState::Working,
        NodeState::Idle,
        NodeState::NeedsInput,
        NodeState::Stalled,
        NodeState::Done,
        NodeState::Failed,
    ];
    for (coordinator, state) in s
        .nodes
        .iter_mut()
        .filter(|n| n.kind == NodeKind::Coordinator)
        .zip(states)
    {
        coordinator.state = state;
    }
    let mut parked = node(
        "Off duty",
        NodeKind::Coordinator,
        Some("run0"),
        NodeState::Idle,
        "stronghold",
    );
    parked.parked_at_ms = Some(1);
    s.nodes.push(parked);
    s.nodes.push(node(
        "Attendant",
        NodeKind::Attendant,
        Some("run0"),
        NodeState::Working,
        "stronghold",
    ));
}

/// The King, 6 runs of a coordinator and 3–5 workers, loose terminals in two repos, and
/// subagents under a worker and a terminal.
fn clan() -> ClanSnapshot {
    let mut s = ClanSnapshot::default();
    let mut envoy = node(
        "envoy",
        NodeKind::Envoy,
        None,
        NodeState::Idle,
        "stronghold",
    );
    envoy.label = "Envoy · listening".into();
    s.nodes.push(envoy);
    s.nodes
        .push(node("king", NodeKind::King, None, NodeState::Working, ""));
    let objectives = [
        "Farm view",
        "Checkout latency",
        "Search reranker eval",
        "Billing migration",
        "Docs cleanup",
        "Flaky tests",
    ];
    let states = [
        NodeState::Working,
        NodeState::Working,
        NodeState::Idle,
        NodeState::Stalled,
        NodeState::Done,
        NodeState::Failed,
    ];
    for (r, objective) in objectives.iter().enumerate() {
        let run = format!("run{r}");
        let total = 6;
        s.runs.push(RunSummary {
            id: run.clone(),
            objective: Some((*objective).into()),
            coordinator: Some(id(&format!("{run}-coord"))),
            task_counts: Some(TaskCounts {
                completed: r,
                pending: total - r,
                ..TaskCounts::default()
            }),
        });
        let coord_state = if r == 4 {
            NodeState::NeedsInput
        } else {
            NodeState::Working
        };
        let coord = format!("{run}-coord");
        s.nodes.push(node(
            &coord,
            NodeKind::Coordinator,
            Some(&run),
            coord_state,
            "stronghold",
        ));
        for w in 0..(3 + r % 3) {
            let name = format!("{run}-w{w}");
            let state = states[(w + r) % states.len()];
            let mut worker = node(&name, NodeKind::Worker, Some(&run), state, "stronghold");
            worker.label = TASKS[(r * 5 + w) % TASKS.len()].into();
            if w == 0 {
                worker.label = format!("{} and tidy the follow-ups", worker.label);
            }
            s.nodes.push(worker);
            s.edges.push(Edge {
                from: id(&coord),
                to: id(&name),
                kind: EdgeKind::CoordinatorWorker,
            });
        }
    }
    s.nodes
        .iter_mut()
        .find(|n| n.id == id("run0-w0"))
        .unwrap()
        .state = NodeState::Working;
    for (name, repo, state) in [
        ("shop-1", "shop", NodeState::Working),
        ("shop-2", "shop", NodeState::NeedsInput),
        ("recs-1", "recs", NodeState::Idle),
    ] {
        s.nodes
            .push(node(name, NodeKind::Terminal, None, state, repo));
    }
    for (sub, parent) in [
        ("sub-a", "run1-w1"),
        ("sub-b", "run1-w1"),
        ("sub-c", "shop-1"),
    ] {
        s.nodes
            .push(node(sub, NodeKind::Subagent, None, NodeState::Working, ""));
        s.edges.push(Edge {
            from: id(parent),
            to: id(sub),
            kind: EdgeKind::Subagent,
        });
    }
    s
}

/// A Ledger of a dozen entries, for the chamber's sign and hover text.
fn demo_ledger() -> Shelf {
    let entry = |title: &str, folder: &str, kind: &str, age_min: i64| Entry {
        path: format!("{folder}/{title}.md").into(),
        title: title.into(),
        folder: folder.into(),
        kind: Some(kind.into()),
        modified_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64)
            - age_min * 60_000,
    };
    Shelf {
        count: 12,
        newest: vec![
            entry("Reranker eval needs the warm cache", "web", "finding", 4),
            entry(
                "Billing invoices migrate per market",
                "billing",
                "decision",
                55,
            ),
            entry(
                "Run the flaky poller test alone",
                "stronghold",
                "how-to",
                180,
            ),
        ],
    }
}

/// Uneven groups in distinct repos, with a shared worktree within each group.
fn workspace_clan(counts: &str) -> ClanSnapshot {
    let mut s = clan();
    s.nodes
        .retain(|n| matches!(n.kind, NodeKind::King | NodeKind::Envoy));
    s.runs.clear();
    s.edges.clear();
    for (r, count) in counts.split(',').enumerate() {
        let count: usize = count.parse().expect("comma-separated dwarf counts");
        assert!(count > 0, "each workspace needs a dwarf");
        let run = format!("run{r}");
        let repo = format!("workspace-{}", r + 1);
        s.runs.push(RunSummary {
            id: run.clone(),
            objective: Some(format!("{repo} · {count} dwarves")),
            coordinator: None,
            task_counts: None,
        });
        for w in 0..count {
            let coordinator = count > 1 && w == count - 1;
            let name = if coordinator {
                format!("{run}-coord")
            } else {
                format!("{run}-w{w}")
            };
            let mut dwarf = node(
                &name,
                if coordinator {
                    NodeKind::Coordinator
                } else {
                    NodeKind::Worker
                },
                Some(&run),
                NodeState::Working,
                &repo,
            );
            dwarf.worktree_path = Some(format!("/x/orca/workspaces/{repo}/main"));
            s.nodes.push(dwarf);
        }
    }
    s
}
