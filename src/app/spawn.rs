//! The app side of starting sessions: the "New dwarf…" dialog, spawns requested through the
//! control API (the King's `spawn_session`), and selecting the new node once it appears (only
//! with "Focus new dwarves when they're spawned" on).

use std::collections::{HashMap, HashSet};

use eframe::egui;

use super::{StrongholdApp, now_ms, repaint_once};
use crate::control::{ControlError, ErrorCode, Reply};
use crate::graveyard::summon::{AfterSummon, SummonLaunch};
use crate::poller::PollerCommand;
use crate::spawn::exec::{Job, JobId, OrcaBackend};
use crate::spawn::pending::{PendingSelect, take_ready};
use crate::spawn::resolve::outcome_json;
use crate::spawn::{LiveAgent, SpawnArgs, SpawnEvent, SpawnRunner};
use crate::ui::spawn::{SpawnClan, SpawnDialog};

/// The spawn runner, the dialog, API spawns waiting for their reply, and the node to select.
pub(super) struct AppSpawn {
    runner: SpawnRunner,
    pub(super) dialog: SpawnDialog,
    replies: HashMap<JobId, Reply>,
    quick_commands: HashSet<JobId>,
    defaults: HashMap<JobId, crate::spawn::settings::SpawnDefaults>,
    /// Summons waiting for their spawn, with what to record once it ran.
    summons: HashMap<JobId, (AfterSummon, Reply)>,
    /// Recovery replies and parking state, applied once the spawn finishes.
    recoveries: HashMap<JobId, (crate::recovery::Row, Reply)>,
    pending: Option<PendingSelect>,
}

impl AppSpawn {
    pub(super) fn start(ctx: &egui::Context) -> Self {
        Self {
            runner: SpawnRunner::spawn(OrcaBackend::default(), Some(repaint_once(ctx))),
            dialog: SpawnDialog::default(),
            replies: HashMap::new(),
            quick_commands: HashSet::new(),
            defaults: HashMap::new(),
            summons: HashMap::new(),
            recoveries: HashMap::new(),
            pending: None,
        }
    }
}

impl AppSpawn {
    fn selection_after_spawn(
        &mut self,
        job: JobId,
        settings: &crate::spawn::SpawnSettings,
        handle: Option<&str>,
        now: i64,
    ) {
        // Recovery preserves selection even when ordinary new dwarves are selected automatically.
        if !self.recoveries.contains_key(&job)
            && let Some(handle) = handle
        {
            self.pending = settings.pending_select(handle, now);
        }
    }
}

impl StrongholdApp {
    /// Opens "New dwarf…", with the sidebar repo `repo` picked.
    pub(super) fn open_spawn_dialog(&mut self, repo: Option<&str>) {
        self.spawn.dialog.open(repo);
    }

    /// Draws the dialog and launches its plan when asked.
    pub(super) fn spawn_dialog(&mut self, ctx: &egui::Context) {
        if !self.spawn.dialog.open {
            return;
        }
        let clan = SpawnClan::from_data(self.data.as_ref()).with_agents(self.snapshot.as_ref());
        let dwarves = self.whip_window.dwarves().clone();
        self.spawn.dialog.form.spawn_settings = self.whip_window.spawn().clone();
        self.spawn.dialog.form.quotas = self.quotas.clone();
        if let Some(plan) = self.spawn.dialog.show(ctx, &clan, &dwarves) {
            log::info!("spawn: launching {:?}", plan.steps);
            let job = self.spawn.runner.submit(Job::Plan(plan.clone()));
            self.spawn.dialog.started(job, plan);
        }
    }

