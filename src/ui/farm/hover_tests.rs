use eframe::egui::{self, Event, PointerButton, Pos2, Rect};

use super::{FarmResponse, FarmView, layout_tests};
use crate::model::{ClanSnapshot, Edge, EdgeKind, NodeId, NodeKind, NodeState};
use crate::ui::{clan_view::ClanView, test_util::text_center};

const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1280.0, 800.0));
const NAME: &str = "A dwarf with a very long name beyond forty characters · åäö 🛠 complete";

fn full_name_visible(output: &egui::FullOutput) -> bool {
    fn contains(shape: &egui::Shape) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.text() == NAME && !text.galley.elided,
            egui::Shape::Vec(shapes) => shapes.iter().any(contains),
            _ => false,
        }
    }
    output.shapes.iter().any(|shape| contains(&shape.shape))
}

struct Harness {
    ctx: egui::Context,
    farm: FarmView,
    clan: ClanView,
    snapshot: ClanSnapshot,
    time: f64,
}

impl Harness {
    fn new(kind: NodeKind, parked: bool) -> Self {
        let mut snapshot = layout_tests::snapshot();
        let mut node = layout_tests::node("subject", kind, Some("r1"), NodeState::Idle);
        node.label = NAME.into();
        node.parked_at_ms = parked.then_some(1);
        if kind == NodeKind::King {
            snapshot.nodes.retain(|n| n.kind != NodeKind::King);
        }
        if kind == NodeKind::Subagent {
            snapshot.edges.push(Edge {
                from: layout_tests::id("loose"),
                to: node.id.clone(),
                kind: EdgeKind::Subagent,
            });
        }
        snapshot.nodes.push(node);
        let mut clan = ClanView::new();
        clan.sync(&snapshot);
        let mut h = Self {
            ctx: egui::Context::default(),
            farm: FarmView::new(),
            clan,
            snapshot,
            time: 0.0,
        };
        h.frame(vec![]);
        assert!(!full_name_visible(&h.frame(vec![]).0));
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> (egui::FullOutput, FarmResponse) {
        self.time += 0.1;
        let mut response = None;
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(SCREEN),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |ui| response = Some(self.farm.show(ui, &self.snapshot, &mut self.clan)),
        );
        output.textures_delta.clear();
        (output, response.unwrap())
    }

    fn body(&self) -> Pos2 {
        layout_tests::dwarf(&layout_tests::scene(&self.snapshot), "subject").pos
    }

    fn assert_hover_and_click(&mut self, at: Pos2) {
        let id = NodeId("subject".into());
        let (_, response) = self.frame(vec![Event::PointerMoved(at)]);
        assert_eq!(response.hovered, Some(id.clone()));
        let shown = (0..7).any(|_| {
            let (output, _) = self.frame(vec![]);
            full_name_visible(&output)
        });
        assert!(shown, "full name must appear within 700 ms");
        assert!(self.clan.selection().is_empty(), "hover does not select");
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![button(true)]);
        let (_, response) = self.frame(vec![button(false)]);
        assert_eq!(response.clicked, Some(id.clone()));
        self.clan.click_node(&id, false);
        assert_eq!(self.clan.selected(), Some(id));
        self.frame(vec![Event::PointerGone]);
        assert!(!full_name_visible(&self.frame(vec![]).0));
    }
}

#[test]
fn every_dwarf_kind_shows_its_full_name_on_hover_and_remains_clickable() {
    for kind in [
        NodeKind::King,
        NodeKind::Coordinator,
        NodeKind::Attendant,
        NodeKind::Worker,
        NodeKind::Terminal,
        NodeKind::Envoy,
        NodeKind::Lorekeeper,
        NodeKind::Subagent,
    ] {
        let mut h = Harness::new(kind, false);
        h.assert_hover_and_click(h.body());
    }
}

#[test]
fn parked_dwarf_shows_its_full_name_on_hover_and_remains_clickable() {
    let mut h = Harness::new(NodeKind::Terminal, true);
    h.assert_hover_and_click(h.body());
}

#[test]
fn truncated_name_tag_is_also_a_hover_and_click_target() {
    for parked in [false, true] {
        for zoom in [1.0, 2.0] {
            let mut h = Harness::new(NodeKind::Terminal, parked);
            h.farm.camera.zoom_at(SCREEN, h.body(), zoom);
            let (output, _) = h.frame(vec![]);
            let tag = text_center(&output, &crate::model::truncate_label(NAME))
                .expect("compact name tag is drawn");
            h.assert_hover_and_click(tag);
        }
    }
}

#[test]
fn zoomed_dwarf_shows_its_full_name_at_its_screen_position() {
    let mut h = Harness::new(NodeKind::Worker, false);
    let body = h.body();
    h.farm.camera.zoom_at(SCREEN, body, 2.0);
    h.frame(vec![]);
    h.assert_hover_and_click(h.farm.camera.transform(SCREEN) * body);
}
