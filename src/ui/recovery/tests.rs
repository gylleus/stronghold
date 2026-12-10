use super::*;
use crate::ui::test_util::text_center;
use fixture::*;

struct Harness {
    ctx: egui::Context,
    panel: RecoveryPanel,
    fake: Arc<Fake>,
    time: f64,
}

impl Harness {
    fn new() -> Self {
        let fake = Arc::new(Fake::new());
        let mut h = Self {
            ctx: egui::Context::default(),
            panel: RecoveryPanel::new(fake.clone()),
            fake,
            time: 0.0,
        };
        h.settle();
        h
    }
    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.time += 0.05;
        let mut out = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 1100.0),
                )),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |ui| {
                self.panel.show_modal(ui.ctx());
                self.panel.banner(ui);
            },
        );
        out.textures_delta.clear();
        out
    }
    fn click(&mut self, label: &str) {
        let at = (0..12)
            .find_map(|_| {
                let out = self.frame(vec![]);
                let rect = if self.panel.is_open() {
                    self.ctx
                        .memory(|m| m.area_rect(egui::Id::new("fallen-modal")))
                } else {
                    None
                };
                fn find(
                    shape: &egui::Shape,
                    label: &str,
                    rect: Option<egui::Rect>,
                ) -> Option<egui::Pos2> {
                    match shape {
                        egui::Shape::Text(t) if t.galley.text() == label => {
                            let at = t.pos
                                + t.galley
                                    .rows
                                    .first()?
                                    .rect_without_leading_space()
                                    .center()
                                    .to_vec2();
                            rect.is_none_or(|r| r.contains(at)).then_some(at)
                        }
                        egui::Shape::Vec(shapes) => {
                            shapes.iter().find_map(|s| find(s, label, rect))
                        }
                        _ => None,
                    }
                }
                out.shapes.iter().find_map(|s| find(&s.shape, label, rect))
            })
            .unwrap_or_else(|| panic!("no {label}"));
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
    }
    /// The dialog header's ✕.
    fn close(&mut self) {
        self.click(&crate::ui::icons::X.to_string());
    }
    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.frame(vec![]);
            if self.panel.busy.is_none() && self.panel.background.is_none() {
                break;
            }
            assert!(Instant::now() < deadline, "act did not finish");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn review(&mut self) {
        self.click("Raise…");
        self.click("Raise 2");
        self.settle();
        assert!(self.panel.can_confirm());
    }
    fn raises(&self) -> Vec<(Selection, String)> {
        self.fake
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter_map(|c| match c {
                Call::Raise(s, d) => Some((s.clone(), d.clone())),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn confirm_uses_the_shown_digest_and_selection() {
    let mut h = Harness::new();
    h.review();
    let digest = h.panel.reviewed.as_ref().unwrap().plan.plan_digest.clone();
    h.click("Confirm");
    h.settle();
    assert_eq!(
        h.raises(),
        [(
            Selection {
                ids: vec![WORKER.into(), COORDINATOR.into()],
                retry: false
            },
            digest
        )]
    );
    assert!(h.panel.take_notice().unwrap().is_ok());
    assert!(h.panel.take_notice().is_none());
}

#[test]
fn selection_changes_require_another_dry_run() {
    let mut h = Harness::new();
    h.review();
    h.click("Lady Copper");
    assert!(!h.panel.can_confirm());
    h.click("Confirm");
    assert!(h.raises().is_empty());
    h.click("Update the plan");
    h.settle();
    assert!(h.panel.can_confirm());
    h.click("Confirm");
    h.settle();
    assert_eq!(h.raises()[0].0.ids, [WORKER]);
}

#[test]
fn parked_starts_unchecked_and_blocked_cannot_be_checked() {
    let mut h = Harness::new();
    h.click("Raise…");
    assert!(!h.panel.selected.contains(PARKED));
    h.click("Sir Moss");
    assert!(h.panel.selected.contains(PARKED));
    h.click("The Envoy");
    assert!(!h.panel.selected.contains(ENVOY));
}

#[test]
fn changed_plan_refusal_plans_once_and_waits_for_confirm() {
    let mut h = Harness::new();
    h.fake.state.lock().unwrap().refusal = Some(Refusal::PlanChanged);
    h.review();
    h.click("Confirm");
    h.settle();
    assert!(
        h.panel
            .note
            .as_deref()
            .unwrap()
            .contains("The plan changed")
    );
    assert!(h.panel.can_confirm());
    assert_eq!(h.raises().len(), 1);
    let calls = &h.fake.state.lock().unwrap().calls;
    assert_eq!(
        calls.iter().filter(|c| matches!(c, Call::Plan(_))).count(),
        2
    );
}

#[test]
fn another_batch_refusal_never_replans_or_retries_automatically() {
    let mut h = Harness::new();
    h.fake.state.lock().unwrap().refusal = Some(Refusal::BeingRaised);
    h.review();
    h.click("Confirm");
    h.settle();
    assert_eq!(h.raises().len(), 1);
    assert!(
        h.panel
            .take_notice()
            .unwrap()
            .unwrap_err()
            .contains("Another raise")
    );
    assert_eq!(
        h.fake
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| matches!(c, Call::Plan(_)))
            .count(),
        1
    );
}

#[test]
fn a_held_batch_streams_progress_without_blocking_frames_or_allowing_dismiss() {
    let mut h = Harness::new();
    let (release, held) = crossbeam_channel::bounded(1);
    *h.fake.raise_hold.lock().unwrap() = Some(held);
    h.review();
    let started = Instant::now();
    h.click("Confirm");
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.panel.progress.get(COORDINATOR).and_then(|r| r.phase) != Some(Phase::Launching) {
        h.frame(vec![]);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(h.panel.progress[WORKER].phase, Some(Phase::Raised));
    assert!(h.panel.is_raising());
    h.click("Dismiss…");
    assert!(h.panel.dismissing.is_none());
    assert!(started.elapsed() < Duration::from_secs(3));
    release.send(()).unwrap();
    h.settle();
    assert!(!h.panel.is_raising());
}

#[test]
fn retry_requires_backend_eligibility_fresh_plan_and_confirmation() {
    let mut h = Harness::new();
    h.fake
        .state
        .lock()
        .unwrap()
        .outcomes
        .insert(WORKER.into(), OutcomeStatus::Attempted);
    h.review();
    h.click("Confirm");
    h.settle();
    assert!(!h.panel.retries.contains(WORKER));
    assert!(text_center(&h.frame(vec![]), "Retry").is_none());
    assert_eq!(h.raises().len(), 1);
    h.fake
        .state
        .lock()
        .unwrap()
        .retry_eligible
        .insert(WORKER.into());
    h.click("Refresh");
    h.settle();
    assert!(h.panel.retries.contains(WORKER));
    h.click("Retry");
    h.settle();
    assert_eq!(h.raises().len(), 1);
    assert!(h.panel.reviewed.as_ref().unwrap().selection.retry);
    h.click("Confirm");
    h.settle();
    assert_eq!(h.raises().len(), 2);
    assert!(h.raises()[1].0.retry);
}

#[test]
fn not_started_requires_a_new_plan_but_not_retry() {
    let mut h = Harness::new();
    h.fake
        .state
        .lock()
        .unwrap()
        .outcomes
        .insert(WORKER.into(), OutcomeStatus::NotStarted);
    h.review();
    h.click("Confirm");
    h.settle();
    assert_eq!(h.panel.progress[WORKER].phase, Some(Phase::NotStarted));
    h.click("Sir Forge");
    h.click("Raise 1");
    h.settle();
    assert!(!h.panel.reviewed.as_ref().unwrap().selection.retry);
    assert_eq!(h.raises().len(), 1);
}

#[test]
fn dismissal_requires_confirmation_and_the_banner_hides_when_settled() {
    let mut h = Harness::new();
    h.click("Dismiss…");
    assert!(
        h.fake
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .all(|c| !matches!(c, Call::Dismiss(_)))
    );
    h.click("Cancel dismissal");
    h.close();
    h.click("Dismiss…");
    h.click("Confirm dismiss");
    h.settle();
    assert_eq!(
        h.fake
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| matches!(c, Call::Dismiss(_)))
            .count(),
        1
    );
    h.close();
    assert!(text_center(&h.frame(vec![]), "Raise…").is_none());
}

#[test]
fn per_row_dismissal_captures_only_that_row() {
    let mut h = Harness::new();
    h.click("Raise…");
    h.click("Dismiss…");
    assert_eq!(h.panel.dismissing.as_ref().unwrap(), &[WORKER]);
    h.click("Confirm dismiss");
    h.settle();
    let s = h.fake.state.lock().unwrap();
    assert!(s.calls.contains(&Call::Dismiss(vec![WORKER.into()])));
    assert_eq!(
        s.plan
            .rows
            .iter()
            .filter(|i| i.fallen.status == Status::Dismissed)
            .count(),
        1
    );
}

#[test]
fn partial_failure_and_panic_preserve_completed_progress_while_closed() {
    for panic in [false, true] {
        let mut h = Harness::new();
        let (release, held) = crossbeam_channel::bounded(1);
        *h.fake.raise_hold.lock().unwrap() = Some(held);
        {
            let mut s = h.fake.state.lock().unwrap();
            s.panic_raise = panic;
            s.fail_raise = !panic;
        }
        h.review();
        h.click("Confirm");
        h.close();
        assert!(!h.panel.is_open());
        release.send(()).unwrap();
        h.settle();
        assert_eq!(h.panel.progress[WORKER].phase, Some(Phase::Raised));
        assert_eq!(h.panel.progress[COORDINATOR].phase, None);
        assert!(!h.panel.is_raising());
        assert!(
            h.panel
                .take_notice()
                .unwrap()
                .unwrap_err()
                .contains("outcome unknown")
        );
        assert!(h.panel.take_notice().is_none());
        assert_eq!(h.raises().len(), 1);
        assert!(!h.panel.is_open());
        assert!(
            h.frame(vec![])
                .viewport_output
                .values()
                .all(|v| !v.commands.contains(&egui::ViewportCommand::Focus))
        );
    }
}

#[test]
fn held_planning_disables_selection_and_validates_its_reply() {
    let mut h = Harness::new();
    let (release, held) = crossbeam_channel::bounded(1);
    *h.fake.plan_hold.lock().unwrap() = Some(held);
    h.click("Raise…");
    h.click("Raise 2");
    h.click("Lady Copper");
    assert!(h.panel.selected.contains(COORDINATOR));
    *h.fake.plan_hold.lock().unwrap() = None;
    release.send(()).unwrap();
    h.settle();
    assert!(h.panel.can_confirm());
    for empty_digest in [false, true] {
        h.click("Refresh");
        h.settle();
        {
            let mut s = h.fake.state.lock().unwrap();
            s.malformed_plan = !empty_digest;
            s.empty_digest = empty_digest;
        }
        h.click("Raise 2");
        h.settle();
        assert!(!h.panel.can_confirm());
        assert!(h.panel.error.as_deref().unwrap().contains("digest"));
    }
}

#[test]
fn the_launch_names_the_chat_style_instead_of_spelling_it_out() {
    let mut h = Harness::new();
    let launch = crate::spawn::launch_command(crate::spawn::Agent::Claude, None, None, "wake up");
    h.fake.state.lock().unwrap().plan.rows[0].launch = Some(launch);
    h.click("Raise…");
    h.click("Launch and wake text");
    let texts = crate::ui::test_util::texts(&h.frame(vec![]));
    assert!(
        texts
            .iter()
            .any(|t| t.contains("--append-system-prompt <chat style> 'wake up'")),
        "{texts:?}"
    );
    assert!(!texts.iter().any(|t| t.contains(crate::spawn::CHAT_STYLE)));
}

#[test]
fn refresh_cannot_change_the_command_beside_an_old_confirmation() {
    let mut h = Harness::new();
    h.review();
    let command = h.panel.reviewed.as_ref().unwrap().plan.rows[0]
        .launch
        .clone();
    {
        let mut s = h.fake.state.lock().unwrap();
        s.revision += 1;
        s.plan.rows[0].launch = Some("changed command".into());
    }
    h.panel.last_refresh = Some(Instant::now() - REFRESH * 2);
    h.frame(vec![]);
    assert_eq!(
        h.panel.reviewed.as_ref().unwrap().plan.rows[0].launch,
        command
    );
    assert!(h.panel.busy.is_none());
    h.click("Refresh");
    h.settle();
    assert!(!h.panel.can_confirm());
    h.click("Raise 2");
    h.settle();
    assert_eq!(
        h.panel.reviewed.as_ref().unwrap().plan.rows[0]
            .launch
            .as_deref(),
        Some("changed command")
    );
}

#[test]
fn a_graveyard_summon_disables_raise_and_confirm() {
    let mut h = Harness::new();
    h.review();
    h.panel.set_summon_busy(true);
    h.click("Confirm");
    assert!(h.raises().is_empty());
    h.panel.set_summon_busy(false);
    h.click("Confirm");
    h.settle();
    assert_eq!(h.raises().len(), 1);
}

#[test]
fn child_origin_requests_focus_root_and_only_root_renders_the_modal() {
    let mut h = Harness::new();
    let child = egui::ViewportId::from_hash_of("hold-test");
    let mut input = egui::RawInput {
        viewport_id: child,
        ..Default::default()
    };
    input.viewports.insert(
        child,
        egui::ViewportInfo {
            parent: Some(egui::ViewportId::ROOT),
            ..Default::default()
        },
    );
    let mut output = h.ctx.run_ui(input, |ui| {
        h.panel.request(ui.ctx(), GROUP.into(), None);
        h.panel.show_modal(ui.ctx());
    });
    output.textures_delta.clear();
    assert!(h.panel.is_open());
    assert!(!h.panel.focus_saved);
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Focus)
    );
    h.frame(vec![]);
    assert!(h.panel.focus_saved);
    assert!(text_center(&h.frame(vec![]), "Raise the fallen").is_some());
}

