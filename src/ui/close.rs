//! "Close session" confirmation dialog, its inline results and the log of past closes.
//!
//! The dialog re-plans every frame from the newest snapshot, so the steps it shows are the
//! ones that run. Confirming hands the plan to the app, which submits its actions and reports
//! their ids through [`CloseDialog::started`]; results come back through
//! [`CloseDialog::on_result`].

use std::collections::{BTreeSet, HashMap};

use eframe::egui;

use crate::actions::{ActionId, ActionResult};
use crate::close::{self, CloseOptions, ClosePlan, CloseStep};
use crate::model::{ClanSnapshot, NodeId};
use crate::orca::Terminal;
use crate::ui::clan_view::kind_label;
use crate::ui::tokens::{self, Tone, space, ty};
use crate::ui::{icons, kit, widgets};

/// How many finished closes the log keeps.
const MAX_LOG: usize = 20;

/// What to close.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseRequest {
    /// These nodes (one from the panel, farm menu or `x`).
    Nodes(Vec<NodeId>),
    /// Every node the filter shows that is a loose terminal or worker (and coordinators when
    /// ticked), re-evaluated while the dialog is open.
    Shown,
}

/// Where one step stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepStatus {
    Pending,
    Ok(Option<String>),
    Failed(String),
}

/// A confirmed plan and how far it got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseRun {
    pub plan: ClosePlan,
    /// Step descriptions, fixed when confirmed (the nodes vanish once closed).
    pub labels: Vec<String>,
    pub statuses: Vec<StepStatus>,
    pub started_ms: i64,
}

impl CloseRun {
    pub fn finished(&self) -> bool {
        !self.statuses.contains(&StepStatus::Pending)
    }

    pub fn failures(&self) -> usize {
        self.statuses
            .iter()
            .filter(|s| matches!(s, StepStatus::Failed(_)))
            .count()
    }

    /// "Closed a, b" / "Close of a: 1 of 2 steps failed".
    pub fn summary(&self) -> String {
        let names: Vec<&str> = self.plan.targets.iter().map(|t| t.label.as_str()).collect();
        let names = if names.len() > 3 {
            format!("{} and {} more", names[..3].join(", "), names.len() - 3)
        } else {
            names.join(", ")
        };
        match self.failures() {
            0 => format!("Closed {names}"),
            n => format!(
                "Close of {names}: {n} of {} steps failed",
                self.statuses.len()
            ),
        }
    }

    /// One line per step with its outcome.
    pub fn details(&self) -> Vec<String> {
        self.labels
            .iter()
            .zip(&self.statuses)
            .map(|(label, status)| match status {
                StepStatus::Pending => format!("… {label}"),
                StepStatus::Ok(None) => format!("✓ {label}"),
                StepStatus::Ok(Some(note)) => format!("✓ {label}: {note}"),
                StepStatus::Failed(err) => format!("✗ {label}: {err}"),
            })
            .collect()
    }
}

/// A finished close, for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseLogEntry {
    pub at_ms: i64,
    pub summary: String,
    pub details: Vec<String>,
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Dialog {
    request: CloseRequest,
    include_coordinators: bool,
    focus_confirmation: bool,
    /// The run this dialog confirmed, once confirmed.
    run: Option<u64>,
}

/// Dialog state, runs in flight and the log.
#[derive(Debug, Default)]
pub struct CloseDialog {
    dialog: Option<Dialog>,
    runs: HashMap<u64, CloseRun>,
    next_run: u64,
    /// Submitted action → (run, step index).
    in_flight: HashMap<ActionId, (u64, usize)>,
    log: Vec<CloseLogEntry>,
}

impl CloseDialog {
    /// Opens the dialog for `request`, replacing any open one.
    pub fn request(&mut self, request: CloseRequest) {
        self.dialog = Some(Dialog {
            request,
            include_coordinators: false,
            focus_confirmation: true,
            run: None,
        });
    }

    pub fn is_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub fn log(&self) -> &[CloseLogEntry] {
        &self.log
    }

