//! A card's owner as the Board shows it: its portrait and where it stands, on the tile and in
//! the opened card, and the dwarves Assign offers. A click follows B-2's rule
//! ([`owner_destination`]): the live dwarf, else its Graveyard entry.

use eframe::egui::{self, Color32, Pos2, Rect, Response, Sense, Stroke, Ui, pos2, vec2};

use crate::attention::navigation::{Destination, owner_destination};
use crate::board::Owner;
use crate::graveyard::watch::Plot;
use crate::model::{ClanSnapshot, Node, NodeKind, NodeState};
use crate::ui::dwarf::{self, Action, cutout::Finish, pixel};
use crate::ui::tokens::{self, Tone, Weight, height, radius, space, ty};
use crate::ui::{icons, kit};

/// The clan and the Graveyard, to find owners in.
#[derive(Clone, Copy, Default)]
pub struct Roster<'a> {
    snapshot: Option<&'a ClanSnapshot>,
    plot: Option<&'a Plot>,
}

/// Where an owner stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Presence<'a> {
    Live(&'a Node),
    /// In the Graveyard.
    Gone,
    /// Neither live nor buried: lost in a restart, or not started yet.
    Away,
}

impl<'a> Roster<'a> {
    pub fn new(snapshot: Option<&'a ClanSnapshot>, plot: &'a Plot) -> Self {
        Self {
            snapshot,
            plot: Some(plot),
        }
    }

    pub fn presence(&self, owner: &Owner) -> Presence<'a> {
        let empty = Plot::default();
        let plot = self.plot.unwrap_or(&empty);
        let to = owner_destination(self.snapshot, plot, &owner.name, owner.terminal.as_deref());
        match to {
            Destination::Live(id) => self
                .snapshot
                .and_then(|s| s.nodes.iter().find(|n| n.id == id))
                .map_or(Presence::Away, Presence::Live),
            Destination::Grave(_) => Presence::Gone,
            Destination::Missing => Presence::Away,
        }
    }

    /// The live dwarves a card can be assigned to, by name: terminals, coordinators and workers.
    pub fn dwarves(&self) -> Vec<&'a Node> {
        let mut dwarves: Vec<&Node> = self
            .snapshot
            .into_iter()
            .flat_map(|s| &s.nodes)
            .filter(|n| {
                n.live
                    && !n.is_history()
                    && n.terminal_handle.is_some()
                    && matches!(
                        n.kind,
                        NodeKind::Terminal | NodeKind::Coordinator | NodeKind::Worker
                    )
                    && Owner::of(n).is_some()
            })
            .collect();
        dwarves.sort_by_cached_key(|n| n.label.to_lowercase());
        dwarves
    }

    /// The dwarf at `node` (`term:<handle>`), as an owner: live, else from its grave.
    pub fn owner_of_node(&self, node: &str) -> Option<Owner> {
        let live = self
            .snapshot
            .into_iter()
            .flat_map(|s| &s.nodes)
            .find(|n| n.id.as_str() == node)
            .and_then(Owner::of);
        live.or_else(|| {
            let grave = self
                .plot?
                .graves
                .iter()
                .filter(|g| g.entry.node_id == node)
                .max_by_key(|g| g.entry.died_at_ms)?;
            let name = grave
                .entry
                .name
                .clone()
                .unwrap_or(grave.entry.label.clone());
            Some(Owner {
                name,
                terminal: node.strip_prefix("term:").map(str::to_owned),
            })
        })
    }

    /// The seed of `node`'s face in the hold: its own, or a risen dwarf's from before it died.
    fn face(&self, node: &Node) -> (u64, bool) {
        match self.snapshot.and_then(|s| s.risen.get(&node.id)) {
            Some(risen) => (dwarf::seed_of(&risen.original_node_id), true),
            None => (dwarf::seed_of(node.id.as_str()), false),
        }
    }
}

