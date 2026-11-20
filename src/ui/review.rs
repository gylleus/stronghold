//! Review actions and compact PR links shared by dwarf headers and the Reviews pane.

use eframe::egui::{self, Sense, Ui, vec2};

use crate::model::NodeId;
use crate::review::github::Ci;
use crate::review::view::ReviewRow;
use crate::ui::clan_view::pr_color;
use crate::ui::kit::{self, Kind};
use crate::ui::tokens::{self, Weight, height, radius, space, ty};

/// Padding either side of a PR chip's label.
const CHIP_PAD: f32 = space::MD;

/// What the user did with the queue this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewAction {
    /// Open the PR in the browser.
    Open(String),
    StartDwarf(crate::spawn::kickoff::Kickoff),
    InOrca {
        url: String,
        diff: bool,
    },
    NodeInOrca {
        id: NodeId,
        what: crate::orca::review::OpenWhat,
    },
    LinkInOrca(NodeId),
    Dismiss(String),
    Reviewed(String),
    /// Select the agent's node.
    Select(NodeId),
}

/// Compact links for one agent, using exactly the rows behind the clan's PR badge.
/// Excess links live in a menu so they cannot displace the header's other controls.
pub fn agent_pr_buttons(ui: &mut Ui, node: &NodeId, rows: &[ReviewRow]) -> Option<ReviewAction> {
    let rows: Vec<_> = rows
        .iter()
        .filter(|row| row.agent.as_ref().is_some_and(|agent| &agent.id == node))
        .collect();
    let mut action = None;
    ui.push_id(("agent_prs", node), |ui| {
        for (index, row) in rows.iter().enumerate() {
            let label = chip_label(ui, &pr_button_text(row));
            let width = label.size().x + 2.0 * CHIP_PAD;
            let remaining = rows.len() - index;
            let reserve = if remaining > 1 { 80.0 } else { 0.0 };
            if width + reserve > ui.available_width() {
                let more = kit::button(Kind::Ghost, &format!("+{remaining} PRs"))
                    .small()
                    .show(ui);
                egui::Popup::menu(&more)
                    .frame(kit::popover_frame(ui.ctx()))
                    .show(|ui| {
                        egui::ScrollArea::vertical()
                            .max_height(280.0)
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = space::XS;
                                for row in &rows[index..] {
                                    let label = chip_label(ui, &pr_button_text(row));
                                    if pr_button(ui, row, label) {
                                        action = Some(ReviewAction::Open(row.url.clone()));
                                    }
                                }
                            });
                    });
                break;
            }
            if pr_button(ui, row, label) {
                action = Some(ReviewAction::Open(row.url.clone()));
            }
        }
    });
    action
}

pub fn node_orca_menu(ui: &mut Ui, node: &NodeId) -> Option<ReviewAction> {
    let mut action = None;
    ui.menu_button("Review in Orca", |ui| {
        for (label, what) in [
            (
                "Uncommitted changes in Orca",
                crate::orca::review::OpenWhat::Diff,
            ),
            ("PR in Orca", crate::orca::review::OpenWhat::Pr),
        ] {
            if ui.button(label).clicked() {
                action = Some(ReviewAction::NodeInOrca {
                    id: node.clone(),
                    what,
                });
                ui.close();
            }
        }
        if ui.button("Link in Orca…").clicked() {
            action = Some(ReviewAction::LinkInOrca(node.clone()));
            ui.close();
        }
    });
    action
}

fn pr_button_text(row: &ReviewRow) -> String {
    let repo = row.repo.rsplit('/').next().unwrap_or(&row.repo);
    let cue = row.state_note().or_else(|| row.ci.map(Ci::symbol));
    match cue {
        Some(cue) => format!("{repo}#{} {cue}", row.number),
        None => format!("{repo}#{}", row.number),
    }
}

/// A PR link as a chip in the PR colour's tint, its label laid out by [`chip_label`].
fn pr_button(ui: &mut Ui, row: &ReviewRow, label: std::sync::Arc<egui::Galley>) -> bool {
    let t = tokens::of(ui);
    let color = pr_color(t.dark);
    let size = vec2(label.size().x + 2.0 * CHIP_PAD, height::SM);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if response.hovered() {
        tokens::mix(t.tint_bg(color), color, 0.15)
    } else {
        t.tint_bg(color)
    };
    ui.painter().rect_filled(rect, radius::PILL, fill);
    if response.has_focus() {
        kit::focus_ring(ui, rect, radius::PILL);
    }
    ui.painter().galley(
        rect.center() - label.size() / 2.0,
        label,
        egui::Color32::PLACEHOLDER,
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.label(pr_tooltip(row));
        })
        .clicked()
}

