//! Reports & attention: what the clan needs from Karl, then what it finished.

use super::super::kit::{self, Face, Kind, Row, icon};
use super::super::tokens::{Tokens, Tone, Weight, radius, space, ty};
use super::State;
use super::common;
use eframe::egui::{self, Align, CornerRadius, Layout, Margin, Rect, Ui, vec2};

pub fn draw(ui: &mut Ui, t: &Tokens, _: &mut State) {
    let rect = super::screen(ui, t.p.panel);
    pane(ui, t, rect);
}

pub fn pane(ui: &mut Ui, t: &Tokens, rect: Rect) {
    let (head, rest) = common::split_top(rect, 56.0);
    common::header(
        ui,
        t,
        head,
        |ui| {
            kit::text_line(ui, "Reports", ty::TITLE, t.p.text);
            kit::count_badge(ui, t, Tone::Neutral, "4");
        },
        |ui| {
            kit::icon_button(icon::DOTS).show(ui, t);
            kit::segmented(ui, t, &["Priority", "Newest", "Oldest"], 0);
        },
    );
    let (tabs, body) = common::split_top(rest, 40.0);
    let mut tb = common::area(
        ui,
        tabs.shrink2(vec2(space::XL, 0.0)),
        Layout::left_to_right(Align::Max),
    );
    kit::tabs(
        &mut tb,
        t,
        &[
            ("All", Some("4")),
            ("Needs you", Some("3")),
            ("Done", Some("1")),
        ],
        0,
    );
    common::hline(ui, t, tabs, tabs.bottom());
    let mut b = common::area(
        ui,
        body.shrink2(vec2(space::XL, 0.0)),
        Layout::top_down(Align::Min),
    );
    b.set_clip_rect(body);
    b.spacing_mut().item_spacing.y = space::MD;
    b.add_space(space::LG);
    let ui = &mut b;

    kit::section_header(ui, t, "For you to do", Some("1"), |_| {});
    todo_card(ui, t);
    ui.add_space(space::MD);
    kit::section_header(ui, t, "Questions and blockers", Some("2"), |ui| {
        kit::button(Kind::Ghost, "Acknowledge older than 24 h")
            .small()
            .show(ui, t);
    });
    report_card(
        ui,
        t,
        Tone::Warning,
        icon::QUESTION,
        "Tax rounding: per line or per order?",
        "The old API rounds per line; the spec says per order.",
        "Dvalin Copperkey · demo-app · 4m",
        &["Answer", "Acknowledge"],
    );
    report_card(
        ui,
        t,
        Tone::Danger,
        icon::WARNING_CIRCLE,
        "Blocked: needs the CI logs bucket",
        "The checkout e2e suite times out on CI only; I need the CI logs bucket to dig further.",
        "Nori Testmarrow · demo-app · 11m",
        &["Open dwarf", "Acknowledge"],
    );
    ui.add_space(space::MD);
    kit::section_header(ui, t, "Done", Some("1"), |ui| {
        kit::button(Kind::Ghost, "Wrap up all").small().show(ui, t);
    });
    ui.spacing_mut().item_spacing.y = 0.0;
    kit::row(
        ui,
        t,
        Row {
            title: "Login fix merged: the session cookie was set twice",
            subtitle: Some("Thora Gatewright · demo-app#42 · 48m"),
            selected: false,
            hovered: true,
            height: 48.0,
        },
        |ui| {
            kit::icon_text(ui, icon::CHECK_CIRCLE, 18.0, t.p.success);
        },
        |ui| {
            kit::icon_button(icon::DOTS).small().show(ui, t);
            kit::button(Kind::Secondary, "Wrap up").small().show(ui, t);
        },
    );
}

fn todo_card(ui: &mut Ui, t: &Tokens) {
    kit::card_frame(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::MD + 2.0;
        card_head(
            ui,
            t,
            Tone::Accent,
            icon::KEY,
            "Log in to the docs host so I can preview the guide",
            "Orrin Pageforge · docs-site · 25m",
        );
        egui::Frame::new()
            .fill(t.p.sunken)
            .corner_radius(CornerRadius::same(radius::MD))
            .inner_margin(Margin {
                left: 12,
                right: 6,
                top: 4,
                bottom: 4,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    kit::text_line(ui, "$", super::super::tokens::ty::MONO, t.p.text_tertiary);
                    kit::text_line(
                        ui,
                        "docs-cli login --profile demo",
                        super::super::tokens::ty::MONO,
                        t.p.text,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        kit::icon_button(icon::COPY).small().show(ui, t);
                    });
                });
            });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            kit::button(Kind::Primary, "Done").small().show(ui, t);
            kit::button(Kind::Secondary, "Run in terminal")
                .icon(icon::TERMINAL)
                .small()
                .show(ui, t);
            kit::button(Kind::Ghost, "Snooze 1 h").small().show(ui, t);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                kit::icon_button(icon::DOTS).small().show(ui, t);
            });
        });
    });
}

fn card_head(ui: &mut Ui, t: &Tokens, tone: Tone, glyph: char, title: &str, meta: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = space::LG;
        kit::avatar(ui, t, Face::Icon(glyph), tone, 30.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            kit::text(ui, title, ty::LABEL.weight(Weight::Semibold), t.p.text);
            kit::text_line(ui, meta, ty::SMALL, t.p.text_tertiary);
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn report_card(
    ui: &mut Ui,
    t: &Tokens,
    tone: Tone,
    glyph: char,
    title: &str,
    body: &str,
    meta: &str,
    actions: &[&str],
) {
    kit::card_frame(t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::MD + 2.0;
        card_head(ui, t, tone, glyph, title, meta);
        ui.horizontal_top(|ui| {
            ui.add_space(42.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = space::MD + 2.0;
                kit::text(ui, body, ty::UI, t.p.text_secondary);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::SM;
                    for (i, a) in actions.iter().enumerate() {
                        let kind = if i == 0 { Kind::Secondary } else { Kind::Ghost };
                        kit::button(kind, a).small().show(ui, t);
                    }
                });
            });
        });
    });
}
