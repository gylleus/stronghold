//! Day-grouped durable history and the return-to-Stronghold summary.
use crate::history::{Event, Kind, Snapshot};
use crate::ui::tokens::{self, Tone, Weight, radius, space, ty};
use crate::ui::top_bar::TopBarAction;
use crate::ui::{icons, kit};
use eframe::egui::{self, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use jiff::tz::TimeZone;
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Panel {
    repo: Option<String>,
    dwarf: Option<String>,
    detail: Option<Event>,
}
impl Panel {
    pub fn show(&mut self, ui: &mut Ui, history: &Snapshot) -> Option<String> {
        let mut open = None;
        let t = tokens::of(ui);
        kit::text_line(ui, "Clan chronicle", ty::TITLE, t.p.text);
        kit::text(
            ui,
            "What the clan finished, reported and merged",
            ty::SMALL,
            t.p.text_tertiary,
        );
        ui.add_space(space::XS);
        // ComboBoxes rather than kit::select: the dwarves list can be long, and only these scroll.
        ui.horizontal_wrapped(|ui| {
            let repos: BTreeSet<_> = history
                .events
                .iter()
                .filter(|e| e.visible())
                .map(|e| e.repo.as_deref().unwrap_or("Unknown repo").to_owned())
                .collect();
            filter(
                ui,
                "chronicle-repo",
                "All repos",
                &mut self.repo,
                repos.into_iter().map(|r| (r.clone(), r)),
            );
            let dwarves: std::collections::BTreeMap<_, _> = history
                .events
                .iter()
                .filter(|e| e.visible())
                .map(|e| (e.dwarf.clone(), e.label.clone()))
                .collect();
            filter(
                ui,
                "chronicle-dwarf",
                "All dwarves",
                &mut self.dwarf,
                dwarves.into_iter(),
            );
        });
        if history.incomplete {
            crate::ui::widgets::callout_text(
                ui,
                Tone::Warning,
                "Some history records could not be read. Intact records are shown.",
            );
        }
        ui.add_space(space::XS);
        kit::hairline(ui);
        egui::ScrollArea::vertical()
            .id_salt("chronicle-entries")
            .show(ui, |ui| {
                let mut previous = String::new();
                let mut shown = 0;
                for event in history.events.iter().rev().filter(|e| {
                    e.visible()
                        && self
                            .repo
                            .as_deref()
                            .is_none_or(|r| Some(r) == e.repo.as_deref().or(Some("Unknown repo")))
                        && self.dwarf.as_deref().is_none_or(|d| d == e.dwarf)
                }) {
                    let zoned = jiff::Timestamp::from_millisecond(event.at_ms)
                        .ok()
                        .map(|t| t.to_zoned(jiff::tz::TimeZone::system()));
                    let day = zoned
                        .as_ref()
                        .map(|z| z.strftime("%A, %e %B %Y").to_string())
                        .unwrap_or_else(|| "Unknown date".into());
                    if day != previous {
                        ui.add_space(space::LG);
                        kit::caption(ui, &day);
                        ui.add_space(space::XS);
                        previous = day;
                    }
                    ui.push_id(&event.id, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(0, space::SM as i8))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing = vec2(space::SM, space::XS);
                                ui.horizontal_wrapped(|ui| {
                                    kit::text_line(
                                        ui,
                                        &zoned
                                            .as_ref()
                                            .map(|z| z.strftime("%H:%M").to_string())
                                            .unwrap_or_default(),
                                        ty::SMALL,
                                        t.p.text_tertiary,
                                    );
                                    kit::pill(ui, kind_tone(event.kind), false, event.kind.label())
                                        .on_hover_text(if event.observed {
                                            "Time first observed by Stronghold"
                                        } else {
                                            "Time recorded by the source"
                                        });
                                    kit::text(ui, &event.label, ty::LABEL, t.p.text);
                                    kit::text_line(
                                        ui,
                                        event.repo.as_deref().unwrap_or("Unknown repo"),
                                        ty::SMALL,
                                        t.p.text_tertiary,
                                    );
                                });
                                if ui.link(&event.summary).clicked() {
                                    if let Some(url) = &event.url {
                                        open = Some(url.clone());
                                    } else {
                                        self.detail = Some(event.clone());
                                    }
                                }
                                if event.url.is_some()
                                    && event.report.is_some()
                                    && kit::button(kit::Kind::Ghost, "Read report")
                                        .small()
                                        .show(ui)
                                        .clicked()
                                {
                                    self.detail = Some(event.clone());
                                }
                            });
                    });
                    shown += 1;
                }
                if shown == 0 {
                    kit::text(
                        ui,
                        "No history matches these filters yet.",
                        ty::UI,
                        t.p.text_tertiary,
                    );
                }
            });
        if let Some(event) = &self.detail {
            let mut visible = true;
            egui::Window::new("Chronicle entry")
                .id(egui::Id::new("chronicle-detail"))
                .open(&mut visible)
                .default_width(460.0)
                .show(ui.ctx(), |ui| {
                    ui.spacing_mut().item_spacing.y = space::SM;
                    kit::text(
                        ui,
                        &format!("{} · {}", event.kind.label(), event.label),
                        ty::LABEL.weight(Weight::Semibold),
                        t.p.text,
                    );
                    if let Some(report) = &event.report {
                        kit::text_line(ui, &report.kind, ty::SMALL, t.p.text_tertiary);
                    }
                    kit::text(ui, &event.summary, ty::BODY, t.p.text);
                    if let Some(url) = &event.url
                        && ui.link("Open linked PR or report").clicked()
                    {
                        open = Some(url.clone());
                    }
                });
            if !visible {
                self.detail = None;
            }
        }
        open
    }
}
/// How an event kind reads at a glance.
fn kind_tone(kind: Kind) -> Tone {
    match kind {
        Kind::Merge | Kind::Finish | Kind::WrappedUp => Tone::Success,
        Kind::FailedRun => Tone::Danger,
        Kind::Report => Tone::Info,
        Kind::Summoned | Kind::Raised => Tone::Accent,
        Kind::Acknowledged => Tone::Neutral,
    }
}