    /// Records that `plan` was confirmed and its steps were submitted as `ids` (one per step).
    pub fn started(&mut self, plan: ClosePlan, labels: Vec<String>, ids: &[ActionId], now_ms: i64) {
        let run_id = self.next_run;
        self.next_run += 1;
        for (step, id) in ids.iter().enumerate() {
            self.in_flight.insert(*id, (run_id, step));
        }
        let statuses = vec![StepStatus::Pending; plan.steps.len()];
        self.runs.insert(
            run_id,
            CloseRun {
                plan,
                labels,
                statuses,
                started_ms: now_ms,
            },
        );
        if let Some(dialog) = &mut self.dialog {
            dialog.run = Some(run_id);
        }
        self.finish_if_done(run_id, now_ms);
    }

    /// Applies an action result; `true` when it finished a close (time to re-poll Orca).
    pub fn on_result(&mut self, result: &ActionResult, now_ms: i64) -> bool {
        let Some((run_id, step)) = self.in_flight.remove(&result.id) else {
            return false;
        };
        let Some(run) = self.runs.get_mut(&run_id) else {
            return false;
        };
        if let Some(status) = run.statuses.get_mut(step) {
            *status = match &result.outcome {
                Ok(()) => StepStatus::Ok(result.note.clone()),
                Err(err) => StepStatus::Failed(err.clone()),
            };
        }
        self.finish_if_done(run_id, now_ms)
    }

    fn finish_if_done(&mut self, run_id: u64, now_ms: i64) -> bool {
        let Some(run) = self.runs.get(&run_id) else {
            return false;
        };
        if !run.finished() {
            return false;
        }
        self.log.push(CloseLogEntry {
            at_ms: now_ms,
            summary: run.summary(),
            details: run.details(),
            ok: run.failures() == 0,
        });
        let excess = self.log.len().saturating_sub(MAX_LOG);
        self.log.drain(..excess);
        self.forget_unshown_runs();
        true
    }

    /// Drops finished runs the dialog no longer shows.
    fn forget_unshown_runs(&mut self) {
        let shown = self.dialog.as_ref().and_then(|d| d.run);
        self.runs
            .retain(|id, run| Some(*id) == shown || !run.finished());
    }

