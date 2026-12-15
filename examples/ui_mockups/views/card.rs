//! The opened Board card, for cards B-4 (comments and attachments) and B-5 (a cleaner card with
//! an assignee). Two directions on real card content:
//! - **A, one reading column:** title, assignee and the brief, then the thread. Labels, tags,
//!   files and history fold into one Details line.
//! - **B, conversation and side panel:** the thread as a chat on the left; the assignee, the lane
//!   and the folded details in a panel on the right.
//!
//! Karl's attached screenshot is today's card dialog (`docs/design/board-card/today-dark.png`).

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Layout, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};
use stronghold::ui::dwarf::{self, Action, Look, cutout::Finish, pixel};
use stronghold::ui::icons;
use stronghold::ui::kit::{self, Face, Kind};
use stronghold::ui::tokens::{Tokens, Tone, Weight, radius, space, ty};

use super::State;
use super::common::{area, split_bottom, split_left, split_top};

// Phosphor glyphs the app doesn't name yet.
const PENCIL: char = '\u{e3b4}';
const PAPERCLIP: char = '\u{e39a}';
const GHOST: char = '\u{e62a}';
const IMAGE: char = '\u{e2ca}';

const SHOT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/docs/design/board-card/today-dark.png"
);

#[derive(Clone, Copy, PartialEq)]
enum Presence {
    Working,
    Asking,
    Parked,
    Gone,
    Nobody,
}

struct Owner {
    name: &'static str,
    short: &'static str,
    role: &'static str,
    presence: Presence,
}

#[derive(Clone, Copy, PartialEq)]
enum Author {
    Karl,
    Owner,
}

struct Msg {
    author: Author,
    when: &'static str,
    text: &'static str,
    image: bool,
    /// A report's kind, e.g. "Finished".
    report: Option<&'static str>,
    /// Karl's own messages: where delivery stands.
    receipt: Option<&'static str>,
}

struct Card {
    id: &'static str,
    lane: &'static str,
    title: &'static str,
    owner: Owner,
    brief: &'static str,
    labels: &'static [&'static str],
    tags: &'static [&'static str],
    made: &'static str,
    files: &'static [&'static str],
    history: &'static [&'static str],
    thread: &'static [Msg],
}

const ULF: Owner = Owner {
    name: "Ulf Lanewright",
    short: "Ulf",
    role: "owner",
    presence: Presence::Working,
};

const B4: Card = Card {
    id: "B-4",
    lane: "In progress",
    title: "Comments and attachments on Board cards, picked up automatically by the card's dwarf",
    owner: ULF,
    brief: "A card should work like a Jira ticket, with a comment thread and extra material the \
            dwarf can use.\n\
            • Comment on a card, and see the owner's replies in the same thread.\n\
            • Attach images and other information to a card.\n\
            • The card's dwarf picks up new comments and attachments automatically, with nobody \
            relaying them.",
    labels: &["design"],
    tags: &["stronghold"],
    made: "The King · Dec 15, 14:00",
    files: &["today-dark.png · 186 KB"],
    history: &[
        "Ulf took it · 14:01",
        "The King made it in In progress · 14:00",
    ],
    thread: &[
        Msg {
            author: Author::Karl,
            when: "14:02",
            text: "The opened card is super cluttered. This is what I see today:",
            image: true,
            report: None,
            receipt: Some("Read 14:03"),
        },
        Msg {
            author: Author::Owner,
            when: "14:06",
            text: "Got it. Labels, tags and history move under Details, and the card opens \
                   for reading. Two mockups within the hour.",
            image: false,
            report: None,
            receipt: None,
        },
        Msg {
            author: Author::Owner,
            when: "15:10",
            text: "Two mockups of the opened card are ready. I recommend A: one column, with \
                   the details folded away.",
            image: false,
            report: Some("Finished"),
            receipt: None,
        },
        Msg {
            author: Author::Karl,
            when: "15:24",
            text: "A looks right. Can the assignee ship first?",
            image: false,
            report: None,
            receipt: Some("Sent, Ulf is working"),
        },
    ],
};

