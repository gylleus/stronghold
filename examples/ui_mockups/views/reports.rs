//! Reports & attention: what the clan needs from Karl, then what it finished.

use super::State;
use super::common;
use eframe::egui::{self, Align, CornerRadius, Layout, Margin, Rect, Ui, vec2};
use stronghold::ui::icons;
use stronghold::ui::kit::{self, Face, Kind, Row};
use stronghold::ui::tokens::{Tokens, Tone, Weight, radius, space, ty};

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
            kit::count_badge(ui, Tone::Neutral, "4");
        },
        |ui| {
            kit::icon_button(icons::DOTS).show(ui);
            kit::segmented(ui, &["Priority", "Newest", "Oldest"], 0);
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

    kit::section_header(ui, "For you to do", Some("1"), |_| {});
    todo_card(ui, t);
    ui.add_space(space::MD);
    kit::section_header(ui, "Questions and blockers", Some("2"), |ui| {
        kit::button(Kind::Ghost, "Acknowledge older than 24 h")
            .small()
            .show(ui);
    });
    report_card(
        ui,
        t,
        Tone::Warning,
        icons::QUESTION,
        "Tax rounding: per line or per order?",
        "The old API rounds per line; the spec says per order.",
        "Dvalin Copperkey · demo-app · 4m",
        &["Answer", "Acknowledge"],
    );
    report_card(
        ui,
        t,
        Tone::Danger,
        icons::WARNING_CIRCLE,
        "Blocked: needs the CI logs bucket",
        "The checkout e2e suite times out on CI only; I need the CI logs bucket to dig further.",
        "Nori Testmarrow · demo-app · 11m",
        &["Open dwarf", "Acknowledge"],
    );
    ui.add_space(space::MD);
    kit::section_header(ui, "Done", Some("1"), |ui| {
        kit::button(Kind::Ghost, "Wrap up all").small().show(ui);
    });
    ui.spacing_mut().item_spacing.y = 0.0;
    kit::row(
        ui,
        Row {
            title: "Login fix merged: the session cookie was set twice",
            subtitle: Some("Thora Gatewright · demo-app#42 · 48m"),
            selected: false,
            hovered: true,
            height: 48.0,
        },
        |ui| {
            kit::icon_text(ui, icons::CHECK_CIRCLE, 18.0, t.p.success);
        },
        |ui| {
            kit::icon_button(icons::DOTS).small().show(ui);
            kit::button(Kind::Secondary, "Wrap up").small().show(ui);
        },
    );
}

fn todo_card(ui: &mut Ui, t: &Tokens) {
    kit::card_frame(ui.ctx()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::MD + 2.0;
        card_head(
            ui,
            t,
            Tone::Accent,
            icons::KEY,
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
                    kit::text_line(ui, "$", stronghold::ui::tokens::ty::MONO, t.p.text_tertiary);
                    kit::text_line(
                        ui,
                        "docs-cli login --profile demo",
                        stronghold::ui::tokens::ty::MONO,
                        t.p.text,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        kit::icon_button(icons::COPY).small().show(ui);
                    });
                });
            });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            kit::button(Kind::Primary, "Done").small().show(ui);
            kit::button(Kind::Secondary, "Run in terminal")
                .icon(icons::TERMINAL_WINDOW)
                .small()
                .show(ui);
            kit::button(Kind::Ghost, "Snooze 1 h").small().show(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                kit::icon_button(icons::DOTS).small().show(ui);
            });
        });
    });
}

fn card_head(ui: &mut Ui, t: &Tokens, tone: Tone, glyph: char, title: &str, meta: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = space::LG;
        kit::avatar(ui, Face::Icon(glyph), tone, 30.0);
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
    kit::card_frame(ui.ctx()).show(ui, |ui| {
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
                        kit::button(kind, a).small().show(ui);
                    }
                });
            });
        });
    });
}
