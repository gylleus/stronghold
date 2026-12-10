use eframe::egui::{self, Ui, collapsing_header::CollapsingState};

use crate::ui::tokens::{self, Tone, radius, space, ty};
use crate::ui::widgets::{self, hint};
use crate::ui::{icons, kit};

use super::*;

impl RecoveryPanel {
    /// Reserves space above the farm canvas; never paints over the hold.
    pub fn banner(&mut self, ui: &mut Ui) {
        let mut groups: BTreeMap<String, Vec<&Item>> = BTreeMap::new();
        for row in self.rows.iter().filter(|i| unsettled(i)) {
            groups
                .entry(row.fallen.restart_id.clone())
                .or_default()
                .push(row);
        }
        let mut requested = None;
        for (id, rows) in groups {
            let uncertain = rows.iter().filter(|i| i.held).count();
            let count = rows.len() - uncertain;
            let label = banner_text(&rows[0].fallen, count, uncertain);
            ui.push_id(&id, |ui| {
                let t = tokens::of(ui);
                egui::Frame::new()
                    .fill(t.tone_bg(Tone::Warning))
                    .corner_radius(radius::MD)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = space::XS;
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = space::SM;
                            kit::icon_text(ui, icons::WARNING, 16.0, t.tone(Tone::Warning));
                            kit::text_line(ui, &label, ty::LABEL, t.tone_text(Tone::Warning));
                            let raising = self.is_raising();
                            let label = if raising {
                                "View progress…"
                            } else if count == 0 {
                                "Review…"
                            } else {
                                "Raise…"
                            };
                            if ui
                                .add_enabled(
                                    raising || (self.busy.is_none() && !self.summon_busy),
                                    kit::button(kit::Kind::Secondary, label).small(),
                                )
                                .clicked()
                            {
                                requested = Some((id.clone(), None));
                            }
                            if ui
                                .add_enabled(
                                    !rows.is_empty() && self.busy.is_none() && !self.summon_busy,
                                    kit::button(kit::Kind::Ghost, "Dismiss…").small(),
                                )
                                .clicked()
                            {
                                requested = Some((
                                    id.clone(),
                                    Some(rows.iter().map(|i| i.fallen.id.clone()).collect()),
                                ));
                            }
                        });
                    });
            });
        }
        if self.banner_warnings() {
            let t = tokens::of(ui);
            kit::card_frame(ui.ctx()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = space::XS;
                ui.horizontal(|ui| {
                    kit::icon_text(ui, icons::WARNING, 16.0, t.tone(Tone::Warning));
                    kit::text_line(
                        ui,
                        "Restart recovery needs attention",
                        ty::LABEL,
                        t.tone_text(Tone::Warning),
                    );
                });
                for warning in &self.warnings {
                    kit::text(ui, warning, ty::UI, t.p.text_secondary);
                }
                if ui
                    .add_enabled(
                        self.busy.is_none(),
                        kit::button(kit::Kind::Secondary, "Review…").small(),
                    )
                    .clicked()
                {
                    requested = Some((
                        self.rows
                            .first()
                            .map(|i| i.fallen.restart_id.clone())
                            .unwrap_or_default(),
                        None,
                    ));
                }
            });
        }
        if let Some((id, dismiss)) = requested {
            self.request(ui.ctx(), id, dismiss);
        }
    }

    pub fn show_modal(&mut self, ctx: &egui::Context) {
        self.poll(ctx);
        if !self.open || ctx.viewport_id() != egui::ViewportId::ROOT {
            return;
        }
        if !self.focus_saved {
            self.previous_focus = ctx.memory(|m| m.focused());
            self.focus_saved = true;
        }
        let size =
            (ctx.content_rect().size() - egui::vec2(40.0, 40.0)).min(egui::vec2(1000.0, 820.0));
        let modal = egui::Modal::new(egui::Id::new("fallen-modal"))
            .frame(kit::window_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(size.x.max(260.0));
                ui.set_height(size.y.max(220.0));
                ui.spacing_mut().item_spacing.y = 0.0;
                if kit::dialog_header(
                    ui,
                    "Raise the fallen",
                    Some("Continue their same sessions in their original worktrees."),
                ) {
                    ui.close();
                }
                kit::dialog_body(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = space::SM;
                    self.actions(ui);
                });
            });
        if modal.should_close() {
            self.close(ctx);
        }
    }

    fn actions(&mut self, ui: &mut Ui) {
        let t = tokens::of(ui);
        if let Some(error) = &self.error {
            widgets::callout_text(ui, Tone::Danger, error);
        }
        if let Some(note) = &self.note {
            kit::text(ui, note, ty::UI, t.p.text);
        }
        let warnings = self
            .reviewed
            .as_ref()
            .map_or(&self.warnings, |r| &r.plan.warnings);
        for warning in warnings {
            widgets::callout_text(ui, Tone::Warning, warning);
        }
        if self.summon_busy {
            hint(
                ui,
                "A Graveyard summon is under way. Raise waits for it to finish.",
            );
        }
        let rows: Vec<_> = self
            .rows
            .iter()
            .filter(|i| self.group.as_ref() == Some(&i.fallen.restart_id))
            .map(|item| {
                self.reviewed
                    .as_ref()
                    .and_then(|r| r.plan.rows.iter().find(|i| i.fallen.id == item.fallen.id))
                    .unwrap_or(item)
                    .clone()
            })
            .collect();
        let can_edit = self.busy.is_none() && self.dismissing.is_none();
        let mut retry = None;
        let mut dismiss = None;
        let height = (ui.available_height() - 100.0).max(100.0);
        egui::ScrollArea::vertical()
            .id_salt("fallen-rows")
            .max_height(height)
            .show(ui, |ui| {
                for item in &rows {
                    let id = &item.fallen.id;
                    ui.push_id(id, |ui| {
                        kit::card_frame(ui.ctx()).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = space::XS;
                            let dwarf = &item.fallen.row.dwarf;
                            ui.horizontal_wrapped(|ui| {
                                let mut checked = self.selected.contains(id);
                                let selectable = can_edit
                                    && !self.retry
                                    && (checked
                                        || (!item.held
                                            && unsettled(item)
                                            && item.fallen.status == Status::Pending
                                            && item.step == Step::Free));
                                let label = item
                                    .fallen
                                    .row
                                    .dwarf
                                    .name
                                    .as_deref()
                                    .unwrap_or(&item.fallen.row.dwarf.label);
                                let clicked = ui
                                    .add_enabled_ui(selectable, |ui| {
                                        kit::checkbox(ui, checked, label).clicked()
                                    })
                                    .inner;
                                if clicked {
                                    checked = !checked;
                                    self.defaults_pending = false;
                                    if checked {
                                        self.selected.insert(id.clone());
                                    } else {
                                        self.selected.remove(id);
                                    }
                                }
                                hint(
                                    ui,
                                    &format!(
                                        "{} · {} · {:?} · {}",
                                        dwarf.label,
                                        dwarf.agent.as_str(),
                                        dwarf.kind.unwrap_or(crate::model::NodeKind::Terminal),
                                        state_text(item.fallen.row.state)
                                    ),
                                );
                                if item.fallen.row.parked {
                                    hint(ui, "Parked · stays parked after raising");
                                }
                                if self.retries.contains(id)
                                    && !item.held
                                    && unsettled(item)
                                    && ui
                                        .add_enabled(
                                            can_edit && !self.summon_busy,
                                            kit::button(kit::Kind::Secondary, "Retry").small(),
                                        )
                                        .clicked()
                                {
                                    retry = Some(id.clone());
                                }
                                if unsettled(item)
                                    && ui
                                        .add_enabled(
                                            can_edit && !self.summon_busy,
                                            kit::button(kit::Kind::Ghost, "Dismiss…").small(),
                                        )
                                        .clicked()
                                {
                                    dismiss = Some(vec![id.clone()]);
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                kit::text_line(
                                    ui,
                                    &format!(
                                        "{} · {}",
                                        dwarf.repo.as_deref().unwrap_or("Unknown repo"),
                                        dwarf.worktree.as_deref().unwrap_or("Unknown worktree")
                                    ),
                                    ty::UI,
                                    t.p.text_secondary,
                                );
                                if let Some(status) = &dwarf.last_status {
                                    hint(ui, status);
                                }
                                if let Some(progress) = self.progress.get(id).filter(|_| !item.held)
                                {
                                    ui.horizontal_wrapped(|ui| {
                                        if matches!(
                                            progress.phase,
                                            Some(Phase::Waiting | Phase::Launching)
                                        ) {
                                            ui.spinner();
                                        }
                                        kit::text_line(
                                            ui,
                                            phase_text(progress.phase),
                                            ty::LABEL,
                                            t.p.text,
                                        );
                                        if let Some(handle) = &progress.raised_as {
                                            kit::text_line(
                                                ui,
                                                handle,
                                                ty::MONO_SMALL,
                                                t.p.text_secondary,
                                            );
                                        }
                                    });
                                    if let Some(error) = &progress.error {
                                        kit::text(ui, error, ty::SMALL, t.tone_text(Tone::Warning));
                                    }
                                } else {
                                    let text = if item.held {
                                        let reason =
                                            item.fallen.held_reason.clone().unwrap_or_else(|| {
                                                match &item.step {
                                                    Step::Blocked { reason } => reason.clone(),
                                                    step => step_text(step, &self.labels),
                                                }
                                            });
                                        format!(
                                            "Held: {reason}; can't tell yet whether it is running"
                                        )
                                    } else {
                                        step_text(&item.step, &self.labels)
                                    };
                                    let color = if item.step.ready() {
                                        t.p.text
                                    } else {
                                        t.tone_text(Tone::Warning)
                                    };
                                    kit::text(ui, &text, ty::UI, color);
                                }
                            });
                            for warning in &item.warnings {
                                widgets::callout_text(ui, Tone::Warning, warning);
                            }
                            if let Some(error) = &item.fallen.error {
                                hint(ui, &format!("Previous attempt: {error}"));
                            }
                            if let Some(handle) = &item.fallen.raised_as {
                                hint(ui, &format!("Previous terminal: {handle}"));
                            }
                            reveal(ui, "Launch and wake text", |ui| {
                                match &item.launch {
                                    Some(command) => kit::code_block(
                                        ui,
                                        None,
                                        &crate::spawn::shown_command(command),
                                    ),
                                    None => {
                                        hint(ui, "No launch is available.");
                                    }
                                }
                                ui.add_space(space::XS);
                                if item.prompt.is_empty() {
                                    hint(ui, "No wake prompt: it was idle.");
                                } else {
                                    kit::text(ui, &item.prompt, ty::UI, t.p.text_secondary);
                                }
                                if let Some(ghost) = &item.ghost_id {
                                    hint(ui, &format!("Graveyard reference: {ghost}"));
                                }
                            });
                        });
                        ui.add_space(space::XS);
                    });
                }
                if rows.is_empty() {
                    hint(
                        ui,
                        if self.warnings.is_empty() && self.error.is_none() {
                            "No fallen dwarves remain in this restart group."
                        } else {
                            "Recovery is not yet certain. \
                         Refresh after the blocking condition is resolved."
                        },
                    );
                }
            });
        if let Some(id) = retry {
            self.retry = true;
            self.selected = BTreeSet::from([id]);
            self.plan(ui.ctx());
        }
        if let Some(ids) = dismiss {
            self.dismissing = Some(ids);
        }
        kit::hairline(ui);
        self.footer(ui);
    }

    fn footer(&mut self, ui: &mut Ui) {
        let t = tokens::of(ui);
        if let Some(ids) = self.dismissing.clone() {
            let question = format!(
                "Dismiss {} entries? Confirmed fallen sessions will be buried as ‘fell in a restart’ \
                 (the Envoy is excluded). Entries still uncertain will be released from recovery \
                 without burial.",
                ids.len()
            );
            kit::text(ui, &question, ty::UI, t.p.text);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        self.busy.is_none() && !self.summon_busy && self.can_dismiss(&ids),
                        kit::button(kit::Kind::Danger, "Confirm dismiss").held(true),
                    )
                    .clicked()
                {
                    self.reviewed = None;
                    self.start(ui.ctx(), Job::Dismiss(ids));
                }
                if ui
                    .add_enabled(
                        self.busy.is_none(),
                        kit::button(kit::Kind::Ghost, "Cancel dismissal"),
                    )
                    .clicked()
                {
                    self.dismissing = None;
                }
            });
            return;
        }
        if let Some(job) = &self.busy {
            ui.horizontal(|ui| {
                ui.spinner();
                kit::text_line(
                    ui,
                    match job {
                        Job::Snapshot | Job::List => "Checking the fallen…",
                        Job::Plan(_) => "Planning the raise…",
                        Job::Raise { .. } => "Raising the chosen dwarves, one at a time…",
                        Job::Dismiss(_) => "Dismissing…",
                    },
                    ty::UI,
                    t.p.text_secondary,
                );
            });
            return;
        }
        let selection = self.selection();
        let unchanged = self
            .reviewed
            .as_ref()
            .is_some_and(|r| r.selection == selection);
        if unchanged {
            let plan = format!(
                "Plan for {} dwarves: workers first, then coordinators, then the rest.",
                selection.ids.len()
            );
            kit::text(ui, &plan, ty::UI, t.p.text);
        }
        ui.horizontal_wrapped(|ui| {
            let (kind, label) = if self.reviewed.is_some() {
                (kit::Kind::Secondary, "Update the plan".to_owned())
            } else {
                (kit::Kind::Primary, format!("Raise {}", selection.ids.len()))
            };
            if !unchanged
                && ui
                    .add_enabled(
                        !selection.ids.is_empty() && !self.summon_busy,
                        kit::button(kind, &label),
                    )
                    .clicked()
            {
                self.note = None;
                self.plan(ui.ctx());
            }
            if self.reviewed.is_some()
                && ui
                    .add_enabled(
                        self.can_confirm(),
                        kit::button(kit::Kind::Primary, "Confirm"),
                    )
                    .clicked()
            {
                self.confirm(ui.ctx());
            }
            if self.retry
                && kit::button(kit::Kind::Ghost, "Choose others")
                    .show(ui)
                    .clicked()
            {
                self.defaults();
            }
            if kit::button(kit::Kind::Ghost, "Refresh").show(ui).clicked() {
                self.reviewed = None;
                self.error = None;
                self.start(ui.ctx(), Job::List);
            }
        });
    }
}