const B1: Card = Card {
    id: "B-1",
    lane: "In progress",
    title: "Redesign the recommendations A/B test UI and the surface picker setting",
    owner: Owner {
        name: "Hild Pixelmoor",
        short: "Hild",
        role: "coordinator",
        presence: Presence::Asking,
    },
    brief: "Karl: the recs A/B test UI in Lite looks awful, and so does the setting for choosing \
            the surface. Redesign both for users who hate reading text and visual noise and \
            want as few clicks as possible.\n\
            Phase 1 (now): a coordinator dwarf runs design-idea and \"impatient human user\" \
            review agents, then delivers 4 different clickable design-flow mockups for Karl to \
            explore. No production code until Karl picks a direction.\n\
            Starting points: depict repo, portal/frontend/app/src/lite/views/Recommendations/\
            abTest/RecommendationAbTest.tsx, SurfaceEditor.tsx, dashboard2/SurfacesTable.tsx.",
    labels: &["design"],
    tags: &["depict", "recommendations"],
    made: "The King · Dec 10, 09:30",
    files: &[],
    history: &[
        "Hild took it · Dec 10, 09:31",
        "The King made it in In progress · Dec 10, 09:30",
    ],
    thread: &[
        Msg {
            author: Author::Owner,
            when: "Yesterday 17:40",
            text: "Four clickable design flows are ready to explore. Flow C needs the fewest \
                   clicks: pick a surface, then see the result.",
            image: false,
            report: Some("Finished"),
            receipt: None,
        },
        Msg {
            author: Author::Karl,
            when: "09:12",
            text: "Going with C. Can the surface picker fit on one row?",
            image: false,
            report: None,
            receipt: Some("Read 09:13"),
        },
        Msg {
            author: Author::Owner,
            when: "09:20",
            text: "Yes, if the surface names get shorter. May I rename \"Product detail page\" \
                   to \"Product page\"?",
            image: false,
            report: Some("Question"),
            receipt: None,
        },
    ],
};

// ---------------------------------------------------------------------------------------------
// The views

pub fn a_b4(ui: &mut Ui, t: &Tokens, _: &mut State) {
    a(ui, t, &B4, false);
}

pub fn a_b4_details(ui: &mut Ui, t: &Tokens, _: &mut State) {
    a(ui, t, &B4, true);
}

pub fn a_b1(ui: &mut Ui, t: &Tokens, _: &mut State) {
    a(ui, t, &B1, false);
}

pub fn b_b4(ui: &mut Ui, t: &Tokens, _: &mut State) {
    b(ui, t, &B4, false);
}

pub fn b_b4_details(ui: &mut Ui, t: &Tokens, _: &mut State) {
    b(ui, t, &B4, true);
}

pub fn b_b1(ui: &mut Ui, t: &Tokens, _: &mut State) {
    b(ui, t, &B1, false);
}

/// The assignee in each state, with what a click does.
pub fn assignee(ui: &mut Ui, t: &Tokens, _: &mut State) {
    let screen = ui.max_rect();
    ui.painter().rect_filled(screen, 0, t.p.panel);
    let states = [
        (Presence::Working, "Working", "Opens Ulf's terminal"),
        (
            Presence::Asking,
            "Waiting on you",
            "Opens Ulf at the question",
        ),
        (
            Presence::Parked,
            "Parked",
            "Opens Ulf; a comment wakes the dwarf",
        ),
        (Presence::Gone, "Gone", "Opens Ulf's Graveyard entry"),
        (
            Presence::Nobody,
            "No owner",
            "Assign: pick a dwarf, or ask the King",
        ),
    ];
    let col = (screen.width() - 2.0 * space::XXL) / states.len() as f32;
    for (i, (presence, title, click)) in states.into_iter().enumerate() {
        let x = screen.left() + space::XXL + i as f32 * col;
        let rect = Rect::from_min_size(pos2(x, screen.top() + space::XL), vec2(col, 140.0));
        let mut c = area(ui, rect, Layout::top_down(Align::Min));
        c.spacing_mut().item_spacing.y = space::MD;
        kit::caption(&mut c, title);
        let owner = Owner { presence, ..ULF };
        assignee_chip(&mut c, t, &owner, presence == Presence::Working);
        kit::text(&mut c, click, ty::SMALL, t.p.text_secondary);
    }
}

