use super::*;
use crate::ui::test_util::{click_label, text_center};

fn day(output: u64) -> Day {
    let tokens = TokenCounts {
        input: output * 2,
        output,
        cache_read: output * 20,
        cache_creation: output * 3,
    };
    Day {
        tokens,
        providers: [("Claude".into(), tokens)].into(),
        models: [("Claude / test-model".into(), tokens)].into(),
        agents: [("Claude:session".into(), tokens)].into(),
        ..Default::default()
    }
}

fn snapshot() -> Arc<Snapshot> {
    let dates = dates_ending(today().parse().unwrap(), 3);
    Arc::new(
        Snapshot {
            days: [
                (dates[0].clone(), day(100_000)),
                (dates[2].clone(), day(200_000)),
            ]
            .into(),
            ..Default::default()
        }
        .with_estimates(),
    )
}

#[test]
fn compact_suffixes_round_without_1000k_or_float_overflow() {
    for (count, expected) in [
        (0, "0"),
        (999, "999"),
        (1_000, "1K"),
        (1_234, "1.23K"),
        (999_994, "999.99K"),
        (999_995, "1M"),
        (2_720_000, "2.72M"),
        (999_995_000, "1B"),
        (2_720_000_000, "2.72B"),
        (u64::MAX, "18446744073.71B"),
    ] {
        assert_eq!(compact(count), expected, "{count}");
    }
}

#[test]
fn all_time_merges_each_kind_and_shared_identities_across_dates() {
    let spend = snapshot();
    let total = aggregate(&spend.days);
    let expected = day(300_000);
    assert_eq!(total.tokens, expected.tokens);
    assert_eq!(total.providers, expected.providers);
    assert_eq!(total.models, expected.models);
    assert_eq!(total.agents, expected.agents);
    assert_eq!(aggregate(&BTreeMap::new()).tokens, TokenCounts::default());
}

#[test]
fn calendar_series_keeps_missing_days_across_month_year_and_dst() {
    assert_eq!(
        dates_ending("2026-01-02".parse().unwrap(), 4),
        ["2025-12-30", "2025-12-31", "2026-01-01", "2026-01-02"]
    );
    assert_eq!(
        dates_ending("2026-10-26".parse().unwrap(), 3),
        ["2026-10-24", "2026-10-25", "2026-10-26"]
    );
    assert_eq!(
        dates_ending("2024-03-01".parse().unwrap(), 3),
        ["2024-02-28", "2024-02-29", "2024-03-01"]
    );
}

#[test]
fn clicking_all_time_and_metric_updates_the_visible_breakdown() {
    let mut dashboard = Dashboard::default();
    let spend = snapshot();
    click_label("All time", |ui| dashboard.show(ui, &spend));
    assert!(dashboard.period == Period::AllTime);
    click_label("All tokens", |ui| dashboard.show(ui, &spend));
    assert!(dashboard.metric == Metric::All);
    let ctx = egui::Context::default();
    let output = ctx.run_ui(egui::RawInput::default(), |ui| dashboard.show(ui, &spend));
    assert!(
        text_center(
            &output,
            "All recorded time · 7.8M all tokens, including cache reads"
        )
        .is_some()
    );
    output.drop_without_applying_deltas();
}

#[test]
fn chart_selects_a_day_and_new_snapshot_refreshes_all_time() {
    let mut dashboard = Dashboard::default();
    let spend = snapshot();
    let date = today();
    click_label(&date[5..], |ui| dashboard.show(ui, &spend));
    assert!(dashboard.period == Period::Day(date.clone()));
    let replacement = Arc::new(
        Snapshot {
            days: [(date, day(400_000))].into(),
            ..Default::default()
        }
        .with_estimates(),
    );
    let ctx = egui::Context::default();
    ctx.run_ui(egui::RawInput::default(), |ui| {
        dashboard.show(ui, &replacement)
    })
    .drop_without_applying_deltas();
    assert_eq!(dashboard.all_time.tokens.output, 400_000);
}

#[test]
fn cards_and_rows_show_priced_subtotals_and_unpriced_usage() {
    let date = today();
    let mut today_day = day(1_000_000);
    today_day.models = [("Codex / gpt-6.1-sol".into(), today_day.tokens)].into();
    today_day.agent_models.insert(
        "Claude:session".into(),
        [(
            "Codex / gpt-6.1-sol".into(),
            crate::spend::ModelUsage {
                tokens: today_day.tokens,
                cache_write_1h: 0,
            },
        )]
        .into(),
    );
    let previous = dates_ending(date.parse().unwrap(), 2)[0].clone();
    let spend = Arc::new(
        Snapshot {
            days: [(date, today_day), (previous, day(1_000_000))].into(),
            ..Default::default()
        }
        .with_estimates(),
    );
    let mut dashboard = Dashboard::default();
    let ctx = egui::Context::default();
    let output = ctx.run_ui(egui::RawInput::default(), |ui| dashboard.show(ui, &spend));
    assert!(text_center(&output, "≈ $23.50 · API list estimate").is_some());
    assert!(text_center(&output, "≈ $23.50 + 1 unpriced model · API list estimate").is_some());
    assert!(text_center(&output, "≈ $23.50").is_some());
    output.drop_without_applying_deltas();
    click_label("All time", |ui| dashboard.show(ui, &spend));
    let output = ctx.run_ui(egui::RawInput::default(), |ui| dashboard.show(ui, &spend));
    assert!(text_center(&output, "≈ $23.50 + unpriced history").is_some());
    assert!(text_center(&output, "≈ $0.00 + 1 unpriced model").is_some());
    output.drop_without_applying_deltas();
}

/// Today and All time switch back and forth; a day picked on the chart becomes a third
/// segment beside the Today card's date.
#[test]
fn the_period_control_round_trips_and_shows_a_picked_day() {
    let mut dashboard = Dashboard::default();
    let spend = snapshot();
    click_label("All time", |ui| dashboard.show(ui, &spend));
    click_label("Today", |ui| dashboard.show(ui, &spend));
    assert!(dashboard.period == Period::Today);
    let date = today();
    let ctx = egui::Context::default();
    let output = ctx.run_ui(egui::RawInput::default(), |ui| dashboard.show(ui, &spend));
    let shown = |output: &egui::FullOutput| {
        crate::ui::test_util::texts(output)
            .iter()
            .filter(|t| **t == date)
            .count()
    };
    assert_eq!(shown(&output), 1, "only the Today card's date");
    output.drop_without_applying_deltas();
    click_label(&date[5..], |ui| dashboard.show(ui, &spend));
    let output = ctx.run_ui(egui::RawInput::default(), |ui| dashboard.show(ui, &spend));
    assert_eq!(shown(&output), 2, "the picked day joins the period control");
    output.drop_without_applying_deltas();
}
