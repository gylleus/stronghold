//! Treasury dashboard. Derived totals are cached per published snapshot; rendering does no IO.
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use eframe::egui::{
    self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, TextStyle, Ui, vec2,
};
use jiff::civil::Date;

use super::icons;
use crate::claude::TokenCounts;
use crate::spend::pricing::{Costs, Estimate, PRICE_DATE};
use crate::spend::{Day, Snapshot, today};

/// Two decimal places at most, promoting a rounded 1000K to 1M (likewise M to B).
pub fn compact(n: u64) -> String {
    if n < 1_000 {
        return n.to_string();
    }
    let units = [(1_000_u128, "K"), (1_000_000, "M"), (1_000_000_000, "B")];
    let mut index = if n >= 1_000_000_000 {
        2
    } else if n >= 1_000_000 {
        1
    } else {
        0
    };
    let rounded = |scale| (u128::from(n) * 100 + scale / 2) / scale;
    if index < 2 && rounded(units[index].0) >= 100_000 {
        index += 1;
    }
    let hundredths = rounded(units[index].0);
    let value = format!("{}.{:02}", hundredths / 100, hundredths % 100);
    format!(
        "{}{}",
        value.trim_end_matches('0').trim_end_matches('.'),
        units[index].1
    )
}

pub(super) fn exact(counts: &TokenCounts) -> String {
    format!(
        "Input: {}\nOutput: {}\nCache read: {}\nCache write: {}\nAll tokens: {}",
        counts.input,
        counts.output,
        counts.cache_read,
        counts.cache_creation,
        counts.total()
    )
}

#[derive(Default, PartialEq)]
enum Period {
    #[default]
    Today,
    AllTime,
    Day(String),
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Metric {
    #[default]
    Output,
    All,
}

impl Metric {
    fn count(self, tokens: &TokenCounts) -> u64 {
        match self {
            Self::Output => tokens.output,
            Self::All => tokens.total(),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Output => "output tokens",
            Self::All => "all tokens, including cache reads",
        }
    }
}

#[derive(Default)]
pub struct Dashboard {
    period: Period,
    metric: Metric,
    source: Weak<Snapshot>,
    all_time: Day,
}

fn aggregate(days: &BTreeMap<String, Day>) -> Day {
    let mut total = Day::default();
    for day in days.values() {
        total.tokens.add(&day.tokens);
        for (target, source) in [
            (&mut total.providers, &day.providers),
            (&mut total.models, &day.models),
            (&mut total.agents, &day.agents),
        ] {
            for (key, tokens) in source {
                target.entry(key.clone()).or_default().add(tokens);
            }
        }
    }
    total
}

/// Calendar arithmetic keeps zero-usage days and DST transitions on the same x-axis.
fn dates_ending(end: Date, count: i32) -> Vec<String> {
    (0..count)
        .rev()
        .map(|ago| {
            end.checked_sub(jiff::Span::new().days(ago))
                .expect("recent date")
                .to_string()
        })
        .collect()
}

fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(244, 196, 92)
    } else {
        Color32::from_rgb(147, 91, 12)
    }
}

fn provider_color(ui: &Ui, provider: &str) -> Color32 {
    match (provider, ui.visuals().dark_mode) {
        ("Claude", true) => Color32::from_rgb(222, 153, 122),
        ("Claude", false) => Color32::from_rgb(166, 83, 49),
        ("Codex", true) => Color32::from_rgb(105, 202, 179),
        ("Codex", false) => Color32::from_rgb(24, 123, 103),
        _ => ui.visuals().text_color(),
    }
}

fn icon_label(ui: &mut Ui, icon: char, label: &str, color: Color32) {
    ui.label(icons::with_icon(
        ui,
        icon,
        label,
        TextStyle::Body,
        Some(color),
    ));
}

fn total_card(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    tokens: &TokenCounts,
    cost: &Estimate,
    icon: char,
) {
    let color = accent(ui);
    egui::Frame::group(ui.style())
        .fill(color.gamma_multiply(0.07))
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            icon_label(ui, icon, title, color);
            ui.label(
                RichText::new(compact(tokens.output))
                    .size(30.0)
                    .strong()
                    .color(color),
            )
            .on_hover_text(format!("{} output tokens", tokens.output));
            ui.weak("output tokens");
            ui.label(format!("{} all tokens", compact(tokens.total())))
                .on_hover_text(exact(tokens));
            estimate_label(ui, cost);
            ui.small(subtitle);
        });
}

pub(super) fn estimate_label(ui: &mut Ui, estimate: &Estimate) {
    ui.label(format!("{} · API list estimate", estimate.label()))
        .on_hover_text(estimate.detail());
}

pub(super) fn token_kinds(ui: &mut Ui, tokens: &TokenCounts) {
    let kinds = [
        (icons::ARROW_RIGHT, "Input", tokens.input),
        (icons::PLAY, "Output", tokens.output),
        (icons::ARROW_LEFT, "Cache read", tokens.cache_read),
        (icons::HARD_HAT, "Cache write", tokens.cache_creation),
    ];
    ui.columns(4, |columns| {
        for (column, (icon, label, count)) in columns.iter_mut().zip(kinds) {
            let color = if label == "Output" {
                accent(column)
            } else {
                column.visuals().text_color()
            };
            icon_label(column, icon, label, color);
            column
                .label(
                    RichText::new(compact(count))
                        .size(20.0)
                        .strong()
                        .color(color),
                )
                .on_hover_text(format!("{count} {label} tokens"));
        }
    });
}