// ---------------------------------------------------------------------------------------------
// A: one reading column

fn a(ui: &mut Ui, t: &Tokens, card: &Card, open: bool) {
    let rect = dialog(ui, t);
    let (body, foot) = split_bottom(rect, 76.0);
    let inner = body.shrink2(vec2(space::XXXL, 0.0));
    let (bar, rest) = split_top(inner, 52.0);
    top_bar(ui, t, bar, card, None);

    let mut c = area(ui, rest, Layout::top_down(Align::Min));
    c.set_clip_rect(rest.expand2(vec2(space::XXXL, 0.0)));
    c.spacing_mut().item_spacing.y = 0.0;
    kit::text(&mut c, card.title, ty::DISPLAY, t.p.text);
    c.add_space(space::LG);
    assignee_chip(&mut c, t, &card.owner, false);
    c.add_space(space::LG);
    brief(&mut c, t, card.brief, 3);
    c.add_space(space::LG);
    details_a(&mut c, t, card, open);
    c.add_space(space::LG);
    hairline(&c, t, rest.x_range(), c.cursor().top());
    c.add_space(space::XL);
    c.spacing_mut().item_spacing.y = space::LG + 2.0;
    for m in card.thread {
        message_a(&mut c, t, card, m);
    }

    composer(
        ui,
        t,
        foot.shrink2(vec2(space::XXXL - 4.0, 0.0)),
        card.owner.short,
    );
}

fn details_a(ui: &mut Ui, t: &Tokens, card: &Card, open: bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        ui.set_height(22.0);
        let caret = if open {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        kit::icon_text(ui, caret, 12.0, t.p.text_tertiary);
        kit::text_line(ui, "Details", ty::LABEL, t.p.text_secondary);
        if !open {
            kit::text_line(ui, &summary(card), ty::SMALL, t.p.text_tertiary);
        }
    });
    if !open {
        return;
    }
    ui.add_space(space::SM);
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = space::SM;
            facts(ui, t, card, 84.0);
        });
    });
}

fn message_a(ui: &mut Ui, t: &Tokens, card: &Card, m: &Msg) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = space::XS;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::MD;
            author_face(ui, t, card, m.author, 22.0);
            kit::text_line(ui, author(card, m.author), ty::LABEL, t.p.text);
            if let Some(kind) = m.report {
                kit::pill(ui, report_tone(kind), false, kind);
            }
            kit::text_line(ui, m.when, ty::SMALL, t.p.text_tertiary);
        });
        ui.horizontal_top(|ui| {
            ui.add_space(30.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = space::SM;
                kit::text(ui, m.text, ty::BODY, t.p.text);
                if m.image {
                    screenshot(ui, t, 220.0);
                }
                if let Some(receipt) = m.receipt {
                    receipt_line(ui, t, receipt);
                }
            });
        });
    });
}

// ---------------------------------------------------------------------------------------------
// B: conversation and side panel

const RAIL: f32 = 276.0;