/// What an owner is doing, in a few words, and the dot's tone.
pub fn state(presence: Presence<'_>) -> (&'static str, Tone) {
    match presence {
        Presence::Live(node) if node.is_parked() => ("parked", Tone::Neutral),
        Presence::Live(node) => {
            let words = match node.state {
                NodeState::Working => "working",
                NodeState::Idle => "idle",
                NodeState::NeedsInput => "waiting on you",
                NodeState::Stalled => "stalled",
                NodeState::Done => "done",
                NodeState::Failed => "failed",
            };
            (words, kit::state_tone(node.state))
        }
        Presence::Gone => ("in the Graveyard", Tone::Neutral),
        Presence::Away => ("not running", Tone::Neutral),
    }
}

/// What a click on the owner does, for its tooltip.
pub fn opens(owner: &Owner, presence: Presence<'_>) -> String {
    match presence {
        Presence::Live(node) if node.state == NodeState::NeedsInput => {
            format!("Open {} at the question", owner.name)
        }
        Presence::Live(_) => format!("Open {}", owner.name),
        Presence::Gone => format!("Open {}'s Graveyard entry", owner.name),
        Presence::Away => format!("{} isn't running", owner.name),
    }
}

/// The owner's face on a round plate in `rect`: its portrait from the hold, dimmed when it isn't
/// running, or a ghost when it's in the Graveyard.
pub fn paint_face(ui: &Ui, rect: Rect, roster: &Roster<'_>, owner: &Owner) {
    let t = tokens::of(ui);
    let p = ui.painter();
    let presence = roster.presence(owner);
    p.circle_filled(rect.center(), rect.width() / 2.0, t.p.sunken);
    let (kind, seed, risen, agent, dim) = match presence {
        Presence::Gone => {
            let glyph = rect.width() * 0.58;
            kit::paint_icon(p, rect.center(), icons::GHOST, glyph, t.p.text_secondary);
            return;
        }
        Presence::Live(node) => {
            let (seed, risen) = roster.face(node);
            (node.kind, seed, risen, node.agent.as_ref(), false)
        }
        Presence::Away => {
            let id = owner
                .terminal
                .as_deref()
                .map(crate::model::NodeId::terminal);
            let seed = dwarf::seed_of(id.as_ref().map_or(owner.name.as_str(), |id| id.as_str()));
            (NodeKind::Terminal, seed, false, None, true)
        }
    };
    let mut look = crate::ui::farm::node_look(kind, seed, agent);
    if risen {
        look = look.risen();
    }
    let texture = portrait(ui.ctx(), &look);
    let uv = Rect::from_min_max(pos2(0.28, 0.2), pos2(0.72, 0.64));
    let tint = if dim {
        Color32::from_white_alpha(110)
    } else {
        Color32::WHITE
    };
    p.image(texture.id(), rect.shrink(1.0), uv, tint);
}

/// A dwarf's still portrait, drawn once per look like the hold's.
fn portrait(ctx: &egui::Context, look: &dwarf::Look) -> egui::TextureHandle {
    let key = format!("{look:?}");
    let id = egui::Id::new(("board-face", &key));
    if let Some(texture) = ctx.data_mut(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return texture;
    }
    let drawing = dwarf::draw(
        pos2(48.0, 89.0),
        64.0,
        look,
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
        format!("board-face/{key}"),
        image,
        egui::TextureOptions::NEAREST,
    );
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}

/// The state dot, or the moon of a parked dwarf, centred on `at`.
fn paint_state(ui: &Ui, at: Pos2, presence: Presence<'_>) {
    let t = tokens::of(ui);
    match presence {
        Presence::Live(node) if node.is_parked() => {
            kit::paint_icon(ui.painter(), at, icons::MOON, 11.0, t.p.text_tertiary);
        }
        Presence::Live(_) => {
            let (_, tone) = state(presence);
            ui.painter().circle_filled(at, 3.5, t.tone(tone));
        }
        Presence::Gone | Presence::Away => {}
    }
}

/// A tile's owner portrait's width and height.
pub const TILE_FACE: f32 = 20.0;

