//! The main window's one-row top bar, drawn from plain data so tests and headless captures
//! draw the real thing without the app.

use std::sync::Arc;

use eframe::egui::{
    self, Align, Layout, Rect, Response, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};

use crate::attention::needs::{NeedsSummary, NeedsTarget};
use crate::quota::{Quotas, Severity, format_percent};
use crate::ui::chronicle::{self, AwayPill};
use crate::ui::kit::{self, Face, Kind};
use crate::ui::tokens::{self, Tone, Weight, height, radius, space, ty};
use crate::ui::{icons, needs_pill};

/// One provider's most constrained plan window, as a compact meter.
#[derive(Debug, Clone, PartialEq)]
pub struct Meter {
    pub name: String,
    pub percent: f64,
    pub severity: Severity,
    pub hover: String,
}

/// The notifications bell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bell {
    pub unread: usize,
    /// The loudest unread notification's tone.
    pub tone: Option<Tone>,
    pub quiet: bool,
    /// The notifications panel is in front.
    pub open: bool,
}

/// Hover texts that name the current key bindings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hints {
    pub back: String,
    pub forward: String,
    pub views: String,
    pub whip: String,
    pub settings: String,
    pub king: String,
}

/// What fills the main window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MainView {
    /// The panes.
    #[default]
    Hold,
    Files,
    Board,
}

/// Everything the bar shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TopBar {
    pub can_back: bool,
    pub can_forward: bool,
    pub view: MainView,
    pub meters: Vec<Meter>,
    pub bell: Bell,
    pub hints: Hints,
    /// What happened while the user was away, until dismissed.
    pub away: Option<AwayPill>,
}

/// What was clicked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopBarAction {
    Back,
    Forward,
    Hold,
    Files,
    Board,
    Search,
    /// An item picked from the needs-you pill or its popover.
    Needs(NeedsTarget),
    Broadcast,
    Whip,
    Notifications,
    Settings,
    King,
    OpenChronicle,
    DismissAway,
}

const SEARCH_WIDTH: f32 = 360.0;
/// The away pill's widest, and the narrowest it truncates to before it folds.
const AWAY_WIDTH: f32 = 240.0;
const AWAY_MIN_WIDTH: f32 = 100.0;
/// Narrower than this, the search field becomes an icon button.
const SEARCH_MIN_WIDTH: f32 = 160.0;
const SEARCH_PLACEHOLDER: &str = "Search dwarves, files and commands";
const SEARCH_HINT: &str = "Search dwarves, files and commands (⌘K or /)";

/// The bar's panel, above everything else in the window.
pub fn panel() -> egui::Panel {
    egui::Panel::top("top_bar")
        .exact_size(height::TOP_BAR)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::NONE)
}

/// How far the bar folds to fit its width; each step keeps the earlier ones. The needs pill,
/// Notifications and the King toggle never fold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fold {
    /// Everything; the search field shrinks to fit.
    Full,
    /// The search field may become an icon button; it stays a field wherever the gap allows.
    SearchIcon,
    /// The quota meters become one icon with a tooltip.
    QuotaIcon,
    /// The app name drops; the crown stays.
    NoTitle,
    /// Hold/Files/Board show icons only.
    ViewIcons,
    /// Broadcast, Whip and Settings move into a `···` menu, which the following join in turn.
    Overflow,
    HistoryInMenu,
    QuotaInMenu,
    /// The away pill becomes a `···` item, and the `···` shows a dot.
    AwayInMenu,
    ViewsInMenu,
    /// The King toggle shows only his crown.
    KingIcon,
    SearchInMenu,
}

impl Fold {
    const ALL: [Fold; 12] = [
        Fold::Full,
        Fold::SearchIcon,
        Fold::QuotaIcon,
        Fold::NoTitle,
        Fold::ViewIcons,
        Fold::Overflow,
        Fold::HistoryInMenu,
        Fold::QuotaInMenu,
        Fold::AwayInMenu,
        Fold::ViewsInMenu,
        Fold::KingIcon,
        Fold::SearchInMenu,
    ];

    /// Room the search needs between the clusters.
    fn search_width(self) -> f32 {
        if self < Fold::SearchIcon {
            SEARCH_MIN_WIDTH
        } else if self < Fold::SearchInMenu {
            height::MD
        } else {
            0.0
        }
    }
}

