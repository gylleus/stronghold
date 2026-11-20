use super::*;
use crate::model::NodeId;
use crate::ui::test_util::{text_center, texts};

fn item(key: &str, group: Group, kind: NeedsKind, urgent: bool) -> NeedsItem {
    NeedsItem {
        key: key.into(),
        group,
        kind,
        title: format!("Title {key}"),
        subtitle: format!("Subtitle {key}"),
        since_ms: Some(0),
        urgent,
        target: NeedsTarget::Node(NodeId::terminal(key)),
    }
}

fn summary(items: Vec<NeedsItem>) -> NeedsSummary {
    NeedsSummary {
        urgent: items.iter().filter(|i| i.urgent).count(),
        items,
    }
}

/// The zero-state galley: the check icon and its label as one text.
fn nothing() -> String {
    format!("{}Nothing needs you", icons::CHECK)
}

/// Three items: two Envoy, one dwarf.
fn three() -> NeedsSummary {
    summary(vec![
        item("a", Group::Envoy, NeedsKind::Draft, false),
        item("b", Group::Envoy, NeedsKind::Ask, false),
        item("c", Group::Dwarf, NeedsKind::Question, false),
    ])
}

struct Harness {
    ctx: egui::Context,
    time: f64,
    summary: NeedsSummary,
}

impl Harness {
    fn new(summary: NeedsSummary) -> Self {
        Self {
            ctx: egui::Context::default(),
            time: 0.0,
            summary,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Option<NeedsTarget>) {
        self.time += 0.1;
        let mut picked = None;
        let summary = &self.summary;
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 800.0),
                )),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |ui| {
                ui.with_layout(Layout::right_to_left(egui::Align::Min), |ui| {
                    picked = needs_pill(ui, summary);
                });
            },
        );
        output.textures_delta.clear();
        (output, picked)
    }

    fn texts(&mut self) -> Vec<String> {
        texts(&self.frame(vec![]).0)
    }

    fn click(&mut self, label: &str) -> Option<NeedsTarget> {
        let at =
            text_center(&self.frame(vec![]).0, label).unwrap_or_else(|| panic!("missing {label}"));
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(at), button(true)]);
        self.frame(vec![button(false)]).1
    }

    fn key(&mut self, key: Key) -> Option<NeedsTarget> {
        self.frame(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }])
        .1
    }
}

#[test]
fn the_pill_reads_nothing_one_many_and_urgent() {
    for (summary, text) in [
        (summary(vec![]), &nothing()[..]),
        (
            summary(vec![item("a", Group::Envoy, NeedsKind::Draft, false)]),
            "1 needs you",
        ),
        (three(), "3 need you"),
        (
            summary(vec![
                item("a", Group::Envoy, NeedsKind::Stuck, true),
                item("b", Group::Envoy, NeedsKind::Draft, false),
                item("c", Group::Envoy, NeedsKind::Draft, false),
                item("d", Group::Dwarf, NeedsKind::Todo, false),
            ]),
            "4 need you · 1 urgent",
        ),
    ] {
        let texts = Harness::new(summary).texts();
        assert!(texts.iter().any(|t| t == text), "{text}: {texts:?}");
        assert!(!texts.iter().any(|t| t.contains("Envoy inbox")));
    }
}

#[test]
fn the_urgent_pill_is_danger_and_the_waiting_pill_warning() {
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let dark = ui.visuals().dark_mode;
        assert_eq!(colors(ui, 3, 0).0, severity_color(Severity::Warn, dark));
        assert_eq!(colors(ui, 3, 1).0, severity_color(Severity::Urgent, dark));
        assert_eq!(colors(ui, 3, 1).1, Color32::WHITE);
        assert_eq!(colors(ui, 0, 0).1, ui.visuals().weak_text_color());
    });
    output.textures_delta.clear();
}

#[test]
fn clicking_opens_the_pane_one_item_or_the_popover() {
    assert_eq!(
        Harness::new(summary(vec![])).click(&nothing()),
        Some(NeedsTarget::EnvoyPane)
    );
    let one = item("only", Group::Dwarf, NeedsKind::Gate, false);
    assert_eq!(
        Harness::new(summary(vec![one.clone()])).click("1 needs you"),
        Some(one.target)
    );

    let mut h = Harness::new(three());
    assert_eq!(h.click("3 need you"), None);
    assert!(
        egui::Popup::is_any_open(&h.ctx),
        "the app's global keys stand down"
    );
    let (output, _) = h.frame(vec![]);
    let messages = text_center(&output, "MESSAGES").expect("Messages section");
    let dwarves = text_center(&output, "DWARVES").expect("Dwarves section");
    assert!(messages.y < dwarves.y);
    assert!(text_center(&output, "Esc closes · ↑↓ and Enter work too").is_some());
    assert_eq!(
        h.click("Title c"),
        Some(NeedsTarget::Node(NodeId::terminal("c")))
    );
    assert!(!egui::Popup::is_any_open(&h.ctx), "picking a row closes it");
}

#[test]
fn arrows_enter_and_escape_drive_the_popover() {
    let mut h = Harness::new(three());
    h.click("3 need you");
    assert_eq!(h.key(Key::ArrowDown), None);
    assert_eq!(
        h.key(Key::Enter),
        Some(NeedsTarget::Node(NodeId::terminal("b")))
    );
    h.click("3 need you");
    assert!(h.texts().iter().any(|t| t == "Title a"));
    h.key(Key::Escape);
    assert!(!h.texts().iter().any(|t| t == "Title a"));
    assert!(!egui::Popup::is_any_open(&h.ctx));

    h.click("3 need you");
    assert_eq!(h.click("Open Envoy pane"), Some(NeedsTarget::EnvoyPane));
}

#[test]
fn the_pulse_starts_only_when_the_count_rises() {
    assert_eq!(pulse_start(None, 3, 1.0), None, "not on the first frame");
    assert_eq!(pulse_start(Some(3), 3, 1.0), None);
    assert_eq!(pulse_start(Some(3), 2, 1.0), None);
    assert_eq!(pulse_start(Some(2), 3, 1.5), Some(1.5));
}
