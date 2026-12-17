//! Offscreen Board captures: cargo run --example board -- [output directory]
#[path = "support/headless.rs"]
mod headless;

use std::collections::BTreeSet;

use eframe::egui;
use stronghold::board::{Actor, Board, CardDraft, CardId, Owner};
use stronghold::graveyard::watch::{Ending, Grave, Plot};
use stronghold::graveyard::{Agent, Cause, EulogyState, IndexEntry};
use stronghold::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState};
use stronghold::ui::board::thread::{Author, CardMessage, Report};
use stronghold::ui::board::{BoardView, Roster};
use stronghold::ui::theme;

/// The brief of the card the captures open.
const BRIEF: &str = "Cards open as an edit form today: every field, both pickers and the \
history at once. Open them for reading instead, with the brief and the conversation first and \
the assignee, lane and details in a side panel.\n\nThe pencil opens today's form. Saving or \
pressing Escape goes back to reading. A new card still opens as the form.\n\nBelow about 760 \
px wide the side panel becomes one row under the title.";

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
    let open = CardId(5);
    let base = CardDraft::from(board.card(open).unwrap());
    let draft = CardDraft {
        description: BRIEF.into(),
        labels: ["needs-review".to_owned()].into(),
        ..base.clone()
    };
    board
        .update(open, &base, draft, Actor::User, 1_764_604_000_000)
        .unwrap();
    for (card, name, handle) in [
        (5, "Ulf Lanewright", "term_ulf"),
        (6, "Solveig Threadloom", "term_sol"),
        (7, "Brokk Emberhand", "term_brokk"),
        (8, "Hild Stonewise", "term_hild"),
    ] {
        let owner = Owner {
            name: name.into(),
            terminal: Some(handle.into()),
        };
        board
            .assign(CardId(card), Some(owner), Actor::King, 1_764_605_000_000)
            .unwrap();
    }
    board
}

/// B-5's conversation: a comment, Ulf's answer to it, and a question he reports.
fn thread() -> Vec<CardMessage> {
    let ulf = Author::Dwarf(Owner {
        name: "Ulf Lanewright".into(),
        terminal: Some("term_ulf".into()),
    });
    let comment = "The side panel feels heavy in light mode. Can it sit on the canvas colour?";
    let ago = |minutes: i64| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        now - minutes * 60_000
    };
    vec![
        CardMessage {
            id: "M-31".into(),
            at_ms: ago(42),
            author: Author::You,
            text: comment.into(),
            pictures: vec!["/tmp/side-panel-light.png".into()],
            report: None,
            answers: None,
            receipt: Some("Read 16:12".into()),
        },
        CardMessage {
            id: "M-32".into(),
            at_ms: ago(31),
            author: ulf.clone(),
            text: "Done: the panel now uses the canvas colour with a hairline, in both themes."
                .into(),
            pictures: Vec::new(),
            report: None,
            answers: Some(("M-31".into(), comment.into())),
            receipt: None,
        },
        CardMessage {
            id: "M-33".into(),
            at_ms: ago(6),
            author: ulf,
            text: "Should the lane select move the card to the top of its new lane, or the bottom?"
                .into(),
            pictures: Vec::new(),
            report: Some(Report::Question),
            answers: None,
            receipt: None,
        },
    ]
}

/// Ulf working, Solveig waiting on the user, Brokk parked; Hild is in the Graveyard.
fn clan() -> (ClanSnapshot, Plot) {
    let mut clan = ClanSnapshot::default();
    for (handle, name, state, parked) in [
        ("term_ulf", "Ulf Lanewright", NodeState::Working, false),
        (
            "term_sol",
            "Solveig Threadloom",
            NodeState::NeedsInput,
            false,
        ),
        ("term_brokk", "Brokk Emberhand", NodeState::Idle, true),
        ("term_vig", "Vigdis Clearpath", NodeState::Working, false),
    ] {
        clan.nodes.push(Node {
            id: NodeId::terminal(handle),
            kind: NodeKind::Terminal,
            label: name.into(),
            terminal_handle: Some(handle.into()),
            live: true,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: None,
            worktree_path: None,
            branch: None,
            last_output_ms: None,
            preview: None,
            status_summary: None,
            mission: None,
            state,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: parked.then_some(1),
        });
    }
    let mut plot = Plot::default();
    plot.graves.push(Grave {
        entry: IndexEntry {
            archived_at_ms: None,
            stats: None,
            ghost_id: "grave-hild".into(),
            name: Some("Hild Stonewise".into()),
            label: "Hild Stonewise".into(),
            repo: None,
            branch: None,
            died_at_ms: 1,
            cause: Cause::Closed,
            agent: Agent::Claude,
            dir: "grave-hild".into(),
            soul_kept: false,
            soul_bytes: 0,
            pinned: false,
            eulogy: EulogyState::Pending,
            summary: String::new(),
            node_id: "term:term_hild".into(),
            sessions: vec![],
            forgotten: false,
        },
        ending: Ending::Died(Cause::Closed),
        eulogy_line: None,
    });
    (clan, plot)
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
    let (clan, plot) = clan();
    let roster = Roster::new(Some(&clan), &plot);
    let talk = thread();
    let repos = BTreeSet::from(["recommendations".to_owned()]);
    let pencil = stronghold::ui::icons::PENCIL.to_string();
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
                let thread = match view.open_card() {
                    Some(CardId(5)) => &talk[..],
                    _ => &[],
                };
                view.show(ui, Ok(&board), &repos, None, &roster, thread);
            });
        };
        let mut capture = headless::Capture::new(&gpu, &ctx, size);
        capture.idle(1.0, &mut draw);
        capture.shot(&format!("{out}/{name}.png"));
        capture.click("Board view with manual cards", &mut draw);
        capture.idle(1.0, &mut draw);
        capture.shot(&format!("{out}/{name}-card.png"));
        capture.click("More details", &mut draw);
        capture.idle(0.5, &mut draw);
        capture.shot(&format!("{out}/{name}-card-details.png"));
        if name == "board-narrow" {
            continue;
        }
        capture.click("Change", &mut draw);
        capture.idle(0.5, &mut draw);
        capture.shot(&format!("{out}/{name}-card-assign.png"));
        capture.press_key(egui::Key::Escape, &mut draw);
        capture.click(&pencil, &mut draw);
        capture.idle(1.0, &mut draw);
        capture.shot(&format!("{out}/{name}-editor.png"));
    }
}
