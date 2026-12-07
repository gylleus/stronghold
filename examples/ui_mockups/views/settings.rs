//! The Settings window: grouped section nav on the left, a form of grouped cards on the right.

use super::State;
use super::common;
use eframe::egui::{self, Align, CornerRadius, Layout, Margin, Rect, Stroke, StrokeKind, Ui, vec2};
use stronghold::ui::icons;
use stronghold::ui::kit::{self, Kind, Row};
use stronghold::ui::tokens::{Tokens, Tone, Weight, radius, space, ty};

pub fn draw(ui: &mut Ui, t: &Tokens, _: &mut State) {
    let screen = super::screen(ui, t.p.canvas);
    let win = screen.shrink(18.0);
    let painter = ui.painter();
    painter.add(
        t.popover_shadow()
            .as_shape(win, CornerRadius::same(radius::XL)),
    );
    painter.rect(
        win,
        CornerRadius::same(radius::XL),
        t.p.panel,
        Stroke::new(1.0, t.p.border),
        StrokeKind::Outside,
    );
    let (nav, content) = common::split_left(win, 216.0);
    painter.rect_filled(
        nav,
        CornerRadius {
            nw: radius::XL,
            sw: radius::XL,
            ne: 0,
            se: 0,
        },
        if t.dark { t.p.canvas } else { t.p.sunken },
    );
    painter.vline(nav.right() - 0.5, nav.y_range(), t.hairline());
    sidebar(ui, t, nav);
    form(ui, t, content);
}

fn sidebar(ui: &mut Ui, t: &Tokens, rect: Rect) {
    let mut s = common::area(
        ui,
        rect.shrink2(vec2(10.0, 14.0)),
        Layout::top_down(Align::Min),
    );
    s.spacing_mut().item_spacing.y = 1.0;
    s.horizontal(|ui| {
        ui.add_space(8.0);
        kit::text_line(ui, "Settings", ty::TITLE, t.p.text);
    });
    s.add_space(space::MD);
    let w = s.available_width();
    kit::field_display(&mut s, w, "", "Search settings", false);
    s.add_space(space::MD);
    let groups: [(&str, &[(char, &str)]); 2] = [
        (
            "Clan",
            &[
                (icons::CROWN, "King"),
                (icons::ENVELOPE_SIMPLE, "Envoy"),
                (icons::PLUG, "MCP servers"),
                (icons::SCROLL, "Lorekeeper"),
                (icons::SHIELD, "Inspector"),
                (icons::LIGHTNING, "Whip"),
            ],
        ),
        (
            "App",
            &[
                (icons::BELL_SIMPLE, "Notifications"),
                (icons::SPEAKER_HIGH, "Voice"),
                (icons::KEYBOARD, "Keyboard"),
                (icons::PALETTE, "Art"),
                (icons::TREE_STRUCTURE, "Worktrees"),
                (icons::GEAR, "General"),
            ],
        ),
    ];
    for (group, items) in groups {
        s.add_space(space::SM);
        s.horizontal(|ui| {
            ui.add_space(8.0);
            kit::caption(ui, group);
        });
        s.add_space(2.0);
        for (glyph, name) in items {
            let on = *name == "Whip";
            kit::row(
                &mut s,
                Row {
                    title: name,
                    subtitle: None,
                    selected: on,
                    hovered: false,
                    height: 30.0,
                },
                |ui| {
                    kit::icon_text(
                        ui,
                        *glyph,
                        16.0,
                        if on {
                            t.p.accent_text
                        } else {
                            t.p.text_tertiary
                        },
                    );
                },
                |ui| {
                    if *name == "MCP servers" {
                        kit::dot(ui, Tone::Warning);
                    }
                },
            );
        }
    }
}

