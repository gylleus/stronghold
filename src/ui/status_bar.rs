//! The quiet status bar under the panes: clan counts and data age on the left, the
//! background chores (health, updates, reviews, closes) on the right. Drawn from plain data;
//! the caller draws each item's menu through a callback.

use eframe::egui::{
    self, Align, Color32, Layout, Rect, Response, Sense, Ui, UiBuilder, pos2, vec2,
};

use crate::stale::Freshness;
use crate::ui::clan_view::format_age;
use crate::ui::tokens::{self, Tone, radius, space, ty};
use crate::ui::top_bar::cluster;
use crate::ui::{icons, kit};

/// The bar's height in points.
pub const HEIGHT: f32 = 26.0;

/// The bar's panel, below the panes.
pub fn panel() -> egui::Panel {
    egui::Panel::bottom("status_bar")
        .exact_size(HEIGHT)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE)
}

/// The whip's mode as its settings set it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WhipMode {
    #[default]
    Off,
    DryRun,
    Live,
}

impl WhipMode {
    pub fn of(enabled: bool, dry_run: bool) -> Self {
        match (enabled, dry_run) {
            (false, _) => WhipMode::Off,
            (true, true) => WhipMode::DryRun,
            (true, false) => WhipMode::Live,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WhipMode::Off => "off",
            WhipMode::DryRun => "dry run",
            WhipMode::Live => "live",
        }
    }
}

/// Everything the bar shows; `None` hides an item.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatusBar {
    pub working: usize,
    pub idle: usize,
    /// Every state's count and the terminal count.
    pub counts_hover: String,
    pub updated: Option<(String, Tone)>,
    /// The first Orca error and all of them.
    pub error: Option<(String, String)>,
    /// "55 worktrees · 101 GB".
    pub worktrees: Option<String>,
    pub whip: WhipMode,
    /// PRs ready for review and those needing a look.
    pub review: Option<(usize, usize)>,
    /// Finished closes and whether one failed.
    pub closed: Option<(usize, bool)>,
    /// Health checks warning or failing and the worst one's tone; `None` when all pass.
    pub health: Option<(usize, Tone)>,
    /// The update item's label, e.g. "1 merge not installed".
    pub update: Option<String>,
}

/// A click that needs no menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusClick {
    Refresh,
    Whip,
    Reviews,
}

/// An item whose menu the caller draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusMenu {
    Worktrees,
    Health,
    Update,
    Closed,
}

/// How far the bar folds to fit its width; each step keeps the earlier ones. The clan counts
/// and the items in a warning or danger tone stay longest; folded items move into a `···`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fold {
    Full,
    Whip,
    Worktrees,
    /// "Updated …" while the data is fresh.
    Updated,
    /// "Closed (n)" when every close succeeded.
    Closed,
    /// "Healthy".
    Healthy,
    /// "N to review" with nothing needing a look.
    Review,
    /// The Orca error shows "Orca error"; the hover keeps every message.
    ShortError,
    /// The counts lose their words.
    CompactCounts,
    /// Stale data, failed closes and reviews needing a look move into the `···` too.
    Toned,
    /// The update item shows "Update"; the hover keeps its label.
    ShortUpdate,
}

impl Fold {
    const ALL: [Fold; 11] = [
        Fold::Full,
        Fold::Whip,
        Fold::Worktrees,
        Fold::Updated,
        Fold::Closed,
        Fold::Healthy,
        Fold::Review,
        Fold::ShortError,
        Fold::CompactCounts,
        Fold::Toned,
        Fold::ShortUpdate,
    ];
}

/// Where each optional item goes at a fold.
struct Placed {
    updated: bool,
    worktrees: bool,
    whip: bool,
    review: bool,
    closed: bool,
    healthy: bool,
}