#[test]
fn closing_restores_the_prior_root_widget_focus() {
    let mut h = Harness::new();
    let id = egui::Id::new("prior-input");
    let mut value = String::new();
    let mut output = h.ctx.run_ui(Default::default(), |ui| {
        let edit = ui.add(egui::TextEdit::singleline(&mut value).id(id));
        edit.request_focus();
        h.panel.request(ui.ctx(), GROUP.into(), None);
        h.panel.show_modal(ui.ctx());
        assert_eq!(h.panel.previous_focus, Some(id));
        h.panel.close(ui.ctx());
        assert_eq!(ui.ctx().memory(|m| m.focused()), Some(id));
    });
    output.textures_delta.clear();
    assert!(!h.panel.is_open());
}

#[test]
fn empty_detection_warnings_require_three_consecutive_failures_and_clear_on_success() {
    let mut h = Harness::new();
    {
        let mut state = h.fake.state.lock().unwrap();
        state.plan.rows.clear();
        state.plan.warnings = vec!["Terminal census unavailable; recovery is held.".into()];
    }
    for failures in 1..=3 {
        h.panel.start(&h.ctx, Job::List);
        h.settle();
        assert_eq!(
            text_center(&h.frame(vec![]), "Restart recovery needs attention").is_some(),
            failures == 3
        );
    }
    h.click("Review…");
    h.settle();
    assert!(h.panel.is_open());
    assert!(
        text_center(
            &h.frame(vec![]),
            "Terminal census unavailable; recovery is held."
        )
        .is_some()
    );
    assert!(!h.panel.can_confirm());
    h.fake.state.lock().unwrap().plan.warnings.clear();
    h.click("Refresh");
    h.settle();
    h.close();
    assert!(text_center(&h.frame(vec![]), "Restart recovery needs attention").is_none());
}