/// The needs pill, or (in a sizing pass) a stand-in of the same size: the real one keeps
/// state and must be drawn once a frame.
#[derive(Clone, Copy)]
enum Pill<'a> {
    Real(&'a NeedsSummary),
    Measure(&'a NeedsSummary),
}

/// Draws the bar over the whole of `ui`'s rect, with the needs-you pill for `needs`.
pub fn top_bar(ui: &mut Ui, bar: &TopBar, needs: &NeedsSummary) -> Option<TopBarAction> {
    let t = tokens::of(ui);
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0, t.p.panel);
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, t.hairline());
    let inner = rect.shrink2(vec2(space::XL, 0.0));
    let (fold, away_room) = Fold::ALL
        .into_iter()
        // Without an away pill this step lays out as the one before.
        .filter(|&fold| fold != Fold::AwayInMenu || bar.away.is_some())
        .find_map(|fold| away_room(ui, bar, needs, inner, fold).map(|room| (fold, room)))
        .unwrap_or((Fold::SearchInMenu, 0.0));
    let away_width = away_room.min(AWAY_WIDTH);
    let mut action = None;

    let mut left = cluster(ui, inner, Layout::left_to_right(Align::Center));
    let pill = leading(&mut left, bar, fold, away_width, &mut action);
    let mut right = cluster(ui, inner, Layout::right_to_left(Align::Center));
    let more = trailing(&mut right, bar, fold, Pill::Real(needs), &mut action);
    // Under the pill, or under the `···` that holds it.
    let anchor = pill
        .as_ref()
        .map(|p| (p, egui::RectAlign::BOTTOM_START))
        .or(more.as_ref().map(|m| (m, egui::RectAlign::BOTTOM_END)));
    if let (Some(away), Some((anchor, align))) = (&bar.away, anchor) {
        if pill.as_ref().is_some_and(Response::clicked) {
            egui::Popup::toggle_id(ui.ctx(), chronicle::away_popover_id());
        }
        if let Some(picked) = chronicle::away_popover(anchor, align, away) {
            action = Some(picked);
        }
    }

    if fold < Fold::SearchInMenu {
        let gap = Rect::from_x_y_ranges(
            left.min_rect().right() + space::LG..=right.min_rect().left() - space::LG,
            inner.y_range(),
        );
        if search(ui, gap, gap.width() < SEARCH_MIN_WIDTH) {
            action = Some(TopBarAction::Search);
        }
    }
    action
}

/// Whether both clusters at `fold`, measured in an invisible sizing pass, leave the search its
/// room: if so, the width the away pill may grow to from its narrowest.
fn away_room(
    ui: &mut Ui,
    bar: &TopBar,
    needs: &NeedsSummary,
    inner: Rect,
    fold: Fold,
) -> Option<f32> {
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
    let mut pill = 0.0;
    let left = measure(Layout::left_to_right(Align::Center), &mut |ui| {
        pill = leading(ui, bar, fold, AWAY_MIN_WIDTH, &mut None).map_or(0.0, |p| p.rect.width());
    });
    let right = measure(Layout::right_to_left(Align::Center), &mut |ui| {
        trailing(ui, bar, fold, Pill::Measure(needs), &mut None);
    });
    let slack = inner.width() - (left + right + fold.search_width() + 2.0 * space::LG);
    (slack >= 0.0).then_some(pill + slack)
}

/// A row of the bar's items over `rect`, as both bars lay them out.
pub(crate) fn cluster(ui: &mut Ui, rect: Rect, layout: Layout) -> Ui {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    child.spacing_mut().item_spacing.x = space::XS;
    child
}