/// The owner on a tile, centred on `center`: a small portrait with its state dot. Returns its
/// rect.
pub fn tile_face(ui: &Ui, center: Pos2, roster: &Roster<'_>, owner: &Owner) -> Rect {
    let rect = Rect::from_center_size(center, vec2(TILE_FACE, TILE_FACE));
    paint_face(ui, rect, roster, owner);
    let presence = roster.presence(owner);
    if matches!(presence, Presence::Live(_)) {
        let t = tokens::of(ui);
        let at = rect.right_bottom() - vec2(2.5, 2.5);
        ui.painter().circle_filled(at, 4.5, t.p.raised);
        paint_state(ui, at, presence);
    }
    rect
}

/// The assignee in the side panel: a larger portrait, the name and where it stands. A click opens
/// the dwarf; with no owner it reads "No owner" and a click assigns one.
pub fn block(ui: &mut Ui, roster: &Roster<'_>, owner: Option<&Owner>) -> Response {
    let t = tokens::of(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
    let hovered = response.hovered();
    let fill = if hovered { t.p.active } else { t.p.hover };
    ui.painter().rect_filled(rect, radius::LG, fill);
    let face = Rect::from_center_size(pos2(rect.left() + 28.0, rect.center().y), vec2(36.0, 36.0));
    let x = face.right() + space::MD;
    let Some(owner) = owner else {
        ui.painter().circle_stroke(
            face.center(),
            face.width() / 2.0 - 1.0,
            Stroke::new(1.0, t.p.border_strong),
        );
        kit::paint_icon(
            ui.painter(),
            face.center(),
            icons::PLUS,
            15.0,
            t.p.text_tertiary,
        );
        let name = kit::galley(ui, "No owner", ty::LABEL, t.p.text_secondary);
        ui.painter()
            .galley(pos2(x, rect.center().y - 17.0), name, t.p.text);
        let assign = kit::galley(
            ui,
            "Assign",
            ty::SMALL.weight(Weight::Medium),
            t.p.accent_text,
        );
        ui.painter()
            .galley(pos2(x, rect.center().y + 1.0), assign, t.p.text);
        return response.on_hover_text("Pick the dwarf that drives this card");
    };
    paint_face(ui, face, roster, owner);
    let presence = roster.presence(owner);
    let name_color = match presence {
        Presence::Live(_) => t.p.text,
        Presence::Gone | Presence::Away => t.p.text_secondary,
    };
    let name = elided(
        ui,
        &owner.name,
        ty::LABEL,
        name_color,
        rect.right() - 30.0 - x,
    );
    ui.painter()
        .galley(pos2(x, rect.center().y - 17.0), name, t.p.text);
    let (words, _) = state(presence);
    let mut line_x = x;
    if matches!(presence, Presence::Live(_)) {
        paint_state(ui, pos2(x + 4.0, rect.center().y + 9.0), presence);
        line_x += 12.0;
    }
    let line = kit::galley(ui, words, ty::SMALL, t.p.text_tertiary);
    ui.painter()
        .galley(pos2(line_x, rect.center().y + 1.0), line, t.p.text);
    if !matches!(presence, Presence::Away) {
        let color = if hovered {
            t.p.text_secondary
        } else {
            t.p.text_tertiary
        };
        let at = pos2(rect.right() - 18.0, rect.center().y);
        kit::paint_icon(ui.painter(), at, icons::ARROW_SQUARE_OUT, 15.0, color);
    }
    if response.has_focus() {
        kit::focus_ring(ui, rect, radius::LG);
    }
    response.on_hover_text(opens(owner, presence))
}

/// The assignee as one pill, for a narrow card: portrait, name and state. A click opens the
/// dwarf; with no owner it reads "No owner · Assign".
pub fn chip(ui: &mut Ui, roster: &Roster<'_>, owner: Option<&Owner>) -> Response {
    let t = tokens::of(ui);
    let presence = owner.map(|o| roster.presence(o));
    let name = owner.map_or("No owner", |o| o.name.as_str());
    let name_color = match presence {
        Some(Presence::Live(_)) => t.p.text,
        _ => t.p.text_secondary,
    };
    let name_g = kit::galley(ui, name, ty::LABEL, name_color);
    let tail = match presence {
        Some(presence) => kit::galley(ui, state(presence).0, ty::SMALL, t.p.text_tertiary),
        None => kit::galley(
            ui,
            "Assign",
            ty::SMALL.weight(Weight::Medium),
            t.p.accent_text,
        ),
    };
    let dot = matches!(presence, Some(Presence::Live(_)));
    let face = 24.0;
    let width = 4.0
        + face
        + space::SM
        + name_g.size().x
        + space::MD
        + if dot { 12.0 } else { 0.0 }
        + tail.size().x
        + space::MD;
    let width = width.min(ui.available_width());
    let (rect, response) = ui.allocate_exact_size(vec2(width, height::LG), Sense::click());
    let fill = if response.hovered() {
        t.p.active
    } else {
        t.p.hover
    };
    ui.painter().rect_filled(rect, radius::PILL, fill);
    let face_rect = Rect::from_min_size(
        pos2(rect.left() + 4.0, rect.center().y - face / 2.0),
        vec2(face, face),
    );
    match owner {
        Some(owner) => paint_face(ui, face_rect, roster, owner),
        None => {
            let p = ui.painter();
            p.circle_stroke(
                face_rect.center(),
                face / 2.0 - 1.0,
                Stroke::new(1.0, t.p.border_strong),
            );
            kit::paint_icon(p, face_rect.center(), icons::PLUS, 13.0, t.p.text_tertiary);
        }
    }
    let cy = rect.center().y;
    let mut x = face_rect.right() + space::SM;
    let name_w = name_g.size().x;
    ui.painter()
        .galley(pos2(x, cy - name_g.size().y / 2.0), name_g, t.p.text);
    x += name_w + space::MD;
    if let Some(presence) = presence.filter(|_| dot) {
        paint_state(ui, pos2(x + 3.0, cy), presence);
        x += 12.0;
    }
    ui.painter()
        .galley(pos2(x, cy - tail.size().y / 2.0), tail, t.p.text);
    if response.has_focus() {
        kit::focus_ring(ui, rect, radius::PILL);
    }
    match (owner, presence) {
        (Some(owner), Some(presence)) => response.on_hover_text(opens(owner, presence)),
        _ => response.on_hover_text("Pick the dwarf that drives this card"),
    }
}

/// The Assign menu under `anchor`: the live dwarves, and No owner when the card has one. Returns
/// the pick: `Some(None)` takes the owner away.
pub fn assign_menu(
    anchor: &Response,
    id: egui::Id,
    roster: &Roster<'_>,
    current: Option<&Owner>,
) -> Option<Option<Owner>> {
    let mut picked = None;
    egui::Popup::menu(anchor)
        .id(id)
        .frame(kit::popover_frame(&anchor.ctx))
        .width(260.0)
        .show(|ui| {
            ui.set_min_width(260.0);
            let t = tokens::of(ui);
            let dwarves = roster.dwarves();
            if dwarves.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(space::MD);
                    kit::text_line(ui, "No live dwarves", ty::SMALL, t.p.text_tertiary);
                });
            }
            egui::ScrollArea::vertical()
                .max_height(kit::SELECT_MAX_HEIGHT)
                .show(ui, |ui| {
                    for node in dwarves {
                        let Some(owner) = Owner::of(node) else {
                            continue;
                        };
                        let on = current.is_some_and(|c| c.name == owner.name);
                        if dwarf_row(ui, roster, &owner, on).clicked() {
                            ui.close();
                            if !on {
                                picked = Some(Some(owner));
                            }
                        }
                    }
                });
            if current.is_some() {
                ui.add_space(space::XS);
                kit::hairline(ui);
                ui.add_space(space::XS);
                if kit::menu_item(ui, Some(icons::X), "No owner", None, false).clicked() {
                    ui.close();
                    picked = Some(None);
                }
            }
        });
    picked
}

