use eframe::egui::{self, Event, PointerButton, Pos2, Rect};

use super::{FarmResponse, FarmView, layout_tests};
use crate::model::{ClanSnapshot, Edge, EdgeKind, NodeId, NodeKind, NodeState};
use crate::ui::{clan_view::ClanView, test_util::text_center};

const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1280.0, 800.0));
const NAME: &str = "A dwarf with a very long name beyond forty characters · åäö 🛠 complete";

#[test]
fn resting_header_collapses_to_a_count_chip_and_expands_again() {
    let mut h = Harness::new(NodeKind::Terminal, true);
    h.farm.set_reduce_motion(true);
    for (label, collapsed) in [("▾ Resting area · 1", true), ("▸ 💤 1", false)] {
        let output = h.frame(vec![]).0;
        let at = text_center(&output, label).expect("rest toggle is visible");
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.frame(vec![Event::PointerMoved(at)]);
        h.frame(vec![button(true)]);
        let (_, response) = h.frame(vec![button(false)]);
        assert_eq!(h.farm.rooms().resting_collapsed, collapsed);
        assert!(
            !response.clicked_empty,
            "toggle must not clear the selection"
        );
        assert!(response.clicked.is_none());
        h.frame(vec![]);
        assert_eq!(
            h.farm
                .dwarf_order(&h.snapshot, &h.clan)
                .contains(&NodeId("subject".into())),
            !collapsed
        );
    }
}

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
        snapshot.inspector_enabled = kind == NodeKind::Inspector;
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
        if kind == NodeKind::Inspector {
            h.farm.set_reduce_motion(true);
        }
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
        NodeKind::Inspector,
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
fn wrapped_long_objective_tag_is_also_a_hover_and_click_target() {
    for parked in [false, true] {
        for zoom in [1.0, 2.0] {
            let mut h = Harness::new(NodeKind::Terminal, parked);
            h.farm.camera.zoom_at(SCREEN, h.body(), zoom);
            let (output, _) = h.frame(vec![]);
            let tag = text_center(&output, NAME).expect("compact name tag is drawn");
            h.assert_hover_and_click(tag);
        }
    }
}

