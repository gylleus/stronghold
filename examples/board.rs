//! Offscreen Board captures: cargo run --example board -- [output directory]
#[path = "support/headless.rs"]
mod headless;

use std::collections::BTreeSet;

use eframe::egui;
use stronghold::board::{Actor, Board, CardDraft};
use stronghold::ui::{board::BoardView, theme};

const CARDS: &[(&str, &str, &[&str], &[&str])] = &[
    (
        "Show the ship date on product pages",
        "backlog",
        &[],
        &["storefront"],
    ),
    (
        "Look into slow cold starts",
        "backlog",
        &[],
        &["stronghold"],
    ),
    (
        "Let lanes have a card limit and show it in the lane's header when it is reached",
        "todo",
        &[],
        &["stronghold"],
    ),
    ("Retry failed webhook deliveries", "todo", &[], &["api"]),
    (
        "Board view with manual cards",
        "in_progress",
        &[],
        &["stronghold"],
    ),
    (
        "Cache search facets",
        "in_review",
        &["needs-review"],
        &["api", "search"],
    ),
    (
        "New empty state for the cart",
        "in_review",
        &["needs-qa", "needs-review"],
        &["storefront"],
    ),
    ("Rename the orders table", "ready_to_merge", &[], &["api"]),
    ("Upgrade the linter", "done", &[], &["api"]),
];

fn board() -> Board {
    let mut board = Board::default();
    for (title, lane, labels, tags) in CARDS {
        let set = |items: &[&str]| items.iter().map(|i| (*i).to_owned()).collect();
        let draft = CardDraft {
            title: (*title).into(),
            description: "What it is and why it matters.".into(),
            lane: (*lane).into(),
            labels: set(labels),
            tags: set(tags),
        };
        let by = match *title {
            "Cache search facets" => ulf(),
            "Retry failed webhook deliveries" => Actor::King,
            _ => Actor::User,
        };
        let lane = draft.lane.clone();
        let made_in = if by == ulf() { "in_progress" } else { &lane };
        let draft = CardDraft {
            lane: made_in.to_owned(),
            ..draft
        };
        let id = board.create(draft, by.clone(), 1_764_600_000_000).unwrap();
        let note = Some("PR #41 is open and CI is green");
        board
            .move_with_note(id, &lane, note, by, 1_764_603_600_000)
            .unwrap();
    }
    board
}

fn ulf() -> Actor {
    Actor::Agent {
        name: Some("Ulf Lanewright".into()),
        terminal: None,
    }
}

fn main() {
    let out = std::env::args().nth(1).expect("an output directory");
    std::fs::create_dir_all(&out).unwrap();
    let gpu = headless::Gpu::new();
    let board = board();
    let repos = BTreeSet::from(["recommendations".to_owned()]);
    for (name, size, dark) in [
        ("board-dark", [1600, 900], true),
        ("board-light", [1600, 900], false),
        ("board-narrow", [620, 900], true),
    ] {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        let mut view = BoardView::default();
        view.focused = true;
        let mut draw = |ui: &mut egui::Ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                view.show(ui, Ok(&board), &repos, None);
            });
        };
        let mut capture = headless::Capture::new(&gpu, &ctx, size);
        capture.idle(1.0, &mut draw);
        capture.shot(&format!("{out}/{name}.png"));
        if name == "board-narrow" {
            continue;
        }
        capture.click("Cache search facets", &mut draw);
        capture.idle(1.0, &mut draw);
        capture.shot(&format!("{out}/{name}-editor.png"));
    }
}
