use super::*;
use crate::model::RunSummary;

fn node(id: &str, kind: NodeKind, run: Option<&str>) -> Node {
    Node {
        status_summary: None,
        mission: None,
        id: NodeId(id.to_string()),
        kind,
        label: id.to_string(),
        terminal_handle: None,
        live: true,
        run_id: run.map(str::to_string),
        task_id: None,
        dispatch_id: None,
        agent: None,
        worktree_path: None,
        branch: None,
        last_output_ms: None,
        preview: None,
        state: NodeState::Working,
        worker_state: None,
        dispatch_status: None,
        worker_terminal_state: None,
        released_at_ms: None,
        parked_at_ms: None,
    }
}

fn id(s: &str) -> NodeId {
    NodeId(s.to_string())
}

const ORCA: &str = "/Users/x/orca/workspaces";

/// Run `alpha` in repo `shop` (coordinator, a live worker, a released dispatch without a
/// worktree), run `beta` in repo `infra` and a loose terminal in `stronghold`.
fn snapshot() -> ClanSnapshot {
    let mut s = ClanSnapshot::default();
    s.runs = vec![
        RunSummary {
            id: "alpha".into(),
            objective: Some("Migrate checkout to Stripe".into()),
            coordinator: Some(id("ca")),
            task_counts: Some(TaskCounts {
                ready: 3,
                dispatched: 2,
                completed: 14,
                ..TaskCounts::default()
            }),
        },
        RunSummary {
            id: "beta".into(),
            objective: Some("Upgrade Postgres".into()),
            coordinator: Some(id("cb")),
            task_counts: None,
        },
    ];

    let mut ca = node("ca", NodeKind::Coordinator, Some("alpha"));
    ca.worktree_path = Some(format!("{ORCA}/shop/main"));
    ca.last_output_ms = Some(1_000);
    ca.state = NodeState::Idle;
    let mut a1 = node("a1", NodeKind::Worker, Some("alpha"));
    a1.worktree_path = Some(format!("{ORCA}/shop/feat-pay"));
    a1.branch = Some("feat/pay-intents".into());
    a1.state = NodeState::Stalled;
    let mut a2 = node("a2", NodeKind::Worker, Some("alpha"));
    a2.live = false;
    a2.released_at_ms = Some(500);
    a2.state = NodeState::Done;

    let mut cb = node("cb", NodeKind::Coordinator, Some("beta"));
    cb.worktree_path = Some(format!("{ORCA}/infra/pg"));
    cb.last_output_ms = Some(5_000);
    let mut b1 = node("b1", NodeKind::Worker, Some("beta"));
    b1.worktree_path = Some(format!("{ORCA}/infra/pg-17"));

    let mut loose = node("loose", NodeKind::Terminal, None);
    loose.worktree_path = Some("/Users/x/repo/saker/stronghold-worktrees/myr-1".into());
    loose.state = NodeState::NeedsInput;

    s.nodes = vec![ca, a1, a2, cb, b1, loose];
    s
}

fn visible(filter: &ClanFilter, s: &ClanSnapshot) -> Vec<String> {
    s.nodes
        .iter()
        .filter(|n| filter.matches(n, s))
        .map(|n| n.id.0.clone())
        .collect()
}

#[test]
fn repo_of_orca_workspace() {
    assert_eq!(
        repo_of("/Users/x/orca/workspaces/shop/feat-pay").as_deref(),
        Some("shop")
    );
    assert_eq!(
        repo_of("/Users/x/orca/workspaces/shop/feat-pay/").as_deref(),
        Some("shop")
    );
    assert_eq!(
        repo_of("/Users/x/orca/workspaces/shop").as_deref(),
        Some("shop")
    );
}

#[test]
fn repo_of_falls_back_to_the_repo_dir() {
    assert_eq!(
        repo_of("/Users/x/code/saker/stronghold").as_deref(),
        Some("stronghold")
    );
    assert_eq!(
        repo_of("/Users/x/repo/stronghold-worktrees/myr-k7y.6").as_deref(),
        Some("stronghold")
    );
    assert_eq!(repo_of("/"), None);
    assert_eq!(repo_of(""), None);
}

