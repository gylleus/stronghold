//! Treasury dashboard. Derived totals are cached per published snapshot; rendering does no IO.
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use eframe::egui::{self, Align, Align2, Color32, Layout, Margin, Rect, Sense, Ui, Vec2, vec2};
use jiff::civil::Date;

use super::tokens::{self, Tone, radius, space, ty};
use super::{icons, kit};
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

/// The window's smallest size; the totals' two cards still fit side by side.
const MIN_SIZE: Vec2 = vec2(420.0, 360.0);

/// A provider's series in the chart, the legend and its share bars.
fn provider_tone(provider: &str) -> Tone {
    match provider {
        "Claude" => Tone::Warning,
        "Codex" => Tone::Info,
        _ => Tone::Neutral,
    }
}

fn total_card(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    counts: &TokenCounts,
    cost: &Estimate,
    icon: char,
) {
    let t = tokens::of(ui);
    kit::card_frame(ui.ctx()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::XS;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            kit::icon_text(ui, icon, 14.0, t.p.accent_text);
            kit::caption(ui, title);
        });
        kit::text_line(
            ui,
            &compact(counts.output),
            ty::DISPLAY.size(28.0),
            t.p.accent_text,
        )
        .on_hover_text(format!("{} output tokens", counts.output));
        kit::text(ui, "output tokens", ty::SMALL, t.p.text_tertiary);
        ui.add_space(space::XS);
        kit::text(
            ui,
            &format!("{} all tokens", compact(counts.total())),
            ty::UI,
            t.p.text_secondary,
        )
        .on_hover_text(exact(counts));
        estimate_label(ui, cost);
        kit::text(ui, subtitle, ty::SMALL, t.p.text_tertiary);
    });
}

pub(super) fn estimate_label(ui: &mut Ui, estimate: &Estimate) {
    let t = tokens::of(ui);
    kit::text(
        ui,
        &format!("{} · API list estimate", estimate.label()),
        ty::UI,
        t.p.text_secondary,
    )
    .on_hover_text(estimate.detail());
}

pub(super) fn token_kinds(ui: &mut Ui, counts: &TokenCounts) {
    let kinds = [
        (icons::ARROW_RIGHT, "Input", counts.input),
        (icons::PLAY, "Output", counts.output),
        (icons::ARROW_LEFT, "Cache read", counts.cache_read),
        (icons::HARD_HAT, "Cache write", counts.cache_creation),
    ];
    ui.columns(4, |columns| {
        for (column, (icon, label, count)) in columns.iter_mut().zip(kinds) {
            let t = tokens::of(column);
            let color = if label == "Output" {
                t.p.accent_text
            } else {
                t.p.text
            };
            column.spacing_mut().item_spacing.y = space::XXS;
            column.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::XS;
                kit::icon_text(ui, icon, 13.0, t.p.text_tertiary);
                kit::text_line(ui, label, ty::SMALL, t.p.text_secondary);
            });
            kit::text_line(column, &compact(count), ty::TITLE.size(18.0), color)
                .on_hover_text(format!("{count} {label} tokens"));
        }
    });
}

