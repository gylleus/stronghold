//! The dedicated Review Bench: only PRs waiting for review.
use crate::review::github::Ci;
use crate::review::view::{ReviewRow, ReviewSection, changes_requested};
use crate::ui::review::ReviewAction;
use eframe::egui::{self, Color32, RichText, Ui};

const GREEN: Color32 = Color32::from_rgb(0x2d, 0xa4, 0x4e);

pub fn reviews(
    ui: &mut Ui,
    rows: &[ReviewRow],
    github_note: Option<&str>,
    now_ms: i64,
) -> Option<ReviewAction> {
    let mut action = None;
    if let Some(note) = github_note {
        ui.colored_label(ui.visuals().warn_fg_color, "GitHub status unavailable")
            .on_hover_text(note);
    }
    if rows.is_empty() {
        ui.weak("No PRs waiting for review.");
        return None;
    }
    egui::ScrollArea::vertical()
        .id_salt("reviews")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (section, title) in [
                (ReviewSection::Ready, "Ready"),
                (ReviewSection::NeedsLook, "Needs a look"),
                (ReviewSection::NotReady, "Not ready"),
            ] {
                let mut section_rows: Vec<_> =
                    rows.iter().filter(|r| r.section == section).collect();
                section_rows.sort_by(|a, b| a.marked_ms.cmp(&b.marked_ms).then(a.url.cmp(&b.url)));
                egui::CollapsingHeader::new(format!("{title} ({})", section_rows.len()))
                    .id_salt(("reviews_section", title))
                    .default_open(section != ReviewSection::NotReady)
                    .show(ui, |ui| {
                        for row in section_rows {
                            ui.push_id(&row.url, |ui| {
                                if let Some(a) = review_row(ui, row, now_ms) {
                                    action = Some(a);
                                }
                            });
                        }
                    });
            }
        });
    action
}

fn chip(ui: &mut Ui, text: impl Into<String>, color: Color32) -> egui::Response {
    ui.label(
        RichText::new(text)
            .small()
            .color(color)
            .background_color(ui.visuals().faint_bg_color),
    )
}