#[test]
fn held_reasons_live_in_dialog_rows_instead_of_the_banner_warning_box() {
    let mut h = Harness::new();
    {
        let mut state = h.fake.state.lock().unwrap();
        let row = &mut state.plan.rows[0];
        row.held = true;
        row.fallen.held_since = Some(1);
        row.fallen.held_reason = Some("Original terminal identity is uncertain".into());
        state.plan.warnings = vec!["forge-fix: Original terminal identity is uncertain".into()];
    }
    h.panel.start(&h.ctx, Job::List);
    h.settle();
    assert!(text_center(&h.frame(vec![]), "Restart recovery needs attention").is_none());
    h.click("Raise…");
    h.settle();
    assert!(
        text_center(
            &h.frame(vec![]),
            "Held: Original terminal identity is uncertain; can't tell yet whether it is running"
        )
        .is_some()
    );
}

#[test]
fn background_detection_leaves_selection_and_raise_clickable_and_discards_stale_reply() {
    let mut h = Harness::new();
    h.click("Raise…");
    h.settle();
    let (release, held) = crossbeam_channel::bounded(1);
    *h.fake.list_hold.lock().unwrap() = Some(held);
    h.fake.state.lock().unwrap().plan.rows.clear();
    let calls = h.fake.state.lock().unwrap().calls.len();
    h.panel.start(&h.ctx, Job::List);
    let deadline = Instant::now() + Duration::from_secs(2);
    while h.fake.state.lock().unwrap().calls.len() == calls {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(h.panel.busy.is_none());
    h.fake.state.lock().unwrap().plan = mixed();
    h.click("Sir Forge");
    assert_eq!(h.panel.selection().ids, [COORDINATOR]);
    h.click("Raise 1");
    while h.panel.busy.is_some() {
        h.frame(vec![]);
        assert!(Instant::now() < deadline);
    }
    assert!(h.panel.can_confirm());
    let digest = h.panel.reviewed.as_ref().unwrap().plan.plan_digest.clone();
    release.send(()).unwrap();
    h.settle();
    assert_eq!(h.panel.reviewed.as_ref().unwrap().plan.plan_digest, digest);
    assert!(!h.panel.rows.is_empty());
    assert!(h.panel.can_confirm());
}

#[test]
fn empty_idle_banner_only_reads_persisted_data_and_full_checks_are_a_minute_apart() {
    let mut h = Harness::new();
    h.fake.state.lock().unwrap().plan.rows.clear();
    h.panel.last_snapshot = None;
    h.settle();
    h.fake.state.lock().unwrap().calls.clear();
    for _ in 0..4 {
        h.panel.last_snapshot = None;
        h.settle();
    }
    assert!(
        h.fake
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .all(|c| matches!(c, Call::Persisted))
    );
    h.fake.state.lock().unwrap().plan = mixed();
    h.panel.last_snapshot = None;
    h.settle();
    h.fake.state.lock().unwrap().calls.clear();
    h.panel.last_refresh = Some(Instant::now() - Duration::from_secs(59));
    h.settle();
    assert!(!h.fake.state.lock().unwrap().calls.contains(&Call::Fallen));
    h.panel.last_refresh = Some(Instant::now() - Duration::from_secs(60));
    h.settle();
    assert_eq!(
        h.fake
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| matches!(c, Call::Fallen))
            .count(),
        1
    );
}