/// One dwarf in the Assign menu: portrait, name, and where it stands.
fn dwarf_row(ui: &mut Ui, roster: &Roster<'_>, owner: &Owner, on: bool) -> Response {
    let t = tokens::of(ui);
    let width = ui.available_width().max(200.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height::ROW), Sense::click());
    if response.hovered() || on {
        ui.painter().rect_filled(rect, radius::SM, t.p.hover);
    }
    let face = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(22.0, 22.0));
    paint_face(ui, face, roster, owner);
    let presence = roster.presence(owner);
    let (words, _) = state(presence);
    let words = kit::galley(ui, words, ty::SMALL, t.p.text_tertiary);
    let words_x = rect.right() - space::MD - words.size().x;
    let name_x = face.right() + space::MD;
    let name = elided(
        ui,
        &owner.name,
        ty::UI,
        t.p.text,
        words_x - space::MD - name_x,
    );
    let cy = rect.center().y;
    ui.painter()
        .galley(pos2(name_x, cy - name.size().y / 2.0), name, t.p.text);
    ui.painter()
        .galley(pos2(words_x, cy - words.size().y / 2.0), words, t.p.text);
    if on {
        let at = pos2(words_x - space::MD - 6.0, cy);
        kit::paint_icon(ui.painter(), at, icons::CHECK, 13.0, t.p.accent_text);
    }
    response
}

