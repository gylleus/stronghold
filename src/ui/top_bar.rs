//! The main window's one-row top bar, drawn from plain data so tests and headless captures
//! draw the real thing without the app.

use std::sync::Arc;

use eframe::egui::{
    self, Align, Layout, Rect, Response, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2,
};

use crate::attention::needs::{NeedsSummary, NeedsTarget};
use crate::quota::{Quotas, Severity, format_percent};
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

/// Everything the bar shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TopBar {
    pub can_back: bool,
    pub can_forward: bool,
    /// The Files view fills the window instead of the panes.
    pub files: bool,
    pub meters: Vec<Meter>,
    pub bell: Bell,
    pub hints: Hints,
}

/// What was clicked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopBarAction {
    Back,
    Forward,
    Hold,
    Files,
    Search,
    /// An item picked from the needs-you pill or its popover.
    Needs(NeedsTarget),
    Broadcast,
    Whip,
    Notifications,
    Settings,
    King,
}

const SEARCH_WIDTH: f32 = 360.0;
/// Narrower than this, the search field becomes an icon button.
const SEARCH_MIN_WIDTH: f32 = 160.0;
/// The needs-you pill's width before it was first drawn, for whether the meters fit.
const NEEDS_ROOM: f32 = 170.0;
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

/// Draws the bar over the whole of `ui`'s rect, with the needs-you pill for `needs`.
pub fn top_bar(ui: &mut Ui, bar: &TopBar, needs: &NeedsSummary) -> Option<TopBarAction> {
    let t = tokens::of(ui);
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0, t.p.panel);
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, t.hairline());
    let inner = rect.shrink2(vec2(space::XL, 0.0));
    let mut action = None;

    let mut left = cluster(ui, inner, Layout::left_to_right(Align::Center));
    leading(&mut left, bar, &mut action);
    let mut right = cluster(ui, inner, Layout::right_to_left(Align::Center));
    trailing(&mut right, bar, needs, left.min_rect().right(), &mut action);

    let gap = Rect::from_x_y_ranges(
        left.min_rect().right() + space::LG..=right.min_rect().left() - space::LG,
        inner.y_range(),
    );
    if search(ui, gap) {
        action = Some(TopBarAction::Search);
    }
    action
}

/// A row of the bar's items over `rect`, as both bars lay them out.
pub(crate) fn cluster(ui: &mut Ui, rect: Rect, layout: Layout) -> Ui {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    child.spacing_mut().item_spacing.x = space::XS;
    child
}

/// The app's name, back and forward, and the Hold/Files switch.
fn leading(ui: &mut Ui, bar: &TopBar, action: &mut Option<TopBarAction>) {
    let t = tokens::of(ui);
    ui.spacing_mut().item_spacing.x = space::SM;
    kit::avatar(ui, Face::Icon(icons::CROWN), Tone::Warning, 26.0);
    kit::text_line(
        ui,
        crate::APP_NAME,
        ty::LABEL.weight(Weight::Semibold),
        t.p.text,
    );
    ui.add_space(space::MD);
    ui.spacing_mut().item_spacing.x = space::XXS;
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
    ui.add_space(space::MD);
    let views = ui.scope(|ui| kit::segmented(ui, &["Hold", "Files"], usize::from(bar.files)));
    // `segmented` returns no response; a hover-only one over it carries the hint.
    ui.interact(views.response.rect, ui.id().with("views"), Sense::hover())
        .on_hover_text(&bar.hints.views);
    match views.inner {
        Some(0) if bar.files => *action = Some(TopBarAction::Hold),
        Some(1) if !bar.files => *action = Some(TopBarAction::Files),
        _ => {}
    }
}

/// The needs-you slot, quota meters, icon buttons and the King toggle. Laid out right to left
/// in one pass, so items are added in reverse reading order and each is drawn once a frame.
/// The meters give way when the bar is too narrow for them beside the search field.
fn trailing(
    ui: &mut Ui,
    bar: &TopBar,
    needs: &NeedsSummary,
    left_end: f32,
    action: &mut Option<TopBarAction>,
) {
    let mut set = |clicked: bool, a: TopBarAction| {
        if clicked {
            *action = Some(a);
        }
    };
    let king = kit::button(Kind::Secondary, "King")
        .icon(icons::CROWN)
        .small()
        .show(ui)
        .on_hover_text(&bar.hints.king);
    set(king.clicked(), TopBarAction::King);
    ui.add_space(space::XS);
    let gear = kit::icon_button(icons::GEAR)
        .show(ui)
        .on_hover_text(&bar.hints.settings);
    set(gear.clicked(), TopBarAction::Settings);
    let bell = bell(ui, &bar.bell);
    set(bell.clicked(), TopBarAction::Notifications);
    let whip = kit::icon_button(icons::LIGHTNING)
        .show(ui)
        .on_hover_text(&bar.hints.whip);
    set(whip.clicked(), TopBarAction::Whip);
    let broadcast = kit::icon_button(icons::MEGAPHONE)
        .show(ui)
        .on_hover_text("Broadcast to coordinators");
    set(broadcast.clicked(), TopBarAction::Broadcast);
    let meters: Vec<_> = bar
        .meters
        .iter()
        .map(|m| (m, MeterText::new(ui, m)))
        .collect();
    let meters_w: f32 = meters
        .iter()
        .map(|(_, text)| text.width() + space::MD + space::XS)
        .sum();
    let pill = needs_pill::anchor(ui.ctx()).map_or(NEEDS_ROOM, |r| r.width());
    let room = ui.min_rect().left() - left_end - space::LG - pill - SEARCH_MIN_WIDTH;
    if meters_w <= room {
        for (m, text) in meters.into_iter().rev() {
            ui.add_space(space::MD);
            meter(ui, m, text);
        }
    }
    ui.add_space(space::LG);
    // A real allocation, never moving: the approve panel anchors under it.
    if let Some(target) = needs_pill::needs_pill(ui, needs) {
        *action = Some(TopBarAction::Needs(target));
    }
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

/// The field that opens the command palette, centred on the bar when the gap allows; an icon
/// button when the gap is too narrow. True when clicked.
fn search(ui: &mut Ui, gap: Rect) -> bool {
    let w = SEARCH_WIDTH.min(gap.width());
    if w < SEARCH_MIN_WIDTH {
        if gap.width() < height::MD {
            return false;
        }
        let rect = Rect::from_center_size(
            pos2(gap.right() - height::MD / 2.0, gap.center().y),
            vec2(height::MD, height::MD),
        );
        return ui
            .put(rect, kit::icon_button(icons::SEARCH))
            .on_hover_text(SEARCH_HINT)
            .clicked();
    }
    let t = tokens::of(ui);
    let center = ui.max_rect().center().x;
    let left = (center - w / 2.0).clamp(gap.left(), gap.right() - w);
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