fn b(ui: &mut Ui, t: &Tokens, card: &Card, open: bool) {
    let rect = dialog(ui, t);
    let (bar, rest) = split_top(rect, 64.0);
    top_bar(
        ui,
        t,
        bar.shrink2(vec2(space::XXL, 0.0)),
        card,
        Some(card.title),
    );
    hairline(ui, t, rect.x_range(), bar.bottom());
    let (main, rail) = split_left(rest, rest.width() - RAIL);
    ui.painter().rect_filled(
        rail,
        CornerRadius {
            se: radius::XL,
            ..Default::default()
        },
        t.p.canvas,
    );
    ui.painter()
        .vline(rail.left() - 0.5, rail.y_range(), t.hairline());

    let (body, foot) = split_bottom(main, 76.0);
    let inner = body.shrink2(vec2(space::XXL, 0.0));
    let mut c = area(
        ui,
        inner.with_min_y(inner.top() + space::XL),
        Layout::top_down(Align::Min),
    );
    c.set_clip_rect(body);
    c.spacing_mut().item_spacing.y = 0.0;
    egui::Frame::new()
        .fill(t.p.sunken)
        .corner_radius(CornerRadius::same(radius::LG))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(&mut c, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::XS;
            kit::caption(ui, "Brief");
            brief(ui, t, card.brief, 4);
        });
    c.add_space(space::XL);
    c.spacing_mut().item_spacing.y = space::LG;
    for m in card.thread {
        message_b(&mut c, t, card, m);
    }
    composer(
        ui,
        t,
        foot.shrink2(vec2(space::XXL - 4.0, 0.0)),
        card.owner.short,
    );

    let mut r = area(
        ui,
        rail.shrink2(vec2(space::XL, space::XL)),
        Layout::top_down(Align::Min),
    );
    r.spacing_mut().item_spacing.y = space::SM;
    kit::caption(&mut r, "Assignee");
    assignee_block(&mut r, t, &card.owner);
    r.add_space(space::LG);
    kit::caption(&mut r, "Lane");
    kit::select_display(&mut r, RAIL - 2.0 * space::XL, card.lane);
    r.add_space(space::LG);
    r.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        let caret = if open {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        kit::icon_text(ui, caret, 12.0, t.p.text_tertiary);
        kit::text_line(ui, "More details", ty::LABEL, t.p.text_secondary);
    });
    if open {
        r.add_space(space::XS);
        facts(&mut r, t, card, 64.0);
    } else {
        kit::text(&mut r, &summary(card), ty::SMALL, t.p.text_tertiary);
    }
}

fn message_b(ui: &mut Ui, t: &Tokens, card: &Card, m: &Msg) {
    let mine = m.author == Author::Karl;
    let max = ui.available_width() * 0.78;
    if mine {
        ui.with_layout(Layout::top_down(Align::Max), |ui| {
            ui.spacing_mut().item_spacing.y = space::XS;
            bubble(ui, t, m, max, t.p.active, None);
            if let Some(receipt) = m.receipt {
                receipt_line(ui, t, &format!("{} · {receipt}", m.when));
            }
        });
        return;
    }
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = space::MD;
        author_face(ui, t, card, m.author, 26.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = space::XS;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                kit::text_line(
                    ui,
                    author(card, m.author),
                    ty::SMALL.weight(Weight::Medium),
                    t.p.text_secondary,
                );
                kit::text_line(ui, m.when, ty::SMALL, t.p.text_tertiary);
            });
            let fill = match m.report {
                Some(kind) => t.tone_bg(report_tone(kind)),
                None => t.p.raised,
            };
            bubble(ui, t, m, max, fill, m.report);
        });
    });
}

fn bubble(ui: &mut Ui, t: &Tokens, m: &Msg, max: f32, fill: Color32, report: Option<&str>) {
    // As wide as the text needs, so a short reply is a short bubble.
    let mut width = kit::galley(ui, m.text, ty::BODY, t.p.text)
        .size()
        .x
        .min(max - 28.0);
    if m.image {
        width = width.max(220.0);
    }
    egui::Frame::new()
        .fill(fill)
        .stroke(if fill == t.p.raised {
            t.hairline()
        } else {
            Stroke::NONE
        })
        .corner_radius(CornerRadius::same(radius::XL))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = space::SM;
                if let Some(kind) = report {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = space::SM;
                        let tone = report_tone(kind);
                        let glyph = if tone == Tone::Success {
                            icons::CHECK_CIRCLE
                        } else {
                            icons::QUESTION
                        };
                        kit::icon_text(ui, glyph, 15.0, t.tone(tone));
                        kit::text_line(
                            ui,
                            kind,
                            ty::SMALL.weight(Weight::Semibold),
                            t.tone_text(tone),
                        );
                    });
                }
                kit::text(ui, m.text, ty::BODY, t.p.text);
                if m.image {
                    screenshot(ui, t, 220.0);
                }
            });
        });
}

