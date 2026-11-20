//! The component sheet: palette, type scale and every component in its states.

use super::State;
use eframe::egui::{self, Color32, CornerRadius, Margin, Stroke, StrokeKind, Ui, vec2};
use stronghold::ui::icons;
use stronghold::ui::kit::{self, Button, Face, Force, Kind, Row, Size, Span};
use stronghold::ui::tokens::{Font, Tokens, Tone, Weight, radius, space, ty};

pub fn draw(ui: &mut Ui, t: &Tokens, _: &mut State) {
    let rect = super::screen(ui, t.p.canvas);
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(28.0)));
    let ui = &mut ui;
    ui.spacing_mut().item_spacing = vec2(space::MD, space::MD);
    ui.horizontal(|ui| {
        kit::text_line(ui, "Stronghold design system", ty::DISPLAY, t.p.text);
        ui.add_space(space::MD);
        kit::pill(ui, Tone::Accent, false, t.direction.name());
        kit::pill(
            ui,
            Tone::Neutral,
            false,
            if t.dark { "Dark" } else { "Light" },
        );
    });
    ui.add_space(space::LG);
    ui.columns(3, |cols| {
        palette(&mut cols[0], t);
        cols[0].add_space(space::XL);
        type_scale(&mut cols[0], t);
        buttons(&mut cols[1]);
        cols[1].add_space(space::XL);
        badges(&mut cols[1]);
        cols[1].add_space(space::XL);
        forms(&mut cols[1]);
        lists(&mut cols[2], t);
    });
}

fn block(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    kit::section_header(ui, title, None, |_| {});
    kit::card_frame(ui.ctx()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui)
    });
}

fn palette(ui: &mut Ui, t: &Tokens) {
    block(ui, "Palette", |ui| {
        let p = t.p;
        let rows: [&[(&str, Color32)]; 4] = [
            &[
                ("canvas", p.canvas),
                ("panel", p.panel),
                ("raised", p.raised),
                ("sunken", p.sunken),
                ("hover", p.hover),
            ],
            &[
                ("border", p.border),
                ("text", p.text),
                ("text 2", p.text_secondary),
                ("text 3", p.text_tertiary),
                ("accent", p.accent),
            ],
            &[
                ("success", p.success),
                ("warning", p.warning),
                ("danger", p.danger),
                ("info", p.info),
                ("acc. text", p.accent_text),
            ],
            &[
                ("ok bg", t.tone_bg(Tone::Success)),
                ("warn bg", t.tone_bg(Tone::Warning)),
                ("err bg", t.tone_bg(Tone::Danger)),
                ("info bg", t.tone_bg(Tone::Info)),
                ("acc. bg", t.tone_bg(Tone::Accent)),
            ],
        ];
        for row in rows {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                for (name, c) in row {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        let (r, _) = ui.allocate_exact_size(vec2(56.0, 30.0), egui::Sense::hover());
                        ui.painter().rect(
                            r,
                            CornerRadius::same(radius::SM),
                            *c,
                            Stroke::new(1.0, t.p.border_subtle),
                            StrokeKind::Inside,
                        );
                        kit::text_line(ui, name, ty::SMALL, t.p.text_tertiary);
                    });
                }
            });
        }
    });
}

fn type_scale(ui: &mut Ui, t: &Tokens) {
    block(ui, "Type · Inter + JetBrains Mono", |ui| {
        ui.spacing_mut().item_spacing.y = space::SM;
        for (name, f, s) in [
            ("Display 20/600", ty::DISPLAY, "Clan overview"),
            ("Title 15/600", ty::TITLE, "Bram Namewright"),
            (
                "Body 14",
                ty::BODY,
                "The login fix is merged and gates are green.",
            ),
            ("Label 13/500", ty::LABEL, "Open in Orca"),
            ("UI 13", ty::UI, "Waiting on CI for demo-app"),
            ("Small 12", ty::SMALL, "updated 2 min ago · auto"),
            ("Mono 12.5", ty::MONO, "cargo test --lib"),
        ] {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(96.0, 18.0), egui::Sense::hover());
                let g = kit::galley(ui, name, ty::SMALL, t.p.text_tertiary);
                ui.painter()
                    .galley(r.left_center() - vec2(0.0, g.size().y / 2.0), g, t.p.text);
                kit::text_line(ui, s, f, t.p.text);
            });
        }
        ui.horizontal(|ui| {
            ui.add_space(104.0);
            kit::caption(ui, "Caption 11/600 · section");
        });
    });
}

