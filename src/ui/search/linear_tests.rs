use super::*;
use crate::linear::{Issue, Project, State};

fn issues() -> Vec<Issue> {
    (0..12)
        .map(|n| Issue {
            identifier: format!("DEMO-{n}"),
            title: "Repair wooden bridges".into(),
            url: format!("https://linear.app/example/issue/DEMO-{n}"),
            description: None,
            state: State {
                name: "Started".into(),
                kind: "started".into(),
                color: None,
            },
            project: Some(Project {
                name: "North country".into(),
            }),
            priority_label: "High".into(),
            updated_at: "2026-10-20".into(),
        })
        .collect()
}

#[test]
fn linear_section_matches_key_title_and_project_and_is_capped() {
    let issues = issues();
    for query in ["DEMO", "wooden bridges", "north bridges"] {
        let rows = palette_rows(
            &[],
            query,
            &Recents::default(),
            &ActionContext::default(),
            &issues,
        );
        let linear: Vec<_> = rows
            .iter()
            .filter(|r| matches!(r.item, PaletteItem::LinearIssue { .. }))
            .collect();
        assert_eq!(linear.len(), 8);
        assert_eq!(linear[0].header, Some("Linear issues"));
    }
    for query in ["", "> DEMO", "absent title"] {
        let rows = palette_rows(
            &[],
            query,
            &Recents::default(),
            &ActionContext::default(),
            &issues,
        );
        assert!(
            !rows
                .iter()
                .any(|r| matches!(r.item, PaletteItem::LinearIssue { .. }))
        );
    }
}

#[test]
fn typing_an_issue_key_draws_the_issue_and_enter_opens_it() {
    let ctx = egui::Context::default();
    let mut palette = SearchPalette::default();
    palette.open();
    let issues = issues();
    let mut picked = None;
    for frame in 0..5 {
        let events = match frame {
            2 => vec![egui::Event::Text("DEMO-7".into())],
            4 => vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            _ => vec![],
        };
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 900.0),
                )),
                time: Some(frame as f64 / 60.0),
                events,
                ..Default::default()
            },
            |ui| {
                picked = palette.show(
                    ui.ctx(),
                    None,
                    None,
                    &BTreeSet::new(),
                    &ActionContext::default(),
                    &issues,
                );
            },
        );
        if frame == 3 {
            for label in ["LINEAR ISSUES", "DEMO-7", "Repair wooden bridges"] {
                assert!(
                    crate::ui::test_util::text_center(&output, label).is_some(),
                    "{label} drawn"
                );
            }
        }
        output.textures_delta.clear();
    }
    assert_eq!(picked, Some(SearchOutcome::OpenLinear("DEMO-7".into())));
}

#[test]
fn exact_issue_key_precedes_a_matching_dwarf() {
    let entries = vec![SearchEntry::new(
        NodeId("dwarf".into()),
        NodeKind::Terminal,
        "DEMO-7".into(),
        NodeState::Working,
        Activity::Active,
        vec![(Field::Label, "DEMO-7".into())],
    )];
    let rows = palette_rows(
        &entries,
        "DEMO-7",
        &Recents::default(),
        &ActionContext::default(),
        &issues(),
    );
    assert!(matches!(&rows[0].item, PaletteItem::LinearIssue { key, .. } if key == "DEMO-7"));
}