/// The assignee in B's side panel: a larger portrait, the name, and its state.
fn assignee_block(ui: &mut Ui, t: &Tokens, owner: &Owner) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(radius::LG), t.p.hover);
    let face = Rect::from_center_size(pos2(rect.left() + 28.0, rect.center().y), vec2(38.0, 38.0));
    portrait(ui, t, face, owner.name, owner.presence == Presence::Gone);
    let x = face.right() + space::MD + 2.0;
    let name = kit::galley(ui, owner.name, ty::LABEL, t.p.text);
    ui.painter()
        .galley(pos2(x, rect.center().y - 17.0), name, t.p.text);
    let (state, tone) = presence(owner);
    let dot = pos2(x + 4.0, rect.center().y + 9.0);
    ui.painter().circle_filled(dot, 3.5, t.tone(tone));
    let line = kit::galley(
        ui,
        &format!("{}, {state}", owner.role),
        ty::SMALL,
        t.p.text_tertiary,
    );
    ui.painter()
        .galley(pos2(x + 12.0, rect.center().y + 1.0), line, t.p.text);
    kit::paint_icon(
        ui.painter(),
        pos2(rect.right() - 18.0, rect.center().y),
        icons::ARROW_SQUARE_OUT,
        15.0,
        t.p.text_tertiary,
    );
}

// ---------------------------------------------------------------------------------------------
// Shared pieces

/// The canvas behind the dialog, and the dialog's surface; returns its rect.
fn dialog(ui: &mut Ui, t: &Tokens) -> Rect {
    let screen = ui.max_rect();
    ui.painter().rect_filled(screen, 0, t.p.canvas);
    let rect = screen.shrink(space::XXL);
    let painter = ui.painter();
    painter.add(
        t.popover_shadow()
            .as_shape(rect, CornerRadius::same(radius::XL)),
    );
    painter.rect(
        rect,
        CornerRadius::same(radius::XL),
        t.p.panel,
        t.border(),
        StrokeKind::Inside,
    );
    rect
}

fn hairline(ui: &Ui, t: &Tokens, x: egui::Rangef, y: f32) {
    ui.painter().hline(x, y - 0.5, t.hairline());
}

/// The id, the lane (a menu: one click moves the card), and edit, more and close.
fn top_bar(ui: &mut Ui, t: &Tokens, rect: Rect, card: &Card, title: Option<&str>) {
    let mut r = area(ui, rect, Layout::right_to_left(Align::Center));
    r.spacing_mut().item_spacing.x = 2.0;
    kit::icon_button(icons::X).show(&mut r);
    kit::icon_button(icons::DOTS).show(&mut r);
    kit::icon_button(PENCIL).show(&mut r);
    let buttons = r.min_rect().width() + space::LG;
    let left = Rect::from_min_max(rect.min, pos2(rect.right() - buttons, rect.bottom()));
    let mut l = area(ui, left, Layout::left_to_right(Align::Center));
    l.spacing_mut().item_spacing.x = space::MD;
    kit::text_line(&mut l, card.id, ty::MONO_SMALL, t.p.text_tertiary);
    match title {
        None => lane_pill(&mut l, t, card.lane),
        Some(title) => {
            kit::text_line(&mut l, title, ty::TITLE, t.p.text);
        }
    }
}