#[test]
fn both_rows_of_a_full_dwarf_name_are_hover_and_click_targets() {
    for parked in [false, true] {
        for zoom in [1.0, 2.0] {
            for row in 0..2 {
                let mut h = Harness::new(NodeKind::Terminal, parked);
                h.farm.set_reduce_motion(true);
                h.snapshot
                    .nodes
                    .iter_mut()
                    .find(|n| n.id.as_str() == "subject")
                    .unwrap()
                    .label = "Master Nameplate".into();
                h.clan.sync(&h.snapshot);
                h.farm.camera.zoom_at(SCREEN, h.body(), zoom);
                let (output, _) = h.frame(vec![]);
                fn find(shape: &egui::Shape) -> Option<&egui::epaint::TextShape> {
                    match shape {
                        egui::Shape::Text(t)
                            if t.galley.text().replace('\n', " ") == "Master Nameplate" =>
                        {
                            Some(t)
                        }
                        egui::Shape::Vec(shapes) => shapes.iter().find_map(find),
                        _ => None,
                    }
                }
                let text = output
                    .shapes
                    .iter()
                    .find_map(|s| find(&s.shape))
                    .expect("full name tag");
                assert!(!text.galley.elided);
                if zoom == 1.0 {
                    assert_eq!(text.galley.rows.len(), 2);
                }
                let at = text.pos
                    + text.galley.rows[row.min(text.galley.rows.len() - 1)]
                        .rect()
                        .center()
                        .to_vec2();
                let id = NodeId("subject".into());
                assert_eq!(
                    h.frame(vec![Event::PointerMoved(at)]).1.hovered,
                    Some(id.clone())
                );
                let button = |pressed| Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                h.frame(vec![button(true)]);
                assert_eq!(h.frame(vec![button(false)]).1.clicked, Some(id));
            }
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

#[test]
fn compact_hold_keeps_report_summaries_in_hover_and_only_paints_badges() {
    for kind in ["done", "question", "blocked"] {
        let mut h = Harness::new(NodeKind::Terminal, false);
        h.farm.set_reduce_motion(true);
        let summary = "Verdict: tuning is finished.";
        let report = crate::agent_reports::Report::new(
            &serde_json::json!({"kind": kind, "summary": summary}),
            crate::review::mark::Origin {
                terminal_handle: Some("subject".into()),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        let badge = report.badge();
        let entry = crate::attention::Entry {
            node_id: "subject".into(),
            handle: "subject".into(),
            label: NAME.into(),
            slot: 0,
            queued_at_ms: 1,
            report: Some(report),
        };
        h.snapshot.add_king();
        h.snapshot.apply_reports(std::slice::from_ref(&entry));
        h.clan.sync(&h.snapshot);
        h.farm.set_attention(&[entry]);
        h.frame(vec![]);
        // Question/blocked reports can move the dwarf to the input landing.
        h.time += 5.0;
        let (output, _) = h.frame(vec![]);
        assert!(
            text_center(&output, summary).is_none(),
            "summary must not be a permanent caption"
        );
        assert!(
            text_center(&output, badge).is_some(),
            "report badge remains visible"
        );
        let tag = text_center(&output, NAME).unwrap();
        h.frame(vec![Event::PointerMoved(tag)]);
        assert!(
            (0..7).any(|_| text_center(&h.frame(vec![]).0, summary).is_some()),
            "{kind} report is still readable on hover"
        );
        h.assert_hover_and_click(tag);
        let (output, _) = h.frame(vec![]);
        assert!(
            text_center(&output, summary).is_none(),
            "selecting a dwarf must not leave its report visible after hover ends"
        );
        assert!(
            text_center(&output, badge).is_some(),
            "selecting a dwarf must preserve its report badge"
        );
    }
}

#[test]
fn long_objective_tags_wrap_then_ellipsize() {
    let mut h = Harness::new(NodeKind::Terminal, false);
    let (output, _) = h.frame(vec![]);
    fn check(shape: &egui::Shape) -> bool {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == NAME => {
                assert!(text.galley.elided);
                assert_eq!(
                    text.galley.rows.len(),
                    2,
                    "long objectives must stay within two rows"
                );
                true
            }
            egui::Shape::Vec(shapes) => shapes.iter().any(check),
            _ => false,
        }
    }
    assert!(output.shapes.iter().any(|s| check(&s.shape)));
}

fn name_galley(output: &egui::FullOutput, name: &str) -> std::sync::Arc<egui::Galley> {
    fn find(shape: &egui::Shape, name: &str) -> Option<std::sync::Arc<egui::Galley>> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == name => Some(text.galley.clone()),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, name)),
            _ => None,
        }
    }
    output
        .shapes
        .iter()
        .find_map(|shape| find(&shape.shape, name))
        .expect("name tag is visible")
}

#[test]
fn screen_space_name_tags_keep_the_holds_custom_palette() {
    let mut h = Harness::new(NodeKind::Terminal, false);
    h.farm.set_reduce_motion(true);
    h.farm.set_art(&super::ArtSettings {
        palette: "hex:264653-2a9d8f-e9c46a".into(),
        ..Default::default()
    });
    let anchor = text_center(&h.frame(vec![]).0, NAME).unwrap();
    h.farm.camera.zoom_at(SCREEN, anchor, 2.0);
    let galley = name_galley(&h.frame(vec![]).0, NAME);
    let color = galley.job.sections[0].format.color;
    assert!(
        [
            egui::Color32::from_rgb(0x26, 0x46, 0x53),
            egui::Color32::from_rgb(0x2a, 0x9d, 0x8f),
            egui::Color32::from_rgb(0xe9, 0xc4, 0x6a),
        ]
        .contains(&color)
    );
}

#[test]
fn all_tagged_dwarf_kinds_reveal_their_name_with_zoom_including_parked_dwarves() {
    for kind in [
        NodeKind::Worker,
        NodeKind::Terminal,
        NodeKind::Coordinator,
        NodeKind::Attendant,
        NodeKind::Envoy,
        NodeKind::Lorekeeper,
        NodeKind::Inspector,
        NodeKind::Subagent,
    ] {
        for parked in [false, true] {
            // Subagents have a name tag only when parked.
            if kind == NodeKind::Subagent && !parked {
                continue;
            }
            let mut h = Harness::new(kind, parked);
            h.farm.set_reduce_motion(true);
            if kind == NodeKind::Subagent {
                // Detached parked subagents have their own bed and name tag.
                h.snapshot.edges.retain(|e| e.to.as_str() != "subject");
                h.clan.sync(&h.snapshot);
            }
            if !parked && matches!(kind, NodeKind::Coordinator | NodeKind::Attendant) {
                h.snapshot
                    .nodes
                    .iter_mut()
                    .find(|n| n.id.as_str() == "subject")
                    .unwrap()
                    .state = NodeState::NeedsInput;
                h.clan.sync(&h.snapshot);
            }
            let name = if kind == NodeKind::Envoy && !parked {
                "Envoy"
            } else {
                NAME
            };
            let anchor = text_center(&h.frame(vec![]).0, name)
                .unwrap_or_else(|| panic!("tag at fit: {kind:?}, parked {parked}"));
            let mut previous = 0;
            for zoom in [1.0, 2.0, 4.0, 8.0] {
                h.farm.camera = super::Camera::default();
                h.farm.camera.zoom_at(SCREEN, anchor, zoom);
                let output = h.frame(vec![]).0;
                let galley = name_galley(&output, name);
                assert!(galley.rows.len() <= 2);
                let visible: usize = galley.rows.iter().map(|row| row.glyphs.len()).sum();
                assert!(
                    visible >= previous,
                    "{kind:?}, parked {parked}, zoom {zoom}"
                );
                if zoom == 8.0 {
                    assert!(!galley.elided, "{kind:?}, parked {parked}");
                }
                previous = visible;
            }
        }
    }
}