fn form(ui: &mut Ui, t: &Tokens, rect: Rect) {
    let (body, foot) = common::split_bottom(rect, 60.0);
    let mut c = common::area(
        ui,
        body.shrink2(vec2(28.0, 0.0)),
        Layout::top_down(Align::Min),
    );
    c.set_clip_rect(body);
    c.spacing_mut().item_spacing.y = space::SM;
    c.add_space(22.0);
    c.horizontal(|ui| {
        kit::text_line(ui, "Whip", ty::DISPLAY, t.p.text);
        ui.add_space(space::XS);
        kit::pill(ui, Tone::Warning, true, "Dry run");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            kit::icon_button(icons::X).show(ui);
        });
    });
    kit::text(
        &mut c,
        "Nudges dwarves that go quiet, and tells you when one stays stuck.",
        ty::UI,
        t.p.text_secondary,
    );
    c.add_space(space::MD);
    c.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        kit::live_dot(ui, Tone::Info);
        kit::text_line(
            ui,
            "Waiting for the first tick",
            ty::SMALL.weight(Weight::Medium),
            t.p.text_secondary,
        );
        kit::text_line(
            ui,
            "·  0 stall findings  ·  0 actions logged",
            ty::SMALL,
            t.p.text_tertiary,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            kit::button(Kind::Secondary, "Whip all stalled now")
                .icon(icons::LIGHTNING)
                .small()
                .show(ui);
        });
    });
    c.add_space(space::LG);
    let cu = &mut c;
    group(cu, |ui| {
        setting(ui, t, "Enabled", None, true, |ui| {
            kit::toggle(ui, true);
        });
        setting(
            ui,
            t,
            "Dry run",
            Some("Log nudges, send none."),
            false,
            |ui| {
                kit::toggle(ui, true);
            },
        );
    });
    cu.add_space(space::LG);
    kit::section_header(cu, "Timing", None, |_| {});
    group(cu, |ui| {
        for (i, (label, help, v, unit)) in [
            (
                "Stall threshold",
                Some("Silence before a dwarf counts as stalled."),
                "900",
                "s",
            ),
            ("Nudge cooldown", None, "600", "s"),
            ("Maximum repeat cooldown", None, "4800", "s"),
            ("Tick every", None, "60", "s"),
            ("Leave runs alone after", None, "24", "h"),
        ]
        .into_iter()
        .enumerate()
        {
            setting(ui, t, label, help, i < 4, move |ui| {
                unit_field(ui, t, v, unit, i == 0)
            });
        }
    });
    cu.add_space(space::LG);
    kit::section_header(cu, "Escalation", None, |_| {});
    group(cu, |ui| {
        setting(ui, t, "Clear ticks before recovery", None, true, |ui| {
            unit_field(ui, t, "3", "", false)
        });
        setting(ui, t, "Nudges before escalating", None, true, |ui| {
            unit_field(ui, t, "2", "", false)
        });
        setting(
            ui,
            t,
            "Notify me",
            Some("On escalation and long needs-input waits."),
            false,
            |ui| {
                kit::toggle(ui, true);
            },
        );
    });

    common::hline(ui, t, foot, foot.top() + 0.5);
    let mut f = common::area(
        ui,
        foot.shrink2(vec2(28.0, 0.0)),
        Layout::right_to_left(Align::Center),
    );
    f.spacing_mut().item_spacing.x = space::SM;
    kit::button(Kind::Primary, "Save").kbd("⌘S").show(&mut f);
    kit::button(Kind::Ghost, "Revert").show(&mut f);
    let mut fl = common::area(
        ui,
        foot.shrink2(vec2(28.0, 0.0)),
        Layout::left_to_right(Align::Center),
    );
    fl.spacing_mut().item_spacing.x = space::SM;
    kit::dot(&mut fl, Tone::Warning);
    kit::text_line(
        &mut fl,
        "Unsaved changes  ·  ~/.stronghold/settings.json",
        ty::SMALL.weight(Weight::Medium),
        t.p.text_secondary,
    );
}

/// A card of settings rows separated by inset hairlines.
fn group(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    kit::card_frame(ui.ctx())
        .inner_margin(Margin::symmetric(16, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            body(ui)
        });
}

fn setting(
    ui: &mut Ui,
    t: &Tokens,
    label: &str,
    help: Option<&str>,
    divider: bool,
    control: impl Fn(&mut Ui),
) {
    let h = if help.is_some() { 60.0 } else { 48.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), egui::Sense::hover());
    let mut l = common::area(ui, rect, Layout::top_down(Align::Min));
    l.spacing_mut().item_spacing.y = 1.0;
    l.add_space(if help.is_some() { 12.0 } else { 15.0 });
    kit::text_line(&mut l, label, ty::LABEL, t.p.text);
    if let Some(h) = help {
        kit::text_line(&mut l, h, ty::SMALL, t.p.text_tertiary);
    }
    kit::align_right(ui, rect, |ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        control(ui)
    });
    if divider {
        ui.painter()
            .hline(rect.x_range(), rect.bottom() - 0.5, t.hairline());
    }
}

/// A numeric field with its unit inside, right-aligned digits.
fn unit_field(ui: &mut Ui, t: &Tokens, value: &str, unit: &str, focused: bool) {
    let w = 96.0;
    let r = kit::field_display(ui, w, "", "", focused).rect;
    let vg = kit::galley(ui, value, ty::UI.weight(Weight::Medium), t.p.text);
    let ug = kit::galley(ui, unit, ty::UI, t.p.text_tertiary);
    let right = r.right() - 10.0;
    let uw = ug.size().x;
    let painter = ui.painter();
    painter.galley(
        egui::pos2(right - uw, r.center().y - ug.size().y / 2.0),
        ug,
        t.p.text,
    );
    let vx = right - uw - if unit.is_empty() { 0.0 } else { 4.0 } - vg.size().x;
    painter.galley(
        egui::pos2(vx, r.center().y - vg.size().y / 2.0),
        vg,
        t.p.text,
    );
}