    /// Takes the runner's events: dialog progress, API replies, refresh and, when the setting
    /// asks for it, the pending select.
    pub(super) fn poll_spawn(&mut self) {
        for event in self.spawn.runner.poll() {
            self.spawn.dialog.on_event(&event);
            let SpawnEvent::Done { job, result } = event else {
                continue;
            };
            let context = match &result {
                Ok(outcome) => Some(&outcome.context),
                Err(failure) => failure.step.map(|_| &*failure.context),
            };
            if let Some(context) = context {
                self.poller.send(PollerCommand::RefreshNow);
                self.spawn.selection_after_spawn(
                    job,
                    self.whip_window.spawn(),
                    context.handle.as_deref(),
                    now_ms(),
                );
            }
            if self.spawn.quick_commands.remove(&job) {
                self.quick_command_notice(match &result {
                    Ok(outcome) => Ok(format!(
                        "Started dwarf.{}",
                        if outcome.verified {
                            " Prompt verified."
                        } else {
                            " Check the terminal: prompt not verified."
                        }
                    )),
                    Err(failure) => Err(failure.to_string()),
                });
            }
            if let Some((after, reply)) = self.spawn.summons.remove(&job) {
                record_summon(after, reply, &result);
            }
            if let Some((row, reply)) = self.spawn.recoveries.remove(&job) {
                if row.parked
                    && result.is_ok()
                    && let Some(handle) = context.and_then(|c| c.handle.clone())
                {
                    self.parking.restore(crate::park::ParkedAgent {
                        node_id: crate::model::NodeId::terminal(&handle).to_string(),
                        handle,
                        label: row.dwarf.label,
                        worktree_path: row.dwarf.worktree,
                        branch: row.dwarf.branch,
                        at_ms: now_ms(),
                    });
                    self.overlays_changed = true;
                }
                reply.send(match &result {
                    Ok(outcome) => Ok(outcome_json(outcome)),
                    Err(e) => Err(ControlError::failed(e.to_string())),
                });
            }
            let defaults = self.spawn.defaults.remove(&job);
            if let Some(reply) = self.spawn.replies.remove(&job) {
                reply.send(match &result {
                    Ok(outcome) => {
                        let mut value = outcome_json(outcome);
                        if let Some(defaults) = &defaults {
                            value["agent"] = serde_json::json!(defaults.agent.as_str());
                            value["quota_rule"] = serde_json::json!(defaults.quota_note);
                        }
                        Ok(value)
                    }
                    Err(failure) => Err(ControlError::failed(failure.to_string())),
                });
            }
        }
    }

    /// Selects and focuses terminal `handle`'s node once the snapshot has it, whatever the
    /// "focus new dwarves" setting.
    pub(super) fn select_when_drawn(&mut self, handle: &str) {
        self.spawn.pending = Some(PendingSelect::new(handle, now_ms()));
    }

    /// Selects and focuses the spawned session's node once the snapshot has it.
    pub(super) fn spawn_select_pending(&mut self) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        if let Some(id) = take_ready(&mut self.spawn.pending, snapshot, now_ms()) {
            log::info!("spawn: selecting {id}");
            self.select_and_focus(id);
        }
    }

    /// The control API's `spawn`: resolves and runs on the spawn thread; replies when done.
    pub(super) fn control_spawn(
        &mut self,
        mut args: SpawnArgs,
        reply: Reply,
    ) -> Result<(), ControlError> {
        let Some(data) = &self.data else {
            let e = ControlError::new(ErrorCode::Unavailable, "the app has no clan data yet");
            reply.send(Err(e.clone()));
            return Err(e);
        };
        if let Some(key) = args.terminal.clone() {
            let handle = if data.terminal(&key).is_some() {
                Ok(key)
            } else {
                self.control_node(&key).and_then(|node| {
                    crate::ui::terminal::watch_handle(node)
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            ControlError::invalid_params(format!(
                                "{} has no live terminal",
                                node.id
                            ))
                        })
                })
            };
            match handle {
                Ok(handle) => args.terminal = Some(handle),
                Err(e) => {
                    reply.send(Err(e.clone()));
                    return Err(e);
                }
            }
        }
        let id = match self.submit_spawn(args) {
            Ok(id) => id,
            Err(e) => {
                reply.send(Err(e.clone()));
                return Err(e);
            }
        };
        self.spawn.replies.insert(id, reply);
        Ok(())
    }

    /// Queues recovery; completion restores parking and answers the caller.
    pub(super) fn control_raise(&mut self, launch: crate::recovery::api::Launch, reply: Reply) {
        let job = self.spawn.runner.submit(Job::Plan(launch.plan));
        self.spawn
            .recoveries
            .insert(job, (launch.guard.item.fallen.row, reply));
    }

    /// Runs a summoned ghost's spawn plan; [`record_summon`] answers once it ran.
    pub(super) fn control_summon(&mut self, launch: SummonLaunch, reply: Reply) {
        log::info!("summon: launching {}", launch.after.ghost_id);
        let job = self.spawn.runner.submit(Job::Plan(launch.plan));
        self.spawn.summons.insert(job, (launch.after, reply));
    }

    pub(super) fn spawn_quick_command(&mut self, args: SpawnArgs) -> Result<(), ControlError> {
        let id = self.submit_spawn(args)?;
        self.spawn.quick_commands.insert(id);
        Ok(())
    }

    fn submit_spawn(&mut self, mut args: SpawnArgs) -> Result<JobId, ControlError> {
        let data = self.data.as_ref().ok_or_else(|| {
            ControlError::new(ErrorCode::Unavailable, "the app has no clan data yet")
        })?;
        let defaults = self.whip_window.spawn().defaults(
            &self.quotas,
            self.whip_window.dwarves(),
            args.agent,
            args.model.clone(),
            args.effort.clone(),
            args.coordinator,
        );
        args.agent = Some(defaults.agent);
        args.model = defaults.model.clone();
        args.effort = defaults.effort.clone();
        let job = Job::Args {
            args,
            runs: data.runs.clone(),
            terminals: data.terminals.clone(),
            agents: self
                .snapshot
                .as_ref()
                .map(LiveAgent::from_snapshot)
                .unwrap_or_default(),
        };
        let id = self.spawn.runner.submit(job);
        self.spawn.defaults.insert(id, defaults);
        Ok(id)
    }
}