impl Dashboard {
    /// The treasury window: a header with close, the dashboard scrolling under it.
    pub fn window(&mut self, ctx: &egui::Context, open: &mut bool, spend: &Arc<Snapshot>) {
        if !*open {
            return;
        }
        let t = tokens::of_ctx(ctx);
        let screen = ctx.content_rect().size();
        let size = vec2(620.0, 740.0)
            .min(screen - vec2(48.0, 48.0))
            .max(MIN_SIZE);
        egui::Window::new("Token spend")
            .id(egui::Id::new("token_spend_window"))
            .title_bar(false)
            .collapsible(false)
            .resizable(true)
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .fill(t.p.panel)
                    .inner_margin(0),
            )
            .default_size(size)
            .min_size(MIN_SIZE)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .inner_margin(Margin {
                        left: space::XL as i8,
                        right: space::LG as i8,
                        top: space::LG as i8,
                        bottom: space::LG as i8,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = space::XXS;
                                kit::text_line(ui, "The treasury", ty::DISPLAY, t.p.text);
                                kit::text_line(
                                    ui,
                                    "Claude + Codex · every local session",
                                    ty::SMALL,
                                    t.p.text_tertiary,
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                if kit::icon_button(icons::X)
                                    .show(ui)
                                    .on_hover_text("Close")
                                    .clicked()
                                {
                                    *open = false;
                                }
                            });
                        });
                    });
                kit::hairline(ui);
                egui::ScrollArea::vertical()
                    .id_salt("token_spend_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(Margin::same(space::XL as i8))
                            .show(ui, |ui| self.show(ui, spend));
                    });
            });
    }

    /// The dashboard: totals, the daily chart and the breakdown of the picked period.
    fn show(&mut self, ui: &mut Ui, spend: &Arc<Snapshot>) {
        if !Weak::ptr_eq(&self.source, &Arc::downgrade(spend)) {
            self.all_time = aggregate(&spend.days);
            self.source = Arc::downgrade(spend);
        }
        let t = tokens::of(ui);
        let date = today();
        let empty = Day::default();
        let empty_cost = Costs::default();
        let today_cost = spend.costs.get(&date).unwrap_or(&empty_cost);
        let today_day = spend.days.get(&date).unwrap_or(&empty);
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = space::MD;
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
        if spend.scanning {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::SM;
                ui.add(egui::Spinner::new().size(12.0).color(t.p.text_tertiary));
                kit::text(
                    ui,
                    "Counting history… totals are still catching up.",
                    ty::UI,
                    t.p.text_secondary,
                );
            });
        }
        if let Some(error) = &spend.error {
            kit::callout(ui, Tone::Danger, icons::WARNING_CIRCLE, |ui| {
                kit::text(ui, error, ty::UI, t.p.text);
            });
        }
        ui.add_space(space::SM);
        kit::section_header(ui, "Daily usage", None, |ui| {
            let selected = usize::from(self.metric == Metric::All);
            match kit::segmented(ui, &["Output", "All tokens"], selected) {
                Some(0) => self.metric = Metric::Output,
                Some(1) => self.metric = Metric::All,
                _ => {}
            }
        });
        self.chart(ui, spend, date.parse().expect("local date"));
        kit::text(
            ui,
            "Last 14 days · hover for counts · click a day to explore",
            ty::SMALL,
            t.p.text_tertiary,
        );
        ui.add_space(space::SM);
        let mut periods = vec!["Today", "All time"];
        let selected = match &self.period {
            Period::Today => 0,
            Period::AllTime => 1,
            Period::Day(day) => {
                periods.push(day);
                2
            }
        };
        let picked = ui.scope(|ui| kit::segmented(ui, &periods, selected));
        if matches!(self.period, Period::Day(_)) {
            picked
                .response
                .on_hover_text("Selected from the daily chart");
        }
        match picked.inner {
            Some(0) => self.period = Period::Today,
            Some(1) => self.period = Period::AllTime,
            _ => {}
        }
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
        kit::text(
            ui,
            &format!(
                "{label} · {} {}",
                compact(self.metric.count(&day.tokens)),
                self.metric.label()
            ),
            ty::LABEL,
            t.p.text,
        )
        .on_hover_text(exact(&day.tokens));
        token_kinds(ui, &day.tokens);
        ui.add_space(space::SM);
        kit::section_header(
            ui,
            "Providers",
            Some(&day.providers.len().to_string()),
            |_| {},
        );
        for (provider, counts) in &day.providers {
            ranked_row(
                ui,
                provider,
                provider,
                (counts, None),
                self.metric,
                self.metric.count(&day.tokens),
                t.tone(provider_tone(provider)),
            );
        }
        if day.providers.is_empty() {
            kit::text(
                ui,
                "No recorded usage for this period.",
                ty::SMALL,
                t.p.text_tertiary,
            );
        }
        if super::worktrees::fold(ui, "spend-models", "Models", day.models.len(), true) {
            ranking(
                ui,
                &day.models,
                &BTreeMap::new(),
                self.metric,
                day,
                &costs.models,
                false,
            );
        }
        if super::worktrees::fold(ui, "spend-dwarves", "Top dwarves", day.agents.len(), true) {
            ranking(
                ui,
                &day.agents,
                &spend.names,
                self.metric,
                day,
                &costs.agents,
                true,
            );
        }
        ui.add_space(space::SM);
        ui.spacing_mut().item_spacing.y = space::XXS;
        for note in [
            &format!("Gold = output tokens · ≈ API list estimates · prices {PRICE_DATE}"),
            "Not an invoice. Subscription usage is not billed this way.",
            "All time covers recorded history. Unavailable or deleted source history cannot be \
             recovered.",
        ] {
            kit::text(ui, note, ty::SMALL, t.p.text_tertiary);
        }
    }

    fn chart(&mut self, ui: &mut Ui, spend: &Snapshot, end: Date) {
        let t = tokens::of(ui);
        let dates = dates_ending(end, 14);
        let value = |date: &String| {
            spend
                .days
                .get(date)
                .map_or(0, |d| self.metric.count(&d.tokens))
        };
        let peak = dates.iter().map(value).max().unwrap_or(0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            for provider in ["Claude", "Codex"] {
                kit::dot(ui, provider_tone(provider));
                kit::text_line(ui, provider, ty::SMALL, t.p.text_secondary);
                ui.add_space(space::XS);
            }
            kit::text_line(ui, self.metric.label(), ty::SMALL, t.p.text_tertiary);
        });
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 140.0), Sense::hover());
        let plot = Rect::from_min_max(rect.min + vec2(48.0, 6.0), rect.max - vec2(0.0, 22.0));
        let painter = ui.painter();
        let axis = ty::SMALL.resolve(ui.ctx());
        for fraction in [0.0, 0.5, 1.0] {
            let y = plot.bottom() - fraction * plot.height();
            painter.hline(plot.x_range(), y, t.hairline());
            painter.text(
                egui::pos2(plot.left() - space::SM, y),
                Align2::RIGHT_CENTER,
                compact((peak as f64 * f64::from(fraction)) as u64),
                axis.clone(),
                t.p.text_tertiary,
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
                painter.rect_filled(hit, radius::XS, t.tint_bg(t.p.accent));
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
                    painter.rect_filled(bar, 1, t.tone(provider_tone(provider)));
                    bottom = bar.top();
                }
            }
            if index.is_multiple_of(3) || index == dates.len() - 1 {
                painter.text(
                    egui::pos2(x + step / 2.0, plot.bottom() + space::SM),
                    Align2::CENTER_TOP,
                    &date[5..],
                    axis.clone(),
                    t.p.text_tertiary,
                );
            }
            if response.clicked() {
                self.period = Period::Day(date.clone());
            }
            response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_ui(|ui| {
                    kit::text_line(ui, date, ty::LABEL, t.p.text);
                    if let Some(day) = spend.days.get(date) {
                        kit::text(ui, &exact(&day.tokens), ty::SMALL, t.p.text_secondary);
                        for (provider, counts) in &day.providers {
                            kit::text(
                                ui,
                                &format!(
                                    "{provider}: {} {}",
                                    self.metric.count(counts),
                                    self.metric.label()
                                ),
                                ty::SMALL,
                                t.p.text_secondary,
                            );
                        }
                    } else {
                        kit::text(ui, "No recorded usage", ty::SMALL, t.p.text_secondary);
                    }
                });
        }
    }
}