fn lane_pill(ui: &mut Ui, t: &Tokens, lane: &str) {
    let g = kit::galley(
        ui,
        lane,
        ty::SMALL.weight(Weight::Medium),
        t.tone_text(Tone::Info),
    );
    let size = vec2(g.size().x + 40.0, 22.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, radius::PILL, t.tone_bg(Tone::Info));
    p.circle_filled(
        pos2(rect.left() + 11.0, rect.center().y),
        3.0,
        t.tone(Tone::Info),
    );
    p.galley(
        pos2(rect.left() + 19.0, rect.center().y - g.size().y / 2.0),
        g,
        t.p.text,
    );
    kit::paint_icon(
        p,
        pos2(rect.right() - 12.0, rect.center().y),
        icons::CARET_DOWN,
        11.0,
        t.tone_text(Tone::Info),
    );
}

/// The assignee as one quiet button: a click opens the dwarf, or its Graveyard entry.
fn assignee_chip(ui: &mut Ui, t: &Tokens, owner: &Owner, hovered: bool) -> Response {
    let nobody = owner.presence == Presence::Nobody;
    let gone = owner.presence == Presence::Gone;
    let name = if nobody { "No owner" } else { owner.name };
    let name_color = if gone || nobody {
        t.p.text_secondary
    } else {
        t.p.text
    };
    let name_g = kit::galley(ui, name, ty::LABEL, name_color);
    let (state, tone) = presence(owner);
    let state_g = kit::galley(ui, state, ty::SMALL, t.p.text_tertiary);
    let assign_g = nobody.then(|| {
        kit::galley(
            ui,
            "Assign",
            ty::SMALL.weight(Weight::Medium),
            t.p.accent_text,
        )
    });
    let face = 24.0;
    let mut w = 4.0 + face + 8.0 + name_g.size().x + 10.0;
    if !nobody {
        w += 7.0 + 5.0 + state_g.size().x + 12.0;
    }
    if let Some(g) = &assign_g {
        w += g.size().x + 12.0;
    }
    let (rect, response) = ui.allocate_exact_size(vec2(w, 32.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(
        rect,
        radius::PILL,
        if hovered { t.p.active } else { t.p.hover },
    );
    let face_rect = Rect::from_min_size(
        pos2(rect.left() + 4.0, rect.center().y - face / 2.0),
        vec2(face, face),
    );
    match owner.presence {
        Presence::Nobody => {
            p.circle_stroke(
                face_rect.center(),
                face / 2.0 - 1.0,
                Stroke::new(1.0, t.p.border_strong),
            );
            kit::paint_icon(p, face_rect.center(), icons::PLUS, 13.0, t.p.text_tertiary);
        }
        Presence::Gone => {
            p.circle_filled(face_rect.center(), face / 2.0, t.p.sunken);
            kit::paint_icon(p, face_rect.center(), GHOST, 14.0, t.p.text_secondary);
        }
        _ => portrait(ui, t, face_rect, owner.name, false),
    }
    let p = ui.painter();
    let mut x = face_rect.right() + 8.0;
    let cy = rect.center().y;
    let name_w = name_g.size().x;
    p.galley(pos2(x, cy - name_g.size().y / 2.0), name_g, t.p.text);
    x += name_w + 10.0;
    if !nobody {
        if owner.presence == Presence::Parked {
            kit::paint_icon(p, pos2(x + 3.0, cy), icons::MOON, 11.0, t.p.text_tertiary);
        } else {
            p.circle_filled(pos2(x + 3.0, cy), 3.5, t.tone(tone));
        }
        x += 12.0;
        p.galley(pos2(x, cy - state_g.size().y / 2.0), state_g, t.p.text);
    }
    if let Some(g) = assign_g {
        p.galley(pos2(x, cy - g.size().y / 2.0), g, t.p.text);
    }
    response
}

fn presence(owner: &Owner) -> (&'static str, Tone) {
    match owner.presence {
        Presence::Working => ("working", Tone::Success),
        Presence::Asking => ("waiting on you", Tone::Attention),
        Presence::Parked => ("parked", Tone::Neutral),
        Presence::Gone => ("in the Graveyard", Tone::Neutral),
        Presence::Nobody => ("", Tone::Neutral),
    }
}

fn report_tone(kind: &str) -> Tone {
    if kind == "Question" {
        Tone::Attention
    } else {
        Tone::Success
    }
}

/// The brief, cut to `rows` lines with a "Show more" link when it's longer.
fn brief(ui: &mut Ui, t: &Tokens, text: &str, rows: usize) {
    let w = ui.available_width();
    let mut job = kit::job(ui.ctx(), text, ty::BODY, t.p.text_secondary, w);
    job.wrap.max_rows = rows;
    job.wrap.overflow_character = None;
    let g = ui.painter().layout_job(job);
    let cut = g.elided;
    let (rect, _) = ui.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
    ui.painter().galley(rect.min, g, t.p.text);
    if cut {
        ui.add_space(space::XS);
        kit::text_line(
            ui,
            "Show more",
            ty::SMALL.weight(Weight::Medium),
            t.p.accent_text,
        );
    }
}

/// Everything the first view hides, in one line.
fn summary(card: &Card) -> String {
    let mut parts: Vec<String> = card
        .labels
        .iter()
        .chain(card.tags)
        .map(|s| (*s).to_owned())
        .collect();
    match card.files.len() {
        0 => {}
        1 => parts.push("1 file".into()),
        n => parts.push(format!("{n} files")),
    }
    parts.push(format!("{} changes", card.history.len()));
    parts.join(" · ")
}

/// The hidden details as label and value rows.
fn facts(ui: &mut Ui, t: &Tokens, card: &Card, key_w: f32) {
    let fact = |ui: &mut Ui, key: &str, body: &mut dyn FnMut(&mut Ui)| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let (r, _) = ui.allocate_exact_size(vec2(key_w, 20.0), Sense::hover());
            ui.painter().text(
                pos2(r.left(), r.center().y),
                Align2::LEFT_CENTER,
                key,
                ty::SMALL.resolve(ui.ctx()),
                t.p.text_tertiary,
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                body(ui)
            });
        });
    };
    let chips = |ui: &mut Ui, items: &[&str]| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(space::XS, space::XS);
            for item in items {
                kit::pill(ui, Tone::Neutral, false, item);
            }
        });
    };
    fact(ui, "Labels", &mut |ui| chips(ui, card.labels));
    fact(ui, "Tags", &mut |ui| chips(ui, card.tags));
    fact(ui, "Made by", &mut |ui| {
        kit::text_line(ui, card.made, ty::UI, t.p.text_secondary);
    });
    if !card.files.is_empty() {
        fact(ui, "Files", &mut |ui| {
            for file in card.files {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::SM;
                    kit::icon_text(ui, IMAGE, 14.0, t.p.text_tertiary);
                    kit::text_line(ui, file, ty::UI, t.p.text_secondary);
                });
            }
        });
    }
    fact(ui, "History", &mut |ui| {
        for line in card.history {
            kit::text(ui, line, ty::UI, t.p.text_secondary);
        }
    });
}