#[test]
fn reopening_the_same_group_resets_unreviewed_defaults() {
    let mut h = Harness::new();
    h.review();
    h.click("Confirm");
    h.settle();
    h.fake.state.lock().unwrap().plan = mixed();
    h.close();
    h.panel.last_snapshot = None;
    h.settle();
    h.click("Raise…");
    h.settle();
    assert_eq!(h.panel.selection().ids, [WORKER, COORDINATOR]);
    assert!(text_center(&h.frame(vec![]), "Raise 2").is_some());
}

#[test]
fn plan_changed_while_closed_notifies_without_an_automatic_raise() {
    let mut h = Harness::new();
    h.review();
    h.panel.open = false;
    h.panel.finish(
        &h.ctx.clone(),
        Job::Raise {
            selection: h.panel.selection(),
            digest: "old".into(),
        },
        Ok(Reply::Raised(RaiseReply::Refused {
            reason: Refusal::PlanChanged,
            plan: None,
        })),
    );
    h.settle();
    assert_eq!(
        h.panel.take_notice().unwrap().unwrap_err(),
        "The plan changed; nothing was raised. Open Raise… to review it."
    );
    assert!(h.raises().is_empty());
}

#[test]
fn refresh_reconciles_unknown_outcomes_and_removes_externally_dismissed_rows() {
    let mut h = Harness::new();
    h.fake.state.lock().unwrap().fail_raise = true;
    h.review();
    h.click("Confirm");
    h.settle();
    assert_eq!(h.panel.progress[COORDINATOR].phase, None);
    {
        let mut state = h.fake.state.lock().unwrap();
        let row = state
            .plan
            .rows
            .iter_mut()
            .find(|i| i.fallen.id == COORDINATOR)
            .unwrap();
        row.fallen.status = Status::Raised;
        row.fallen.raised_as = Some("term-confirmed".into());
    }
    h.click("Refresh");
    h.settle();
    assert_eq!(h.panel.progress[COORDINATOR].phase, Some(Phase::Raised));
    assert_eq!(
        h.panel.progress[COORDINATOR].raised_as.as_deref(),
        Some("term-confirmed")
    );
    h.fake.state.lock().unwrap().plan.rows.clear();
    h.click("Refresh");
    h.settle();
    assert!(h.panel.rows.is_empty());
    h.close();
    assert!(text_center(&h.frame(vec![]), "Raise…").is_none());
}