/// The crown and app name, back and forward, the Hold/Files/Board switch and the away pill, which it
/// returns.
fn leading(
    ui: &mut Ui,
    bar: &TopBar,
    fold: Fold,
    away_width: f32,
    action: &mut Option<TopBarAction>,
) -> Option<Response> {
    let t = tokens::of(ui);
    ui.spacing_mut().item_spacing.x = space::SM;
    kit::avatar(ui, Face::Icon(icons::CROWN), Tone::Warning, 26.0);
    if fold < Fold::NoTitle {
        kit::text_line(
            ui,
            crate::APP_NAME,
            ty::LABEL.weight(Weight::Semibold),
            t.p.text,
        );
    }
    ui.spacing_mut().item_spacing.x = space::XXS;
    if fold < Fold::HistoryInMenu {
        ui.add_space(space::MD);
        for (glyph, enabled, hint, clicked) in [
            (
                icons::ARROW_LEFT,
                bar.can_back,
                &bar.hints.back,
                TopBarAction::Back,
            ),
            (
                icons::ARROW_RIGHT,
                bar.can_forward,
                &bar.hints.forward,
                TopBarAction::Forward,
            ),
        ] {
            if ui
                .add_enabled(enabled, kit::icon_button(glyph).small())
                .on_hover_text(hint)
                .on_disabled_hover_text(hint)
                .clicked()
            {
                *action = Some(clicked);
            }
        }
    }
    if fold < Fold::ViewsInMenu {
        ui.add_space(space::MD);
        let hold = icons::HARD_HAT.to_string();
        let files = icons::FILE_TEXT.to_string();
        let board = icons::KANBAN.to_string();
        let items = if fold < Fold::ViewIcons {
            ["Hold", "Files", "Board"]
        } else {
            [hold.as_str(), files.as_str(), board.as_str()]
        };
        let views = ui.scope(|ui| kit::segmented(ui, &items, bar.view as usize));
        // `segmented` returns no response; a hover-only one over it carries the hint.
        ui.interact(views.response.rect, ui.id().with("views"), Sense::hover())
            .on_hover_text(&bar.hints.views);
        match views.inner {
            Some(0) if bar.view != MainView::Hold => *action = Some(TopBarAction::Hold),
            Some(1) if bar.view != MainView::Files => *action = Some(TopBarAction::Files),
            Some(2) if bar.view != MainView::Board => *action = Some(TopBarAction::Board),
            _ => {}
        }
    }
    let away = bar.away.as_ref().filter(|_| fold < Fold::AwayInMenu)?;
    ui.add_space(space::MD);
    Some(chronicle::away_pill(ui, away, away_width))
}

/// The needs-you slot, quota meters, icon buttons and the King toggle. Laid out right to left
/// in one pass, so items are added in reverse reading order and each is drawn once a frame.
/// Returns the `···` button when there is one.
fn trailing(
    ui: &mut Ui,
    bar: &TopBar,
    fold: Fold,
    pill: Pill,
    action: &mut Option<TopBarAction>,
) -> Option<Response> {
    let mut set = |clicked: bool, a: TopBarAction| {
        if clicked {
            *action = Some(a);
        }
    };
    let king = if fold < Fold::KingIcon {
        kit::button(Kind::Secondary, "King")
    } else {
        kit::button(Kind::Secondary, "")
    };
    let king = king
        .icon(icons::CROWN)
        .small()
        .show(ui)
        .on_hover_text(&bar.hints.king);
    set(king.clicked(), TopBarAction::King);
    ui.add_space(space::XS);
    let more = if fold < Fold::Overflow {
        let gear = kit::icon_button(icons::GEAR)
            .show(ui)
            .on_hover_text(&bar.hints.settings);
        set(gear.clicked(), TopBarAction::Settings);
        None
    } else {
        let dots = kit::icon_button(icons::DOTS).show(ui).on_hover_text("More");
        if fold >= Fold::AwayInMenu && bar.away.is_some() {
            kit::badge_on(ui, dots.rect, Tone::Accent, None);
        }
        if !ui.is_sizing_pass()
            && let Some(picked) = egui::Popup::menu(&dots)
                .show(|ui| overflow(ui, bar, fold))
                .and_then(|menu| menu.inner)
        {
            set(true, picked);
        }
        Some(dots)
    };
    let bell = bell(ui, &bar.bell);
    set(bell.clicked(), TopBarAction::Notifications);
    if fold < Fold::Overflow {
        let whip = kit::icon_button(icons::LIGHTNING)
            .show(ui)
            .on_hover_text(&bar.hints.whip);
        set(whip.clicked(), TopBarAction::Whip);
        let broadcast = kit::icon_button(icons::MEGAPHONE)
            .show(ui)
            .on_hover_text("Broadcast to coordinators");
        set(broadcast.clicked(), TopBarAction::Broadcast);
    }
    if fold < Fold::QuotaIcon {
        for m in bar.meters.iter().rev() {
            ui.add_space(space::MD);
            meter(ui, m, MeterText::new(ui, m));
        }
    } else if fold < Fold::QuotaInMenu && !bar.meters.is_empty() {
        ui.add_space(space::XS);
        quota_icon(ui, &bar.meters);
    }
    ui.add_space(space::LG);
    match pill {
        // A real allocation, never moving: the approve panel anchors under it.
        Pill::Real(needs) => {
            if let Some(target) = needs_pill::needs_pill(ui, needs) {
                *action = Some(TopBarAction::Needs(target));
            }
        }
        Pill::Measure(needs) => {
            kit::needs_pill(ui, needs.items.len(), needs.urgent);
        }
    }
    more
}

