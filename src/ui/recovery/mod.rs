//! The fallen after a restart: review a plan, then raise the chosen sessions.

pub mod port;
#[cfg(test)]
mod tests;
#[cfg(test)]
use crate as app;
#[cfg(test)]
#[path = "../../../examples/support/recovery.rs"]
pub(crate) mod fixture;
mod view;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui;

use crate::control::ControlError;
use port::*;

const REFRESH: Duration = Duration::from_secs(5);

#[derive(Clone)]
enum Job {
    List,
    Plan(Selection),
    Raise {
        selection: Selection,
        digest: String,
    },
    Dismiss(Vec<String>),
}

enum Reply {
    Listed {
        plan: Plan,
        retries: BTreeSet<String>,
    },
    Planned(Plan),
    Raised(RaiseReply),
    Dismissed(Vec<String>),
}

enum Message {
    Progress(Progress),
    Finished(Job, Result<Reply, ControlError>),
}

struct Completion {
    tx: Sender<Message>,
    ctx: egui::Context,
    message: Option<Message>,
}

impl Drop for Completion {
    fn drop(&mut self) {
        if let Some(message) = self.message.take() {
            let _ = self.tx.send(message);
            self.ctx.request_repaint();
        }
    }
}

struct Reviewed {
    selection: Selection,
    plan: Plan,
}

#[derive(Clone)]
struct RowResult {
    phase: Option<Phase>,
    raised_as: Option<String>,
    error: Option<String>,
}

pub struct RecoveryPanel {
    port: Arc<dyn RecoveryPort>,
    tx: Sender<Message>,
    rx: Receiver<Message>,
    busy: Option<Job>,
    last_refresh: Option<Instant>,
    rows: Vec<Item>,
    warnings: Vec<String>,
    labels: BTreeMap<String, String>,
    retries: BTreeSet<String>,
    selected: BTreeSet<String>,
    retry: bool,
    reviewed: Option<Reviewed>,
    progress: BTreeMap<String, RowResult>,
    group: Option<String>,
    open: bool,
    previous_focus: Option<egui::Id>,
    focus_saved: bool,
    dismissing: Option<Vec<String>>,
    summon_busy: bool,
    error: Option<String>,
    note: Option<String>,
    notices: VecDeque<Result<String, String>>,
}

impl RecoveryPanel {
    pub fn new(port: Arc<dyn RecoveryPort>) -> Self {
        let (tx, rx) = unbounded();
        Self {
            port,
            tx,
            rx,
            busy: None,
            last_refresh: None,
            rows: Vec::new(),
            warnings: Vec::new(),
            labels: BTreeMap::new(),
            retries: BTreeSet::new(),
            selected: BTreeSet::new(),
            retry: false,
            reviewed: None,
            progress: BTreeMap::new(),
            group: None,
            open: false,
            previous_focus: None,
            focus_saved: false,
            dismissing: None,
            summon_busy: false,
            error: None,
            note: None,
            notices: VecDeque::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_raising(&self) -> bool {
        matches!(self.busy, Some(Job::Raise { .. }))
    }

    pub fn set_summon_busy(&mut self, busy: bool) {
        self.summon_busy = busy;
    }

    pub fn set_clan(&mut self, snapshot: &crate::model::ClanSnapshot) {
        self.labels.clear();
        for node in snapshot
            .nodes
            .iter()
            .filter(|n| n.kind != crate::model::NodeKind::Subagent)
        {
            if let Some(handle) = &node.terminal_handle {
                self.labels.insert(handle.clone(), node.label.clone());
            }
            if let Some(dispatch) = &node.dispatch_id {
                self.labels
                    .insert(format!("dispatch {dispatch}"), node.label.clone());
            }
        }
    }

    /// The app reports these without selecting or focusing a dwarf.
    pub fn take_notice(&mut self) -> Option<Result<String, String>> {
        self.notices.pop_front()
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::Progress(p) => {
                    if self.is_raising() && self.progress.contains_key(&p.id) {
                        self.progress.get_mut(&p.id).unwrap().phase = Some(p.phase);
                    }
                }
                Message::Finished(job, result) => {
                    self.busy = None;
                    self.finish(ctx, job, result);
                }
            }
        }
        if !self.open && self.busy.is_none() {
            self.reviewed = None;
        }
        // Keep the commands and wake text beside Confirm tied to the reviewed digest.
        if self.busy.is_none()
            && self.reviewed.is_none()
            && self.last_refresh.is_none_or(|at| at.elapsed() >= REFRESH)
        {
            self.start(ctx, Job::List);
        }
    }