fn pr_tooltip(row: &ReviewRow) -> String {
    let mut tooltip = format!(
        "{}\n{}\n{}",
        row.title,
        row.url,
        row.state.map_or("Reading GitHub…", |state| state.name())
    );
    if let Some(ci) = row.ci {
        tooltip.push_str(&format!("\n{}", ci.describe()));
    }
    if let Some(marker) = row.marker_text() {
        tooltip.push_str(&format!("\n{marker}"));
    }
    if let Some(error) = &row.error {
        tooltip.push_str(&format!("\n{error}"));
    }
    tooltip
}

/// A PR chip's label in the colour it is drawn in.
fn chip_label(ui: &Ui, text: &str) -> std::sync::Arc<egui::Galley> {
    let t = tokens::of(ui);
    kit::galley(
        ui,
        text,
        ty::SMALL.weight(Weight::Medium),
        t.tint_text(pr_color(t.dark)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::github::PrState;
    use crate::review::view::AgentRef;
    use crate::ui::reviews::reviews;
    use crate::ui::test_util::click_label;

    fn row() -> ReviewRow {
        ReviewRow {
            section: crate::review::view::ReviewSection::NeedsLook,
            reason: Some("Stale ready marker"),
            fetched_at_ms: Some(0),
            ankra_sha: Some("abcdef123".into()),
            marker_sha: Some("abcdef123".into()),
            url: "https://github.com/acme/api/pull/255".into(),
            repo: "acme/api".into(),
            number: 255,
            title: "recs: gate legacy config retirement".into(),
            summary: Some("green, threads closed".into()),
            agent: Some(AgentRef {
                id: NodeId::terminal("term_a"),
                label: "worker-a".into(),
                live: true,
            }),
            agent_handle: None,
            source: "tool",
            marked_ms: 0,
            review_hold_released: false,
            state: Some(PrState::Open),
            ci: Some(Ci::Passing { total: 9 }),
            head_sha: Some("92b1c94".into()),
            ankra_verdict: Some("comments".into()),
            ankra_on_head: Some(false),
            marker: Some("ready"),
            marker_on_head: Some(false),
            review_decision: None,
            error: None,
            updated_since_review: false,
        }
    }

    fn draw(ui: &mut Ui, rows: &[ReviewRow]) -> Option<ReviewAction> {
        reviews(ui, rows, None, 3_600_000)
    }

    #[test]
    fn queue_opens_pr_in_orca_without_changing_browser_action() {
        assert_eq!(
            click_label("PR in Orca", |ui| draw(ui, &[row()])),
            Some(ReviewAction::InOrca {
                url: row().url,
                diff: false
            })
        );
        assert_eq!(
            click_label("Open", |ui| draw(ui, &[row()])),
            Some(ReviewAction::Open(row().url))
        );
    }

    #[test]
    fn agent_buttons_open_each_pr_and_only_show_the_selected_agents_rows() {
        let first = row();
        let mut second = row();
        second.number = 256;
        second.url = "https://github.com/acme/api/pull/256".into();
        second.ci = Some(Ci::Pending {
            pending: 1,
            total: 9,
        });
        let rows = [first, second];
        for row in &rows {
            assert_eq!(
                click_label(&pr_button_text(row), |ui| {
                    ui.horizontal(|ui| agent_pr_buttons(ui, &NodeId::terminal("term_a"), &rows))
                        .inner
                }),
                Some(ReviewAction::Open(row.url.clone()))
            );
        }
        let ctx = egui::Context::default();
        // Reuse the context as selection and queue contents change: no stale links.
        for (node, rows, expected) in [
            (NodeId::terminal("term_a"), &rows[..1], true),
            (NodeId::terminal("term_b"), &rows[..], false),
            (NodeId::terminal("term_a"), &rows[..], true),
            (NodeId::terminal("term_a"), &[][..], false),
        ] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.horizontal(|ui| agent_pr_buttons(ui, &node, rows));
            });
            output.textures_delta.clear();
            assert_eq!(
                crate::ui::test_util::text_center(&output, "api#255 ✓").is_some(),
                expected
            );
        }
    }

    #[test]
    fn agent_button_overflow_keeps_every_pr_clickable() {
        use egui::{Event, PointerButton, Pos2, Rect};
        let rows = [row(), {
            let mut r = row();
            r.number = 256;
            r.url.push_str("/files");
            r
        }];
        let ctx = egui::Context::default();
        let mut action = None;
        let mut frame = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(500.0, 400.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_max_width(100.0);
                    action = ui
                        .horizontal(|ui| agent_pr_buttons(ui, &NodeId::terminal("term_a"), &rows))
                        .inner;
                },
            );
            output.textures_delta.clear();
            output
        };
        for label in ["+2 PRs", "api#256 ✓"] {
            let output = frame(vec![]);
            let at = crate::ui::test_util::text_center(&output, label).expect(label);
            frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                frame(vec![Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
        }
        assert_eq!(action, Some(ReviewAction::Open(rows[1].url.clone())));
    }

    #[test]
    fn orphaned_review_can_be_handed_to_a_new_dwarf() {
        let mut orphan = row();
        orphan.agent = None;
        let expected = crate::spawn::kickoff::Kickoff::review(&orphan);
        assert_eq!(
            click_label("Start dwarf", |ui| draw(ui, std::slice::from_ref(&orphan))),
            Some(ReviewAction::StartDwarf(expected))
        );
    }

    #[test]
    fn row_actions() {
        let rows = [row()];
        let url = rows[0].url.clone();
        assert_eq!(
            click_label("api#255 recs: gate legacy config retirement", |ui| draw(
                ui, &rows
            )),
            Some(ReviewAction::Open(url.clone()))
        );
        assert_eq!(
            click_label("Dismiss", |ui| draw(ui, &rows)),
            Some(ReviewAction::Dismiss(url.clone()))
        );
        assert_eq!(
            click_label("Reviewed", |ui| draw(ui, &rows)),
            Some(ReviewAction::Reviewed(url.clone()))
        );
        assert_eq!(
            click_label("worker-a", |ui| draw(ui, &rows)),
            Some(ReviewAction::Select(NodeId::terminal("term_a")))
        );
    }

    #[test]
    fn narrow_review_rows_keep_actions_and_later_sections_in_view() {
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(320.0, 850.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    draw(ui, &[row()]);
                },
            );
            output.textures_delta.clear();
            for label in ["Open", "PR in Orca", "Reviewed", "Dismiss", "Not ready (0)"] {
                let at = crate::ui::test_util::text_center(&output, label).expect(label);
                assert!(
                    at.x >= 0.0 && at.x < 320.0 && at.y < 400.0,
                    "{label}: {at:?}"
                );
            }
        }
    }

    #[test]
    fn draws_headless_in_every_state() {
        let mut unknown = row();
        unknown.agent = None;
        unknown.state = None;
        unknown.ci = None;
        let mut errored = unknown.clone();
        errored.error = Some("not found".into());
        let mut merged = row();
        merged.state = Some(PrState::Merged);
        merged.updated_since_review = true;
        let rows = [row(), unknown, errored, merged];
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                assert_eq!(reviews(ui, &rows, Some("gh auth login"), 0), None);
                assert_eq!(reviews(ui, &[], None, 0), None);
            });
            out.textures_delta.clear();
        }
    }

    #[test]
    fn clan_view_marks_pr_nodes() {
        use crate::clan::ClanData;
        use crate::model::ClanSnapshot;
        use crate::orca::Terminal;
        use crate::ui::clan_view::ClanView;
        let data = ClanData {
            terminals: vec![Terminal {
                handle: "term_a".into(),
                ..Terminal::default()
            }],
            ..ClanData::default()
        };
        let snapshot = ClanSnapshot::build(&data, 0);
        let mut clan = ClanView::new();
        clan.sync(&snapshot);
        let id = NodeId::terminal("term_a");
        let pr = |g: &ClanView| g.pr_ready().contains(&id);
        assert!(!pr(&clan));
        clan.set_pr_ready([id.clone()].into());
        assert!(pr(&clan));
        clan.sync(&snapshot);
        assert!(pr(&clan), "kept across syncs");
        clan.set_pr_ready(Default::default());
        assert!(!pr(&clan));
    }
}