/// What folded into the `···` menu, most used first.
fn overflow(ui: &mut Ui, bar: &TopBar, fold: Fold) -> Option<TopBarAction> {
    let mut picked = None;
    let mut item = |ui: &mut Ui, enabled: bool, label: &str, action: TopBarAction| {
        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
            picked = Some(action);
        }
    };
    if fold >= Fold::AwayInMenu && bar.away.is_some() && ui.button("While you were away…").clicked()
    {
        // Takes over from this menu as the open popup.
        egui::Popup::open_id(ui.ctx(), chronicle::away_popover_id());
    }
    if fold >= Fold::SearchInMenu {
        item(ui, true, "Search…", TopBarAction::Search);
    }
    if fold >= Fold::ViewsInMenu {
        for (view, label, action) in [
            (MainView::Hold, "Show Hold", TopBarAction::Hold),
            (MainView::Files, "Show Files", TopBarAction::Files),
            (MainView::Board, "Show Board", TopBarAction::Board),
        ] {
            item(ui, bar.view != view, label, action);
        }
    }
    if fold >= Fold::HistoryInMenu {
        item(ui, bar.can_back, "Back", TopBarAction::Back);
        item(ui, bar.can_forward, "Forward", TopBarAction::Forward);
    }
    item(
        ui,
        true,
        "Broadcast to coordinators",
        TopBarAction::Broadcast,
    );
    item(ui, true, "Whip settings", TopBarAction::Whip);
    item(ui, true, "Settings", TopBarAction::Settings);
    if fold >= Fold::QuotaInMenu && !bar.meters.is_empty() {
        ui.separator();
        for m in &bar.meters {
            ui.label(format!("{} {}", m.name, format_percent(m.percent)))
                .on_hover_text(&m.hover);
        }
    }
    picked
}

/// The meters folded into one icon: a dot in the worst tone, every meter in the tooltip.
fn quota_icon(ui: &mut Ui, meters: &[Meter]) {
    let t = tokens::of(ui);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(height::MD), Sense::hover());
    kit::paint_icon(
        ui.painter(),
        rect.center(),
        icons::HOURGLASS_HIGH,
        16.0,
        t.p.text_secondary,
    );
    match meters.iter().map(|m| m.severity).max() {
        Some(Severity::Warn) => kit::badge_on(ui, rect, Tone::Warning, None),
        Some(Severity::Critical) => kit::badge_on(ui, rect, Tone::Danger, None),
        _ => {}
    }
    let summary: Vec<_> = meters
        .iter()
        .map(|m| format!("{} {}\n{}", m.name, format_percent(m.percent), m.hover))
        .collect();
    response.on_hover_text(summary.join("\n\n"));
}

fn bell(ui: &mut Ui, bell: &Bell) -> Response {
    let glyph = if bell.quiet {
        icons::BELL_SLASH
    } else {
        icons::BELL_SIMPLE
    };
    let response = kit::icon_button(glyph).show(ui);
    if bell.unread > 0 {
        let n = bell.unread.to_string();
        kit::badge_on(ui, response.rect, bell.tone.unwrap_or(Tone::Info), Some(&n));
    }
    response.on_hover_text(match (bell.unread, bell.open) {
        (0, true) => "Notifications: hide the panel".to_owned(),
        (0, false) => "Notifications: show the panel".to_owned(),
        (n, _) => format!("{n} unread notifications"),
    })
}

const METER_BAR: f32 = 32.0;

/// A meter's laid-out name and percentage, measured before it is placed.
struct MeterText {
    name: Arc<egui::Galley>,
    percent: Arc<egui::Galley>,
    tone: Tone,
}

impl MeterText {
    fn new(ui: &Ui, m: &Meter) -> Self {
        let t = tokens::of(ui);
        let tone = match m.severity {
            Severity::Normal => Tone::Accent,
            Severity::Warn => Tone::Warning,
            Severity::Critical => Tone::Danger,
        };
        let font = ty::SMALL.weight(Weight::Medium);
        let percent_color = if m.severity == Severity::Normal {
            t.p.text_tertiary
        } else {
            t.tone_text(tone)
        };
        MeterText {
            name: kit::galley(ui, &m.name, font, t.p.text),
            percent: kit::galley(ui, &format_percent(m.percent), font, percent_color),
            tone,
        }
    }

