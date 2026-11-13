//! Risen dwarves next to living ones, rendered headless (no window):
//! `cargo run --example risen_dwarves -- OUT_DIR`.
//!
//! Writes close-ups (idle and walking, dark and light), the same in small palettes, pixel
//! dwarves at farm sizes, and the real hold with a risen terminal, also under reduced motion.
//! All data is synthetic.
#[path = "support/headless.rs"]
mod headless;

use eframe::egui::{self, Align2, Color32, FontId, Rect, pos2, vec2};
use stronghold::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState};
use stronghold::risen::RisenAgent;
use stronghold::ui::clan_view::ClanView;
use stronghold::ui::dwarf::pixel::Mapper;
use stronghold::ui::dwarf::{Action, Look, Role};
use stronghold::ui::farm::art::{self, ArtSettings, DwarfArt, Figure, Pixels};
use stronghold::ui::farm::sprites::Coat;
use stronghold::ui::farm::{FarmView, rot};

const SEEDS: [u64; 2] = [11, 23];
/// A four-colour palette, as a user might import one.
const FOUR: &str = "hex:1f2420-55624a-a7b08a-eef0dc";

fn main() {
    let out = std::env::args().nth(1).expect("output directory");
    std::fs::create_dir_all(&out).unwrap();
    let gpu = headless::Gpu::new();
    for dark in [true, false] {
        let theme = if dark { "dark" } else { "light" };
        closeups(&gpu, &format!("{out}/closeup-{theme}.png"), dark, "", 64);
        hold(
            &gpu,
            &format!("{out}/hold-{theme}.png"),
            dark,
            false,
            "Risen one",
        );
        details(&gpu, &format!("{out}/sidebar-and-card-{theme}.png"), dark);
    }
    for palette in ["oil-6", "slso8", FOUR] {
        let name = if palette == FOUR { "hex4" } else { palette };
        closeups(
            &gpu,
            &format!("{out}/closeup-{name}.png"),
            true,
            palette,
            32,
        );
    }
    farm_sizes(&gpu, &format!("{out}/farm-sizes.png"));
    hold(
        &gpu,
        &format!("{out}/hold-working.png"),
        true,
        false,
        "Risen two",
    );
    hold(
        &gpu,
        &format!("{out}/hold-reduced-motion.png"),
        true,
        true,
        "Risen one",
    );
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

fn look(seed: u64, risen: bool) -> Look {
    let mut look = Look::for_role(Role::Miner, seed);
    art::dress(&mut look, Coat::Claude);
    if risen { look.risen() } else { look }
}

/// Paints a zombie's rot, mapped to `mapper`'s palette when there is one.
fn paint_rot(
    painter: &egui::Painter,
    mapper: &mut Option<Mapper>,
    cell: Rect,
    px: f32,
    rot: rot::Rot,
) {
    let mut shapes = rot::shapes(
        &rot::frame(&rot),
        cell.center_bottom(),
        rot.height,
        true,
        px,
    );
    if let Some(mapper) = mapper {
        shapes.iter_mut().for_each(|s| mapper.shape(s));
    }
    painter.extend(shapes);
}

/// Living and risen, idle and walking, for two seeds, `pixels` tall each.
fn closeups(gpu: &headless::Gpu, path: &str, dark: bool, palette: &str, pixels: u32) {
    let ctx = context(dark);
    let settings = ArtSettings {
        pixels: Pixels::Height(pixels),
        palette: palette.into(),
        ..Default::default()
    };
    let mut mapper = Mapper::selection(palette);
    let mut dwarves = DwarfArt::default();
    let size = [1320, 640];
    let now = 41.31;
    let frames = (0..3).map(|f| headless::input(size, now + f as f64 * 0.001, vec![]));
    gpu.capture(&ctx, size, frames, path, |ui| {
        dwarves.begin_frame();
        let painter = ui.painter().clone();
        let ground = if dark {
            Color32::from_rgb(0x22, 0x24, 0x2e)
        } else {
            Color32::from_rgb(0xe9, 0xe4, 0xd8)
        };
        let text = if dark {
            Color32::from_gray(220)
        } else {
            Color32::from_gray(40)
        };
        painter.rect_filled(ui.max_rect(), 0.0, ground);
        let title = if palette.is_empty() {
            format!(
                "Risen dwarves · {pixels} px · {}",
                if dark { "dark" } else { "light" }
            )
        } else {
            format!("Risen dwarves · {pixels} px · palette {palette}")
        };
        painter.text(
            pos2(20.0, 16.0),
            Align2::LEFT_TOP,
            title,
            FontId::proportional(20.0),
            text,
        );
        let mut col = 0;
        for seed in SEEDS {
            for (action, verb) in [(Action::Still, "idle"), (Action::Walk, "walking")] {
                for risen in [false, true] {
                    let key = format!("closeup {seed} {verb} {risen}");
                    let cell = Rect::from_min_size(
                        pos2(10.0 + col as f32 * 164.0, 250.0),
                        vec2(150.0, 230.0),
                    );
                    let figure = Figure {
                        key: &key,
                        look: look(seed, risen),
                        action,
                        upside_down: false,
                        facing_right: true,
                        alpha: 1.0,
                    };
                    let px = cell.height() / pixels as f32;
                    dwarves.paint(&painter, &settings, &figure, cell, px, now);
                    if risen {
                        paint_rot(
                            &painter,
                            &mut mapper,
                            cell,
                            px,
                            rot::Rot {
                                seed: stronghold::ui::dwarf::seed_of(&key),
                                t: art::clock(&key, now),
                                walking: action == Action::Walk,
                                lying: false,
                                height: cell.height() * 0.95,
                                risen_s: 30.0,
                                still: false,
                            },
                        );
                    }
                    painter.text(
                        pos2(cell.center().x, 540.0),
                        Align2::CENTER_TOP,
                        format!("{} · {verb}", if risen { "risen" } else { "living" }),
                        FontId::proportional(15.0),
                        text,
                    );
                    col += 1;
                }
            }
        }
    });
    println!("{path}");
}

/// Pixel dwarves at the heights the hold draws them, scaled up so their pixels show, in the
/// drawing's own colours and in the small palettes.
fn farm_sizes(gpu: &headless::Gpu, path: &str) {
    let ctx = context(true);
    let mut dwarves = DwarfArt::default();
    let size = [1100, 560];
    let rows = ["", "slso8", "oil-6", FOUR];
    let frames = (0..3).map(|f| headless::input(size, 7.0 + f as f64 * 0.001, vec![]));
    gpu.capture(&ctx, size, frames, path, |ui| {
        dwarves.begin_frame();
        let painter = ui.painter().clone();
        painter.rect_filled(ui.max_rect(), 0.0, Color32::from_rgb(0x22, 0x24, 0x2e));
        for (row, palette) in rows.iter().enumerate() {
            let y = 30.0 + row as f32 * 130.0;
            painter.text(
                pos2(12.0, y),
                Align2::LEFT_TOP,
                if palette.is_empty() {
                    "own colours"
                } else {
                    palette
                },
                FontId::proportional(13.0),
                Color32::from_gray(220),
            );
            let mut x = 120.0;
            for pixels in [16, 24, 32] {
                for risen in [false, true] {
                    let key = format!("farm {row} {pixels} {risen}");
                    let settings = ArtSettings {
                        pixels: Pixels::Height(pixels),
                        palette: (*palette).into(),
                        ..Default::default()
                    };
                    let cell = Rect::from_min_size(pos2(x, y), vec2(56.0, 112.0));
                    let px = cell.height() / pixels as f32;
                    dwarves.paint(
                        &painter,
                        &settings,
                        &Figure {
                            key: &key,
                            look: look(SEEDS[0], risen),
                            action: Action::Still,
                            upside_down: false,
                            facing_right: true,
                            alpha: 1.0,
                        },
                        cell,
                        px,
                        7.0,
                    );
                    if risen {
                        paint_rot(
                            &painter,
                            &mut Mapper::selection(palette),
                            cell,
                            px,
                            rot::Rot {
                                seed: stronghold::ui::dwarf::seed_of(&key),
                                t: art::clock(&key, 7.0),
                                walking: false,
                                lying: false,
                                height: cell.height() * 0.95,
                                risen_s: 30.0,
                                still: false,
                            },
                        );
                    }
                    x += 150.0;
                }
            }
        }
    });
    println!("{path}");
}

fn node(name: &str, kind: NodeKind, state: NodeState) -> Node {
    Node {
        status_summary: None,
        id: NodeId(format!("term:{name}")),
        kind,
        label: name.into(),
        terminal_handle: Some(name.into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: None,
        worktree_path: Some(format!("/tmp/risen-fixture/demo-repo/{name}")),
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

/// Two living terminals and two risen ones: one of each waiting on the user, one of each at
/// work.
fn clan() -> ClanSnapshot {
    let mut snapshot = ClanSnapshot::default();
    snapshot
        .nodes
        .push(node("king", NodeKind::King, NodeState::Idle));
    for (name, state) in [
        ("Living one", NodeState::NeedsInput),
        ("Risen one", NodeState::NeedsInput),
        ("Living two", NodeState::Working),
        ("Risen two", NodeState::Working),
    ] {
        snapshot.nodes.push(node(name, NodeKind::Terminal, state));
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    for (name, old) in [("Risen one", "old-one"), ("Risen two", "old-two")] {
        let id = format!("term:{name}");
        snapshot.risen.insert(
            NodeId(id.clone()),
            RisenAgent {
                node_id: id,
                handle: name.into(),
                ghost_id: format!("ghost-{old}"),
                original_node_id: format!("term:{old}"),
                name: "Thrarik Flintbrow".into(),
                label: name.into(),
                risen_at_ms: now_ms - 20_000,
                died_at_ms: now_ms - 40 * 86_400_000,
            },
        );
    }
    snapshot
}

/// The sidebar's loose terminals and a risen dwarf's hover card, as the app shows them.
fn details(gpu: &headless::Gpu, path: &str, dark: bool) {
    let snapshot = clan();
    let mut clan_view = ClanView::new();
    clan_view.sync(&snapshot);
    let mut filter = stronghold::ui::sidebar::ClanFilter::default();
    let ctx = context(dark);
    let size = [760, 420];
    let frames = (0..3).map(|f| headless::input(size, 1.0 + f as f64 * 0.01, vec![]));
    gpu.capture(&ctx, size, frames, path, |ui| {
        ui.painter()
            .rect_filled(ui.max_rect(), 0.0, ui.visuals().panel_fill);
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(300.0, 400.0), |ui| {
                ui.set_width(300.0);
                stronghold::ui::sidebar::sidebar(ui, &snapshot, &mut filter);
            });
            ui.add_space(24.0);
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.vertical(|ui| {
                    clan_view.node_tooltip_ui(ui, &NodeId("term:Risen one".into()));
                });
            });
        });
    });
    println!("{path}");
}

/// The real hold, zoomed in on the dwarf labelled `center`.
fn hold(gpu: &headless::Gpu, path: &str, dark: bool, reduced: bool, center: &str) {
    let snapshot = clan();
    let mut farm = FarmView::new();
    farm.set_reduce_motion(reduced);
    let mut clan = ClanView::new();
    clan.sync(&snapshot);
    let ctx = context(dark);
    let size = [900, 620];
    // Settle, zoom in with a pinch, then pan onto the dwarf.
    let at = pos2(450.0, 310.0);
    let frames = (0..14).map(|f| {
        let events = match f {
            3 => vec![egui::Event::PointerMoved(at), egui::Event::Zoom(3.0)],
            _ => vec![egui::Event::PointerMoved(at)],
        };
        headless::input(size, 12.0 + f as f64 * 0.04, events)
    });
    let mut frame = 0;
    gpu.capture(&ctx, size, frames, path, |ui| {
        if frame == 5 {
            clan.center_on(&NodeId(format!("term:{center}")));
        }
        frame += 1;
        farm.show(ui, &snapshot, &mut clan);
    });
    println!("{path}");
}
