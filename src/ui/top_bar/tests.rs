use super::*;
use crate::attention::needs::{Group, NeedsItem, NeedsKind};
use crate::model::NodeId;
use crate::orca::{ProviderRateLimit, RateWindow};
use crate::quota::ProviderQuota;
use crate::ui::test_util::{after_clicks, click_label, text_center};

fn fixture() -> TopBar {
    TopBar {
        can_back: true,
        can_forward: true,
        meters: vec![
            Meter {
                name: "Claude".into(),
                percent: 18.0,
                severity: Severity::Normal,
                hover: String::new(),
            },
            Meter {
                name: "Codex".into(),
                percent: 85.0,
                severity: Severity::Warn,
                hover: String::new(),
            },
        ],
        bell: Bell {
            unread: 2,
            tone: Some(Tone::Warning),
            ..Bell::default()
        },
        ..TopBar::default()
    }
}

fn target() -> NeedsTarget {
    NeedsTarget::Node(NodeId::terminal("w-tax"))
}

/// One dwarf question waiting.
fn needs() -> NeedsSummary {
    NeedsSummary {
        items: vec![NeedsItem {
            key: "report:w-tax".into(),
            group: Group::Dwarf,
            kind: NeedsKind::Question,
            title: "Tax rounding: line or order?".into(),
            subtitle: "Dvalin Copperkey".into(),
            since_ms: Some(0),
            urgent: false,
            target: target(),
        }],
        urgent: 0,
    }
}

/// The bar drawn `width` wide at the top of the screen.
fn draw(width: f32, bar: &TopBar) -> impl FnMut(&mut Ui) -> Option<TopBarAction> {
    let needs = needs();
    move |ui| {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, height::TOP_BAR));
        top_bar(
            &mut ui.new_child(UiBuilder::new().max_rect(rect)),
            bar,
            &needs,
        )
    }
}

fn frame(width: f32, bar: &TopBar) -> egui::FullOutput {
    let mut draw = draw(width, bar);
    after_clicks(&[], |ui| {
        draw(ui);
    })
}

#[test]
fn each_control_reports_its_action() {
    let bar = fixture();
    for (label, action) in [
        (icons::ARROW_LEFT.to_string(), TopBarAction::Back),
        (icons::ARROW_RIGHT.to_string(), TopBarAction::Forward),
        ("Files".into(), TopBarAction::Files),
        (SEARCH_PLACEHOLDER.into(), TopBarAction::Search),
        ("1 needs you".into(), TopBarAction::Needs(target())),
        (icons::MEGAPHONE.to_string(), TopBarAction::Broadcast),
        (icons::LIGHTNING.to_string(), TopBarAction::Whip),
        (icons::BELL_SIMPLE.to_string(), TopBarAction::Notifications),
        (icons::GEAR.to_string(), TopBarAction::Settings),
        ("King".into(), TopBarAction::King),
    ] {
        assert_eq!(
            click_label(&label, draw(1200.0, &bar)),
            Some(action),
            "{label}"
        );
    }
}

#[test]
fn the_shown_view_and_missing_history_click_to_nothing() {
    let bar = TopBar {
        can_back: false,
        can_forward: false,
        ..fixture()
    };
    for label in [
        icons::ARROW_LEFT.to_string(),
        icons::ARROW_RIGHT.to_string(),
        "Hold".into(),
    ] {
        assert_eq!(click_label(&label, draw(1200.0, &bar)), None, "{label}");
    }
    let files = TopBar {
        files: true,
        ..fixture()
    };
    assert_eq!(
        click_label("Hold", draw(1200.0, &files)),
        Some(TopBarAction::Hold)
    );
}

#[test]
fn the_right_cluster_keeps_its_reading_order() {
    let output = frame(1200.0, &fixture());
    let x = |label: &str| {
        text_center(&output, label)
            .unwrap_or_else(|| panic!("{label} is drawn"))
            .x
    };
    let order = [
        "1 needs you".to_owned(),
        "Claude".into(),
        "Codex".into(),
        icons::MEGAPHONE.to_string(),
        icons::LIGHTNING.to_string(),
        icons::BELL_SIMPLE.to_string(),
        icons::GEAR.to_string(),
        "King".into(),
    ];
    for pair in order.windows(2) {
        assert!(x(&pair[0]) < x(&pair[1]), "{} before {}", pair[0], pair[1]);
    }
    assert!(
        x(SEARCH_PLACEHOLDER) < x("1 needs you"),
        "search sits between the clusters"
    );
    let unread = text_center(&output, "2").expect("the bell's count");
    assert!((unread.x - x(&icons::BELL_SIMPLE.to_string())).abs() < 20.0);
}

#[test]
fn a_narrow_bar_turns_search_into_an_icon() {
    let bar = fixture();
    let output = frame(760.0, &bar);
    assert!(text_center(&output, SEARCH_PLACEHOLDER).is_none());
    assert_eq!(
        click_label(&icons::SEARCH.to_string(), draw(760.0, &bar)),
        Some(TopBarAction::Search)
    );
}