fn filter(
    ui: &mut Ui,
    id: &str,
    all: &str,
    selected: &mut Option<String>,
    choices: impl Iterator<Item = (String, String)>,
) {
    let choices: Vec<_> = choices.collect();
    let label = selected
        .as_ref()
        .and_then(|s| choices.iter().find(|(id, _)| id == s))
        .map(|(_, label)| label.as_str())
        .unwrap_or(all);
    egui::ComboBox::from_id_salt(id)
        .selected_text(label)
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, all);
            for (id, label) in choices {
                ui.selectable_value(selected, Some(id), label);
            }
        });
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Summary {
    pub merged: usize,
    pub reports: usize,
    pub questions: usize,
    pub failed: usize,
    pub finishes: usize,
}
impl Summary {
    pub fn since(history: &Snapshot, since: i64, until: i64) -> Self {
        let mut result = Self::default();
        let mut failed = BTreeSet::new();
        for e in history
            .events
            .iter()
            .filter(|e| e.visible() && e.at_ms > since && e.at_ms <= until)
        {
            match e.kind {
                Kind::Merge => result.merged += 1,
                Kind::Finish => result.finishes += 1,
                Kind::Report if e.report.as_ref().is_some_and(|r| r.kind == "question") => {
                    result.questions += 1
                }
                Kind::Report => result.reports += 1,
                Kind::FailedRun => {
                    failed.insert(e.run_id.as_deref().unwrap_or(&e.id));
                }
                _ => {}
            }
        }
        result.failed = failed.len();
        result
    }
    /// Each non-zero count in words ("3 merged"), with its tone and icon.
    fn parts(&self) -> Vec<(String, Tone, char)> {
        [
            (
                self.merged,
                "merged",
                "merged",
                Tone::Success,
                icons::CHECK_CIRCLE,
            ),
            (
                self.reports,
                "new report",
                "new reports",
                Tone::Info,
                icons::FILE_TEXT,
            ),
            (
                self.questions,
                "question",
                "questions",
                Tone::Warning,
                icons::QUESTION,
            ),
            (
                self.failed,
                "run failed",
                "runs failed",
                Tone::Danger,
                icons::WARNING_CIRCLE,
            ),
            (
                self.finishes,
                "finished",
                "finished",
                Tone::Success,
                icons::CHECK,
            ),
        ]
        .into_iter()
        .filter(|(count, ..)| *count > 0)
        .map(|(count, one, many, tone, glyph)| {
            let words = if count == 1 { one } else { many };
            (format!("{count} {words}"), tone, glyph)
        })
        .collect()
    }
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
    pub fn text(&self) -> String {
        let parts: Vec<_> = self.parts().into_iter().map(|(words, ..)| words).collect();
        if parts.is_empty() {
            "No new activity recorded.".into()
        } else {
            parts.join(" · ")
        }
    }
}