impl Placed {
    /// Which items stay on the bar (the rest go in the `···`).
    fn at(bar: &StatusBar, fold: Fold) -> Self {
        let toned_until = |toned: bool, step: Fold| fold < if toned { Fold::Toned } else { step };
        Placed {
            updated: bar
                .updated
                .as_ref()
                .is_some_and(|(_, tone)| toned_until(*tone != Tone::Neutral, Fold::Updated)),
            worktrees: bar.worktrees.is_some() && fold < Fold::Worktrees,
            whip: fold < Fold::Whip,
            review: bar
                .review
                .is_some_and(|(_, look)| toned_until(look > 0, Fold::Review)),
            closed: bar
                .closed
                .is_some_and(|(_, failed)| toned_until(failed, Fold::Closed)),
            healthy: bar.health.is_some() || fold < Fold::Healthy,
        }
    }

    /// Whether anything went into the `···`.
    fn folded(&self, bar: &StatusBar) -> bool {
        (bar.updated.is_some() && !self.updated)
            || (bar.worktrees.is_some() && !self.worktrees)
            || !self.whip
            || (bar.review.is_some() && !self.review)
            || (bar.closed.is_some() && !self.closed)
            || !self.healthy
    }
}

/// Draws the bar over the whole of `ui`'s rect. `menus` draws the menu of an item that has
/// one, on the bar or in the `···`.
pub fn status_bar(
    ui: &mut Ui,
    bar: &StatusBar,
    menus: &mut dyn FnMut(&mut Ui, StatusMenu),
) -> Option<StatusClick> {
    let t = tokens::of(ui);
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0, t.p.panel);
    ui.painter()
        .hline(rect.x_range(), rect.top() + 0.5, t.hairline());
    let inner = rect.shrink2(vec2(space::LG, 0.0));
    let fold = Fold::ALL
        .into_iter()
        .find(|&fold| fits(ui, bar, inner, fold))
        .unwrap_or(Fold::ShortUpdate);
    let mut clicked = None;
    let mut left = cluster(ui, inner, Layout::left_to_right(Align::Center));
    leading(&mut left, bar, fold, menus, &mut clicked);
    let mut right = cluster(ui, inner, Layout::right_to_left(Align::Center));
    trailing(&mut right, bar, fold, menus, &mut clicked);
    clicked
}

/// Whether both rows at `fold`, measured in an invisible sizing pass, fit side by side.
fn fits(ui: &mut Ui, bar: &StatusBar, inner: Rect, fold: Fold) -> bool {
    let mut measure = |layout: Layout, draw: &mut dyn FnMut(&mut Ui)| {
        let mut probe = ui.new_child(
            UiBuilder::new()
                .max_rect(inner)
                .layout(layout)
                .sizing_pass()
                .invisible(),
        );
        probe.spacing_mut().item_spacing.x = space::XS;
        draw(&mut probe);
        probe.min_rect().width()
    };
    let left = measure(Layout::left_to_right(Align::Center), &mut |ui| {
        leading(ui, bar, fold, &mut |_, _| {}, &mut None)
    });
    let right = measure(Layout::right_to_left(Align::Center), &mut |ui| {
        trailing(ui, bar, fold, &mut |_, _| {}, &mut None)
    });
    left + right + space::LG <= inner.width()
}

/// Opens `item`'s menu under `response`; nothing in a sizing pass.
fn attach(
    ui: &Ui,
    response: &Response,
    item: StatusMenu,
    menus: &mut dyn FnMut(&mut Ui, StatusMenu),
) {
    if !ui.is_sizing_pass() {
        egui::Popup::menu(response).show(|ui| menus(ui, item));
    }
}

