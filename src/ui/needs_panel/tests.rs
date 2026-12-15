use super::*;
use crate::{
    attention::needs::{NeedsInputs, collect},
    envoy::{drafts::ReplyTo, inbox::Inbox},
    ui::{envoy::DraftAction, envoy::DraftsPanel, test_util::text_center},
};
use std::collections::BTreeSet;

fn draft(id: &str, created_ms: i64) -> Draft {
    let mut draft = Draft::reply(
        ReplyTo {
            conversation: "C123".into(),
            ts: "1.000001".into(),
        },
        None,
        format!("Reply {id}"),
        "Avery asked".into(),
        created_ms,
    );
    draft.id = id.into();
    draft
}

struct Harness {
    ctx: egui::Context,
    time: f64,
    panel: NeedsPanel,
    drafts_panel: DraftsPanel,
    drafts: Vec<Draft>,
    entries: Vec<Entry>,
}

impl Harness {
    fn new(ids: &[&str]) -> Self {
        let drafts = ids
            .iter()
            .enumerate()
            .map(|(i, id)| draft(id, i as i64))
            .collect();
        Self {
            ctx: egui::Context::default(),
            time: 0.0,
            panel: NeedsPanel::default(),
            drafts_panel: DraftsPanel::default(),
            drafts,
            entries: Vec::new(),
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, PanelResponse) {
        self.time += 0.1;
        let empty = BTreeSet::new();
        let summary = collect(
            &NeedsInputs {
                dismissals: &Default::default(),
                drafts: &self.drafts,
                hidden_drafts: &empty,
                requests: &[],
                dismissed_requests: &empty,
                reports: &self.entries,
                asks: &EnvoyAsks::default(),
                snapshot: &ClanSnapshot::default(),
                gates: vec![],
            },
            0,
        );
        let mut response = PanelResponse::default();
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 900.0),
                )),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |ui| {
                response = self.panel.show(
                    ui.ctx(),
                    &summary,
                    EnvoyReview {
                        panel: &mut self.drafts_panel,
                        drafts: &self.drafts,
                        inbox: &Inbox::default(),
                        dry_run: true,
                    },
                    &self.entries,
                    &EnvoyAsks::default(),
                    &ClanSnapshot::default(),
                    None,
                );
            },
        );
        output.textures_delta.clear();
        (output, response)
    }

    /// A new area is laid out invisibly on its first frame, so this draws two.
    fn visible(&mut self, label: &str) -> bool {
        self.frame(vec![]);
        text_center(&self.frame(vec![]).0, label).is_some()
    }

    /// Presses and releases on `label` within 0.4 s; returns the release frame's response.
    fn click(&mut self, label: &str) -> PanelResponse {
        self.frame(vec![]);
        let at =
            text_center(&self.frame(vec![]).0, label).unwrap_or_else(|| panic!("missing {label}"));
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(at), button(true)]);
        self.frame(vec![button(false)]).1
    }

    fn wait(&mut self) {
        for _ in 0..7 {
            self.frame(vec![]);
        }
    }

    fn send(&mut self) -> Option<DraftAction> {
        self.click("Send").report.envoy_draft_action
    }
}

fn approves(action: Option<DraftAction>, id: &str) -> bool {
    matches!(action, Some(DraftAction::Approve { id: ref approved, .. }) if approved == id)
}

#[test]
fn send_waits_out_the_cooldown_after_the_panel_opens() {
    let mut h = Harness::new(&["d1"]);
    h.panel.open_at("draft:d1");
    assert_eq!(h.send(), None, "a click inside 600 ms of opening");
    h.wait();
    assert!(approves(h.send(), "d1"));
}

#[test]
fn keyboard_never_sends_from_the_panel() {
    let mut h = Harness::new(&["d1"]);
    h.panel.open_at("draft:d1");
    h.wait();
    for step in 0..12 {
        let key = [egui::Key::Tab, egui::Key::Enter, egui::Key::Space][step % 3];
        let press = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let (_, response) = h.frame(vec![press(true), press(false)]);
        assert_eq!(response.report.envoy_draft_action, None, "{key:?}");
    }
}