#[test]
fn a_quiet_bell_is_crossed_out() {
    let bar = TopBar {
        bell: Bell {
            quiet: true,
            ..Bell::default()
        },
        ..fixture()
    };
    let output = frame(1200.0, &bar);
    assert!(text_center(&output, &icons::BELL_SLASH.to_string()).is_some());
    assert!(text_center(&output, &icons::BELL_SIMPLE.to_string()).is_none());
}

#[test]
fn meters_follow_each_providers_most_constrained_window() {
    let window = |key: &str, used: f64, resets_at_ms| RateWindow {
        key: key.into(),
        used_percent: used,
        window_minutes: Some(300),
        resets_at_ms,
        reset_description: None,
    };
    let provider = |key: &str, windows| ProviderQuota {
        limit: ProviderRateLimit {
            key: key.into(),
            status: Some("ok".into()),
            error: None,
            updated_at_ms: None,
            windows,
        },
    };
    let quotas = Quotas {
        providers: vec![
            provider(
                "claude",
                vec![window("session", 18.0, None), window("weekly", 4.0, None)],
            ),
            provider("codex", vec![window("session", 96.0, Some(500))]),
        ],
        fetched_at_ms: 0,
        error: Some("timed out".into()),
    };
    let meters = meters(&quotas, 1_000);
    let summary: Vec<_> = meters
        .iter()
        .map(|m| (m.name.as_str(), m.percent, m.severity))
        .collect();
    assert_eq!(
        summary,
        [
            ("Claude", 18.0, Severity::Normal),
            ("Codex", 96.0, Severity::Critical),
        ]
    );
    assert!(meters[1].hover.contains("Awaiting refresh"));
    assert!(!meters[0].hover.contains("Awaiting refresh"));
    assert!(meters.iter().all(|m| m.hover.contains("timed out")));
}

fn urgent_needs() -> NeedsSummary {
    let mut summary = needs();
    let first = summary.items[0].clone();
    for (i, key) in ["report:w-ci", "draft:d1"].into_iter().enumerate() {
        summary.items.push(NeedsItem {
            key: key.into(),
            urgent: i == 0,
            ..first.clone()
        });
    }
    summary.urgent = 1;
    summary
}

/// One frame of the bar `width` wide on a themed context: every enabled widget's rect (the
/// sizing passes are disabled), the pill's rect and the texts drawn.
fn placed(width: f32, needs: &NeedsSummary) -> (Vec<Rect>, Rect, Vec<String>) {
    let ctx = egui::Context::default();
    crate::ui::theme::install(&ctx);
    let bar = fixture();
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 200.0));
    // The Uis the bar is drawn into; they hold its rows rather than sit beside them.
    let mut holders = Vec::new();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ui| {
            let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, height::TOP_BAR));
            let mut bar_ui = ui.new_child(UiBuilder::new().max_rect(rect));
            holders = vec![ui.unique_id(), bar_ui.unique_id()];
            top_bar(&mut bar_ui, &bar, needs);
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
    let pill = needs_pill::anchor(&ctx).expect("the pill is drawn");
    (rects, pill, crate::ui::test_util::texts(&output))
}

#[test]
fn no_widgets_overlap_and_the_pill_shows_at_any_width() {
    for width in [390.0, 640.0, 900.0, 1440.0] {
        for needs in [needs(), urgent_needs()] {
            let (rects, pill, _) = placed(width, &needs);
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
            let bar = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, height::TOP_BAR));
            assert!(
                bar.shrink2(vec2(space::XL, 0.0)).contains_rect(pill),
                "{width}: the pill {pill:?} is cut"
            );
        }
    }
}

#[test]
fn the_bar_folds_in_order_as_it_narrows() {
    let has = |texts: &[String], s: &str| texts.iter().any(|t| t == s);
    let (_, _, wide) = placed(1440.0, &needs());
    for shown in [
        SEARCH_PLACEHOLDER,
        "Claude",
        crate::APP_NAME,
        "Hold",
        "King",
    ] {
        assert!(has(&wide, shown), "1440 shows {shown}");
    }
    let (_, _, narrow) = placed(390.0, &needs());
    for kept in ["1 needs you", "King"] {
        assert!(has(&narrow, kept), "390 keeps {kept}");
    }
    let kept = [icons::BELL_SIMPLE, icons::DOTS, icons::CROWN];
    for glyph in kept {
        assert!(has(&narrow, &glyph.to_string()), "390 keeps {glyph:?}");
    }
    for folded in [SEARCH_PLACEHOLDER, "Claude", crate::APP_NAME, "Hold"] {
        assert!(!has(&narrow, folded), "390 folds {folded}");
    }
    let gear = icons::GEAR.to_string();
    assert!(!has(&narrow, &gear), "Settings moves into the menu");
}

#[test]
fn folded_controls_run_from_the_overflow_menu() {
    let bar = fixture();
    let dots = icons::DOTS.to_string();
    for (label, action) in [
        ("Settings", TopBarAction::Settings),
        ("Broadcast to coordinators", TopBarAction::Broadcast),
        ("Whip settings", TopBarAction::Whip),
    ] {
        let clicked = crate::ui::test_util::click_labels(&[&dots, label], draw(390.0, &bar));
        assert_eq!(clicked, Some(action), "{label}");
    }
}