#[test]
fn a_selected_row_that_becomes_busy_can_be_unchecked_and_replanned() {
    let mut h = Harness::new();
    h.click("Raise…");
    h.settle();
    h.fake
        .state
        .lock()
        .unwrap()
        .plan
        .rows
        .iter_mut()
        .find(|i| i.fallen.id == COORDINATOR)
        .unwrap()
        .step = Step::Busy {
        who: vec!["term-live".into()],
    };
    h.click("Raise 2");
    h.settle();
    assert!(!h.panel.can_confirm());
    h.click("Lady Copper");
    assert!(!h.panel.selected.contains(COORDINATOR));
    h.click("Lady Copper");
    assert!(!h.panel.selected.contains(COORDINATOR));
    h.click("Update the plan");
    h.settle();
    assert!(h.panel.can_confirm());
    assert_eq!(h.panel.reviewed.as_ref().unwrap().selection.ids, [WORKER]);
}

#[test]
fn busy_steps_use_live_labels_and_fall_back_to_unknown_handles() {
    let mut h = Harness::new();
    h.fake
        .state
        .lock()
        .unwrap()
        .plan
        .rows
        .retain(|i| i.fallen.id == BUSY);
    h.panel.last_refresh = None;
    h.settle();
    let mut snapshot = crate::model::ClanSnapshot::default();
    snapshot
        .nodes
        .push(fixture::live_node("term-other", "Sir Iron"));
    h.panel.set_clan(&snapshot);
    h.click("Raise…");
    h.frame(vec![]);
    assert!(text_center(&h.frame(vec![]), "Busy: Sir Iron works there").is_some());
    h.panel.set_clan(&crate::model::ClanSnapshot::default());
    assert!(text_center(&h.frame(vec![]), "Busy: term-other").is_some());
}

