use super::*;
use crate::attention::needs::{Group, NeedsItem, NeedsKind};
use crate::model::NodeId;
use crate::orca::{ProviderRateLimit, RateWindow};
use crate::quota::ProviderQuota;
use crate::ui::test_util::{click_label, text_center};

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
    let ctx = egui::Context::default();
    let mut draw = draw(width, bar);
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        draw(ui);
    });
    output.textures_delta.clear();
    output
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