fn buttons(ui: &mut Ui) {
    block(ui, "Buttons", |ui| {
        ui.horizontal(|ui| {
            kit::button(Kind::Primary, "Send answer").show(ui);
            kit::button(Kind::Secondary, "Open in Orca")
                .icon(icons::ARROW_SQUARE_OUT)
                .show(ui);
            kit::button(Kind::Ghost, "Cancel").show(ui);
        });
        ui.horizontal(|ui| {
            kit::button(Kind::Primary, "Hover")
                .force(Force::Hover)
                .show(ui);
            kit::button(Kind::Secondary, "Hover")
                .force(Force::Hover)
                .show(ui);
            kit::button(Kind::Ghost, "Hover")
                .force(Force::Hover)
                .show(ui);
            kit::button(Kind::Danger, "Deny")
                .force(Force::Hover)
                .show(ui);
        });
        ui.horizontal(|ui| {
            kit::button(Kind::Primary, "Disabled")
                .force(Force::Disabled)
                .show(ui);
            kit::button(Kind::Secondary, "Focused")
                .force(Force::Focus)
                .show(ui);
            kit::button(Kind::Danger, "Delete")
                .icon(icons::TRASH)
                .show(ui);
        });
        ui.horizontal(|ui| {
            kit::button(Kind::Primary, "Done").small().show(ui);
            kit::button(Kind::Secondary, "Snooze 1 h").small().show(ui);
            kit::button(Kind::Ghost, "Copy")
                .icon(icons::COPY)
                .small()
                .show(ui);
            kit::button(Kind::Secondary, "Search")
                .icon(icons::SEARCH)
                .kbd("⌘K")
                .show(ui);
        });
        ui.horizontal(|ui| {
            for g in [
                icons::BELL_SIMPLE,
                icons::GEAR,
                icons::MEGAPHONE,
                icons::DOTS,
                icons::SIDEBAR,
            ] {
                let r = kit::icon_button(g).show(ui);
                if g == icons::BELL_SIMPLE {
                    kit::badge_on(ui, r.rect, Tone::Danger, Some("3"));
                }
            }
            kit::icon_button(icons::GEAR).force(Force::Hover).show(ui);
            Button::show(
                kit::button(Kind::Primary, "")
                    .icon(icons::ARROW_UP)
                    .size(Size::Md),
                ui,
            );
        });
    });
}

fn badges(ui: &mut Ui) {
    block(ui, "Pills, badges, avatars", |ui| {
        ui.horizontal_wrapped(|ui| {
            kit::pill(ui, Tone::Info, true, "working");
            kit::pill(ui, Tone::Warning, true, "needs input");
            kit::pill(ui, Tone::Danger, true, "stalled");
            kit::pill(ui, Tone::Success, true, "done");
            kit::pill(ui, Tone::Neutral, true, "idle");
        });
        ui.horizontal_wrapped(|ui| {
            kit::needs_pill(ui, 3, 0);
            kit::needs_pill(ui, 4, 1);
            kit::needs_pill(ui, 0, 0);
        });
        ui.horizontal(|ui| {
            kit::pill(ui, Tone::Accent, false, "Coordinator");
            kit::count_badge(ui, Tone::Accent, "12");
            kit::count_badge(ui, Tone::Danger, "3");
            kit::kbd(ui, "⌘K");
            kit::kbd(ui, "⇧⏎");
        });
        ui.horizontal(|ui| {
            kit::avatar(ui, Face::Icon(icons::CROWN), Tone::Warning, 28.0);
            kit::avatar(ui, Face::Initials("BN"), Tone::Info, 28.0);
            kit::avatar(ui, Face::Initials("TC"), Tone::Success, 28.0);
            kit::avatar(ui, Face::Icon(icons::ENVELOPE_SIMPLE), Tone::Accent, 28.0);
            kit::avatar(ui, Face::Icon(icons::HARD_HAT), Tone::Neutral, 28.0);
        });
    });
}

