//! A dwarf's pane: identity header, status line, Chat/Screen tabs, transcript, and the prompt
//! card asking Karl a question.

use super::super::kit::{self, Face, Kind, Span, icon};
use super::super::tokens::{Tokens, Tone, Weight, mix, radius, space, ty};
use super::State;
use super::common::{self, Tool};
use eframe::egui::{Align, CornerRadius, Layout, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

pub fn draw(ui: &mut Ui, t: &Tokens, _: &mut State) {
    let rect = super::screen(ui, t.p.panel);
    let (head, rest) = common::split_top(rect, 60.0);
    common::header(
        ui,
        t,
        head,
        |ui| {
            kit::avatar(ui, t, Face::Initials("DC"), Tone::Info, 32.0);
            common::title_block(
                ui,
                t,
                "Dvalin Copperkey",
                Some("demo-app  ·  gylleus/tax-rounding"),
            );
        },
        |ui| {
            kit::icon_button(icon::X).show(ui, t);
            kit::icon_button(icon::DOTS).show(ui, t);
            kit::button(Kind::Secondary, "Open in Orca")
                .icon(icon::OPEN_OUT)
                .small()
                .show(ui, t);
            kit::pill(ui, t, Tone::Warning, true, "needs input");
        },
    );
    let (status, rest) = common::split_top(rest, 64.0);
    status_line(ui, t, status.shrink2(vec2(space::XL, 8.0)));
    let (tabs, rest) = common::split_top(rest, 36.0);
    let mut tb = common::area(
        ui,
        tabs.shrink2(vec2(space::XL, 0.0)),
        Layout::left_to_right(Align::Max),
    );
    kit::tabs(&mut tb, t, &[("Chat", None), ("Screen", None)], 0);
    common::hline(ui, t, tabs, tabs.bottom());

    let (body, foot) = common::split_bottom(rest, 92.0);
    let (log, card) = common::split_bottom(body, 314.0);
    let mut b = common::area(
        ui,
        log.shrink2(vec2(20.0, 0.0)),
        Layout::top_down(Align::Min),
    );
    b.set_clip_rect(log);
    b.spacing_mut().item_spacing.y = space::LG;
    b.add_space(space::XL);
    transcript(&mut b, t);
    prompt_card(ui, t, card.shrink2(vec2(16.0, 6.0)));
    reply(ui, t, foot.shrink2(vec2(16.0, 0.0)));
}

fn status_line(ui: &mut Ui, t: &Tokens, rect: Rect) {
    ui.painter()
        .rect_filled(rect, CornerRadius::same(radius::MD), t.p.hover);
    let mut a = common::area(
        ui,
        rect.shrink2(vec2(12.0, 6.0)),
        Layout::top_down(Align::Min),
    );
    a.spacing_mut().item_spacing.y = 2.0;
    a.spacing_mut().interact_size.y = 16.0;
    a.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        kit::icon_text(ui, icon::SPARKLE, 13.0, t.p.accent_text);
        kit::text_line(
            ui,
            "Status",
            ty::SMALL.weight(Weight::Semibold),
            t.p.text_secondary,
        );
        kit::text_line(ui, "· updated 2 min ago", ty::SMALL, t.p.text_tertiary);
    });
    kit::text_line(
        &mut a,
        "Waiting for your answer on the sample color. Next: update the tax module.",
        ty::UI,
        t.p.text,
    );
}

fn transcript(ui: &mut Ui, t: &Tokens) {
    common::user_bubble(ui, t, "Pick the rounding rule and update the tax module.");
    common::speaker(
        ui,
        t,
        Face::Initials("DC"),
        Tone::Info,
        "Dvalin Copperkey",
        "16:05",
    );
    common::indented(ui, |ui| {
        common::tool_row(
            ui,
            t,
            &Tool {
                glyph: icon::FILE_TEXT,
                name: "Read",
                summary: "src/tax/rounding.rs",
                ok: true,
                expanded: None,
            },
        );
        kit::rich(
            ui,
            t,
            ty::BODY,
            &[Span::T(
                "I have a question before continuing. The full prompt is below.",
            )],
        );
    });
}

