//! The sections' shared layout: cards of setting rows (label and help on the left, the control
//! right-aligned, inset hairlines between rows), toggles, notes, callouts and the quiet status
//! line under a section's header.

use eframe::egui::{
    self, Align, Id, InnerResponse, Layout, Margin, Rect, Response, Sense, Ui, UiBuilder, Vec2,
    pos2, vec2,
};

use crate::ui::icons;
use crate::ui::kit;
use crate::ui::tokens::{self, Tone, Weight, height, space, ty};

/// Width of a numeric field.
const FIELD_WIDTH: f32 = 96.0;
/// What a row's title keeps beside the widest control.
const MIN_TEXT_WIDTH: f32 = 120.0;

/// A card of rows. `key` gives the rows a stable id, so widget state such as text focus
/// survives rows appearing above the card.
pub fn card<R>(ui: &mut Ui, key: &str, body: impl FnOnce(&mut Ui) -> R) -> R {
    kit::card_frame(ui.ctx())
        .inner_margin(Margin::symmetric(16, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.scope_builder(UiBuilder::new().id(Id::new(("settings_card", key))), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                body(ui)
            })
            .inner
        })
        .inner
}

/// Whether nothing was laid out in `ui` yet: the first row of a card has no hairline above.
fn first_in(ui: &Ui) -> bool {
    ui.cursor().top() <= ui.max_rect().top() + 0.5
}

fn divider(ui: &Ui) {
    if !first_in(ui) {
        let t = tokens::of(ui);
        ui.painter().hline(
            ui.max_rect().x_range(),
            ui.cursor().top() + 0.5,
            t.hairline(),
        );
    }
}

/// A setting: `title` and optional `help` on the left, `control` right-aligned. The response
/// covers the whole row, for hover texts.
pub fn row<R>(
    ui: &mut Ui,
    title: &str,
    help: Option<&str>,
    control: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    row_sensing(ui, title, help, Sense::hover(), control)
}

/// The size of the trailing content `id` drew last pass.
fn remembered(ui: &Ui, id: Id) -> Option<Vec2> {
    ui.data(|d| d.get_temp(id))
}

/// Keeps `size` for the next pass; a new or changed size redoes this pass before it shows, as
/// egui's `Grid` does for its columns. Controls draw once, so their state and ids stay simple.
fn remember(ui: &Ui, id: Id, size: Vec2, known: Option<Vec2>) {
    if known.is_none_or(|k| (k - size).length() > 0.5) {
        ui.data_mut(|d| d.insert_temp(id, size));
        ui.ctx().request_discard("settings control measured");
    }
}

/// Lays `trailing` out left to right, ending at `right`, centred on `center_y` (or from `top`
/// when given). Without a remembered size it gets the room from `left`.
fn place_trailing<R>(
    ui: &mut Ui,
    id: Id,
    known: Option<Vec2>,
    left: f32,
    right: f32,
    y: (f32, Option<f32>),
    trailing: impl FnOnce(&mut Ui) -> R,
) -> R {
    let size = known.unwrap_or(vec2(right - left, height::LG));
    let (center_y, top) = y;
    let min = pos2(right - size.x, top.unwrap_or(center_y - size.y / 2.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(min, size))
            .layout(Layout::left_to_right(Align::Center)),
    );
    let inner = trailing(&mut child);
    remember(ui, id, child.min_rect().size(), known);
    inner
}

fn row_sensing<R>(
    ui: &mut Ui,
    title: &str,
    help: Option<&str>,
    sense: Sense,
    control: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    let t = tokens::of(ui);
    let width = ui.available_width();
    let id = ui.next_auto_id().with("settings_row");
    let known = remembered(ui, id);
    // The help wraps beside the control, and the row fits the taller of the two.
    let control_size = known.unwrap_or(vec2(width / 2.0, height::LG));
    let wrap = (width - control_size.x - space::XXXL).max(MIN_TEXT_WIDTH);
    let title_g = ui
        .painter()
        .layout_job(kit::job(ui.ctx(), title, ty::LABEL, t.p.text, wrap));
    let help_g = help.map(|h| {
        ui.painter()
            .layout_job(kit::job(ui.ctx(), h, ty::SMALL, t.p.text_tertiary, wrap))
    });
    let text_h = title_g.size().y + help_g.as_ref().map_or(0.0, |g| 2.0 + g.size().y);
    let min_h: f32 = if help.is_some() { 60.0 } else { 48.0 };
    let h = min_h
        .max(text_h + space::XXXL)
        .max(control_size.y + space::XXL);
    divider(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(width, h), sense);
    // A tall control (stacked fields) reads from the top; a single line centres.
    let tall = control_size.y > height::LG + space::MD;
    let text_top = if tall {
        rect.top() + 14.0
    } else {
        rect.center().y - text_h / 2.0
    };
    let title_h = title_g.size().y;
    let painter = ui.painter();
    painter.galley(pos2(rect.left(), text_top), title_g, t.p.text);
    if let Some(g) = help_g {
        painter.galley(
            pos2(rect.left(), text_top + title_h + 2.0),
            g,
            t.p.text_tertiary,
        );
    }
    let top = tall.then_some(rect.top() + space::LG - 2.0);
    let inner = place_trailing(
        ui,
        id,
        known,
        rect.left() + MIN_TEXT_WIDTH,
        rect.right(),
        (rect.center().y, top),
        control,
    );
    InnerResponse { inner, response }
}

