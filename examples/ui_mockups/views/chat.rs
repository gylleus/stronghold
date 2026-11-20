//! The King's chat pane.

use super::super::kit::{self, Face, Kind, Span, icon};
use super::super::tokens::{Tokens, Tone, Weight, radius, space, ty};
use super::State;
use super::common::{self, Tool};
use eframe::egui::{self, Align, CornerRadius, Layout, Margin, Rect, Ui, vec2};

pub fn draw(ui: &mut Ui, t: &Tokens, _: &mut State) {
    let rect = super::screen(ui, t.p.panel);
    pane(ui, t, rect, true);
}

/// The whole pane in `rect`; `header` false when a dock tab already names it.
pub fn pane(ui: &mut Ui, t: &Tokens, rect: Rect, header: bool) {
    let (head, rest) = common::split_top(rect, if header { 60.0 } else { 0.0 });
    if header {
        common::header(
            ui,
            t,
            head,
            |ui| {
                kit::avatar(ui, t, Face::Icon(icon::CROWN), Tone::Warning, 30.0);
                common::title_block(ui, t, "King", Some("Opus 5.5 · speaks for the clan"));
                kit::pill(ui, t, Tone::Success, true, "ready");
            },
            |ui| {
                kit::icon_button(icon::DOTS).show(ui, t);
                kit::button(Kind::Secondary, "New chat")
                    .icon(icon::PLUS)
                    .small()
                    .show(ui, t);
                ui.add_space(space::XS);
                kit::toggle(ui, t, false);
                kit::text_line(
                    ui,
                    "Auto",
                    ty::SMALL.weight(Weight::Medium),
                    t.p.text_secondary,
                );
            },
        );
    }
    let (body, foot) = common::split_bottom(rest, 132.0);
    let mut b = common::area(
        ui,
        body.shrink2(vec2(20.0, 0.0)),
        Layout::top_down(Align::Min),
    );
    b.set_clip_rect(body);
    b.spacing_mut().item_spacing.y = space::LG;
    b.add_space(space::XL);
    transcript(&mut b, t);
    let composer = foot.shrink2(vec2(16.0, 0.0));
    let composer = Rect::from_min_max(
        composer.min + vec2(0.0, 6.0),
        composer.max - vec2(0.0, 14.0),
    );
    common::composer(
        ui,
        t,
        composer,
        "Ask the King…",
        "",
        false,
        Some(("Context 42%  ·  $3.18 today", "Speak replies off")),
    );
}

fn transcript(ui: &mut Ui, t: &Tokens) {
    common::tool_group(
        ui,
        t,
        "2 tool calls",
        &[
            Tool {
                glyph: icon::TERMINAL,
                name: "clan_status",
                summary: "14 dwarves · 2 need input",
                ok: true,
                expanded: None,
            },
            Tool {
                glyph: icon::USER,
                name: "get_agent",
                summary: "term:w-tax",
                ok: true,
                expanded: Some(
                    "{ \"label\": \"Dvalin Copperkey\",\n  \"state\": \"needs_input\", \"waiting_min\": 4 }",
                ),
            },
        ],
    );
    common::speaker(
        ui,
        t,
        Face::Icon(icon::CROWN),
        Tone::Warning,
        "King",
        "16:09",
    );
    common::indented(ui, |ui| {
        kit::rich(
            ui,
            t,
            ty::BODY,
            &[
                Span::T("Six dwarves are working and "),
                Span::B("two wait on you"),
                Span::T(":"),
            ],
        );
        ui.spacing_mut().item_spacing.y = space::SM;
        common::bullet(
            ui,
            t,
            &[
                Span::Link("Dvalin Copperkey"),
                Span::T(" asks how to round tax (per line or per order)"),
            ],
        );
        common::bullet(
            ui,
            t,
            &[
                Span::Link("Nori Testmarrow"),
                Span::T(" is blocked on the CI logs bucket"),
            ],
        );
        common::bullet(
            ui,
            t,
            &[
                Span::T("the docs guide needs a login: run "),
                Span::Code("docs-cli login"),
            ],
        );
        ui.add_space(space::XS);
        kit::rich(
            ui,
            t,
            ty::BODY,
            &[
                Span::T("One dwarf is stalled in "),
                Span::Code("docs-site"),
                Span::T(". Want me to nudge it?"),
            ],
        );
    });
    common::user_bubble(
        ui,
        t,
        "Yes, nudge it and tell the tax dwarf to round per order.",
    );
    permission(ui, t);
}

fn permission(ui: &mut Ui, t: &Tokens) {
    common::indented(ui, |ui| {
        kit::card_frame(t)
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = space::MD + 2.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::MD;
                    kit::icon_text(ui, icon::SHIELD, 17.0, t.tone(Tone::Warning));
                    kit::text_line(ui, "Allow send_to_agent?", ty::LABEL, t.p.text);
                });
                kit::text(
                    ui,
                    "This acts on agents as the King; they treat it as your instruction.",
                    ty::UI,
                    t.p.text_secondary,
                );
                egui::Frame::new()
                    .fill(t.p.sunken)
                    .corner_radius(CornerRadius::same(radius::MD))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = space::XS;
                        for (k, v) in [
                            ("agent", "term:w-tax"),
                            ("text", "King: round per order, as the spec says."),
                        ] {
                            ui.horizontal(|ui| {
                                let (r, _) =
                                    ui.allocate_exact_size(vec2(44.0, 18.0), egui::Sense::hover());
                                let g = kit::galley(ui, k, ty::SMALL, t.p.text_tertiary);
                                ui.painter().galley(
                                    r.left_center() - vec2(0.0, g.size().y / 2.0),
                                    g,
                                    t.p.text,
                                );
                                kit::text_line(
                                    ui,
                                    v,
                                    if k == "agent" { ty::MONO } else { ty::UI },
                                    t.p.text,
                                );
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = space::XS;
                            kit::icon_text(ui, icon::CARET_RIGHT, 12.0, t.p.text_tertiary);
                            kit::text_line(
                                ui,
                                "Full input",
                                ty::SMALL.weight(Weight::Medium),
                                t.p.text_secondary,
                            );
                        });
                    });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::SM;
                    kit::button(Kind::Primary, "Approve").kbd("⏎").show(ui, t);
                    kit::button(Kind::Secondary, "Always allow in this chat").show(ui, t);
                    kit::button(Kind::Ghost, "Deny").show(ui, t);
                });
            });
    });
}