#[test]
fn next_replacement_reopen_and_revision_each_rearm_the_cooldown() {
    let mut h = Harness::new(&["d1", "d2", "d3"]);
    h.panel.open_at("draft:d1");
    assert!(h.visible("Needs you · 1 of 3"));
    h.wait();
    h.click("next ›");
    assert!(h.visible("Needs you · 2 of 3"));
    assert_eq!(h.send(), None, "right after next");
    h.wait();

    // d2 is sent elsewhere: d3 takes its place under the pointer.
    h.drafts[1].status = DraftStatus::Approved;
    assert!(h.visible("Needs you · 2 of 2"));
    assert_eq!(h.send(), None, "right after the replacement");
    h.wait();

    h.panel.close();
    h.panel.open_at("draft:d3");
    assert_eq!(h.send(), None, "right after reopening the same draft");
    h.wait();

    h.drafts[2].revision += 1;
    h.drafts[2].text = "Revised by the Envoy".into();
    assert_eq!(h.send(), None, "right after a revision under the same key");
    h.wait();
    assert!(approves(h.send(), "d3"));
}

#[test]
fn the_panel_closes_when_nothing_is_left_and_opens_drafts_in_the_pane() {
    let mut h = Harness::new(&["d1"]);
    h.panel.open_at("draft:d1");
    h.wait();
    let response = h.click("Open in Envoy pane");
    assert_eq!(response.report.open_envoy_draft.as_deref(), Some("d1"));
    assert!(!h.panel.is_open());

    h.panel.open_at("draft:d1");
    h.frame(vec![]);
    h.drafts[0].status = DraftStatus::Sent;
    h.frame(vec![]);
    assert!(!h.panel.is_open());
}

#[test]
fn the_panel_grows_past_its_first_frame_size() {
    let mut h = Harness::new(&["d1"]);
    h.drafts[0].text = "A longer reply.\n\n".repeat(12);
    h.panel.open_at("draft:d1");
    h.wait();
    let (output, _) = h.frame(vec![]);
    let footer = output.shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text() == "Open in Envoy pane" => {
            Some(c.clip_rect.contains(t.pos))
        }
        _ => None,
    });
    assert_eq!(
        footer,
        Some(true),
        "drawn inside the visible part of the panel"
    );
}

#[test]
fn ask_answers_wait_out_the_cooldown_on_open_and_under_a_popover() {
    let report = crate::agent_reports::envoy::ask_report(
        "Reply to Avery?",
        serde_json::json!({"thread": "C123:1791300000.000001"}),
        0,
    );
    let key = format!("report:{}", report.id);
    let mut h = Harness::new(&[]);
    h.entries.push(Entry {
        node_id: report.node_id.clone(),
        handle: String::new(),
        label: "Envoy".into(),
        slot: 0,
        queued_at_ms: 0,
        report: Some(report),
    });
    let answer = |h: &mut Harness| h.click("Ignore").report.envoy_answer;
    h.panel.open_at(&key);
    assert_eq!(answer(&mut h), None, "right after opening");
    h.wait();
    // A popover over the panel, picked or closed, uncovers buttons under the pointer.
    egui::Popup::open_id(&h.ctx, egui::Id::new("a popover"));
    h.frame(vec![]);
    assert_eq!(answer(&mut h), None, "right after a popover");
    h.wait();
    assert!(matches!(answer(&mut h), Some((_, _, a)) if a.answer == "ignore"));
}

#[test]
fn navigation_is_available_during_send_cooldown() {
    let mut h = Harness::new(&["d1"]);
    h.panel.open_at("draft:d1");
    assert_eq!(
        h.click("Open in Envoy pane")
            .report
            .open_envoy_draft
            .as_deref(),
        Some("d1")
    );
}

#[test]
fn dismiss_during_cooldown_does_not_answer_or_send() {
    let mut h = Harness::new(&["d1"]);
    h.panel.open_at("draft:d1");
    let r = h.click("Dismiss");
    assert_eq!(r.open, Some(NeedsTarget::Dismiss("draft:d1".into())));
    assert!(r.report.envoy_draft_action.is_none());
    assert!(r.report.envoy_answer.is_none());
    assert_eq!(h.drafts[0].status, DraftStatus::Pending);
}

#[test]
fn undo_notice_reports_only_the_requested_action() {
    let mut picked = (false, false);
    crate::ui::test_util::click_label("Undo", |ui| {
        let r = undo_notice(ui.ctx());
        if r.0 || r.1 {
            picked = r;
        }
    });
    assert_eq!(picked, (true, false));
}