fn author(card: &Card, who: Author) -> &'static str {
    match who {
        Author::Karl => "Karl",
        Author::Owner => card.owner.name,
    }
}

fn author_face(ui: &mut Ui, t: &Tokens, card: &Card, who: Author, d: f32) {
    match who {
        Author::Karl => {
            kit::avatar(ui, Face::Initials("K"), Tone::Neutral, d);
        }
        Author::Owner => {
            let (rect, _) = ui.allocate_exact_size(vec2(d, d), Sense::hover());
            portrait(ui, t, rect, card.owner.name, false);
        }
    }
}

fn receipt_line(ui: &mut Ui, t: &Tokens, s: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        kit::icon_text(ui, icons::CHECK, 12.0, t.p.text_tertiary);
        kit::text_line(ui, s, ty::SMALL, t.p.text_tertiary);
    });
}

/// A dwarf's pixel portrait on a round plate, like the farm's.
fn portrait(ui: &Ui, t: &Tokens, rect: Rect, name: &str, dim: bool) {
    let ctx = ui.ctx().clone();
    let id = egui::Id::new(("card-portrait", name));
    let texture = ctx
        .data_mut(|d| d.get_temp::<egui::TextureHandle>(id))
        .unwrap_or_else(|| {
            let look = Look::from_seed(dwarf::seed_of(name));
            let drawing = dwarf::draw(
                pos2(48.0, 89.0),
                64.0,
                &look,
                &dwarf::pose(Action::Still, 0.0),
                true,
                &Finish {
                    outline: 1.6,
                    ..Finish::INK
                },
            );
            let image = pixel::rasterize(
                &drawing.shapes,
                Rect::from_min_size(Pos2::ZERO, vec2(96.0, 96.0)),
                [96, 96],
                1,
            );
            let texture = ctx.load_texture(
                format!("card-portrait/{name}"),
                image,
                egui::TextureOptions::NEAREST,
            );
            ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
            texture
        });
    let p = ui.painter();
    p.circle_filled(rect.center(), rect.width() / 2.0, t.p.sunken);
    let uv = Rect::from_min_max(pos2(0.28, 0.2), pos2(0.72, 0.64));
    let tint = if dim {
        Color32::from_white_alpha(110)
    } else {
        Color32::WHITE
    };
    p.image(texture.id(), rect.shrink(1.0), uv, tint);
}

