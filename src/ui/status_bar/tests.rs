use super::*;
use crate::ui::test_util::{after_clicks, click_label, click_labels, text_center, texts};
use eframe::egui::UiBuilder;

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

/// The bar `width` wide; each item's menu reads "<item> menu".
fn draw_at(width: f32, bar: &StatusBar) -> impl FnMut(&mut Ui) -> Option<StatusClick> {
    move |ui| {
        let rect = egui::Rect::from_min_size(pos2(0.0, 200.0), vec2(width, HEIGHT));
        let mut menus = |ui: &mut Ui, menu: StatusMenu| {
            ui.label(format!("{menu:?} menu"));
        };
        status_bar(
            &mut ui.new_child(UiBuilder::new().max_rect(rect)),
            bar,
            &mut menus,
        )
    }
}

fn draw(bar: &StatusBar) -> impl FnMut(&mut Ui) -> Option<StatusClick> {
    draw_at(1200.0, bar)
}

#[test]
fn plain_clicks_report_what_they_do() {
    let bar = fixture();
    for (label, click) in [
        ("Updated 5s ago", StatusClick::Refresh),
        ("Whip: dry run", StatusClick::Whip),
        ("2 to review · 1 need a look", StatusClick::Reviews),
    ] {
        assert_eq!(click_label(label, draw(&bar)), Some(click), "{label}");
    }
}

#[test]
fn items_with_menus_open_them() {
    let bar = fixture();
    for (label, menu) in [
        ("2 issues", "Health menu"),
        ("1 merge not installed", "Update menu"),
        ("55 worktrees · 101 GB", "Worktrees menu"),
        ("Closed (3)", "Closed menu"),
    ] {
        let mut draw = draw(&bar);
        let output = after_clicks(&[label], |ui| {
            draw(ui);
        });
        assert!(texts(&output).iter().any(|t| t == menu), "{label}");
    }
}

#[test]
fn left_items_read_left_and_chores_right() {
    let bar = fixture();
    let mut draw = draw(&bar);
    let output = after_clicks(&[], |ui| {
        draw(ui);
    });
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

/// Everything at once, in warning and danger tones where it can be.
fn crowded() -> StatusBar {
    StatusBar {
        updated: Some(("Updated 2m ago".into(), Tone::Warning)),
        error: Some((
            "orca terminal list: connection refused (+2 more)".into(),
            "all of them".into(),
        )),
        closed: Some((3, true)),
        update: Some("12 merges not installed".into()),
        ..fixture()
    }
}

/// One frame of the bar `width` wide on a themed context: every enabled widget's rect (the
/// sizing passes are disabled) and the texts drawn.
fn placed(width: f32, bar: &StatusBar) -> (Vec<Rect>, Vec<String>) {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 300.0));
    let mut holders = Vec::new();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ui| {
            let rect = Rect::from_min_size(pos2(0.0, 200.0), vec2(width, HEIGHT));
            let mut bar_ui = ui.new_child(UiBuilder::new().max_rect(rect));
            holders = vec![ui.unique_id(), bar_ui.unique_id()];
            status_bar(&mut bar_ui, bar, &mut |_, _| {});
        },
    );
    output.textures_delta.clear();
    let rects = ctx.viewport(|v| {
        let widgets = &v.prev_pass.widgets;
        widgets
            .layer_ids()
            .flat_map(|layer| widgets.get_layer(layer))
            .filter(|w| w.enabled && w.rect.is_positive() && !holders.contains(&w.id))
            .map(|w| w.rect)
            .collect()
    });
    (rects, texts(&output))
}

#[test]
fn no_widgets_overlap_at_any_width() {
    for width in [390.0, 640.0, 900.0, 1440.0] {
        for bar in [fixture(), crowded()] {
            let (rects, _) = placed(width, &bar);
            for (i, a) in rects.iter().enumerate() {
                for b in &rects[i + 1..] {
                    let overlap = a.intersect(*b);
                    let nested = a.contains_rect(*b) || b.contains_rect(*a);
                    assert!(
                        nested || overlap.width() <= 0.0 || overlap.height() <= 0.0,
                        "{width}: {a:?} overlaps {b:?}"
                    );
                }
            }
            let row = Rect::from_min_size(
                pos2(space::LG, 200.0),
                vec2(width - 2.0 * space::LG, HEIGHT),
            );
            assert!(
                rects
                    .iter()
                    .all(|r| row.contains_rect(*r) || r.contains_rect(row)),
                "{width}: an item leaves the bar"
            );
        }
    }
}

#[test]
fn counts_and_warnings_stay_longest() {
    let has = |texts: &[String], s: &str| texts.iter().any(|t| t == s);
    let (_, wide) = placed(1440.0, &crowded());
    for shown in [
        "6 working",
        "Updated 2m ago",
        "orca terminal list: connection refused (+2 more)",
        "55 worktrees · 101 GB",
        "Whip: dry run",
        "Closed (3)",
        "2 issues",
        "12 merges not installed",
    ] {
        assert!(has(&wide, shown), "1440 shows {shown}");
    }
    let (_, narrow) = placed(390.0, &crowded());
    for kept in ["6", "Orca error", "2 issues"] {
        assert!(has(&narrow, kept), "390 keeps {kept}: {narrow:?}");
    }
    assert!(has(&narrow, "Update") || has(&narrow, "12 merges not installed"));
    for folded in ["55 worktrees · 101 GB", "Whip: dry run"] {
        assert!(!has(&narrow, folded), "390 folds {folded}");
    }
    let (_, roomy) = placed(1440.0, &fixture());
    assert!(
        !has(&roomy, &icons::DOTS.to_string()),
        "no ··· when nothing folds"
    );
}

#[test]
fn folded_items_run_from_the_overflow_menu() {
    let bar = crowded();
    let dots = icons::DOTS.to_string();
    for (label, click) in [
        ("Whip: dry run", StatusClick::Whip),
        ("Updated 2m ago · Refresh", StatusClick::Refresh),
    ] {
        let clicked = click_labels(&[&dots, label], draw_at(390.0, &bar));
        assert_eq!(clicked, Some(click), "{label}");
    }
}