#[test]
fn default_filter_shows_everything() {
    let s = snapshot();
    let filter = ClanFilter::default();
    assert!(!filter.is_active());
    assert_eq!(visible(&filter, &s).len(), s.nodes.len());
    assert!(filter.hidden(&s).is_empty());
}

#[test]
fn worker_without_worktree_inherits_coordinator_repo() {
    let s = snapshot();
    assert_eq!(node_repo(&s.nodes[2], &s), "shop");
    let mut orphan = node("x", NodeKind::Worker, None);
    orphan.worktree_path = None;
    assert_eq!(node_repo(&orphan, &s), NO_REPO);
}

#[test]
fn repo_filter() {
    let s = snapshot();
    let filter = ClanFilter {
        repos: ["infra".to_string()].into(),
        ..ClanFilter::default()
    };
    assert_eq!(visible(&filter, &s), ["cb", "b1"]);
}

#[test]
fn state_and_kind_filters() {
    let s = snapshot();
    let filter = ClanFilter {
        states: [NodeState::Stalled, NodeState::NeedsInput].into(),
        ..ClanFilter::default()
    };
    assert_eq!(visible(&filter, &s), ["a1", "loose"]);

    let filter = ClanFilter {
        kinds: [NodeKind::Coordinator].into(),
        ..ClanFilter::default()
    };
    assert_eq!(visible(&filter, &s), ["ca", "cb"]);
}

#[test]
fn loose_and_released_toggles() {
    let s = snapshot();
    let filter = ClanFilter {
        show_loose: false,
        show_released: false,
        ..ClanFilter::default()
    };
    assert_eq!(visible(&filter, &s), ["ca", "a1", "cb", "b1"]);
    assert_eq!(filter.hidden(&s), [id("a2"), id("loose")].into());
}

#[test]
fn text_matches_label_branch_and_objective_case_insensitively() {
    let s = snapshot();
    let by = |text: &str| {
        let filter = ClanFilter {
            text: text.into(),
            ..ClanFilter::default()
        };
        visible(&filter, &s)
    };
    assert_eq!(by("PAY-INTENTS"), ["a1"]);
    assert_eq!(by("stripe"), ["ca", "a1", "a2"]);
    assert_eq!(by("loose"), ["loose"]);
    assert_eq!(by("  "), ["ca", "a1", "a2", "cb", "b1", "loose"]);
    assert!(by("nothing-matches").is_empty());
}

#[test]
fn filters_combine() {
    let s = snapshot();
    let filter = ClanFilter {
        repos: ["shop".to_string()].into(),
        kinds: [NodeKind::Worker].into(),
        show_released: false,
        ..ClanFilter::default()
    };
    assert_eq!(visible(&filter, &s), ["a1"]);
}

#[test]
fn counts() {
    let s = snapshot();
    let repos = repo_counts(&s);
    assert_eq!(repos["shop"], 3);
    assert_eq!(repos["infra"], 2);
    assert_eq!(repos["stronghold"], 1);
    assert_eq!(state_counts(&s)[&NodeState::Working], 2);
    assert_eq!(kind_counts(&s)[&NodeKind::Worker], 3);
}

#[test]
fn toggle_member_treats_empty_as_all() {
    let universe = ["a", "b", "c"].map(String::from);
    let mut set = BTreeSet::new();
    toggle_member(&mut set, &universe, &"b".to_string());
    assert_eq!(set, ["a", "c"].map(String::from).into());
    toggle_member(&mut set, &universe, &"a".to_string());
    assert_eq!(set, ["c"].map(String::from).into());
    toggle_member(&mut set, &universe, &"a".to_string());
    toggle_member(&mut set, &universe, &"b".to_string());
    assert!(set.is_empty(), "all selected collapses to empty");
}