fn prompt_card(ui: &mut Ui, t: &Tokens, rect: Rect) {
    let painter = ui.painter();
    painter.add(
        t.popover_shadow()
            .as_shape(rect, CornerRadius::same(radius::LG)),
    );
    painter.rect(
        rect,
        CornerRadius::same(radius::LG),
        t.p.raised,
        Stroke::new(
            1.0,
            mix(t.p.border, t.p.warning, if t.dark { 0.35 } else { 0.45 }),
        ),
        StrokeKind::Inside,
    );
    let mut c = common::area(ui, rect.shrink(14.0), Layout::top_down(Align::Min));
    c.spacing_mut().item_spacing.y = space::MD;
    c.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::MD;
        kit::icon_text(ui, icon::QUESTION, 17.0, t.tone(Tone::Warning));
        kit::text_line(
            ui,
            "Dvalin is asking",
            ty::LABEL,
            t.tone_text(Tone::Warning),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            kit::text_line(ui, "Press 1–3 to choose", ty::SMALL, t.p.text_tertiary);
        });
    });
    kit::text(
        &mut c,
        "Which sample color should the scratch demo use?",
        ty::BODY.weight(Weight::Semibold),
        t.p.text,
    );
    c.add_space(2.0);
    c.spacing_mut().item_spacing.y = space::SM;
    for (i, (title, desc)) in [
        (
            "Amber (warm)",
            "Warm amber sample color for the scratch demo.",
        ),
        (
            "Blue (cool)",
            "Cool blue sample color for the scratch demo.",
        ),
        ("Type something", "Your answer"),
    ]
    .into_iter()
    .enumerate()
    {
        option(&mut c, t, i, title, desc, i == 0, i == 1);
    }
    c.add_space(space::XS);
    c.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        kit::button(Kind::Primary, "Send answer")
            .kbd("⏎")
            .show(ui, t);
        kit::button(Kind::Secondary, "Chat about this")
            .icon(icon::CHAT)
            .show(ui, t);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            kit::button(Kind::Ghost, "Open Screen").small().show(ui, t);
            kit::button(Kind::Ghost, "Cancel").small().show(ui, t);
        });
    });
}

fn option(
    ui: &mut Ui,
    t: &Tokens,
    i: usize,
    title: &str,
    desc: &str,
    selected: bool,
    hovered: bool,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    let painter = ui.painter();
    let (fill, stroke) = if selected {
        (
            t.tone_bg(Tone::Accent),
            Stroke::new(1.0, mix(t.p.border, t.p.accent, 0.7)),
        )
    } else if hovered {
        (t.p.hover, Stroke::new(1.0, t.p.border))
    } else {
        (t.p.raised, Stroke::new(1.0, t.p.border))
    };
    painter.rect(
        rect,
        CornerRadius::same(radius::MD),
        fill,
        stroke,
        StrokeKind::Inside,
    );
    let kr = Rect::from_center_size(pos2(rect.left() + 22.0, rect.center().y), vec2(20.0, 20.0));
    painter.rect(
        kr,
        CornerRadius::same(radius::SM),
        if selected { t.p.accent } else { t.p.raised },
        if selected {
            Stroke::NONE
        } else {
            Stroke::new(1.0, t.p.border_strong)
        },
        StrokeKind::Inside,
    );
    let n = kit::galley(
        ui,
        &(i + 1).to_string(),
        ty::SMALL.weight(Weight::Semibold),
        if selected {
            t.p.on_accent
        } else {
            t.p.text_secondary
        },
    );
    painter.galley(kr.center() - n.size() / 2.0, n, t.p.text);
    let mut a = common::area(
        ui,
        Rect::from_min_max(pos2(rect.left() + 44.0, rect.top()), rect.max),
        Layout::top_down(Align::Min),
    );
    a.spacing_mut().item_spacing.y = 0.0;
    a.add_space(7.0);
    kit::text_line(&mut a, title, ty::LABEL, t.p.text);
    kit::text_line(
        &mut a,
        desc,
        ty::SMALL,
        if i == 2 {
            t.p.text_tertiary
        } else {
            t.p.text_secondary
        },
    );
}

fn reply(ui: &mut Ui, t: &Tokens, rect: Rect) {
    let field = Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(rect.width(), 36.0));
    let painter = ui.painter();
    painter.rect(
        field,
        CornerRadius::same(radius::MD),
        t.p.sunken,
        Stroke::new(1.0, t.p.border_subtle),
        StrokeKind::Inside,
    );
    let mut f = common::area(
        ui,
        field.shrink2(vec2(12.0, 0.0)),
        Layout::left_to_right(Align::Center),
    );
    f.spacing_mut().item_spacing.x = space::SM;
    kit::icon_text(&mut f, icon::LOCK, 14.0, t.p.text_disabled);
    kit::text_line(
        &mut f,
        "Answer the prompt above before sending a message",
        ty::UI,
        t.p.text_tertiary,
    );
    let keys = Rect::from_min_max(
        pos2(rect.left() - 6.0, field.bottom() + 6.0),
        pos2(rect.right(), field.bottom() + 34.0),
    );
    let mut k = common::area(ui, keys, Layout::left_to_right(Align::Center));
    k.spacing_mut().item_spacing.x = 2.0;
    kit::button(Kind::Ghost, "Keys…")
        .icon(icon::KEYBOARD)
        .small()
        .show(&mut k, t);
    let mut kr = common::area(ui, keys, Layout::right_to_left(Align::Center));
    kit::button(Kind::Danger, "Interrupt")
        .icon(icon::STOP)
        .small()
        .show(&mut kr, t);
}