impl Dashboard {
    pub fn show(&mut self, ui: &mut Ui, spend: &Arc<Snapshot>) {
        if !Weak::ptr_eq(&self.source, &Arc::downgrade(spend)) {
            self.all_time = aggregate(&spend.days);
            self.source = Arc::downgrade(spend);
        }
        let date = today();
        let empty = Day::default();
        let empty_cost = Costs::default();
        let today_cost = spend.costs.get(&date).unwrap_or(&empty_cost);
        let today_day = spend.days.get(&date).unwrap_or(&empty);
        ui.heading("The treasury");
        ui.weak("Claude + Codex · every local session");
        ui.add_space(8.0);
        ui.columns(2, |columns| {
            total_card(
                &mut columns[0],
                "Today",
                &date,
                &today_day.tokens,
                &today_cost.total,
                icons::HOURGLASS_HIGH,
            );
            let since = spend
                .days
                .first_key_value()
                .map_or("No recorded usage yet".into(), |(date, _)| {
                    format!("Recorded since {date}")
                });
            total_card(
                &mut columns[1],
                "All time",
                &since,
                &self.all_time.tokens,
                &spend.all_time_cost.total,
                icons::CROWN,
            );
        });
        ui.add_space(8.0);
        if spend.scanning {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Counting history… totals are still catching up.");
            });
        }
        if let Some(error) = &spend.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong("Daily usage");
            ui.selectable_value(&mut self.metric, Metric::Output, "Output");
            ui.selectable_value(&mut self.metric, Metric::All, "All tokens");
        });
        self.chart(ui, spend, date.parse().expect("local date"));
        ui.small("Last 14 days · hover for counts · click a day to explore");
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.period, Period::Today, "Today");
            ui.selectable_value(&mut self.period, Period::AllTime, "All time");
            if let Period::Day(day) = &self.period {
                ui.selectable_label(true, day)
                    .on_hover_text("Selected from the daily chart");
            }
        });
        let (label, day) = match &self.period {
            Period::Today => (date.as_str(), today_day),
            Period::AllTime => ("All recorded time", &self.all_time),
            Period::Day(date) => (date.as_str(), spend.days.get(date).unwrap_or(&empty)),
        };
        let costs = match &self.period {
            Period::Today => today_cost,
            Period::AllTime => &spend.all_time_cost,
            Period::Day(date) => spend.costs.get(date).unwrap_or(&empty_cost),
        };
        ui.add_space(4.0);
        ui.strong(format!(
            "{label} · {} {}",
            compact(self.metric.count(&day.tokens)),
            self.metric.label()
        ))
        .on_hover_text(exact(&day.tokens));
        ui.add_space(8.0);
        token_kinds(ui, &day.tokens);
        ui.add_space(10.0);
        ui.separator();
        icon_label(
            ui,
            icons::TERMINAL_WINDOW,
            "Providers",
            ui.visuals().text_color(),
        );
        for (provider, counts) in &day.providers {
            ranked_row(
                ui,
                provider,
                provider,
                (counts, None),
                self.metric,
                self.metric.count(&day.tokens),
                provider_color(ui, provider),
            );
        }
        if day.providers.is_empty() {
            ui.weak("No recorded usage for this period.");
        }
        egui::CollapsingHeader::new(format!("Models · {}", day.models.len()))
            .default_open(true)
            .show(ui, |ui| {
                ranking(
                    ui,
                    &day.models,
                    &BTreeMap::new(),
                    self.metric,
                    day,
                    &costs.models,
                    false,
                );
            });
        egui::CollapsingHeader::new(format!("Top dwarves · {} sessions", day.agents.len()))
            .default_open(true)
            .show(ui, |ui| {
                ranking(
                    ui,
                    &day.agents,
                    &spend.names,
                    self.metric,
                    day,
                    &costs.agents,
                    true,
                );
            });
        ui.add_space(8.0);
        ui.weak(format!(
            "Gold = output tokens · ≈ API list estimates · prices {PRICE_DATE}"
        ));
        ui.small("Not an invoice. Subscription usage is not billed this way.");
        ui.small("All time covers recorded history. Unavailable or deleted source history cannot be recovered.");
    }

    fn chart(&mut self, ui: &mut Ui, spend: &Snapshot, end: Date) {
        let dates = dates_ending(end, 14);
        let value = |date: &String| {
            spend
                .days
                .get(date)
                .map_or(0, |d| self.metric.count(&d.tokens))
        };
        let peak = dates.iter().map(value).max().unwrap_or(0);
        ui.horizontal(|ui| {
            icon_label(
                ui,
                icons::TERMINAL_WINDOW,
                "Claude",
                provider_color(ui, "Claude"),
            );
            icon_label(
                ui,
                icons::TERMINAL_WINDOW,
                "Codex",
                provider_color(ui, "Codex"),
            );
            ui.weak(self.metric.label());
        });
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 140.0), Sense::hover());
        let plot = Rect::from_min_max(rect.min + vec2(48.0, 6.0), rect.max - vec2(0.0, 22.0));
        let painter = ui.painter();
        let muted = ui.visuals().weak_text_color();
        for fraction in [0.0, 0.5, 1.0] {
            let y = plot.bottom() - fraction * plot.height();
            painter.hline(
                plot.x_range(),
                y,
                Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
            );
            painter.text(
                egui::pos2(plot.left() - 6.0, y),
                Align2::RIGHT_CENTER,
                compact((peak as f64 * f64::from(fraction)) as u64),
                FontId::proportional(10.0),
                muted,
            );
        }
        let step = plot.width() / dates.len() as f32;
        for (index, date) in dates.iter().enumerate() {
            let x = plot.left() + index as f32 * step;
            let hit = Rect::from_min_max(
                egui::pos2(x, plot.top()),
                egui::pos2(x + step, rect.bottom()),
            );
            let response = ui.interact(hit, ui.id().with(("spend-day", date)), Sense::click());
            let selected = match &self.period {
                Period::Today => date == &end.to_string(),
                Period::Day(d) => d == date,
                Period::AllTime => false,
            };
            if response.hovered() || selected {
                painter.rect_filled(hit, 3.0, accent(ui).gamma_multiply(0.10));
            }
            let mut bottom = plot.bottom();
            if let Some(day) = spend.days.get(date) {
                for (provider, counts) in &day.providers {
                    let height = self.metric.count(counts) as f64 / peak.max(1) as f64
                        * f64::from(plot.height());
                    let bar = Rect::from_min_max(
                        egui::pos2(x + 3.0, bottom - height as f32),
                        egui::pos2(x + step - 3.0, bottom),
                    );
                    painter.rect_filled(bar, 1.0, provider_color(ui, provider));
                    bottom = bar.top();
                }
            }
            if index.is_multiple_of(3) || index == dates.len() - 1 {
                painter.text(
                    egui::pos2(x + step / 2.0, plot.bottom() + 8.0),
                    Align2::CENTER_TOP,
                    &date[5..],
                    FontId::proportional(10.0),
                    muted,
                );
            }
            if response.clicked() {
                self.period = Period::Day(date.clone());
            }
            response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_ui(|ui| {
                    ui.strong(date);
                    if let Some(day) = spend.days.get(date) {
                        ui.label(exact(&day.tokens));
                        for (provider, counts) in &day.providers {
                            ui.label(format!(
                                "{provider}: {} {}",
                                self.metric.count(counts),
                                self.metric.label()
                            ));
                        }
                    } else {
                        ui.label("No recorded usage");
                    }
                });
        }
    }
}