/// What the top bar's away pill and its popover show, until dismissed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AwayPill {
    pub summary: Summary,
    /// When the away window began, e.g. "since 14:20".
    pub since: String,
    /// Why the history may be incomplete.
    pub error: Option<String>,
}

impl AwayPill {
    pub fn new(
        history: &Snapshot,
        (since, until): (i64, i64),
        error: Option<String>,
        now_ms: i64,
    ) -> Self {
        Self {
            summary: Summary::since(history, since, until),
            since: since_label(since, now_ms, &TimeZone::system()),
            error,
        }
    }

    fn label(&self) -> String {
        if self.summary.is_empty() {
            "Away · nothing new".into()
        } else {
            format!("Away · {}", self.summary.text())
        }
    }
}

/// The start of an away window: the time today, the day too before that.
fn since_label(since_ms: i64, now_ms: i64, tz: &TimeZone) -> String {
    let zoned = |ms| {
        jiff::Timestamp::from_millisecond(ms)
            .ok()
            .map(|t| t.to_zoned(tz.clone()))
    };
    let (Some(since), Some(now)) = (zoned(since_ms), zoned(now_ms)) else {
        return String::new();
    };
    if since.date() == now.date() {
        format!("since {}", since.strftime("%H:%M"))
    } else if now.date().yesterday().ok() == Some(since.date()) {
        format!("since yesterday {}", since.strftime("%H:%M"))
    } else {
        format!("since {}", since.strftime("%a %-d %b, %H:%M"))
    }
}

const AWAY_POPOVER_WIDTH: f32 = 300.0;