/// One entry of a ranking: its name, then its share of the period and its estimate on the
/// right, over a bar of that share in `color`.
fn ranked_row(
    ui: &mut Ui,
    label: &str,
    id: &str,
    usage: (&TokenCounts, Option<&Estimate>),
    metric: Metric,
    total: u64,
    color: Color32,
) {
    let t = tokens::of(ui);
    let (counts, estimate) = usage;
    let value = metric.count(counts);
    let share = value as f64 / total.max(1) as f64;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = space::XS;
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = space::MD;
                if let Some(estimate) = estimate {
                    kit::text_line(ui, &estimate.label(), ty::SMALL, t.p.text_tertiary)
                        .on_hover_text(estimate.detail());
                }
                kit::text_line(
                    ui,
                    &format!("{}  ·  {:.0}%", compact(value), share * 100.0),
                    ty::SMALL,
                    t.p.text_secondary,
                )
                .on_hover_text(exact(counts));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    kit::text_line(ui, label, ty::LABEL, t.p.text)
                        .on_hover_text(format!("{id}\n{}", exact(counts)));
                });
            });
        });
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 3.0), Sense::hover());
        ui.painter().rect_filled(rect, radius::PILL, t.p.active);
        ui.painter().rect_filled(
            Rect::from_min_size(
                rect.min,
                vec2(rect.width() * share.clamp(0.0, 1.0) as f32, 3.0),
            ),
            radius::PILL,
            color,
        );
    });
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
    let t = tokens::of(ui);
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
            t.p.accent_text
        } else {
            t.p.text_tertiary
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
        kit::text(
            ui,
            &format!("Top 8 of {} · ranked by {}", entries.len(), metric.label()),
            ty::SMALL,
            t.p.text_tertiary,
        );
    }
}

#[cfg(test)]
mod tests;