#[test]
fn toggle_chip_adds_and_removes() {
    let mut set = BTreeSet::new();
    toggle_chip(&mut set, NodeState::Stalled);
    assert_eq!(set, [NodeState::Stalled].into());
    toggle_chip(&mut set, NodeState::Stalled);
    assert!(set.is_empty());
}

#[test]
fn runs_sorted_by_recent_activity() {
    let s = snapshot();
    let rows = run_rows(&s);
    assert_eq!(rows[0].id, "beta");
    assert_eq!(rows[0].last_activity_ms, Some(5_000));
    assert_eq!(rows[0].workers, 1);
    assert_eq!(rows[1].id, "alpha");
    assert_eq!(rows[1].workers, 2);
    assert_eq!(rows[1].coordinator_state, Some(NodeState::Idle));
}

#[test]
fn task_summary_lists_non_zero_buckets() {
    let s = snapshot();
    assert_eq!(
        task_summary(&s.runs[0].task_counts.unwrap()),
        "3 ready · 2 running · 14 done"
    );
    assert_eq!(task_summary(&TaskCounts::default()), "no tasks");
}

#[test]
fn sidebar_renders_headless() {
    let ctx = egui::Context::default();
    let s = snapshot();
    let mut filter = ClanFilter::default();
    let mut response = SidebarResponse::default();
    ctx.run_ui(egui::RawInput::default(), |ui| {
        response = sidebar(ui, &s, &mut filter);
    })
    .drop_without_applying_deltas();
    assert_eq!(response, SidebarResponse::default());
}

/// Regression: a row wider than the panel made the resizable sidebar grow every frame until the
/// farm was squeezed out.
#[test]
fn sidebar_panel_width_is_stable() {
    let ctx = egui::Context::default();
    let s = snapshot();
    let mut filter = ClanFilter::default();
    let mut whip_log = crate::ui::whip_log::WhipLog::default();
    whip_log.extend((1..=40).map(long_whip_item));
    let whip_status = crate::whip::WhipStatus {
        enabled: true,
        dry_run: true,
        findings: 12,
        last_tick_ms: Some(0),
        ..Default::default()
    };
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 800.0),
        )),
        ..Default::default()
    };
    let mut widths = Vec::new();
    for _ in 0..30 {
        ctx.run_ui(input(), |ui| {
            let width = egui::Panel::left("sidebar")
                .resizable(true)
                .default_size(260.0)
                .show(ui, |ui| {
                    sidebar_with(ui, &s, &mut filter, |ui| {
                        whip_log.section(ui, &whip_status, &s, 5_000);
                    });
                })
                .response
                .rect
                .width();
            widths.push(width);
        })
        .drop_without_applying_deltas();
    }
    let settled = widths[5];
    assert!(
        widths[5..].iter().all(|w| (w - settled).abs() < 0.5),
        "sidebar width drifted: {widths:?}"
    );
    assert!(settled < 400.0, "sidebar grew to {settled}");
}

/// A whip log entry with long texts on a node of [`snapshot`].
fn long_whip_item(seq: u64) -> crate::whip::WhipLogItem {
    let long = "a very long piece of text without any natural break ".repeat(8);
    crate::whip::WhipLogItem {
        seq,
        entry: crate::whip::WhipLogEntry {
            at_ms: 1_000,
            action: "nudge #1 via bus to dispatch:d1".into(),
            target: long.clone(),
            reason: long.clone(),
            dry_run: seq.is_multiple_of(2),
            outcome: format!("failed: {long}"),
            manual: false,
        },
        handle: Some(long),
        run_id: Some("alpha".into()),
        task_id: None,
    }
}