#[test]
fn held_rows_are_unselectable_but_can_be_released_by_confirmed_dismissal() {
    let mut h = Harness::new();
    {
        let mut state = h.fake.state.lock().unwrap();
        let row = &mut state.plan.rows[0];
        row.held = true;
        row.fallen.held_since = Some(1);
        row.step = Step::Blocked {
            reason: "term-uncertain has an unresolved session".into(),
        };
    }
    h.panel.last_refresh = None;
    h.settle();
    assert!(h.frame(vec![]).shapes.iter().any(|s| matches!(&s.shape,
        egui::Shape::Text(t) if t.galley.text().contains("5 dwarves fell") && t.galley.text().contains("1 uncertain"))));
    h.click("Raise…");
    h.click("Sir Forge");
    assert!(!h.panel.selected.contains(WORKER));
    h.click("Dismiss…");
    assert_eq!(h.panel.dismissing.as_ref().unwrap(), &[WORKER]);
    let output = h.frame(vec![]);
    assert!(
        output.shapes.iter().any(|s| matches!(&s.shape,
        egui::Shape::Text(t) if t.galley.text().contains("released from recovery without burial")))
    );
    assert!(
        h.fake
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .all(|c| !matches!(c, Call::Dismiss(_)))
    );
    h.click("Confirm dismiss");
    h.settle();
    assert_eq!(
        h.fake.state.lock().unwrap().plan.rows[0].fallen.status,
        Status::Released
    );
    assert!(
        !h.panel
            .rows
            .iter()
            .any(|i| i.fallen.id == WORKER && unsettled(i))
    );
}