/// The counts, data age, Orca error, worktrees, whip mode and the `···` of what folded.
fn leading(
    ui: &mut Ui,
    bar: &StatusBar,
    fold: Fold,
    menus: &mut dyn FnMut(&mut Ui, StatusMenu),
    clicked: &mut Option<StatusClick>,
) {
    let t = tokens::of(ui);
    let placed = Placed::at(bar, fold);
    let compact = fold >= Fold::CompactCounts;
    let counts = ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        let count = |ui: &mut Ui, n: usize, word: &str| {
            let label = if compact {
                n.to_string()
            } else {
                format!("{n} {word}")
            };
            kit::text_line(ui, &label, ty::SMALL, t.p.text_secondary);
        };
        kit::live_dot(ui, Tone::Info);
        count(ui, bar.working, "working");
        ui.add_space(space::XS);
        kit::dot(ui, Tone::Neutral);
        count(ui, bar.idle, "idle");
    });
    ui.interact(counts.response.rect, ui.id().with("counts"), Sense::hover())
        .on_hover_text(&bar.counts_hover);
    ui.add_space(space::MD);
    if placed.updated
        && let Some((label, tone)) = &bar.updated
    {
        let (color, hover) = match tone {
            Tone::Neutral => (t.p.text_tertiary, "Refresh now"),
            tone => (
                t.tone_text(*tone),
                "Orca hasn't answered lately: the clan shown may be out of date. Refresh now",
            ),
        };
        if item(ui, None, label, color, true)
            .on_hover_text(hover)
            .clicked()
        {
            *clicked = Some(StatusClick::Refresh);
        }
    }
    if let Some((first, all)) = &bar.error {
        let label = if fold >= Fold::ShortError {
            "Orca error"
        } else {
            first
        };
        item(
            ui,
            Some(Tone::Danger),
            label,
            t.tone_text(Tone::Danger),
            false,
        )
        .on_hover_text(all);
    }
    if placed.worktrees
        && let Some(label) = &bar.worktrees
    {
        let response = item(ui, None, label, t.p.text_tertiary, true)
            .on_hover_text("Orca worktrees (linked, not main checkouts) and their disk usage");
        attach(ui, &response, StatusMenu::Worktrees, menus);
    }
    if placed.whip
        && item(ui, None, &whip_label(bar.whip), t.p.text_tertiary, true)
            .on_hover_text("Whip settings")
            .clicked()
    {
        *clicked = Some(StatusClick::Whip);
    }
    if placed.folded(bar) {
        let more = kit::icon_button(icons::DOTS)
            .small()
            .show(ui)
            .on_hover_text("More status");
        if !ui.is_sizing_pass()
            && let Some(pick) = egui::Popup::menu(&more)
                .show(|ui| overflow(ui, bar, &placed, menus))
                .and_then(|menu| menu.inner)
        {
            *clicked = Some(pick);
        }
    }
}

/// The updates, health, reviews and closes, laid out right to left: the far-right item first.
fn trailing(
    ui: &mut Ui,
    bar: &StatusBar,
    fold: Fold,
    menus: &mut dyn FnMut(&mut Ui, StatusMenu),
    clicked: &mut Option<StatusClick>,
) {
    let t = tokens::of(ui);
    let placed = Placed::at(bar, fold);
    if let Some(label) = &bar.update {
        let shown = if fold >= Fold::ShortUpdate {
            "Update"
        } else {
            label
        };
        let response = item(
            ui,
            Some(Tone::Warning),
            shown,
            t.tone_text(Tone::Warning),
            true,
        )
        .on_hover_text(format!(
            "{label}: merges on main that this build doesn't have"
        ));
        attach(ui, &response, StatusMenu::Update, menus);
    }
    if placed.healthy {
        let response = item(
            ui,
            bar.health.map(|(_, tone)| tone),
            &health_label(bar.health.map_or(0, |(n, _)| n)),
            t.p.text_tertiary,
            true,
        )
        .on_hover_text("Health checks");
        attach(ui, &response, StatusMenu::Health, menus);
    }
    if placed.review
        && let Some((ready, needs_look)) = bar.review
        && item(
            ui,
            Some(if needs_look > 0 {
                Tone::Warning
            } else {
                Tone::Info
            }),
            &review_label(ready, needs_look),
            t.p.text_tertiary,
            true,
        )
        .on_hover_text("Open Reviews")
        .clicked()
    {
        *clicked = Some(StatusClick::Reviews);
    }
    if placed.closed
        && let Some((n, failed)) = bar.closed
    {
        let color = if failed {
            t.tone_text(Tone::Warning)
        } else {
            t.p.text_tertiary
        };
        let response = item(ui, None, &closed_label(n), color, true).on_hover_text("Recent closes");
        attach(ui, &response, StatusMenu::Closed, menus);
    }
}