#[test]
fn cache_derives_once_per_snapshot_and_recounts_hidden_per_filter() {
    let mut s = snapshot();
    let mut cache = SidebarCache::default();
    let groups = repo_groups(&s);
    let derived = &cache.derived(&s).groups;
    assert_eq!(derived.len(), groups.len());
    assert_eq!(derived[0].runs[0].row, groups[0].runs[0]);
    assert_eq!(cache.derived(&s).repos, repo_counts(&s));

    let workers = ClanFilter {
        kinds: [NodeKind::Worker].into(),
        ..ClanFilter::default()
    };
    let hidden = workers.hidden(&s).len();
    assert_eq!(cache.hidden_count(&s, &ClanFilter::default()), 0);
    assert_eq!(cache.hidden_count(&s, &workers), hidden);

    // Changes to the snapshot show once the cache is told.
    s.nodes.pop();
    assert_eq!(cache.derived(&s).repos, snapshot_repo_counts());
    cache.snapshot_changed();
    assert_eq!(cache.derived(&s).repos, repo_counts(&s));
    assert_ne!(repo_counts(&s), snapshot_repo_counts());
}

fn snapshot_repo_counts() -> BTreeMap<String, usize> {
    repo_counts(&snapshot())
}

#[test]
fn filters_never_hide_the_king_and_counts_skip_it() {
    let mut s = snapshot();
    s.add_king();
    let filters = [
        ClanFilter {
            show_loose: false,
            show_released: false,
            ..ClanFilter::default()
        },
        ClanFilter {
            states: [NodeState::Done].into(),
            ..ClanFilter::default()
        },
        ClanFilter {
            kinds: [NodeKind::Worker].into(),
            ..ClanFilter::default()
        },
        ClanFilter {
            repos: ["infra".to_string()].into(),
            ..ClanFilter::default()
        },
        ClanFilter {
            text: "no such node".into(),
            ..ClanFilter::default()
        },
    ];
    for filter in filters {
        assert!(!filter.hidden(&s).contains(&NodeId::king()), "{filter:?}");
    }
    assert_eq!(kind_counts(&s).get(&NodeKind::King), None);
    assert_eq!(state_counts(&s).values().sum::<usize>(), 6);
    assert_eq!(repo_counts(&s).values().sum::<usize>(), 6);
}

#[test]
fn runs_and_loose_terminals_group_by_repo() {
    let mut s = snapshot();
    let mut other = node("other", NodeKind::Terminal, None);
    other.worktree_path = Some(format!("{ORCA}/infra/scratch"));
    other.label = "a scratch shell".into();
    s.nodes.push(other);
    let mut bare = node("bare", NodeKind::Terminal, None);
    bare.state = NodeState::Idle;
    s.nodes.push(bare);

    let groups = repo_groups(&s);
    let names: Vec<&str> = groups.iter().map(|g| g.repo.as_str()).collect();
    assert_eq!(names, ["infra", "shop", "stronghold", NO_REPO]);

    let infra = &groups[0];
    assert_eq!(infra.runs.len(), 1);
    assert_eq!(infra.runs[0].id, "beta");
    assert_eq!(infra.loose.len(), 1);
    assert_eq!(infra.loose[0].id, id("other"));
    assert_eq!(infra.states.values().sum::<usize>(), 3);

    let shop = &groups[1];
    assert_eq!(shop.runs[0].id, "alpha");
    assert!(shop.loose.is_empty());
    // The released worker without a worktree counts under its run's repo.
    assert_eq!(shop.states.get(&NodeState::Done), Some(&1));
    assert_eq!(shop.states.values().sum::<usize>(), 3);

    let stronghold = &groups[2];
    assert!(stronghold.runs.is_empty());
    assert_eq!(stronghold.loose[0].state, NodeState::NeedsInput);
    assert_eq!(groups[3].loose[0].id, id("bare"));
}

#[test]
fn clicking_a_repo_header_focuses_its_region() {
    let s = snapshot();
    let mut filter = ClanFilter::default();
    let response = crate::ui::test_util::click_label("infra", |ui| sidebar(ui, &s, &mut filter));
    assert_eq!(response.focus_repo.as_deref(), Some("infra"));
    assert_eq!(response.select, None);
}