    /// Draws the dialog; returns the plan and its step labels when "Kill" was clicked.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        snapshot: Option<&ClanSnapshot>,
        terminals: &[Terminal],
        hidden: &BTreeSet<NodeId>,
        worktrees: Option<&crate::worktrees::Plan>,
    ) -> Option<(ClosePlan, Vec<String>)> {
        let dialog = self.dialog.as_mut()?;
        let mut confirmed = None;
        let mut dismiss = false;
        let run = dialog.run.and_then(|id| self.runs.get(&id));
        // A finished run hides the dialog unless a step failed, so failures stay visible.
        if run.is_some_and(|r| r.finished() && r.failures() == 0) {
            self.dialog = None;
            self.forget_unshown_runs();
            return None;
        }
        let plan_with = |whole_tab: bool| match (run, snapshot) {
            (Some(_), _) => None,
            (None, Some(snapshot)) => {
                let mut plan = plan_request(
                    &dialog.request,
                    snapshot,
                    terminals,
                    hidden,
                    CloseOptions { whole_tab },
                    dialog.include_coordinators,
                );
                if let Some(worktrees) = worktrees {
                    add_worktree_warnings(&mut plan, snapshot, worktrees);
                }
                Some(plan)
            }
            (None, None) => Some(ClosePlan {
                refused: Some("no clan data yet".into()),
                ..ClosePlan::default()
            }),
        };
        let plan = plan_with(false);
        let tab_plan = plan_with(true);
        let companions = match (&plan, snapshot) {
            (Some(plan), Some(snapshot)) => {
                close::tab_companions(&plan.targets, snapshot, terminals)
            }
            _ => Vec::new(),
        };
        let title = match &dialog.request {
            CloseRequest::Nodes(ids) if ids.len() == 1 => "Close session",
            _ => "Close sessions",
        };
        let modal = egui::Modal::new(egui::Id::new("close_sessions"))
            .frame(kit::window_frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(DIALOG_WIDTH);
                ui.spacing_mut().item_spacing.y = 0.0;
                dismiss |= kit::dialog_header(ui, title, None);
                match (run, &plan, &tab_plan) {
                    (Some(run), _, _) => {
                        kit::dialog_body(ui, |ui| run_view(ui, run));
                        dismiss |= kit::action_bar(
                            ui,
                            |_| {},
                            |ui| {
                                kit::button(kit::Kind::Secondary, "Close")
                                    .show(ui)
                                    .clicked()
                            },
                        );
                    }
                    (None, Some(plan), Some(tab_plan)) => {
                        let labels = step_labels(plan, snapshot);
                        match confirm_view(ui, dialog, plan, tab_plan, &labels, &companions) {
                            Some(Choice::Kill) => confirmed = Some((plan.clone(), labels)),
                            Some(Choice::KillTab) => {
                                confirmed =
                                    Some((tab_plan.clone(), step_labels(tab_plan, snapshot)));
                            }
                            Some(Choice::Cancel) => dismiss = true,
                            None => {}
                        }
                    }
                    _ => {}
                }
            });
        if modal.should_close() || dismiss {
            confirmed = None;
            self.dialog = None;
            self.forget_unshown_runs();
        }
        confirmed
    }

    /// How many closes finished, and whether one failed; `None` before any.
    pub fn log_summary(&self) -> Option<(usize, bool)> {
        (!self.log.is_empty()).then(|| (self.log.len(), self.log.iter().any(|e| !e.ok)))
    }

    /// The status bar's `Closed (n)` menu: finished closes, newest first, and Clear.
    pub fn log_menu(&mut self, ui: &mut egui::Ui, now_ms: i64) {
        for entry in self.log.iter().rev() {
            let age = crate::ui::clan_view::format_age(now_ms - entry.at_ms);
            let text = format!("{} ({age} ago)", entry.summary);
            let glyph = if entry.ok {
                icons::CHECK
            } else {
                icons::WARNING_CIRCLE
            };
            kit::menu_item(ui, Some(glyph), &text, None, !entry.ok)
                .on_hover_text(entry.details.join("\n"));
        }
        kit::hairline(ui);
        if kit::menu_item(ui, Some(icons::TRASH), "Clear", None, false).clicked() {
            self.log.clear();
            ui.close();
        }
    }
}

/// The plan for `request` against the current snapshot.
pub fn plan_request(
    request: &CloseRequest,
    snapshot: &ClanSnapshot,
    terminals: &[Terminal],
    hidden: &BTreeSet<NodeId>,
    options: CloseOptions,
    include_coordinators: bool,
) -> ClosePlan {
    match request {
        CloseRequest::Nodes(ids) => {
            let nodes: Vec<_> = ids.iter().filter_map(|id| snapshot.node(id)).collect();
            match nodes.as_slice() {
                [] => ClosePlan {
                    refused: Some("the node is gone".into()),
                    ..ClosePlan::default()
                },
                [node] => close::plan_close(node, snapshot, terminals, options),
                _ => close::plan_bulk_close(nodes, snapshot, terminals, options),
            }
        }
        CloseRequest::Shown => close::plan_bulk_close(
            close::bulk_candidates(snapshot, hidden, include_coordinators),
            snapshot,
            terminals,
            options,
        ),
    }
}

/// Include the latest cached Git/PR warnings without running filesystem work on the UI thread.
fn add_worktree_warnings(
    plan: &mut ClosePlan,
    snapshot: &ClanSnapshot,
    worktrees: &crate::worktrees::Plan,
) {
    let paths: BTreeSet<_> = plan
        .targets
        .iter()
        .filter_map(|target| snapshot.node(&target.id)?.worktree_path.as_deref())
        .collect();
    for entry in worktrees
        .entries
        .iter()
        .filter(|entry| paths.contains(entry.path.as_str()))
    {
        plan.warnings.extend(
            entry
                .wrap_up
                .warnings
                .iter()
                .map(|warning| format!("{}: {warning}", entry.path)),
        );
    }
}