/// The away summary as a top-bar pill: info-toned, muted when nothing happened, its label
/// truncated to `max_width`. The tooltip has it all.
pub fn away_pill(ui: &mut Ui, away: &AwayPill, max_width: f32) -> Response {
    let t = tokens::of(ui);
    let quiet = away.summary.is_empty();
    let (fill, fg, icon) = if quiet {
        (t.p.hover, t.p.text_tertiary, t.p.text_tertiary)
    } else {
        (
            t.tone_bg(Tone::Info),
            t.tone_text(Tone::Info),
            t.tone(Tone::Info),
        )
    };
    let font = ty::SMALL.weight(Weight::Medium);
    let mut job = kit::job(ui.ctx(), &away.label(), font, fg, max_width - 34.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let label = ui.painter().layout_job(job);
    let (rect, response) =
        ui.allocate_exact_size(vec2(label.size().x + 34.0, 26.0), Sense::click());
    let border = match (quiet, response.hovered()) {
        (true, false) => t.p.border,
        (true, true) => t.p.border_strong,
        (false, false) => tokens::mix(t.p.panel, t.tone(Tone::Info), 0.3),
        (false, true) => tokens::mix(t.p.panel, t.tone(Tone::Info), 0.7),
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        radius::PILL,
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let cy = rect.center().y;
    kit::paint_icon(
        painter,
        pos2(rect.left() + 14.0, cy),
        icons::MOON,
        14.0,
        icon,
    );
    painter.galley(
        pos2(rect.left() + 25.0, cy - label.size().y / 2.0),
        label,
        fg,
    );
    if response.has_focus() {
        kit::focus_ring(ui, rect, radius::PILL);
    }
    response.on_hover_ui(|ui| {
        ui.label(format!(
            "While you were away, {}\n{}",
            away.since,
            away.summary.text()
        ));
    })
}

pub fn away_popover_id() -> egui::Id {
    egui::Id::new("away-popover")
}

/// The away details under `anchor` while [`away_popover_id`] is open; Esc or a click outside
/// closes them.
pub fn away_popover(
    anchor: &Response,
    align: egui::RectAlign,
    away: &AwayPill,
) -> Option<TopBarAction> {
    let ctx = anchor.ctx.clone();
    let width = AWAY_POPOVER_WIDTH.min(ctx.content_rect().width() - 16.0);
    let action = egui::Popup::from_response(anchor)
        .id(away_popover_id())
        .open_memory(None)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .align(align)
        .gap(space::XS)
        .width(width)
        .frame(kit::popover_frame(&ctx))
        .show(|ui| away_details(ui, away, width))?
        .inner;
    if action.is_some() {
        egui::Popup::close_id(&ctx, away_popover_id());
    }
    action
}

fn away_details(ui: &mut Ui, away: &AwayPill, width: f32) -> Option<TopBarAction> {
    let t = tokens::of(ui);
    let mut action = None;
    ui.set_width(width);
    ui.spacing_mut().item_spacing.y = space::XS;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(space::MD as i8, space::SM as i8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                kit::text_line(
                    ui,
                    "While you were away",
                    ty::LABEL.weight(Weight::Semibold),
                    t.p.text,
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    kit::text_line(ui, &away.since, ty::SMALL, t.p.text_tertiary);
                });
            });
        });
    let parts = away.summary.parts();
    if parts.is_empty() {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(space::MD as i8, space::XS as i8))
            .show(ui, |ui| {
                kit::text(ui, &away.summary.text(), ty::UI, t.p.text_tertiary);
            });
    }
    for (words, tone, glyph) in parts {
        let row = kit::row(
            ui,
            kit::Row {
                title: &words,
                subtitle: None,
                selected: false,
                hovered: false,
                height: 30.0,
            },
            |ui| {
                kit::icon_text(ui, glyph, 16.0, t.tone(tone));
            },
            |_| {},
        );
        if row.on_hover_text("Open Chronicle").clicked() {
            action = Some(TopBarAction::OpenChronicle);
        }
    }
    if let Some(error) = &away.error {
        ui.add_space(space::XS);
        crate::ui::widgets::callout_text(
            ui,
            Tone::Warning,
            &format!("History may be incomplete: {error}"),
        );
    }
    ui.add_space(space::SM);
    ui.horizontal(|ui| {
        ui.add_space(space::XS);
        if kit::button(kit::Kind::Secondary, "Open Chronicle")
            .small()
            .show(ui)
            .clicked()
        {
            action = Some(TopBarAction::OpenChronicle);
        }
        if kit::button(kit::Kind::Ghost, "Dismiss")
            .small()
            .show(ui)
            .on_hover_text("Hide this summary until you are away again")
            .clicked()
        {
            action = Some(TopBarAction::DismissAway);
        }
    });
    ui.add_space(space::XS);
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn since_names_the_day_only_when_it_is_not_today() {
        let at = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        let now = at("2026-11-23T16:00:00Z");
        for (since, label) in [
            ("2026-11-23T14:20:00Z", "since 14:20"),
            ("2026-11-22T18:05:00Z", "since yesterday 18:05"),
            ("2026-11-14T08:05:00Z", "since Sat 14 Nov, 08:05"),
        ] {
            assert_eq!(since_label(at(since), now, &TimeZone::UTC), label);
        }
    }

    #[test]
    fn the_pill_reads_the_counts_or_nothing_new() {
        let away = |summary| AwayPill {
            summary,
            ..AwayPill::default()
        };
        assert_eq!(away(Summary::default()).label(), "Away · nothing new");
        let summary = Summary {
            merged: 3,
            questions: 1,
            failed: 2,
            ..Summary::default()
        };
        assert_eq!(
            away(summary).label(),
            "Away · 3 merged · 1 question · 2 runs failed"
        );
    }
}
