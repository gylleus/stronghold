use super::*;
use crate::linear::{Issue, State};
use crate::ui::test_util::click_label;

fn cache() -> Cache {
    Cache {
        fetched_at_ms: Some(0),
        issues: vec![Issue {
            identifier: "DEMO-7".into(),
            title: "Repair the bridge".into(),
            url: "https://linear.app/example/issue/DEMO-7".into(),
            description: None,
            state: State {
                name: "Started".into(),
                kind: "started".into(),
                color: None,
            },
            project: None,
            priority_label: "High".into(),
            updated_at: "2026-10-20".into(),
        }],
    }
}

#[test]
fn start_dwarf_returns_the_issue_without_sending_it() {
    let mut pane = LinearPane::default();
    assert_eq!(
        click_label("Start dwarf", |ui| pane.show(ui, &cache(), None, 60000)),
        Some(Action::StartDwarf("DEMO-7".into()))
    );
}

#[test]
fn clicking_send_to_king_returns_the_issue_key() {
    let mut pane = LinearPane::default();
    assert_eq!(
        click_label("Send to King", |ui| pane.show(ui, &cache(), None, 60000)),
        Some(Action::SendToKing("DEMO-7".into()))
    );
}

#[test]
fn issue_link_and_refresh_return_actions() {
    let mut pane = LinearPane::default();
    assert_eq!(
        click_label("Repair the bridge", |ui| pane.show(
            ui,
            &cache(),
            Some("offline"),
            60000
        )),
        Some(Action::Open(cache().issues[0].url.clone()))
    );
    assert_eq!(
        click_label("Refresh", |ui| pane.show(ui, &cache(), None, 60000)),
        Some(Action::Refresh)
    );
}

#[test]
fn selection_clears_a_filter_that_would_hide_the_issue() {
    let mut pane = LinearPane {
        filter: "missing".into(),
        ..Default::default()
    };
    pane.select("DEMO-7".into());
    assert!(pane.filter.is_empty());
    assert_eq!(
        click_label("Send to King", |ui| pane.show(ui, &cache(), None, 60000)),
        Some(Action::SendToKing("DEMO-7".into()))
    );
    assert!(!pane.scroll_to_selected);
}

#[test]
fn selected_issue_scrolls_into_view() {
    let ctx = egui::Context::default();
    let mut pane = LinearPane::default();
    let mut data = cache();
    let issue = data.issues[0].clone();
    data.issues = (0..40)
        .map(|n| crate::linear::Issue {
            identifier: format!("DEMO-{n}"),
            title: format!("Bridge {n}"),
            ..issue.clone()
        })
        .collect();
    pane.select("DEMO-35".into());
    let mut visible = false;
    for frame in 0..15 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500.0, 600.0),
                )),
                time: Some(frame as f64 / 10.0),
                ..Default::default()
            },
            |ui| {
                pane.show(ui, &data, None, 60000);
            },
        );
        if frame == 14 {
            visible = output.shapes.iter().any(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => {
                    text.galley.text() == "DEMO-35" && clipped.clip_rect.contains(text.pos)
                }
                _ => false,
            });
        }
        output.textures_delta.clear();
    }
    assert!(visible, "the selected issue is inside the scroll viewport");
}
