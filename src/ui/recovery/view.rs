use eframe::egui::{self, RichText, Ui};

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
                egui::Frame::new()
                    .fill(ui.visuals().warn_fg_color.gamma_multiply(0.08))
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(label)
                                    .strong()
                                    .color(ui.visuals().warn_fg_color),
                            );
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
                                    egui::Button::new(label),
                                )
                                .clicked()
                            {
                                requested = Some((id.clone(), None));
                            }
                            if ui
                                .add_enabled(
                                    !rows.is_empty() && self.busy.is_none() && !self.summon_busy,
                                    egui::Button::new("Dismiss…"),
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
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "Restart recovery needs attention",
                );
                for warning in &self.warnings {
                    ui.label(warning);
                }
                if ui
                    .add_enabled(self.busy.is_none(), egui::Button::new("Review…"))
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
        let modal = egui::Modal::new(egui::Id::new("fallen-modal")).show(ctx, |ui| {
            ui.set_width(size.x.max(260.0));
            ui.set_height(size.y.max(220.0));
            ui.horizontal(|ui| {
                ui.heading("Raise the fallen");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close  Esc").clicked() {
                        ui.close();
                    }
                });
            });
            ui.weak("Continue their same sessions in their original worktrees.");
            ui.separator();
            self.actions(ui);
        });
        if modal.should_close() {
            self.close(ctx);
        }
    }

    fn actions(&mut self, ui: &mut Ui) {
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(note) = &self.note {
            ui.label(note);
        }
        let warnings = self
            .reviewed
            .as_ref()
            .map_or(&self.warnings, |r| &r.plan.warnings);
        for warning in warnings {
            ui.colored_label(ui.visuals().warn_fg_color, warning);
        }
        if self.summon_busy {
            ui.weak("A Graveyard summon is under way. Raise waits for it to finish.");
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
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 3.0;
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
                                if ui
                                    .add_enabled(
                                        selectable,
                                        egui::Checkbox::new(
                                            &mut checked,
                                            RichText::new(label).strong(),
                                        ),
                                    )
                                    .changed()
                                {
                                    self.defaults_pending = false;
                                    if checked {
                                        self.selected.insert(id.clone());
                                    } else {
                                        self.selected.remove(id);
                                    }
                                }
                                ui.weak(format!(
                                    "{} · {} · {:?} · {}",
                                    dwarf.label,
                                    dwarf.agent.as_str(),
                                    dwarf.kind.unwrap_or(crate::model::NodeKind::Terminal),
                                    state_text(item.fallen.row.state)
                                ));
                                if item.fallen.row.parked {
                                    ui.weak("Parked · stays parked after raising");
                                }
                                if self.retries.contains(id)
                                    && !item.held
                                    && unsettled(item)
                                    && ui
                                        .add_enabled(
                                            can_edit && !self.summon_busy,
                                            egui::Button::new("Retry"),
                                        )
                                        .clicked()
                                {
                                    retry = Some(id.clone());
                                }
                                if unsettled(item)
                                    && ui
                                        .add_enabled(
                                            can_edit && !self.summon_busy,
                                            egui::Button::new("Dismiss…"),
                                        )
                                        .clicked()
                                {
                                    dismiss = Some(vec![id.clone()]);
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label(format!(
                                    "{} · {}",
                                    dwarf.repo.as_deref().unwrap_or("Unknown repo"),
                                    dwarf.worktree.as_deref().unwrap_or("Unknown worktree")
                                ));
                                if let Some(status) = &dwarf.last_status {
                                    ui.weak(status);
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
                                        ui.strong(phase_text(progress.phase));
                                        if let Some(handle) = &progress.raised_as {
                                            ui.monospace(handle);
                                        }
                                    });
                                    if let Some(error) = &progress.error {
                                        ui.colored_label(ui.visuals().warn_fg_color, error);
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
                                    if item.step.ready() {
                                        ui.label(text);
                                    } else {
                                        ui.colored_label(ui.visuals().warn_fg_color, text);
                                    }
                                }
                            });
                            for warning in &item.warnings {
                                ui.colored_label(ui.visuals().warn_fg_color, warning);
                            }
                            if let Some(error) = &item.fallen.error {
                                ui.weak(format!("Previous attempt: {error}"));
                            }
                            if let Some(handle) = &item.fallen.raised_as {
                                ui.weak(format!("Previous terminal: {handle}"));
                            }
                            egui::CollapsingHeader::new("Launch and wake text")
                                .id_salt("launch")
                                .show(ui, |ui| {
                                    match &item.launch {
                                        Some(command) => {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(command).monospace(),
                                                )
                                                .wrap()
                                                .selectable(true),
                                            );
                                        }
                                        None => {
                                            ui.weak("No launch is available.");
                                        }
                                    }
                                    ui.add_space(4.0);
                                    if item.prompt.is_empty() {
                                        ui.weak("No wake prompt: it was idle.");
                                    } else {
                                        ui.add(
                                            egui::Label::new(&item.prompt).wrap().selectable(true),
                                        );
                                    }
                                    if let Some(ghost) = &item.ghost_id {
                                        ui.weak(format!("Graveyard reference: {ghost}"));
                                    }
                                });
                        });
                        ui.add_space(4.0);
                    });
                }
                if rows.is_empty() {
                    ui.weak(if self.warnings.is_empty() && self.error.is_none() {
                        "No fallen dwarves remain in this restart group."
                    } else {
                        "Recovery is not yet certain. \
                         Refresh after the blocking condition is resolved."
                    });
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
        ui.separator();
        self.footer(ui);
    }

    fn footer(&mut self, ui: &mut Ui) {
        if let Some(ids) = self.dismissing.clone() {
            ui.label(format!(
                "Dismiss {} entries? Confirmed fallen sessions will be buried as ‘fell in a restart’ \
                 (the Envoy is excluded). Entries still uncertain will be released from recovery \
                 without burial.",
                ids.len()
            ));
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        self.busy.is_none() && !self.summon_busy && self.can_dismiss(&ids),
                        egui::Button::new("Confirm dismiss"),
                    )
                    .clicked()
                {
                    self.reviewed = None;
                    self.start(ui.ctx(), Job::Dismiss(ids));
                }
                if ui
                    .add_enabled(self.busy.is_none(), egui::Button::new("Cancel dismissal"))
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
                ui.label(match job {
                    Job::Snapshot | Job::List => "Checking the fallen…",
                    Job::Plan(_) => "Planning the raise…",
                    Job::Raise { .. } => "Raising the chosen dwarves, one at a time…",
                    Job::Dismiss(_) => "Dismissing…",
                });
            });
            return;
        }
        let selection = self.selection();
        let unchanged = self
            .reviewed
            .as_ref()
            .is_some_and(|r| r.selection == selection);
        if unchanged {
            ui.label(format!(
                "Plan for {} dwarves: workers first, then coordinators, then the rest.",
                selection.ids.len()
            ));
        }
        ui.horizontal_wrapped(|ui| {
            let label = if self.reviewed.is_some() {
                "Update the plan".to_owned()
            } else {
                format!("Raise {}", selection.ids.len())
            };
            if !unchanged
                && ui
                    .add_enabled(
                        !selection.ids.is_empty() && !self.summon_busy,
                        egui::Button::new(label),
                    )
                    .clicked()
            {
                self.note = None;
                self.plan(ui.ctx());
            }
            if self.reviewed.is_some()
                && ui
                    .add_enabled(self.can_confirm(), egui::Button::new("Confirm"))
                    .clicked()
            {
                self.confirm(ui.ctx());
            }
            if self.retry && ui.button("Choose others").clicked() {
                self.defaults();
            }
            if ui.button("Refresh").clicked() {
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
