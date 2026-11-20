use super::*;
use crate::ui::test_util::{click_label, text_center};

fn fixture() -> StatusBar {
    StatusBar {
        working: 6,
        idle: 4,
        counts_hover: "6 working · 4 idle · 18 terminals".into(),
        updated: Some(("Updated 5s ago".into(), Tone::Neutral)),
        worktrees: Some("55 worktrees · 101 GB".into()),
        whip: WhipMode::DryRun,
        review: Some((2, 1)),
        closed: Some((3, false)),
        health: Some((2, Tone::Warning)),
        update: Some("1 merge not installed".into()),
        ..StatusBar::default()
    }
}

fn draw(bar: &StatusBar) -> impl FnMut(&mut Ui) -> StatusBarResponse {
    move |ui| {
        let rect = egui::Rect::from_min_size(pos2(0.0, 200.0), vec2(1200.0, HEIGHT));
        status_bar(&mut ui.new_child(UiBuilder::new().max_rect(rect)), bar)
    }
}

#[test]
fn plain_clicks_report_what_they_do() {
    let bar = fixture();
    for (label, click) in [
        ("Updated 5s ago", StatusClick::Refresh),
        ("Whip: dry run", StatusClick::Whip),
        ("2 to review · 1 need a look", StatusClick::Reviews),
    ] {
        let out = click_label(label, draw(&bar));
        assert_eq!(out.clicked, Some(click), "{label}");
    }
}

#[test]
fn menu_items_hand_back_their_responses() {
    let out = click_label("2 issues", draw(&fixture()));
    assert!(out.health.clicked());
    assert_eq!(out.clicked, None);
    assert!(out.worktrees.is_some() && out.update.is_some() && out.closed.is_some());
    let bare = StatusBar::default();
    let out = click_label("Healthy", draw(&bare));
    assert!(out.health.clicked());
    assert!(out.worktrees.is_none() && out.update.is_none() && out.closed.is_none());
}

#[test]
fn left_items_read_left_and_chores_right() {
    let ctx = egui::Context::default();
    let bar = fixture();
    let mut draw = draw(&bar);
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        draw(ui);
    });
    output.textures_delta.clear();
    let x = |label: &str| text_center(&output, label).expect(label).x;
    assert!(x("6 working") < x("4 idle"));
    assert!(x("4 idle") < x("Updated 5s ago"));
    assert!(x("Updated 5s ago") < x("55 worktrees · 101 GB"));
    assert!(x("55 worktrees · 101 GB") < x("Whip: dry run"));
    assert!(x("Whip: dry run") < x("Closed (3)"));
    assert!(x("Closed (3)") < x("2 to review · 1 need a look"));
    assert!(x("2 issues") < x("1 merge not installed"));
}

#[test]
fn labels() {
    assert_eq!(WhipMode::of(false, true), WhipMode::Off);
    assert_eq!(WhipMode::of(true, true).label(), "dry run");
    assert_eq!(WhipMode::of(true, false).label(), "live");
    assert_eq!(health_label(0), "Healthy");
    assert_eq!(health_label(1), "1 issue");
    assert_eq!(health_label(3), "3 issues");
    assert_eq!(review_label(2, 0), "2 to review");
    assert_eq!(review_label(0, 1), "0 to review · 1 need a look");
}

#[test]
fn updated_tones_follow_freshness() {
    assert_eq!(
        updated(Freshness::Fresh, Some(5_000)),
        ("Updated 5s ago".into(), Tone::Neutral)
    );
    assert_eq!(updated(Freshness::Fresh, None).1, Tone::Neutral);
    assert_eq!(
        updated(Freshness::Stale { age_ms: 12_000 }, Some(12_000)),
        ("Updated 12s ago".into(), Tone::Warning)
    );
    assert_eq!(
        updated(
            Freshness::Failing {
                age_ms: None,
                failures: 3
            },
            None
        ),
        ("No data from Orca yet".into(), Tone::Danger)
    );
}
