//! The quiet status bar under the panes: clan counts and data age on the left, the
//! background chores (health, updates, reviews, closes) on the right. Drawn from plain data;
//! the app opens each item's menu from the response returned here.

use eframe::egui::{self, Align, Color32, Layout, Response, Sense, Ui, UiBuilder, pos2, vec2};

use crate::stale::Freshness;
use crate::ui::clan_view::format_age;
use crate::ui::kit;
use crate::ui::tokens::{self, Tone, radius, space, ty};

/// The bar's height in points.
pub const HEIGHT: f32 = 26.0;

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

/// What was clicked, and the items that open a menu, for the app to attach it to.
pub struct StatusBarResponse {
    pub clicked: Option<StatusClick>,
    pub worktrees: Option<Response>,
    pub health: Response,
    pub update: Option<Response>,
    pub closed: Option<Response>,
}

/// Draws the bar over the whole of `ui`'s rect.
pub fn status_bar(ui: &mut Ui, bar: &StatusBar) -> StatusBarResponse {
    let t = tokens::of(ui);
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0, t.p.panel);
    ui.painter()
        .hline(rect.x_range(), rect.top() + 0.5, t.hairline());
    let inner = rect.shrink2(vec2(space::LG, 0.0));
    let mut clicked = None;

    let mut left = row(ui, inner, Layout::left_to_right(Align::Center));
    let counts = left.scope(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        kit::live_dot(ui, Tone::Info);
        kit::text_line(
            ui,
            &format!("{} working", bar.working),
            ty::SMALL,
            t.p.text_secondary,
        );
        ui.add_space(space::XS);
        kit::dot(ui, Tone::Neutral);
        kit::text_line(
            ui,
            &format!("{} idle", bar.idle),
            ty::SMALL,
            t.p.text_secondary,
        );
    });
    left.interact(
        counts.response.rect,
        left.id().with("counts"),
        Sense::hover(),
    )
    .on_hover_text(&bar.counts_hover);
    left.add_space(space::MD);
    if let Some((label, tone)) = &bar.updated {
        let color = tone_text(&t, *tone);
        let hover = if *tone == Tone::Neutral {
            "Refresh now"
        } else {
            "Orca hasn't answered lately: the clan shown may be out of date. Refresh now"
        };
        if item(&mut left, None, label, color, true)
            .on_hover_text(hover)
            .clicked()
        {
            clicked = Some(StatusClick::Refresh);
        }
    }
    if let Some((first, all)) = &bar.error {
        item(
            &mut left,
            Some(Tone::Danger),
            first,
            t.tone_text(Tone::Danger),
            false,
        )
        .on_hover_text(all);
    }
    let worktrees = bar.worktrees.as_ref().map(|label| {
        item(&mut left, None, label, t.p.text_tertiary, true)
            .on_hover_text("Orca worktrees (linked, not main checkouts) and their disk usage")
    });
    if item(
        &mut left,
        None,
        &format!("Whip: {}", bar.whip.label()),
        t.p.text_tertiary,
        true,
    )
    .on_hover_text("Whip settings")
    .clicked()
    {
        clicked = Some(StatusClick::Whip);
    }

    // Right to left: the far-right item first.
    let mut right = row(ui, inner, Layout::right_to_left(Align::Center));
    let update = bar.update.as_ref().map(|label| {
        item(
            &mut right,
            Some(Tone::Warning),
            label,
            t.tone_text(Tone::Warning),
            true,
        )
        .on_hover_text("Merges on main that this build doesn't have")
    });
    let health = item(
        &mut right,
        bar.health.map(|(_, tone)| tone),
        &health_label(bar.health.map_or(0, |(n, _)| n)),
        t.p.text_tertiary,
        true,
    )
    .on_hover_text("Health checks");
    if let Some((ready, needs_look)) = bar.review
        && item(
            &mut right,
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
        clicked = Some(StatusClick::Reviews);
    }
    let closed = bar.closed.map(|(n, failed)| {
        let color = if failed {
            t.tone_text(Tone::Warning)
        } else {
            t.p.text_tertiary
        };
        item(&mut right, None, &format!("Closed ({n})"), color, true).on_hover_text("Recent closes")
    });
    StatusBarResponse {
        clicked,
        worktrees,
        health,
        update,
        closed,
    }
}

fn row(ui: &mut Ui, rect: egui::Rect, layout: Layout) -> Ui {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    child.spacing_mut().item_spacing.x = space::XS;
    child
}

fn tone_text(t: &tokens::Tokens, tone: Tone) -> Color32 {
    match tone {
        Tone::Neutral => t.p.text_tertiary,
        tone => t.tone_text(tone),
    }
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