/// The top of Karl's attached screenshot, as a thumbnail that opens in the file viewer.
fn screenshot(ui: &mut Ui, t: &Tokens, width: f32) {
    let ctx = ui.ctx().clone();
    let id = egui::Id::new("card-shot");
    let texture = ctx
        .data_mut(|d| d.get_temp::<egui::TextureHandle>(id))
        .unwrap_or_else(|| {
            let image = image::open(SHOT).expect(SHOT).to_rgba8();
            let size = [image.width() as usize, image.height() as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
            let texture = ctx.load_texture("card-shot", image, egui::TextureOptions::LINEAR);
            ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
            texture
        });
    let [w, h] = texture.size();
    let shown = 0.62;
    let height = width * h as f32 * shown / w as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    ui.put(
        rect,
        egui::Image::new(egui::load::SizedTexture::new(texture.id(), rect.size()))
            .uv(Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, shown)))
            .corner_radius(CornerRadius::same(radius::MD)),
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(radius::MD),
        t.border(),
        StrokeKind::Outside,
    );
}

/// The comment box: one line until you type, with attach and send; pasted or dropped images
/// land in it.
fn composer(ui: &mut Ui, t: &Tokens, rect: Rect, to: &str) {
    let field = Rect::from_center_size(rect.center(), vec2(rect.width(), 44.0));
    let p = ui.painter();
    p.rect(
        field,
        CornerRadius::same(radius::LG),
        t.p.raised,
        Stroke::new(1.0, t.p.border),
        StrokeKind::Inside,
    );
    let mut l = area(
        ui,
        field.shrink2(vec2(14.0, 0.0)),
        Layout::left_to_right(Align::Center),
    );
    kit::text_line(
        &mut l,
        &format!("Comment to {to}. Paste or drop images"),
        ty::BODY,
        t.p.text_tertiary,
    );
    let mut r = area(
        ui,
        field.shrink2(vec2(6.0, 0.0)),
        Layout::right_to_left(Align::Center),
    );
    r.spacing_mut().item_spacing.x = 2.0;
    kit::button(Kind::Primary, "")
        .icon(icons::ARROW_UP)
        .force(kit::Force::Disabled)
        .show(&mut r);
    kit::icon_button(PAPERCLIP).show(&mut r);
}