#[test]
fn clicking_a_loose_terminal_selects_and_pans_to_it() {
    let mut s = snapshot();
    s.nodes[5].label = "karl's shell".into();
    let mut filter = ClanFilter::default();
    let response =
        crate::ui::test_util::click_label("karl's shell", |ui| sidebar(ui, &s, &mut filter));
    assert_eq!(response.select, Some(id("loose")));
    assert_eq!(response.focus_node, Some(id("loose")));
}

#[test]
fn repo_plus_button_asks_for_a_new_session_in_that_repo() {
    let s = snapshot();
    let mut filter = ClanFilter::default();
    let repo = repo_groups(&s)
        .into_iter()
        .map(|g| g.repo)
        .find(|r| r != NO_REPO && r != RESTING_AREA)
        .expect("a repo");
    // The "+" shows while the pointer is on the repo's row.
    let plus = crate::ui::icons::PLUS.to_string();
    let response =
        crate::ui::test_util::click_labels(&[&repo, &plus], |ui| sidebar(ui, &s, &mut filter));
    assert_eq!(response.new_session_repo, Some(repo));
    assert_eq!(response.focus_repo, None);
}

#[test]
fn show_failures_expands_the_run_without_focusing_it() {
    let mut snapshot = snapshot();
    snapshot.run_failures.insert(
        "alpha".into(),
        vec![crate::whip::rules::failures::Failure {
            attempt: "attempt".into(),
            task_id: "task".into(),
            label: "Checkout".into(),
            reason: "Build failed".into(),
            last_output: Some("Missing import".into()),
            failed_at_ms: Some(1),
        }],
    );
    let mut filter = ClanFilter::default();
    let (response, expanded) = crate::ui::test_util::click_label("Show failures", |ui| {
        let response = sidebar(ui, &snapshot, &mut filter);
        let expanded = ui
            .ctx()
            .data_mut(|d| d.get_temp::<bool>(egui::Id::new(("run-failures", "alpha"))));
        (response, expanded)
    });
    assert_eq!(expanded, Some(true));
    assert!(response.focus_run.is_none());
}

#[test]
fn a_risen_loose_terminal_carries_its_rising() {
    let mut s = snapshot();
    let risen = crate::risen::fixture("loose");
    s.risen.insert(id("loose"), risen.clone());
    let groups = repo_groups(&s);
    let rows: Vec<&LooseRow> = groups.iter().flat_map(|g| &g.loose).collect();
    let row = rows.iter().find(|r| r.id == id("loose")).unwrap();
    assert_eq!(row.risen, Some(risen.caption()));
    assert!(
        rows.iter()
            .filter(|r| r.id != id("loose"))
            .all(|r| r.risen.is_none())
    );
}

#[test]
fn the_caret_collapses_a_repo_without_focusing_it() {
    let s = snapshot();
    let mut filter = ClanFilter::default();
    let caret = crate::ui::icons::CARET_DOWN.to_string();
    let response = crate::ui::test_util::click_label(&caret, |ui| sidebar(ui, &s, &mut filter));
    assert_eq!(response.focus_repo, None);
    assert_eq!(response.select, None);
    let after = crate::ui::test_util::after_clicks(&[&caret], |ui| {
        sidebar(ui, &s, &mut filter);
    });
    assert!(
        crate::ui::test_util::text_center(&after, &crate::ui::icons::CARET_RIGHT.to_string())
            .is_some()
    );
}

#[test]
fn the_selected_row_is_tinted() {
    let s = snapshot();
    let mut filter = ClanFilter::default();
    let mut cache = SidebarCache::default();
    let mut tinted = |selected: Option<&NodeId>| {
        let ctx = egui::Context::default();
        let mut active = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            active = Some(crate::ui::tokens::of(ui).p.active);
            sidebar_selected(ui, &s, &mut cache, &mut filter, selected, None, |_| {});
        });
        output.textures_delta.clear();
        let active = active.unwrap();
        crate::ui::test_util::shapes(&output)
            .into_iter()
            .filter(|shape| matches!(shape, egui::Shape::Rect(r) if r.fill == active))
            .count()
    };
    assert_eq!(tinted(None), 0);
    assert_eq!(tinted(Some(&id("loose"))), 1);
}