/// Records a summoned dwarf's rising on a thread of its own, since it takes file locks a burial
/// may hold, then answers the summon.
fn record_summon(
    after: AfterSummon,
    reply: Reply,
    result: &Result<crate::spawn::SpawnOutcome, crate::spawn::exec::SpawnFailure>,
) {
    // After a failed step the dwarf may still be coming up in the terminal it got.
    let (handle, verified, answer) = match result {
        Ok(outcome) => (
            outcome.context.handle.clone(),
            outcome.verified,
            Ok(outcome_json(outcome)),
        ),
        Err(failure) => (
            failure.context.handle.clone(),
            false,
            Err(ControlError::failed(failure.to_string())),
        ),
    };
    let spawned = std::thread::Builder::new()
        .name("summon-record".into())
        .spawn(move || {
            let problems = after.finish(handle.as_deref(), verified);
            reply.send(answer.map(|mut value| {
                value["problems"] = serde_json::json!(problems);
                value
            }));
        });
    if let Err(e) = spawned {
        log::warn!("summon: can't record the rising: {e}");
    }
}

#[cfg(test)]
mod recovery_selection_tests {
    use super::*;
    use crate::spawn::SpawnSettings;

    #[test]
    fn recovery_completion_keeps_existing_selection_even_with_focus_new_enabled() {
        let mut spawn = AppSpawn::start(&egui::Context::default());
        let settings = SpawnSettings {
            focus_new: true,
            ..Default::default()
        };
        let row: crate::recovery::Row = serde_json::from_value(serde_json::json!({
            "node_id": "term:old", "label": "synthetic", "agent": "claude", "cause": "unknown", "died_at_ms": 1,
            "runtime_id": "old", "first_seen_ms": 1, "last_seen_ms": 2, "parked": false, "state": "Working"
        })).unwrap();
        let (reply, _rx) = Reply::pair();
        spawn.recoveries.insert(1, (row, reply));
        for initial in [None, Some(PendingSelect::new("term-user-chose", 10))] {
            spawn.pending = initial.clone();
            // Both successful and partially failed spawns may report a created handle.
            for handle in ["term-raised", "term-partial"] {
                spawn.selection_after_spawn(1, &settings, Some(handle), 20);
                assert_eq!(spawn.pending, initial);
            }
        }
        spawn.selection_after_spawn(2, &settings, Some("term-new"), 30);
        assert_eq!(spawn.pending, Some(PendingSelect::new("term-new", 30)));
    }
}
