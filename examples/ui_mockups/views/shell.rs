//! The whole window: one-row top bar, Clan sidebar, the real hold, the King docked right and
//! a quiet status bar. The hold is the real `FarmView` on a synthetic clan.

use super::super::kit::{self, Face, Kind, Row, icon};
use super::super::tokens::{Tokens, Tone, Weight, height, radius, space, ty};
use super::State;
use super::common;
use eframe::egui::{
    self, Align, CornerRadius, Layout, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use stronghold::model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState};
use stronghold::ui::clan_view::ClanView;
use stronghold::ui::farm::FarmView;

pub struct Hold {
    snapshot: ClanSnapshot,
    farm: FarmView,
    clan: ClanView,
}

fn node(name: &str, kind: NodeKind, state: NodeState, repo: &str) -> Node {
    Node {
        status_summary: None,
        mission: None,
        id: NodeId(name.into()),
        kind,
        label: name.into(),
        terminal_handle: Some(name.into()),
        live: true,
        run_id: None,
        task_id: None,
        dispatch_id: None,
        agent: None,
        worktree_path: Some(format!(
            "/tmp/mockup-clan/{repo}/{}",
            name.to_lowercase().replace(' ', "-")
        )),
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

impl Hold {
    pub fn new() -> Self {
        let mut snapshot = ClanSnapshot::default();
        for (name, kind) in [
            ("king", NodeKind::King),
            ("Envoy", NodeKind::Envoy),
            ("Ledger", NodeKind::Lorekeeper),
        ] {
            snapshot
                .nodes
                .push(node(name, kind, NodeState::Idle, "myrstack"));
        }
        for (name, state, repo) in [
            ("Dvalin Copperkey", NodeState::NeedsInput, "demo-app"),
            ("Nori Testmarrow", NodeState::NeedsInput, "api-server"),
            ("Orrin Stoneledger", NodeState::Working, "docs-site"),
            ("Sir Inkpot", NodeState::Working, "docs-site"),
            ("Dagny Forgehand", NodeState::Working, "demo-app"),
            ("Captain Rivet", NodeState::Working, "api-server"),
            ("Ulf Brightseam", NodeState::Idle, "demo-app"),
            ("Master Tally", NodeState::Working, "myrstack"),
            ("Hilde Coppervein", NodeState::Working, "myrstack"),
        ] {
            snapshot
                .nodes
                .push(node(name, NodeKind::Terminal, state, repo));
        }
        let mut clan = ClanView::new();
        clan.sync(&snapshot);
        Hold {
            snapshot,
            farm: FarmView::new(),
            clan,
        }
    }

    fn show(&mut self, ui: &mut Ui, rect: Rect) {
        let mut child = common::area(ui, rect, Layout::top_down(Align::Min));
        child.set_clip_rect(rect);
        self.farm.show(&mut child, &self.snapshot, &mut self.clan);
    }
}

pub fn draw(ui: &mut Ui, t: &Tokens, state: &mut State) {
    let rect = super::screen(ui, t.p.canvas);
    let (top, rest) = common::split_top(rect, height::TOP_BAR);
    let (main, status) = common::split_bottom(rest, 26.0);
    top_bar(ui, t, top);
    status_bar(ui, t, status);
    let (side, main) = common::split_left(main, 272.0);
    let (center, right) = common::split_left(main, main.width() - 432.0);
    let painter = ui.painter();
    for r in [side, center, right] {
        painter.rect_filled(r, 0, t.p.panel);
    }
    painter.vline(side.right() - 0.5, side.y_range(), t.hairline());
    painter.vline(right.left() + 0.5, right.y_range(), t.hairline());
    sidebar(ui, t, side);

    let (tabs, hold) = common::split_top(center, height::TAB_BAR + 1.0);
    dock_tabs(
        ui,
        t,
        tabs,
        &[("Hold", true), ("Files", false), ("Reviews", false)],
    );
    state.hold.show(ui, hold);

    let (tabs, king) = common::split_top(right, height::TAB_BAR + 1.0);
    dock_tabs_with(
        ui,
        t,
        tabs,
        &[("King", true), ("Details", false), ("Chronicle", false)],
        |ui| {
            kit::pill(ui, t, Tone::Success, true, "ready");
            ui.add_space(space::XS);
            kit::icon_button(icon::PLUS).small().show(ui, t);
            kit::icon_button(icon::DOTS).small().show(ui, t);
        },
    );
    super::chat::pane(ui, t, king, false);
}

fn top_bar(ui: &mut Ui, t: &Tokens, rect: Rect) {
    ui.painter().rect_filled(rect, 0, t.p.panel);
    common::hline(ui, t, rect, rect.bottom());
    let inner = rect.shrink2(vec2(space::LG + 2.0, 0.0));
    let mut l = common::area(ui, inner, Layout::left_to_right(Align::Center));
    l.spacing_mut().item_spacing.x = space::SM;
    kit::avatar(&mut l, t, Face::Icon(icon::CROWN), Tone::Warning, 26.0);
    kit::text_line(
        &mut l,
        "Stronghold",
        ty::LABEL.weight(Weight::Semibold),
        t.p.text,
    );
    l.add_space(space::MD);
    kit::icon_button(icon::ARROW_LEFT).small().show(&mut l, t);
    kit::icon_button(icon::ARROW_RIGHT).small().show(&mut l, t);

    let search = Rect::from_center_size(
        pos2(rect.center().x - 40.0, rect.center().y),
        vec2(320.0, 30.0),
    );
    search_box(ui, t, search);

    common::align_right(ui, inner, |r| {
        r.spacing_mut().item_spacing.x = space::XS;
        needs_you(r, t, 3);
        r.add_space(space::LG);
        common::meter(r, t, "Claude", 0.18, Tone::Accent);
        r.add_space(space::MD);
        common::meter(r, t, "Codex", 0.85, Tone::Warning);
        r.add_space(space::MD);
        kit::icon_button(icon::MEGAPHONE).show(r, t);
        kit::icon_button(icon::LIGHTNING).show(r, t);
        let bell = kit::icon_button(icon::BELL).show(r, t);
        kit::badge_on(r, t, bell.rect, Tone::Danger, Some("2"));
        kit::icon_button(icon::GEAR).show(r, t);
        r.add_space(space::XS);
        kit::button(Kind::Secondary, "King")
            .icon(icon::CROWN)
            .small()
            .show(r, t);
    });
}

/// The always-visible "needs you" pill (Orrin Beaconhall's slot).
fn needs_you(ui: &mut Ui, t: &Tokens, n: usize) {
    let g = kit::galley(
        ui,
        &format!("{n} need you"),
        ty::SMALL.weight(Weight::Semibold),
        t.tone_text(Tone::Warning),
    );
    let (rect, _) = ui.allocate_exact_size(vec2(g.size().x + 34.0, 26.0), Sense::click());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(radius::PILL),
        t.tone_bg(Tone::Warning),
        Stroke::new(1.0, t.tone(Tone::Warning).gamma_multiply(0.35)),
        StrokeKind::Inside,
    );
    kit::paint_icon(
        ui,
        pos2(rect.left() + 14.0, rect.center().y),
        icon::WAVE,
        14.0,
        t.tone(Tone::Warning),
    );
    painter.galley(
        pos2(rect.left() + 25.0, rect.center().y - g.size().y / 2.0),
        g,
        t.p.text,
    );
}

fn search_box(ui: &mut Ui, t: &Tokens, rect: Rect) {
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(radius::MD),
        if t.dark { t.p.raised } else { t.p.sunken },
        Stroke::new(1.0, t.p.border_subtle),
        StrokeKind::Inside,
    );
    let mut a = common::area(
        ui,
        rect.shrink2(vec2(10.0, 0.0)),
        Layout::left_to_right(Align::Center),
    );
    a.spacing_mut().item_spacing.x = space::MD;
    kit::icon_text(&mut a, icon::SEARCH, 15.0, t.p.text_tertiary);
    kit::text_line(
        &mut a,
        "Search dwarves, files and commands",
        ty::UI,
        t.p.text_tertiary,
    );
    let mut k = common::area(
        ui,
        rect.shrink2(vec2(6.0, 0.0)),
        Layout::right_to_left(Align::Center),
    );
    kit::kbd(&mut k, t, "⌘K");
}