fn banner_text(fallen: &Fallen, count: usize, uncertain: usize) -> String {
    let time = jiff::Timestamp::from_millisecond(fallen.at_ms)
        .ok()
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "unknown time".into());
    let dwarves = if count == 1 { "dwarf" } else { "dwarves" };
    let mut text = match fallen.cause {
        Restart::Reboot if count == 0 => format!("Restart at {time}"),
        Restart::Reboot => format!("{count} {dwarves} fell in the restart at {time}"),
        Restart::OrcaRestart if count == 0 => format!("Orca restarted at {time}"),
        Restart::OrcaRestart => format!("Orca restarted at {time} · {count} {dwarves} fell"),
    };
    if uncertain > 0 {
        text.push_str(&format!(" · {uncertain} uncertain"));
    }
    text
}

fn step_text(step: &Step, labels: &BTreeMap<String, String>) -> String {
    match step {
        Step::Free => "Free worktree · resume here".into(),
        Step::Retry => "Retry eligible · a fresh confirmation is required".into(),
        Step::Busy { who } => format!(
            "Busy: {}",
            who.iter()
                .map(|handle| {
                    labels
                        .get(handle)
                        .map(|label| format!("{label} works there"))
                        .unwrap_or_else(|| handle.clone())
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Step::WorktreeMissing => "Worktree missing · check the Graveyard".into(),
        Step::SessionMissing => "Session missing · check the Graveyard".into(),
        Step::Blocked { reason } => format!("Blocked: {reason}"),
    }
}

fn phase_text(phase: Option<Phase>) -> &'static str {
    match phase {
        Some(Phase::Waiting) => "Waiting",
        Some(Phase::Launching) => "Launching",
        Some(Phase::Raised) => "Raised",
        Some(Phase::Failed) => "Failed",
        Some(Phase::NotStarted) => "Not started · make a new plan",
        Some(Phase::Blocked) => "Refused",
        None => "Outcome unknown",
    }
}

fn state_text(state: crate::model::NodeState) -> &'static str {
    use crate::model::NodeState::*;
    match state {
        Working => "working",
        Idle => "idle",
        NeedsInput => "waiting for you",
        Stalled => "stalled",
        Done => "done",
        Failed => "failed",
    }
}

/// A ghost toggle showing `body` under it while open; the open state is kept per row.
fn reveal(ui: &mut Ui, label: &str, body: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id(("reveal", label));
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let glyph = if state.is_open() {
        icons::CARET_DOWN
    } else {
        icons::CARET_RIGHT
    };
    if kit::button(kit::Kind::Ghost, label)
        .icon(glyph)
        .small()
        .show(ui)
        .clicked()
    {
        state.toggle(ui);
    }
    let open = state.is_open();
    state.store(ui.ctx());
    if open {
        body(ui);
    }
}