/// A switch row: clicking anywhere on it flips `on`; the response is `changed()` then.
pub fn toggle_row(ui: &mut Ui, title: &str, help: Option<&str>, on: &mut bool) -> Response {
    let state = *on;
    let InnerResponse {
        inner: knob,
        mut response,
    } = row_sensing(ui, title, help, Sense::click(), |ui| kit::toggle(ui, state));
    if response.clicked() || knob.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
}

/// A full-width card row for content that isn't a label and a control.
pub fn block<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    divider(ui);
    ui.add_space(space::LG);
    let inner = ui
        .scope(|ui| {
            ui.spacing_mut().item_spacing.y = space::SM;
            body(ui)
        })
        .inner;
    ui.add_space(space::LG);
    inner
}

/// A caption above the next card.
pub fn group(ui: &mut Ui, caption: &str) {
    ui.add_space(space::XXL);
    kit::section_header(ui, caption, None, |_| {});
    ui.add_space(space::XS);
}

/// Explanatory text under a card.
pub fn note(ui: &mut Ui, text: &str) {
    let t = tokens::of(ui);
    ui.add_space(space::SM);
    kit::text(ui, text, ty::SMALL, t.p.text_tertiary);
}

/// A warning or error in a tinted box.
pub fn callout(ui: &mut Ui, tone: Tone, text: &str) {
    let t = tokens::of(ui);
    ui.add_space(space::SM);
    let glyph = match tone {
        Tone::Danger => icons::WARNING_CIRCLE,
        Tone::Warning => icons::WARNING,
        _ => icons::INFO,
    };
    kit::callout(ui, tone, glyph, |ui| {
        kit::text(ui, text, ty::UI, t.p.text);
    });
}

/// The quiet live-status line under a section's header: a dot, a lead in medium weight, the
/// rest dimmer, and actions right-aligned.
pub fn status_line(
    ui: &mut Ui,
    dot: Option<Tone>,
    lead: &str,
    rest: &str,
    trailing: impl FnOnce(&mut Ui),
) {
    let t = tokens::of(ui);
    let id = ui.next_auto_id().with("settings_status");
    let known = remembered(ui, id);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height::MD), Sense::hover());
    let trailing_w = known.map_or(0.0, |k| k.x + space::LG);
    let mut left = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                rect.min,
                pos2(rect.right() - trailing_w, rect.bottom()),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    left.spacing_mut().item_spacing.x = space::SM;
    if let Some(tone) = dot {
        kit::live_dot(&mut left, tone);
    }
    if !lead.is_empty() {
        kit::text_line(
            &mut left,
            lead,
            ty::SMALL.weight(Weight::Medium),
            t.p.text_secondary,
        );
    }
    if !rest.is_empty() {
        kit::text_line(&mut left, rest, ty::SMALL, t.p.text_tertiary);
    }
    place_trailing(
        ui,
        id,
        known,
        rect.center().x,
        rect.right(),
        (rect.center().y, None),
        trailing,
    );
}

/// A read-only value in a row's control slot, at its natural width.
pub fn value(ui: &mut Ui, text: &str) -> Response {
    let t = tokens::of(ui);
    let job = kit::job(ui.ctx(), text, ty::UI, t.p.text_secondary, f32::INFINITY);
    ui.add(egui::Label::new(job).extend())
}

/// A number in a fixed-width box with its unit as `suffix`.
pub fn unit_field<N: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    suffix: &str,
) -> Response {
    ui.add_sized(
        [FIELD_WIDTH, height::LG],
        egui::DragValue::new(value).range(range).suffix(suffix),
    )
}

/// `kit::segmented` over `items`, setting `value` to the clicked one; returns whether it changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, items: &[(T, &str)]) -> bool {
    let labels: Vec<&str> = items.iter().map(|(_, label)| *label).collect();
    let selected = items.iter().position(|(v, _)| v == value).unwrap_or(0);
    match kit::segmented(ui, &labels, selected) {
        Some(i) if items[i].0 != *value => {
            *value = items[i].0;
            true
        }
        _ => false,
    }
}

/// A small secondary button with an icon.
pub fn action(ui: &mut Ui, glyph: Option<char>, label: &str) -> Response {
    let mut button = kit::button(kit::Kind::Secondary, label).small();
    if let Some(g) = glyph {
        button = button.icon(g);
    }
    button.show(ui)
}