fn review_row(ui: &mut Ui, row: &ReviewRow, now_ms: i64) -> Option<ReviewAction> {
    let mut action = None;
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let neutral = ui.visuals().text_color();
            let amber = ui.visuals().warn_fg_color;
            let red = ui.visuals().error_fg_color;
            if row.section == ReviewSection::NeedsLook
                && let Some(reason) = row.reason
            {
                ui.label(RichText::new(reason).small().color(amber));
            }
            let wide = ui.available_width() >= 820.0;
            ui.horizontal(|ui| {
                let color = match row.section {
                    ReviewSection::Ready => GREEN,
                    ReviewSection::NeedsLook => amber,
                    ReviewSection::NotReady => ui.visuals().weak_text_color(),
                };
                ui.colored_label(color, "●");
                // Reserve the age at the right, even when the title needs truncating.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if wide && let Some(a) = row_actions(ui, row) {
                        action = Some(a);
                    }
                    let age = (now_ms - row.marked_ms).max(0);
                    let age_color = if age > 3 * 86_400_000 {
                        red
                    } else if age >= 86_400_000 {
                        amber
                    } else {
                        neutral
                    };
                    chip(ui, crate::ui::clan_view::format_age(age), age_color)
                        .on_hover_text(format!("Time since marked via {}", row.source));
                    let repo = row.repo.rsplit('/').next().unwrap_or(&row.repo);
                    let title = format!("{repo}#{} {}", row.number, row.title);
                    if ui
                        .with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(title).strong().color(
                                        crate::ui::clan_view::pr_color(ui.visuals().dark_mode),
                                    ),
                                )
                                .truncate()
                                .sense(egui::Sense::click()),
                            )
                        })
                        .inner
                        .on_hover_text(format!("{}\n{}", row.title, row.url))
                        .clicked()
                    {
                        action = Some(ReviewAction::Open(row.url.clone()));
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                let (ci, color) = match row.ci {
                    Some(Ci::Passing { total }) => (format!("CI ✓ {total}"), GREEN),
                    Some(Ci::Failing { failed, .. }) => (format!("CI ✗ {failed} failing"), red),
                    Some(Ci::Pending { .. }) => ("CI ◌ running".into(), amber),
                    Some(Ci::None) => ("CI — no checks".into(), neutral),
                    None => ("Reading GitHub…".into(), neutral),
                };
                chip(ui, ci, color);
                let verdict = row.ankra_verdict.as_deref().unwrap_or("no review");
                let stale = row.ankra_on_head == Some(false);
                let color = if stale {
                    amber
                } else if changes_requested(verdict) {
                    red
                } else if matches!(verdict, "looks good" | "approved") {
                    GREEN
                } else {
                    neutral
                };
                let verdict = if matches!(verdict, "looks good") {
                    "approved"
                } else {
                    verdict
                };
                chip(
                    ui,
                    format!("Ankra {}", if stale { "↻ old head" } else { verdict }),
                    color,
                )
                .on_hover_text(format!(
                    "Ankra: {verdict}\nReviewed SHA: {}\nPR head SHA: {}",
                    row.ankra_sha.as_deref().unwrap_or("unknown"),
                    row.head_sha.as_deref().unwrap_or("unknown")
                ));
                let (marker, color) = if row.marker_on_head == Some(false) {
                    ("↻ stale", amber)
                } else {
                    match row.marker {
                        Some("ready") => ("ready", GREEN),
                        Some(_) => ("not ready", ui.visuals().weak_text_color()),
                        None => ("no marker", neutral),
                    }
                };
                chip(ui, marker, color).on_hover_text(format!(
                    "Marker: {}\nMarker SHA: {}\nPR head SHA: {}",
                    row.marker.unwrap_or("no marker"),
                    row.marker_sha.as_deref().unwrap_or("unknown"),
                    row.head_sha.as_deref().unwrap_or("unknown")
                ));
                if row.updated_since_review {
                    chip(ui, "pushed since review", amber);
                }
                if let Some(decision) = &row.review_decision {
                    chip(ui, decision.to_lowercase().replace('_', " "), neutral);
                }
                if let Some(agent) = &row.agent
                    && agent.live
                {
                    if ui.link(&agent.label).clicked() {
                        action = Some(ReviewAction::Select(agent.id.clone()));
                    }
                } else {
                    chip(ui, "agent gone", ui.visuals().weak_text_color());
                }
                if let Some(error) = &row.error {
                    chip(ui, "GitHub error", amber).on_hover_text(error);
                }
            });
            if !wide {
                ui.horizontal_wrapped(|ui| {
                    if let Some(a) = row_actions(ui, row) {
                        action = Some(a);
                    }
                });
            }
            if let Some(summary) = &row.summary {
                ui.add(
                    egui::Label::new(RichText::new(summary.replace('\n', " ")).small().weak())
                        .truncate(),
                )
                .on_hover_text(summary);
            }
        });
    action
}

fn row_actions(ui: &mut Ui, row: &ReviewRow) -> Option<ReviewAction> {
    let mut action = None;
    let mut buttons = [
        (
            "Start dwarf",
            ReviewAction::StartDwarf(crate::spawn::kickoff::Kickoff::review(row)),
            "Prepare a kickoff for a new dwarf, including when the original agent is gone",
        ),
        (
            "Open",
            ReviewAction::Open(row.url.clone()),
            "Open in the browser",
        ),
        (
            "PR in Orca",
            ReviewAction::InOrca {
                url: row.url.clone(),
                diff: false,
            },
            "Open the PR's worktree in Orca",
        ),
        (
            "Reviewed",
            ReviewAction::Reviewed(row.url.clone()),
            "Hide until pushed to or marked again",
        ),
        (
            "Dismiss",
            ReviewAction::Dismiss(row.url.clone()),
            "Hide until marked again",
        ),
    ];
    if ui.layout().main_dir() == egui::Direction::RightToLeft {
        buttons.reverse();
    }
    for (label, clicked, tooltip) in buttons {
        if ui.small_button(label).on_hover_text(tooltip).clicked() {
            action = Some(clicked);
        }
    }
    action
}

pub fn review_badge(ui: &mut Ui, ready: usize, needs_look: usize) -> bool {
    if ready + needs_look == 0 {
        return false;
    }
    let mut text = egui::text::LayoutJob::default();
    text.append(
        &format!("Review {ready}"),
        0.0,
        egui::TextFormat {
            color: ui.visuals().text_color(),
            ..Default::default()
        },
    );
    if needs_look > 0 {
        text.append(
            &format!(" · {needs_look}"),
            0.0,
            egui::TextFormat {
                color: ui.visuals().warn_fg_color,
                ..Default::default()
            },
        );
    }
    ui.button(text)
        .on_hover_text(format!(
            "{ready} ready · {needs_look} need a look — Open Reviews"
        ))
        .clicked()
}