    fn selection(&self) -> Selection {
        Selection {
            ids: self.selected.iter().cloned().collect(),
            retry: self.retry,
        }
    }

    fn can_confirm(&self) -> bool {
        self.busy.is_none()
            && !self.summon_busy
            && self.dismissing.is_none()
            && self.reviewed.as_ref().is_some_and(|r| {
                r.selection == self.selection()
                    && !r.selection.ids.is_empty()
                    && r.plan.rows.iter().all(|i| !i.held && i.step.ready())
            })
    }

    fn can_dismiss(&self, ids: &[String]) -> bool {
        !ids.is_empty()
            && ids
                .iter()
                .all(|id| self.rows.iter().any(|i| i.fallen.id == *id && unsettled(i)))
    }

    fn defaults(&mut self) {
        self.retry = false;
        self.reviewed = None;
        self.selected = self
            .rows
            .iter()
            .filter(|i| {
                self.group.as_ref() == Some(&i.fallen.restart_id)
                    && !i.held
                    && i.fallen.status == Status::Pending
                    && i.step == Step::Free
                    && !i.fallen.row.parked
            })
            .map(|i| i.fallen.id.clone())
            .collect();
    }

    fn request(&mut self, ctx: &egui::Context, group: String, dismiss: Option<Vec<String>>) {
        if self.busy.is_some() && !self.is_raising() {
            return;
        }
        if self.group.as_ref() != Some(&group) && !self.is_raising() {
            self.group = Some(group);
            self.defaults();
            self.note = None;
        }
        self.open = true;
        if !self.is_raising() {
            self.dismissing = dismiss;
        }
        ctx.send_viewport_cmd_to(
            egui::ViewportId::ROOT,
            egui::ViewportCommand::Minimized(false),
        );
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn close(&mut self, ctx: &egui::Context) {
        self.open = false;
        self.dismissing = None;
        if let Some(id) = self.previous_focus.take() {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        self.focus_saved = false;
    }

    fn plan(&mut self, ctx: &egui::Context) {
        let selection = self.selection();
        if selection.ids.is_empty() || self.busy.is_some() {
            return;
        }
        self.reviewed = None;
        self.error = None;
        for id in &selection.ids {
            self.progress.remove(id);
        }
        self.start(ctx, Job::Plan(selection));
    }

    fn confirm(&mut self, ctx: &egui::Context) {
        if !self.can_confirm() {
            return;
        }
        let reviewed = self.reviewed.take().unwrap();
        self.dismissing = None;
        self.note = None;
        self.error = None;
        self.progress = reviewed
            .selection
            .ids
            .iter()
            .map(|id| {
                (
                    id.clone(),
                    RowResult {
                        phase: Some(Phase::Waiting),
                        raised_as: None,
                        error: None,
                    },
                )
            })
            .collect();
        self.start(
            ctx,
            Job::Raise {
                selection: reviewed.selection,
                digest: reviewed.plan.plan_digest,
            },
        );
    }

    fn start(&mut self, ctx: &egui::Context, job: Job) {
        if self.busy.is_some() {
            return;
        }
        if matches!(job, Job::List) {
            self.last_refresh = Some(Instant::now());
        }
        self.busy = Some(job.clone());
        let (port, tx, ctx) = (self.port.clone(), self.tx.clone(), ctx.clone());
        let failed = (tx.clone(), job.clone());
        let started = std::thread::Builder::new()
            .name("fallen-act".into())
            .spawn(move || {
                let mut done = Completion {
                    tx: tx.clone(),
                    ctx: ctx.clone(),
                    message: Some(Message::Finished(
                        job.clone(),
                        Err(ControlError::failed("the recovery act thread panicked")),
                    )),
                };
                let result = match &job {
                    Job::List => port.fallen().map(|reply| {
                        let plan = reply.plan;
                        let ids = plan
                            .rows
                            .iter()
                            .filter(|i| i.fallen.status == Status::Attempted)
                            .map(|i| i.fallen.id.clone())
                            .collect::<Vec<_>>();
                        let retries = if ids.is_empty() {
                            BTreeSet::new()
                        } else {
                            port.plan(&Selection { ids, retry: true })
                                .map(|p| {
                                    p.rows
                                        .into_iter()
                                        .filter(|i| i.step == Step::Retry)
                                        .map(|i| i.fallen.id)
                                        .collect()
                                })
                                .unwrap_or_default()
                        };
                        Reply::Listed { plan, retries }
                    }),
                    Job::Plan(s) => port.plan(s).and_then(|p| {
                        let mut ids = p
                            .rows
                            .iter()
                            .map(|i| i.fallen.id.clone())
                            .collect::<Vec<_>>();
                        ids.sort();
                        if ids != s.ids || p.plan_digest.is_empty() {
                            Err(ControlError::failed(
                                "the plan did not name each chosen dwarf once with a digest",
                            ))
                        } else {
                            Ok(Reply::Planned(p))
                        }
                    }),
                    Job::Raise { selection, digest } => port
                        .raise(selection, digest, &|p| {
                            let _ = tx.send(Message::Progress(p));
                            ctx.request_repaint();
                        })
                        .map(Reply::Raised),
                    Job::Dismiss(ids) => port.dismiss(ids).map(|r| Reply::Dismissed(r.dismissed)),
                };
                done.message = Some(Message::Finished(job, result));
            });
        if let Err(e) = started {
            let _ = failed.0.send(Message::Finished(
                failed.1,
                Err(ControlError::failed(format!(
                    "the recovery thread did not start: {e}"
                ))),
            ));
        }
    }

    fn finish(&mut self, ctx: &egui::Context, job: Job, result: Result<Reply, ControlError>) {
        match (job, result) {
            (Job::List, Ok(Reply::Listed { plan, retries })) => {
                self.progress
                    .retain(|id, _| plan.rows.iter().any(|i| i.fallen.id == *id));
                for item in &plan.rows {
                    if let Some(result) = self.progress.get_mut(&item.fallen.id) {
                        match item.fallen.status {
                            Status::Raised => {
                                result.phase = Some(Phase::Raised);
                                result.raised_as = item.fallen.raised_as.clone();
                                result.error = item.fallen.error.clone();
                            }
                            Status::Attempted if item.fallen.error.is_some() => {
                                result.phase = Some(Phase::Failed);
                                result.raised_as = item.fallen.raised_as.clone();
                                result.error = item.fallen.error.clone();
                            }
                            _ => {}
                        }
                    }
                }
                self.rows = plan.rows;
                self.warnings = plan.warnings;
                self.retries = retries;
                self.selected.retain(|id| {
                    self.rows
                        .iter()
                        .any(|i| i.fallen.id == *id && !i.held && i.step.ready() && unsettled(i))
                });
                self.error = None;
            }
            (Job::Plan(selection), Ok(Reply::Planned(plan))) => {
                self.selected
                    .retain(|id| !plan.rows.iter().any(|i| i.fallen.id == *id && i.held));
                self.reviewed = Some(Reviewed { selection, plan });
            }
            (
                Job::Raise { selection, .. },
                Ok(Reply::Raised(RaiseReply::Completed {
                    dry_run: false,
                    results: outcomes,
                })),
            ) => {
                for outcome in outcomes {
                    if self.progress.contains_key(&outcome.id) {
                        if outcome.status == OutcomeStatus::Raised
                            && let Some(item) =
                                self.rows.iter_mut().find(|i| i.fallen.id == outcome.id)
                        {
                            item.fallen.status = Status::Raised;
                        }
                        self.progress.insert(
                            outcome.id,
                            RowResult {
                                phase: Some(match outcome.status {
                                    OutcomeStatus::Raised => Phase::Raised,
                                    OutcomeStatus::Attempted => Phase::Failed,
                                    OutcomeStatus::Blocked => Phase::Blocked,
                                    OutcomeStatus::NotStarted => Phase::NotStarted,
                                }),
                                raised_as: outcome.raised_as,
                                error: outcome.error.or(outcome.reason),
                            },
                        );
                    }
                }
                self.unknown_unfinished();
                self.batch_notice(&selection, None);
                self.after_mutation();
            }
            (
                Job::Raise { selection, .. },
                Ok(Reply::Raised(RaiseReply::Refused {
                    reason: Refusal::PlanChanged,
                    ..
                })),
            ) => {
                self.note = Some("The plan changed. Review it and confirm again.".into());
                self.progress.clear();
                self.start(ctx, Job::Plan(selection));
            }
            (
                Job::Raise { .. },
                Ok(Reply::Raised(RaiseReply::Refused {
                    reason: Refusal::BeingRaised,
                    ..
                })),
            ) => {
                self.progress.clear();
                let text =
                    "Another raise is running. This request did not start any dwarves.".to_owned();
                self.note = Some(text.clone());
                self.notices.push_back(Err(text));
            }
            (Job::Raise { selection, .. }, Err(e)) => {
                self.unknown_unfinished();
                self.batch_notice(&selection, Some(&e.message));
                self.error = Some(format!(
                    "{}; check the hold before trying again.",
                    e.message
                ));
                self.after_mutation();
            }
            (Job::Dismiss(_), Ok(Reply::Dismissed(ids))) => {
                self.rows.retain(|i| !ids.contains(&i.fallen.id));
                self.progress.retain(|id, _| !ids.contains(id));
                self.selected.retain(|id| !ids.contains(id));
                self.note = Some(format!(
                    "Dismissed {} entries from restart recovery.",
                    ids.len()
                ));
                self.dismissing = None;
                self.reviewed = None;
                self.last_refresh = None;
            }
            (_, Err(e)) => {
                self.error = Some(e.message);
            }
            _ => {
                self.error = Some("Unexpected recovery reply".into());
            }
        }
    }

    fn unknown_unfinished(&mut self) {
        for row in self.progress.values_mut() {
            if matches!(row.phase, Some(Phase::Waiting | Phase::Launching)) {
                row.phase = None;
                row.error =
                    Some("Outcome unknown; inspect the hold and refresh before retrying.".into());
            }
        }
    }

    fn batch_notice(&mut self, selection: &Selection, error: Option<&str>) {
        let count = |phase| self.progress.values().filter(|p| p.phase == phase).count();
        let raised = count(Some(Phase::Raised));
        let mut text = format!(
            "Raised {raised} of {} dwarves in their same sessions.",
            selection.ids.len()
        );
        for (phase, label) in [
            (Some(Phase::Failed), "failed"),
            (Some(Phase::NotStarted), "not started"),
            (Some(Phase::Blocked), "refused"),
            (None, "outcome unknown"),
        ] {
            let n = count(phase);
            if n > 0 {
                text.push_str(&format!(" {n} {label}."));
            }
        }
        if let Some(error) = error {
            text.push_str(&format!(" {error}"));
        }
        let ok = raised == selection.ids.len() && error.is_none();
        self.note = Some(text.clone());
        self.notices
            .push_back(if ok { Ok(text) } else { Err(text) });
    }

    fn after_mutation(&mut self) {
        self.selected.clear();
        self.retry = false;
        self.last_refresh = None;
    }
}

fn unsettled(item: &Item) -> bool {
    !matches!(
        item.fallen.status,
        Status::Raised | Status::Dismissed | Status::Released
    )
}