#[test]
fn terminal_object_names_expand_with_zoom_and_keep_full_name_hover() {
    for zoom in [1.0, 2.0, 4.0, 8.0] {
        let mut h = Harness::new(NodeKind::Terminal, false);
        let mut object = layout_tests::node("plain", NodeKind::Terminal, None, NodeState::Idle);
        object.label = NAME.into();
        h.snapshot.objects.push(object);
        let scene = layout_tests::scene(&h.snapshot);
        let body = scene.rect.right_top() + egui::vec2(-22.0, 12.0) * scene.px;
        h.farm.camera.zoom_at(SCREEN, body, zoom);
        let output = h.frame(vec![]).0;
        // Both the dwarf and the object use NAME; the object is painted first.
        let galley = name_galley(&output, NAME);
        assert_eq!(galley.rows.len(), 1);
        if zoom == 1.0 {
            assert!(galley.elided);
        }
        if zoom == 8.0 {
            assert!(!galley.elided);
        }
        let at = h.farm.camera.transform(SCREEN) * body;
        h.frame(vec![Event::PointerMoved(at)]);
        assert!((0..7).any(|_| full_name_visible(&h.frame(vec![]).0)));
    }
}

#[test]
fn plain_lanterns_have_command_labels_can_be_hidden_and_never_enter_cycling() {
    let mut h = Harness::new(NodeKind::Terminal, false);
    let mut object = layout_tests::node("plain", NodeKind::Terminal, None, NodeState::Idle);
    object.label = "cloudflared".into();
    h.snapshot.objects.push(object);
    let (output, _) = h.frame(vec![]);
    assert!(text_center(&output, "cloudflared").is_some());
    assert!(
        !h.farm
            .dwarf_order(&h.snapshot, &h.clan)
            .contains(&NodeId("plain".into()))
    );
    h.farm.hide_plain_terminals = true;
    let (output, _) = h.frame(vec![]);
    assert!(text_center(&output, "cloudflared").is_none());
}

#[test]
fn separate_piles_keep_spend_details_and_dashboard_in_hover() {
    let mut h = Harness::new(NodeKind::Terminal, false);
    h.farm.set_reduce_motion(true);
    h.farm.set_weekly_shipments(5);
    h.farm.spend = std::sync::Arc::new(crate::spend::Snapshot {
        days: [(
            crate::spend::today(),
            crate::spend::Day {
                tokens: crate::claude::TokenCounts {
                    output: 1_500_000,
                    ..Default::default()
                },
                ..Default::default()
            },
        )]
        .into(),
        ..Default::default()
    });
    h.frame(vec![]);
    let output = h.frame(vec![]).0;
    assert!(
        text_center(&output, "1.5M").is_some(),
        "gold keeps its separate output-token headline"
    );
    let at = text_center(&output, "5").expect("weekly shipped headline is visible");
    h.frame(vec![Event::PointerMoved(at)]);
    let mut output = h.frame(vec![]).0;
    for _ in 0..10 {
        output = h.frame(vec![]).0;
    }
    assert!(text_center(&output, "5 shipped this week").is_some());
    assert!(text_center(&output, "1.5M output tokens · 1.5M all tokens").is_some());
    let at = text_center(&output, "Explore token usage").expect("usage dashboard stays accessible");
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(at)]);
    h.frame(vec![button(true)]);
    let (_, response) = h.frame(vec![button(false)]);
    assert!(h.farm.gold_open);
    assert!(!response.clicked_empty);
    assert!(response.clicked.is_none());
}