#[test]
fn group_dismissal_includes_held_rows_and_released_rows_do_not_count() {
    let mut h = Harness::new();
    h.fake.state.lock().unwrap().plan.rows[0].held = true;
    h.panel.last_refresh = None;
    h.settle();
    h.click("Dismiss…");
    assert!(
        h.panel
            .dismissing
            .as_ref()
            .unwrap()
            .contains(&WORKER.into())
    );
    h.click("Confirm dismiss");
    h.settle();
    assert!(!h.panel.rows.iter().any(unsettled));
    h.close();
    assert!(text_center(&h.frame(vec![]), "Raise…").is_none());
}

#[test]
fn reviewed_rows_show_the_backends_warning() {
    let mut h = Harness::new();
    h.fake.state.lock().unwrap().plan.rows[0]
        .warnings
        .push("Opening the original tab can resume this session".into());
    h.review();
    assert!(
        text_center(
            &h.frame(vec![]),
            "Opening the original tab can resume this session"
        )
        .is_some()
    );
}

#[test]
fn a_selected_row_held_by_the_new_plan_becomes_unchecked() {
    let mut h = Harness::new();
    h.click("Raise…");
    h.settle();
    {
        let mut state = h.fake.state.lock().unwrap();
        let row = &mut state.plan.rows[0];
        row.held = true;
        row.step = Step::Blocked {
            reason: "unresolved live session".into(),
        };
    }
    h.click("Raise 2");
    h.settle();
    assert!(!h.panel.selected.contains(WORKER));
    assert!(!h.panel.can_confirm());
    h.click("Update the plan");
    h.settle();
    assert!(h.panel.can_confirm());
    assert_eq!(
        h.panel.reviewed.as_ref().unwrap().selection.ids,
        [COORDINATOR]
    );
}

#[test]
fn persisted_read_errors_require_a_streak_and_a_success_clears_them() {
    let mut h = Harness::new();
    h.panel.rows.clear();
    for failure in 1..=3 {
        h.panel.finish(
            &h.ctx.clone(),
            Job::Snapshot,
            Err(ControlError::failed(
                "recovery file temporarily unavailable",
            )),
        );
        assert_eq!(h.panel.banner_warnings(), failure == 3);
    }
    h.panel.finish(
        &h.ctx.clone(),
        Job::Snapshot,
        Ok(Reply::Persisted(Vec::new())),
    );
    assert!(!h.panel.banner_warnings());
    assert_eq!(h.panel.detection_failures, 0);
}