/// Human descriptions of each step, naming the node behind a handle.
pub fn step_labels(plan: &ClosePlan, snapshot: Option<&ClanSnapshot>) -> Vec<String> {
    let name = |handle: &str| {
        snapshot
            .and_then(|s| s.node(&NodeId::terminal(handle)))
            .map_or_else(|| handle.to_owned(), |n| n.label.clone())
    };
    plan.steps
        .iter()
        .map(|step| match step {
            CloseStep::AcknowledgeReport { node_id, .. } => {
                let label = snapshot
                    .and_then(|s| s.node(node_id))
                    .map_or(node_id.as_str(), |n| n.label.as_str());
                format!("Acknowledge report and dismiss {label}")
            }
            CloseStep::WorkerStop {
                dispatch_id,
                handle,
            } => match handle {
                Some(h) => format!("Stop dispatch {dispatch_id} of {}", name(h)),
                None => format!("Stop dispatch {dispatch_id}"),
            },
            CloseStep::CloseTerminal { handle, tab: false } => {
                format!("Close terminal {}", name(handle))
            }
            CloseStep::CloseTerminal { handle, tab: true } => {
                format!("Close the whole tab of {}", name(handle))
            }
        })
        .collect()
}

enum Choice {
    Kill,
    KillTab,
    Cancel,
}