fn ranked_row(
    ui: &mut Ui,
    label: &str,
    id: &str,
    usage: (&TokenCounts, Option<&Estimate>),
    metric: Metric,
    total: u64,
    color: Color32,
) {
    let (counts, estimate) = usage;
    let value = metric.count(counts);
    let share = value as f64 / total.max(1) as f64;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{}  ·  {:.0}%", compact(value), share * 100.0)).color(color),
        )
        .on_hover_text(exact(counts));
        if let Some(estimate) = estimate {
            ui.label(estimate.label()).on_hover_text(estimate.detail());
        }
        ui.add(egui::Label::new(label).truncate())
            .on_hover_text(format!("{id}\n{}", exact(counts)));
    });
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 3.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 1.0, ui.visuals().extreme_bg_color);
    ui.painter().rect_filled(
        Rect::from_min_size(
            rect.min,
            vec2(rect.width() * share.clamp(0.0, 1.0) as f32, 3.0),
        ),
        1.0,
        color,
    );
    ui.add_space(4.0);
}

fn ranking(
    ui: &mut Ui,
    entries: &BTreeMap<String, TokenCounts>,
    names: &BTreeMap<String, String>,
    metric: Metric,
    day: &Day,
    costs: &BTreeMap<String, Estimate>,
    dwarves: bool,
) {
    let mut rows: Vec<_> = entries.iter().collect();
    rows.sort_by(|a, b| {
        metric
            .count(b.1)
            .cmp(&metric.count(a.1))
            .then_with(|| a.0.cmp(b.0))
    });
    for (id, counts) in rows.into_iter().take(if dwarves { 8 } else { usize::MAX }) {
        let label = names.get(id).map_or(id.as_str(), String::as_str);
        let color = if dwarves {
            accent(ui)
        } else {
            ui.visuals().text_color()
        };
        ranked_row(
            ui,
            label,
            id,
            (counts, costs.get(id)),
            metric,
            metric.count(&day.tokens),
            color,
        );
    }
    if dwarves && entries.len() > 8 {
        ui.weak(format!(
            "Top 8 of {} · ranked by {}",
            entries.len(),
            metric.label()
        ));
    }
}

#[cfg(test)]
mod tests;
