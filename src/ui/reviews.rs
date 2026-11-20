//! The dedicated Review Bench: only PRs waiting for review.
use crate::review::github::Ci;
use crate::review::view::{ReviewRow, ReviewSection, changes_requested};
use crate::ui::icons;
use crate::ui::kit::{self, Kind};
use crate::ui::review::ReviewAction;
use crate::ui::tokens::{self, Tone, Weight, space, ty};
use eframe::egui::{self, Ui, vec2};

pub fn reviews(
    ui: &mut Ui,
    rows: &[ReviewRow],
    github_note: Option<&str>,
    now_ms: i64,
) -> Option<ReviewAction> {
    let t = tokens::of(ui);
    let mut action = None;
    if let Some(note) = github_note {
        kit::pill(ui, Tone::Warning, true, "GitHub status unavailable").on_hover_text(note);
    }
    if rows.is_empty() {
        kit::text(ui, "No PRs waiting for review.", ty::UI, t.p.text_tertiary);
        return None;
    }
    egui::ScrollArea::vertical()
        .id_salt("reviews")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::SM;
            for (section, title) in [
                (ReviewSection::Ready, "Ready"),
                (ReviewSection::NeedsLook, "Needs a look"),
                (ReviewSection::NotReady, "Not ready"),
            ] {
                let mut section_rows: Vec<_> =
                    rows.iter().filter(|r| r.section == section).collect();
                section_rows.sort_by(|a, b| a.marked_ms.cmp(&b.marked_ms).then(a.url.cmp(&b.url)));
                let title = format!("{title} ({})", section_rows.len());
                egui::CollapsingHeader::new(fold_title(ui, &title))
                    .id_salt(("reviews_section", title))
                    .default_open(section != ReviewSection::NotReady)
                    .icon(fold_caret)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = space::SM;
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

/// A collapsing header's title in the kit's label style.
pub(crate) fn fold_title(ui: &Ui, title: &str) -> egui::text::LayoutJob {
    let t = tokens::of(ui);
    kit::job(
        ui.ctx(),
        title,
        ty::LABEL.weight(Weight::Semibold),
        t.p.text_secondary,
        f32::INFINITY,
    )
}

/// A collapsing header's icon: the kit's caret instead of egui's triangle.
pub(crate) fn fold_caret(ui: &mut Ui, openness: f32, response: &egui::Response) {
    let t = tokens::of(ui);
    let glyph = if openness > 0.5 {
        icons::CARET_DOWN
    } else {
        icons::CARET_RIGHT
    };
    kit::paint_icon(
        ui.painter(),
        response.rect.center(),
        glyph,
        12.0,
        t.p.text_tertiary,
    );
}

fn review_row(ui: &mut Ui, row: &ReviewRow, now_ms: i64) -> Option<ReviewAction> {
    let t = tokens::of(ui);
    let mut action = None;
    kit::card_frame(ui.ctx())
        .inner_margin(egui::Margin::symmetric(space::LG as i8, space::MD as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(space::SM, space::SM);
            if row.section == ReviewSection::NeedsLook
                && let Some(reason) = row.reason
            {
                kit::text(ui, reason, ty::SMALL, t.tone_text(Tone::Warning));
            }
            let wide = ui.available_width() >= 820.0;
            ui.horizontal(|ui| {
                kit::dot(
                    ui,
                    match row.section {
                        ReviewSection::Ready => Tone::Success,
                        ReviewSection::NeedsLook => Tone::Warning,
                        ReviewSection::NotReady => Tone::Neutral,
                    },
                );
                // Reserve the age at the right, even when the title needs truncating.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if wide && let Some(a) = row_actions(ui, row) {
                        action = Some(a);
                    }
                    let age = (now_ms - row.marked_ms).max(0);
                    let tone = if age > 3 * 86_400_000 {
                        Tone::Danger
                    } else if age >= 86_400_000 {
                        Tone::Warning
                    } else {
                        Tone::Neutral
                    };
                    kit::pill(ui, tone, false, &crate::ui::clan_view::format_age(age))
                        .on_hover_text(format!("Time since marked via {}", row.source));
                    let repo = row.repo.rsplit('/').next().unwrap_or(&row.repo);
                    let title = format!("{repo}#{} {}", row.number, row.title);
                    if ui
                        .with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            kit::text_line(
                                ui,
                                &title,
                                ty::LABEL.weight(Weight::Semibold),
                                t.p.accent_text,
                            )
                            .interact(egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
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
                ui.spacing_mut().item_spacing = vec2(space::XS, space::XS);
                let (ci, tone) = match row.ci {
                    Some(Ci::Passing { total }) => (format!("CI ✓ {total}"), Tone::Success),
                    Some(Ci::Failing { failed, .. }) => {
                        (format!("CI ✗ {failed} failing"), Tone::Danger)
                    }
                    Some(Ci::Pending { .. }) => ("CI ◌ running".into(), Tone::Warning),
                    Some(Ci::None) => ("CI — no checks".into(), Tone::Neutral),
                    None => ("Reading GitHub…".into(), Tone::Neutral),
                };
                kit::pill(ui, tone, false, &ci);
                let verdict = row.ankra_verdict.as_deref().unwrap_or("no review");
                let stale = row.ankra_on_head == Some(false);
                let tone = if stale {
                    Tone::Warning
                } else if changes_requested(verdict) {
                    Tone::Danger
                } else if matches!(verdict, "looks good" | "approved") {
                    Tone::Success
                } else {
                    Tone::Neutral
                };
                let verdict = if matches!(verdict, "looks good") {
                    "approved"
                } else {
                    verdict
                };
                kit::pill(
                    ui,
                    tone,
                    false,
                    &format!("Ankra {}", if stale { "↻ old head" } else { verdict }),
                )
                .on_hover_text(format!(
                    "Ankra: {verdict}\nReviewed SHA: {}\nPR head SHA: {}",
                    row.ankra_sha.as_deref().unwrap_or("unknown"),
                    row.head_sha.as_deref().unwrap_or("unknown")
                ));
                let (marker, tone) = if row.marker_on_head == Some(false) {
                    ("↻ stale", Tone::Warning)
                } else {
                    match row.marker {
                        Some("ready") => ("ready", Tone::Success),
                        Some(_) => ("not ready", Tone::Neutral),
                        None => ("no marker", Tone::Neutral),
                    }
                };
                kit::pill(ui, tone, false, marker).on_hover_text(format!(
                    "Marker: {}\nMarker SHA: {}\nPR head SHA: {}",
                    row.marker.unwrap_or("no marker"),
                    row.marker_sha.as_deref().unwrap_or("unknown"),
                    row.head_sha.as_deref().unwrap_or("unknown")
                ));
                if row.updated_since_review {
                    kit::pill(ui, Tone::Warning, false, "pushed since review");
                }
                if let Some(decision) = &row.review_decision {
                    kit::pill(
                        ui,
                        Tone::Neutral,
                        false,
                        &decision.to_lowercase().replace('_', " "),
                    );
                }
                if let Some(agent) = &row.agent
                    && agent.live
                {
                    if ui.link(&agent.label).clicked() {
                        action = Some(ReviewAction::Select(agent.id.clone()));
                    }
                } else {
                    kit::pill(ui, Tone::Neutral, false, "agent gone");
                }
                if let Some(error) = &row.error {
                    kit::pill(ui, Tone::Warning, false, "GitHub error").on_hover_text(error);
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
                kit::text_line(
                    ui,
                    &summary.replace('\n', " "),
                    ty::SMALL,
                    t.p.text_tertiary,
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
            Kind::Ghost,
            "Start dwarf",
            ReviewAction::StartDwarf(crate::spawn::kickoff::Kickoff::review(row)),
            "Prepare a kickoff for a new dwarf, including when the original agent is gone",
        ),
        (
            Kind::Secondary,
            "Open",
            ReviewAction::Open(row.url.clone()),
            "Open in the browser",
        ),
        (
            Kind::Ghost,
            "PR in Orca",
            ReviewAction::InOrca {
                url: row.url.clone(),
                diff: false,
            },
            "Open the PR's worktree in Orca",
        ),
        (
            Kind::Ghost,
            "Reviewed",
            ReviewAction::Reviewed(row.url.clone()),
            "Hide until pushed to or marked again",
        ),
        (
            Kind::Ghost,
            "Dismiss",
            ReviewAction::Dismiss(row.url.clone()),
            "Hide until marked again",
        ),
    ];
    if ui.layout().main_dir() == egui::Direction::RightToLeft {
        buttons.reverse();
    }
    ui.spacing_mut().item_spacing.x = space::XS;
    for (kind, label, clicked, tooltip) in buttons {
        if kit::button(kind, label)
            .small()
            .show(ui)
            .on_hover_text(tooltip)
            .clicked()
        {
            action = Some(clicked);
        }
    }
    action
}