fn dock_tabs(ui: &mut Ui, t: &Tokens, rect: Rect, tabs: &[(&str, bool)]) {
    dock_tabs_with(ui, t, rect, tabs, |ui| {
        kit::icon_button(icon::DOTS).small().show(ui, t);
    });
}

fn dock_tabs_with(
    ui: &mut Ui,
    t: &Tokens,
    rect: Rect,
    tabs: &[(&str, bool)],
    trailing: impl Fn(&mut Ui),
) {
    common::hline(ui, t, rect, rect.bottom());
    let mut a = common::area(
        ui,
        rect.shrink2(vec2(space::XL, 0.0)),
        Layout::left_to_right(Align::Max),
    );
    let items: Vec<_> = tabs.iter().map(|(s, _)| (*s, None)).collect();
    let selected = tabs.iter().position(|(_, on)| *on).unwrap_or(0);
    kit::tabs(&mut a, t, &items, selected);
    common::align_right(ui, rect.shrink2(vec2(space::MD, 0.0)), |ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        trailing(ui)
    });
}

fn sidebar(ui: &mut Ui, t: &Tokens, rect: Rect) {
    let (tabs, body) = common::split_top(rect, height::TAB_BAR + 1.0);
    dock_tabs(ui, t, tabs, &[("Clan", true), ("Envoy", false)]);
    let mut s = common::area(
        ui,
        body.shrink2(vec2(10.0, 0.0)),
        Layout::top_down(Align::Min),
    );
    s.set_clip_rect(body);
    s.spacing_mut().item_spacing.y = 1.0;
    s.add_space(space::LG);
    let ui = &mut s;
    pad(ui, |ui| {
        kit::section_header(ui, t, "Needs you", Some("3"), |ui| {
            kit::button(Kind::Ghost, "All reports").small().show(ui, t);
        })
    });
    for (glyph, tone, title, sub) in [
        (
            icon::KEY,
            Tone::Accent,
            "Log in to the docs host",
            "Orrin Pageforge · 25m",
        ),
        (
            icon::QUESTION,
            Tone::Warning,
            "Tax rounding: line or order?",
            "Dvalin Copperkey · 4m",
        ),
        (
            icon::WARNING_CIRCLE,
            Tone::Danger,
            "Needs the CI logs bucket",
            "Nori Testmarrow · 11m",
        ),
    ] {
        kit::row(
            ui,
            t,
            Row {
                title,
                subtitle: Some(sub),
                selected: false,
                hovered: false,
                height: 42.0,
            },
            |ui| {
                kit::avatar(ui, t, Face::Icon(glyph), tone, 24.0);
            },
            |_| {},
        );
    }
    ui.add_space(space::XL);
    pad(ui, |ui| {
        kit::section_header(ui, t, "Repos", Some("4"), |ui| {
            kit::icon_button(icon::FUNNEL).small().show(ui, t);
        })
    });
    repo(
        ui,
        t,
        "demo-app",
        "3",
        true,
        &[
            ("Tax rounding", Tone::Warning, "needs input"),
            ("Dagny Forgehand", Tone::Info, "working"),
            ("Ulf Brightseam", Tone::Neutral, "idle"),
        ],
    );
    repo(
        ui,
        t,
        "api-server",
        "2",
        true,
        &[
            ("Checkout e2e", Tone::Warning, "needs input"),
            ("Captain Rivet", Tone::Danger, "stalled"),
        ],
    );
    repo(ui, t, "docs-site", "2", false, &[]);
    repo(ui, t, "myrstack", "2", false, &[]);
}