fn needs_item(n: usize, kind: crate::attention::needs::NeedsKind) -> NeedsItem {
    NeedsItem {
        key: format!("report:{n}"),
        group: crate::attention::needs::Group::Dwarf,
        kind,
        title: format!("Item {n}"),
        subtitle: "Dvalin Copperkey".into(),
        since_ms: Some(0),
        urgent: false,
        target: NeedsTarget::Node(id(&format!("n{n}"))),
    }
}

fn with_needs(
    ui: &mut egui::Ui,
    s: &ClanSnapshot,
    filter: &mut ClanFilter,
    needs: &NeedsSummary,
) -> SidebarResponse {
    sidebar_selected(
        ui,
        s,
        &mut SidebarCache::default(),
        filter,
        None,
        Some(needs),
        |_| {},
    )
}

#[test]
fn needs_you_rows_open_their_target_and_all_reports_opens_the_window() {
    use crate::attention::needs::NeedsKind;
    let s = snapshot();
    let mut filter = ClanFilter::default();
    let needs = NeedsSummary {
        items: vec![
            needs_item(1, NeedsKind::Question),
            needs_item(2, NeedsKind::Todo),
        ],
        urgent: 0,
    };
    let output = crate::ui::test_util::after_clicks(&[], |ui| {
        with_needs(ui, &s, &mut filter, &needs);
    });
    let y = |t| crate::ui::test_util::text_center(&output, t).unwrap().y;
    assert!(y("NEEDS YOU") < y("Item 1") && y("Item 1") < y("Item 2"));
    assert!(y("Item 2") < y("REPOS"));
    let picked =
        crate::ui::test_util::click_label("Item 2", |ui| with_needs(ui, &s, &mut filter, &needs));
    assert_eq!(picked.needs, Some(NeedsTarget::Node(id("n2"))));
    assert_eq!(picked.focus_repo, None);
    let all = crate::ui::test_util::click_label("All reports", |ui| {
        with_needs(ui, &s, &mut filter, &needs)
    });
    assert!(all.open_reports);
    let empty = crate::ui::test_util::after_clicks(&[], |ui| {
        with_needs(ui, &s, &mut filter, &NeedsSummary::default());
    });
    assert!(crate::ui::test_util::text_center(&empty, "Nothing needs you").is_some());
}

#[test]
fn needs_you_folds_long_lists() {
    use crate::attention::needs::NeedsKind;
    let s = snapshot();
    let mut filter = ClanFilter::default();
    let needs = NeedsSummary {
        items: (1..=7).map(|n| needs_item(n, NeedsKind::Blocked)).collect(),
        urgent: 0,
    };
    let folded = crate::ui::test_util::after_clicks(&[], |ui| {
        with_needs(ui, &s, &mut filter, &needs);
    });
    assert!(crate::ui::test_util::text_center(&folded, "Item 5").is_some());
    assert!(crate::ui::test_util::text_center(&folded, "Item 6").is_none());
    let open = crate::ui::test_util::after_clicks(&["2 more"], |ui| {
        with_needs(ui, &s, &mut filter, &needs);
    });
    assert!(crate::ui::test_util::text_center(&open, "Item 7").is_some());
}

/// egui draws ID clashes into debug builds; the sidebar must not have any.
#[test]
fn the_sidebar_has_no_id_clashes() {
    use crate::attention::needs::NeedsKind;
    let mut s = snapshot();
    s.nodes[5].label = "karl's shell".into();
    let mut filter = ClanFilter::default();
    let needs = NeedsSummary {
        items: vec![needs_item(1, NeedsKind::Question)],
        urgent: 0,
    };
    let output = crate::ui::test_util::after_clicks(&["karl's shell"], |ui| {
        with_needs(ui, &s, &mut filter, &needs);
    });
    let texts = crate::ui::test_util::texts(&output);
    assert!(!texts.iter().any(|t| t.contains("widget ID")), "{texts:?}");
}