    fn width(&self) -> f32 {
        self.name.size().x + space::SM + METER_BAR + space::SM + self.percent.size().x
    }
}

fn meter(ui: &mut Ui, m: &Meter, text: MeterText) -> Response {
    let t = tokens::of(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(text.width(), 20.0), Sense::hover());
    let painter = ui.painter();
    let cy = rect.center().y;
    let track = Rect::from_min_size(
        pos2(rect.left() + text.name.size().x + space::SM, cy - 2.0),
        vec2(METER_BAR, 4.0),
    );
    let name_y = cy - text.name.size().y / 2.0;
    painter.galley(pos2(rect.left(), name_y), text.name, t.p.text);
    painter.rect_filled(track, 2, t.p.active);
    let filled = track.width() * (m.percent as f32 / 100.0).clamp(0.0, 1.0);
    painter.rect_filled(
        Rect::from_min_size(track.min, vec2(filled, track.height())),
        2,
        t.tone(text.tone),
    );
    let percent_y = cy - text.percent.size().y / 2.0;
    painter.galley(
        pos2(track.right() + space::SM, percent_y),
        text.percent,
        t.p.text,
    );
    response.on_hover_text(&m.hover)
}

/// The field that opens the command palette, centred on the bar when the gap allows, or its
/// icon button. True when clicked.
fn search(ui: &mut Ui, gap: Rect, icon: bool) -> bool {
    let w = if icon {
        height::MD
    } else {
        SEARCH_WIDTH.min(gap.width())
    };
    let center = ui.max_rect().center().x;
    let left = (center - w / 2.0).clamp(gap.left(), (gap.right() - w).max(gap.left()));
    if icon {
        let rect = Rect::from_min_size(
            pos2(left, gap.center().y - height::MD / 2.0),
            Vec2::splat(height::MD),
        );
        return ui
            .put(rect, kit::icon_button(icons::SEARCH))
            .on_hover_text(SEARCH_HINT)
            .clicked();
    }
    let t = tokens::of(ui);
    let rect = Rect::from_min_size(pos2(left, gap.center().y - 15.0), vec2(w, 30.0));
    let response = ui
        .interact(rect, ui.id().with("search_field"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(SEARCH_HINT);
    let painter = ui.painter();
    painter.rect(
        rect,
        radius::MD,
        if t.dark { t.p.raised } else { t.p.sunken },
        Stroke::new(
            1.0,
            if response.hovered() {
                t.p.border
            } else {
                t.p.border_subtle
            },
        ),
        StrokeKind::Inside,
    );
    let icon = pos2(rect.left() + 18.0, rect.center().y);
    kit::paint_icon(painter, icon, icons::SEARCH, 15.0, t.p.text_tertiary);
    let mut kbd = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(vec2(6.0, 0.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    let kbd_left = kit::kbd(&mut kbd, "⌘K").rect.left();
    let text_left = icon.x + 7.5 + space::MD;
    let mut job = kit::job(
        ui.ctx(),
        SEARCH_PLACEHOLDER,
        ty::UI,
        t.p.text_tertiary,
        kbd_left - space::MD - text_left,
    );
    job.wrap.max_rows = 1;
    let placeholder = ui.painter().layout_job(job);
    ui.painter().galley(
        pos2(text_left, rect.center().y - placeholder.size().y / 2.0),
        placeholder,
        t.p.text_tertiary,
    );
    response.clicked()
}

/// One meter per provider that reported a window, Claude and Codex first.
pub fn meters(quotas: &Quotas, now_ms: i64) -> Vec<Meter> {
    quotas
        .providers
        .iter()
        .filter_map(|provider| {
            let window = provider.most_constrained()?;
            let mut hover = provider.hover(now_ms);
            if crate::quota::is_stale(window, now_ms) {
                hover.push_str("\nAwaiting refresh after the reset");
            }
            if let Some(error) = &quotas.error {
                hover.push_str(&format!("\nLast refresh failed: {error}"));
            }
            Some(Meter {
                name: provider.name(),
                percent: window.used_percent,
                severity: Severity::from_percent(window.used_percent),
                hover,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