/// The plan and its buttons. `tab_plan` is the same request closing whole tabs, and
/// `companions` the other sessions those tabs would take down with them.
fn confirm_view(
    ui: &mut egui::Ui,
    dialog: &mut Dialog,
    plan: &ClosePlan,
    tab_plan: &ClosePlan,
    labels: &[String],
    companions: &[String],
) -> Option<Choice> {
    let dismiss_only = !plan.steps.is_empty()
        && plan
            .steps
            .iter()
            .all(|s| matches!(s, CloseStep::AcknowledgeReport { .. }));
    kit::dialog_body(ui, |ui| {
        let t = tokens::of(ui);
        if !plan.targets.is_empty() {
            let count = plan.targets.len().to_string();
            kit::section_header(ui, "Targets", Some(&count), |_| {});
            egui::ScrollArea::vertical()
                .id_salt("close_targets")
                .max_height(140.0)
                .show(ui, |ui| {
                    for target in &plan.targets {
                        let text = format!("{} · {}", target.label, kind_label(target.kind));
                        kit::text_line(ui, &text, ty::UI, t.p.text);
                    }
                });
        }
        if !plan.steps.is_empty() {
            ui.add_space(space::LG);
            kit::section_header(ui, "Steps", None, |_| {});
            egui::ScrollArea::vertical()
                .id_salt("close_steps")
                .max_height(160.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = space::XXS;
                    for (i, (step, label)) in plan.steps.iter().zip(labels).enumerate() {
                        kit::text_line(ui, &format!("{}. {label}", i + 1), ty::UI, t.p.text);
                        kit::text_line(ui, &step.command(), ty::MONO_SMALL, t.p.text_tertiary);
                        ui.add_space(space::XS);
                    }
                });
            if plan
                .steps
                .iter()
                .any(|s| matches!(s, CloseStep::WorkerStop { .. }))
            {
                ui.add_space(space::SM);
                widgets::callout_text(
                    ui,
                    Tone::Warning,
                    "Active dispatch: it will be stopped before closing the terminal.",
                );
                kit::text(
                    ui,
                    "worker-stop fences the dispatch first and closes a supervised worker's pane \
                     itself; the close after it then reports \"already closed\".",
                    ty::SMALL,
                    t.p.text_tertiary,
                );
            }
        }
        for warning in plan.warnings.iter().chain(
            tab_plan
                .warnings
                .iter()
                .filter(|warning| !plan.warnings.contains(warning)),
        ) {
            ui.add_space(space::SM);
            widgets::callout_text(ui, Tone::Warning, warning);
        }
        if let Some(reason) = &plan.refused {
            ui.add_space(space::SM);
            widgets::callout_text(ui, Tone::Danger, &format!("Can't close: {reason}"));
        }
        if dialog.request == CloseRequest::Shown {
            ui.add_space(space::MD);
            if kit::checkbox(ui, dialog.include_coordinators, "Include coordinators").clicked() {
                dialog.include_coordinators = !dialog.include_coordinators;
            }
        }
        if !dismiss_only {
            ui.add_space(space::LG);
            kit::card_frame(ui.ctx()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = space::XS;
                kit::text_line(ui, "Close whole tab", ty::LABEL, t.p.text);
                if companions.is_empty() {
                    kit::text(
                        ui,
                        "Nothing else is in the tab; only the session above closes.",
                        ty::SMALL,
                        t.p.text_tertiary,
                    );
                } else {
                    let also = format!("Also closes {}:", companions.len());
                    kit::text(ui, &also, ty::SMALL, t.p.text_secondary);
                    for name in companions {
                        kit::text_line(ui, &format!("• {name}"), ty::SMALL, t.p.text_secondary);
                    }
                }
            });
        }
    });
    // Made in reading order, so Tab from the default reaches Cancel next.
    kit::action_bar(
        ui,
        |_| {},
        |ui| {
            let mut choice = None;
            let text = if dismiss_only {
                format!("Dismiss {} closed", plan.targets.len())
            } else {
                match plan.targets.len() {
                    1 => "Kill session".to_string(),
                    n => format!("Close {n} agents"),
                }
            };
            let kill = ui.add_enabled(
                plan.can_run(),
                kit::button(kit::Kind::Danger, &text).held(true),
            );
            if dismiss_only && plan.can_run() && dialog.focus_confirmation {
                kill.request_focus();
                dialog.focus_confirmation = false;
            }
            if kill.clicked() {
                choice = Some(Choice::Kill);
            }
            if !dismiss_only {
                let tab = ui
                    .add_enabled(
                        tab_plan.can_run(),
                        kit::button(kit::Kind::Danger, "Close whole tab").held(true),
                    )
                    .on_hover_text("Closes every pane in the selected dwarf's Orca tab");
                if tab_plan.can_run() && dialog.focus_confirmation {
                    tab.request_focus();
                    dialog.focus_confirmation = false;
                }
                if tab.clicked() {
                    choice = Some(Choice::KillTab);
                }
            }
            let cancel = kit::button(kit::Kind::Ghost, "Cancel").show(ui);
            if !tab_plan.can_run() && dialog.focus_confirmation {
                cancel.request_focus();
                dialog.focus_confirmation = false;
            }
            if cancel.clicked() {
                choice = Some(Choice::Cancel);
            }
            choice
        },
    )
}

const DIALOG_WIDTH: f32 = 480.0;

/// Progress of a confirmed close. A successful run hides the dialog on its own; a failed one
/// stays open until dismissed.
fn run_view(ui: &mut egui::Ui, run: &CloseRun) {
    let t = tokens::of(ui);
    for (label, status) in run.labels.iter().zip(&run.statuses) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            match status {
                StepStatus::Pending => {
                    ui.spinner();
                    kit::text_line(ui, label, ty::UI, t.p.text);
                }
                StepStatus::Ok(note) => {
                    kit::icon_text(ui, icons::CHECK, 14.0, t.tone(Tone::Success));
                    kit::text_line(ui, label, ty::UI, t.p.text);
                    if let Some(note) = note {
                        kit::text_line(ui, note, ty::SMALL, t.p.text_tertiary);
                    }
                }
                StepStatus::Failed(err) => {
                    kit::icon_text(ui, icons::WARNING_CIRCLE, 14.0, t.tone(Tone::Danger));
                    let text = format!("{label}: {err}");
                    kit::text(ui, &text, ty::UI, t.tone_text(Tone::Danger));
                }
            }
        });
    }
    if run.finished() {
        ui.add_space(space::MD);
        kit::text_line(ui, &run.summary(), ty::LABEL, t.p.text);
    }
}

#[cfg(test)]
mod tests;