/// The folded items as menu entries; the ones with menus open them as submenus.
fn overflow(
    ui: &mut Ui,
    bar: &StatusBar,
    placed: &Placed,
    menus: &mut dyn FnMut(&mut Ui, StatusMenu),
) -> Option<StatusClick> {
    let mut picked = None;
    if !placed.updated
        && let Some((label, _)) = &bar.updated
        && ui.button(format!("{label} · Refresh")).clicked()
    {
        picked = Some(StatusClick::Refresh);
    }
    if !placed.worktrees
        && let Some(label) = &bar.worktrees
    {
        ui.menu_button(label.as_str(), |ui| menus(ui, StatusMenu::Worktrees));
    }
    if !placed.whip && ui.button(whip_label(bar.whip)).clicked() {
        picked = Some(StatusClick::Whip);
    }
    if !placed.review
        && let Some((ready, needs_look)) = bar.review
        && ui.button(review_label(ready, needs_look)).clicked()
    {
        picked = Some(StatusClick::Reviews);
    }
    if !placed.closed
        && let Some((n, _)) = bar.closed
    {
        ui.menu_button(closed_label(n), |ui| menus(ui, StatusMenu::Closed));
    }
    if !placed.healthy {
        ui.menu_button(health_label(0), |ui| menus(ui, StatusMenu::Health));
    }
    picked
}

fn whip_label(whip: WhipMode) -> String {
    format!("Whip: {}", whip.label())
}

fn closed_label(n: usize) -> String {
    format!("Closed ({n})")
}

/// An optional dot and a small label; clickable ones get the row hover fill.
fn item(ui: &mut Ui, dot: Option<Tone>, label: &str, color: Color32, clickable: bool) -> Response {
    let t = tokens::of(ui);
    let g = kit::galley(ui, label, ty::SMALL, color);
    let dot_w = if dot.is_some() { 6.0 + space::SM } else { 0.0 };
    let size = vec2(g.size().x + dot_w + 2.0 * space::SM, 20.0);
    let sense = if clickable {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter();
    if clickable && response.hovered() {
        painter.rect_filled(rect, radius::SM, t.p.hover);
    }
    let mut x = rect.left() + space::SM;
    if let Some(tone) = dot {
        painter.circle_filled(pos2(x + 3.0, rect.center().y), 3.0, t.tone(tone));
        x += dot_w;
    }
    painter.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, color);
    response
}

/// "Updated 5s ago", toned by how stale the data is; `None` before the first poll.
pub fn updated(freshness: Freshness, age_ms: Option<i64>) -> (String, Tone) {
    let ago = |ms: i64| format!("Updated {} ago", format_age(ms));
    match freshness {
        Freshness::Fresh => age_ms.map_or(("Waiting for Orca…".into(), Tone::Neutral), |ms| {
            (ago(ms), Tone::Neutral)
        }),
        Freshness::Stale { age_ms } => (ago(age_ms), Tone::Warning),
        Freshness::Failing {
            age_ms: Some(ms), ..
        } => (ago(ms), Tone::Danger),
        Freshness::Failing { age_ms: None, .. } => ("No data from Orca yet".into(), Tone::Danger),
    }
}

pub fn health_label(issues: usize) -> String {
    match issues {
        0 => "Healthy".into(),
        1 => "1 issue".into(),
        n => format!("{n} issues"),
    }
}

pub fn review_label(ready: usize, needs_look: usize) -> String {
    match needs_look {
        0 => format!("{ready} to review"),
        n => format!("{ready} to review · {n} need a look"),
    }
}

#[cfg(test)]
mod tests;