/// One line of text cut with `…` to `width`.
fn elided(
    ui: &Ui,
    text: &str,
    font: tokens::Font,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = kit::job(ui.ctx(), text, font, color, width.max(20.0));
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    ui.painter().layout_job(job)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NodeId;

    fn node(handle: &str, label: &str, kind: NodeKind) -> Node {
        Node {
            id: NodeId::terminal(handle),
            kind,
            label: label.into(),
            terminal_handle: Some(handle.into()),
            live: true,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: None,
            worktree_path: None,
            branch: None,
            last_output_ms: None,
            preview: None,
            status_summary: None,
            mission: None,
            state: NodeState::Working,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: None,
        }
    }

    #[test]
    fn owners_are_found_live_parked_gone_or_away() {
        let mut snapshot = ClanSnapshot::default();
        snapshot.nodes = vec![
            node("t1", "Ulf", NodeKind::Terminal),
            node("t2", "Solveig", NodeKind::Coordinator),
            node("t3", "term_t3", NodeKind::Terminal),
            node("t4", "Helper", NodeKind::Subagent),
        ];
        snapshot.nodes[0].state = NodeState::NeedsInput;
        snapshot.nodes[1].parked_at_ms = Some(1);
        let plot = Plot::default();
        let roster = Roster::new(Some(&snapshot), &plot);
        let ulf = Owner {
            name: "Ulf".into(),
            terminal: Some("gone".into()),
        };
        let Presence::Live(found) = roster.presence(&ulf) else {
            panic!("Ulf is live by name")
        };
        assert_eq!(found.id, NodeId::terminal("t1"));
        assert_eq!(
            state(roster.presence(&ulf)),
            ("waiting on you", Tone::Attention)
        );
        assert_eq!(
            opens(&ulf, roster.presence(&ulf)),
            "Open Ulf at the question"
        );
        let solveig = Owner::of(&snapshot.nodes[1]).unwrap();
        assert_eq!(solveig.terminal.as_deref(), Some("t2"));
        assert_eq!(state(roster.presence(&solveig)).0, "parked");
        let bob = Owner {
            name: "Bob".into(),
            terminal: None,
        };
        assert_eq!(roster.presence(&bob), Presence::Away);
        assert_eq!(opens(&bob, Presence::Away), "Bob isn't running");
        // Nameless terminals and subagents can't own cards.
        let names: Vec<_> = roster.dwarves().iter().map(|n| n.label.as_str()).collect();
        assert_eq!(names, ["Solveig", "Ulf"]);
    }
}