fn forms(ui: &mut Ui) {
    block(ui, "Form controls", |ui| {
        ui.spacing_mut().item_spacing.y = space::LG;
        kit::field(ui, ui.available_width(), "", "Ask the King…", false);
        kit::field(ui, ui.available_width(), "demo-app", "", true);
        ui.horizontal(|ui| {
            kit::toggle(ui, true);
            kit::toggle(ui, false);
            ui.add_space(space::MD);
            kit::checkbox(ui, true, "Speak replies");
            kit::radio(ui, true);
            kit::radio(ui, false);
        });
        ui.horizontal(|ui| {
            kit::segmented(ui, &["Off", "Dry run", "Live"], 1);
            kit::select(ui, 120.0, "Opus 5.5");
        });
        kit::slider(ui, 200.0, 0.4, "15 min");
    });
}

fn lists(ui: &mut Ui, t: &Tokens) {
    block(ui, "Tabs, rows, callouts", |ui| {
        ui.horizontal(|ui| {
            kit::tabs(
                ui,
                &[("Chat", None), ("Screen", None), ("Files", Some("3"))],
                0,
            )
        });
        kit::hairline(ui);
        ui.add_space(space::XS);
        ui.spacing_mut().item_spacing.y = 2.0;
        for (i, (name, sub, tone, live)) in [
            (
                "Bram Namewright",
                "demo-app · fix-login",
                Tone::Warning,
                false,
            ),
            (
                "Tova Cinderhall",
                "api-server · retry-queue",
                Tone::Info,
                true,
            ),
            (
                "Orrin Stoneledger",
                "docs-site · search",
                Tone::Success,
                false,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            kit::row(
                ui,
                Row {
                    title: name,
                    subtitle: Some(sub),
                    selected: i == 0,
                    hovered: i == 1,
                    height: 44.0,
                },
                |ui| {
                    kit::avatar(ui, Face::Initials(&name[..1]), tone, 28.0);
                },
                |ui| {
                    if live {
                        kit::live_dot(ui, tone);
                    } else {
                        kit::text_line(ui, "4m", ty::SMALL, t.p.text_tertiary);
                    }
                },
            );
        }
        ui.add_space(space::MD);
        ui.spacing_mut().item_spacing.y = space::MD;
        kit::callout(ui, Tone::Warning, icons::WARNING, |ui| {
            kit::text(
                ui,
                "Codex weekly quota is at 85%. New workers start on Claude.",
                ty::UI,
                t.p.text,
            );
        });
        kit::callout(ui, Tone::Info, icons::INFO, |ui| {
            kit::rich(
                ui,
                ty::UI,
                &[
                    Span::T("Run "),
                    Span::Code("just install"),
                    Span::T(" and reopen to update."),
                ],
            );
        });
        kit::code_block(
            ui,
            Some("bash"),
            "cargo clippy --all-targets\ncargo test -- --test-threads=4",
        );
        ui.add_space(space::XS);
        kit::popover_frame(ui.ctx()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, (g, s, k)) in [
                (icons::CHAT, "New chat", "⌘N"),
                (icons::MEGAPHONE, "Broadcast…", "⌘B"),
                (icons::GEAR, "Settings", "⌘,"),
            ]
            .into_iter()
            .enumerate()
            {
                kit::row(
                    ui,
                    Row {
                        title: s,
                        subtitle: None,
                        selected: false,
                        hovered: i == 1,
                        height: 30.0,
                    },
                    |ui| {
                        kit::icon_text(ui, g, 16.0, t.p.text_secondary);
                    },
                    |ui| {
                        kit::text_line(
                            ui,
                            k,
                            Font {
                                size: 12.0,
                                ..ty::MONO_SMALL
                            },
                            t.p.text_tertiary,
                        );
                    },
                );
            }
        });
        let _ = (Margin::ZERO, Weight::Regular);
    });
}