fn pad(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width() - 8.0);
            body(ui)
        });
    });
}

fn repo(
    ui: &mut Ui,
    t: &Tokens,
    name: &str,
    count: &str,
    open: bool,
    items: &[(&str, Tone, &str)],
) {
    kit::row(
        ui,
        t,
        Row {
            title: name,
            subtitle: None,
            selected: false,
            hovered: false,
            height: 30.0,
        },
        |ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            kit::icon_text(
                ui,
                if open {
                    icon::CARET_DOWN
                } else {
                    icon::CARET_RIGHT
                },
                12.0,
                t.p.text_tertiary,
            );
            kit::icon_text(ui, icon::FOLDER, 16.0, t.p.text_secondary);
        },
        |ui| {
            kit::text_line(ui, count, ty::SMALL, t.p.text_tertiary);
        },
    );
    for (i, (title, tone, state)) in items.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            ui.vertical(|ui| {
                kit::row(
                    ui,
                    t,
                    Row {
                        title,
                        subtitle: None,
                        selected: i == 0 && name == "demo-app",
                        hovered: false,
                        height: 30.0,
                    },
                    |ui| {
                        if *tone == Tone::Info {
                            kit::live_dot(ui, t, *tone);
                        } else {
                            ui.add_space(1.0);
                            kit::dot(ui, t, *tone);
                        }
                    },
                    |ui| {
                        kit::text_line(ui, state, ty::SMALL, t.p.text_tertiary);
                    },
                );
            });
        });
    }
}

fn status_bar(ui: &mut Ui, t: &Tokens, rect: Rect) {
    ui.painter().rect_filled(rect, 0, t.p.panel);
    common::hline(ui, t, rect, rect.top() + 1.0);
    let inner = rect.shrink2(vec2(space::LG + 2.0, 0.0));
    let mut l = common::area(ui, inner, Layout::left_to_right(Align::Center));
    l.spacing_mut().item_spacing.x = space::LG;
    l.spacing_mut().item_spacing.x = space::SM;
    kit::live_dot(&mut l, t, Tone::Info);
    kit::text_line(&mut l, "6 working", ty::SMALL, t.p.text_secondary);
    kit::dot(&mut l, t, Tone::Neutral);
    kit::text_line(&mut l, "4 idle", ty::SMALL, t.p.text_secondary);
    l.add_space(space::LG);
    for s in ["Updated 5 s ago", "55 worktrees · 101 GB", "Whip: dry run"] {
        kit::text_line(&mut l, s, ty::SMALL, t.p.text_tertiary);
        l.add_space(space::SM);
    }
    let mut r = common::area(ui, inner, Layout::right_to_left(Align::Center));
    r.spacing_mut().item_spacing.x = space::SM;
    kit::text_line(
        &mut r,
        "1 merge not installed",
        ty::SMALL,
        t.tone_text(Tone::Warning),
    );
    kit::dot(&mut r, t, Tone::Warning);
    r.add_space(space::MD);
    kit::text_line(&mut r, "2 issues", ty::SMALL, t.p.text_tertiary);
    let _ = egui::Id::NULL;
}
