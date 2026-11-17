//! Shared control, MCP and CLI entry points. Real raises run through the app's spawn queue.
use super::{
    Fallen, Status,
    plan::{Args, Guard, Plan},
    store::Store,
};
use crate::{
    control::ControlError,
    graveyard::{Sources, store},
    spawn::{SpawnPlan, Step},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

// Reserve terminal creation, idle wait and prompt verification before starting another row.
const RESERVE: Duration = Duration::from_secs(100);
const CHECK_BUDGET: Duration = Duration::from_secs(30);
pub const METHODS: [&str; 3] = ["fallen_dwarves", "raise_fallen", "dismiss_fallen"];
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub plan: SpawnPlan,
    pub guard: Guard,
}
pub type Launcher<'a> = dyn Fn(Launch, Duration) -> Result<Value, ControlError> + 'a;

#[derive(Debug, Clone, serde::Serialize)]
pub struct Progress {
    pub id: String,
    pub phase: Phase,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Waiting,
    Launching,
    Raised,
    Failed,
    NotStarted,
    Blocked,
}

/// In-app callers supply their own batch deadline and receive each row's progress.
pub fn call_with(
    method: &str,
    params: &Value,
    launch: Option<&Launcher<'_>>,
    deadline: Instant,
    progress: &dyn Fn(Progress),
) -> Result<Value, ControlError> {
    run_with(method, params, launch, deadline, progress)
        .map_err(|e| ControlError::failed(format!("{e:#}")))
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct FallenReply {
    pub groups: BTreeMap<String, Vec<String>>,
    pub plan: Plan,
}
#[derive(Debug, Clone, serde::Serialize)]
pub struct DismissReply {
    pub dismissed: Vec<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    PlanChanged,
    BeingRaised,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeStatus {
    Raised,
    Attempted,
    Blocked,
    NotStarted,
}
#[derive(Debug, Clone, serde::Serialize)]
pub struct RowOutcome {
    pub id: String,
    pub status: OutcomeStatus,
    pub raised_as: Option<String>,
    pub error: Option<String>,
    pub result: Option<Value>,
    pub step: Option<super::plan::Step>,
    pub reason: Option<String>,
}
impl RowOutcome {
    fn skipped(
        id: String,
        status: OutcomeStatus,
        reason: Option<String>,
        step: Option<super::plan::Step>,
    ) -> Self {
        Self {
            id,
            status,
            reason,
            step,
            raised_as: None,
            error: None,
            result: None,
        }
    }
}
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RaiseReply {
    Completed {
        dry_run: bool,
        results: Vec<RowOutcome>,
    },
    Refused {
        reason: Refusal,
        plan: Option<Box<Plan>>,
    },
}
impl RaiseReply {
    pub fn json(&self) -> Value {
        serde_json::to_value(self).expect("raise reply JSON")
    }
}

/// Cheap banner data: no census, external calls, locks or writes.
pub fn persisted() -> Result<Vec<Fallen>> {
    persisted_in(&Sources::from_env().data_dir)
}

pub(super) fn persisted_in(dir: &std::path::Path) -> Result<Vec<Fallen>> {
    Ok(Store::new(dir)
        .fallen()?
        .into_values()
        .filter(|f| matches!(f.status, Status::Pending | Status::Attempted))
        .collect())
}

pub fn fallen() -> Result<FallenReply> {
    fallen_with(false)
}
pub fn fallen_with(include_settled: bool) -> Result<FallenReply> {
    let plan = current(&Sources::from_env(), None, include_settled)?;
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for item in &plan.rows {
        groups
            .entry(item.fallen.restart_id.clone())
            .or_default()
            .push(item.fallen.id.clone());
    }
    Ok(FallenReply { groups, plan })
}
pub fn plan(ids: &[String], retry: bool) -> Result<Plan> {
    let args = Args {
        ids: ids.to_vec(),
        all: false,
        retry,
        dry_run: true,
        plan_digest: None,
    };
    args.validate()?;
    current(&Sources::from_env(), Some(&args), false)
}
pub fn raise(
    args: &Args,
    deadline: Instant,
    launcher: &Launcher<'_>,
    progress: &dyn Fn(Progress),
) -> Result<RaiseReply> {
    ensure!(
        !args.dry_run,
        "typed raise requires dry_run=false; use plan for a dry run"
    );
    args.validate()?;
    let sources = Sources::from_env();
    execute(
        &sources,
        args,
        deadline,
        &|| current(&sources, Some(args), false),
        launcher,
        progress,
    )
}
pub fn dismiss(ids: &[String]) -> Result<DismissReply> {
    ensure!(!ids.is_empty(), "ids are required");
    let sources = Sources::from_env();
    store::private_dir(&sources.data_dir)?;
    let _batch = store::try_summon_lock(&sources.data_dir, "recovery-batch")?
        .context("being_raised: a raise or dismissal is already running")?;
    let c = super::tracker::refresh(&sources);
    dismiss_in(&sources, ids, c)
}
pub(super) fn dismiss_in(
    sources: &Sources,
    ids: &[String],
    c: Result<super::live::Census>,
) -> Result<DismissReply> {
    let mut s = Store::new(&sources.data_dir).lock()?;
    for id in ids {
        let f = s.state.fallen.get(id).context("unknown fallen id")?;
        if matches!(
            f.status,
            Status::Raised | Status::Dismissed | Status::Released
        ) || f.held_since.is_some()
        {
            continue;
        }
        let c = c.as_ref().map_err(|e| anyhow::anyhow!("{e:#}"))?;
        ensure!(
            !f.row.session().is_some_and(|id| c.session_live(id)),
            "session is live; refusing dismissal"
        );
        ensure!(
            c.uncertainty(&f.row).is_none(),
            "cannot establish that the session is gone"
        );
        ensure!(
            f.raised_as.as_ref().is_none_or(|h| !c.has_handle(h)),
            "previous launch terminal is present"
        );
    }
    s.dismiss(ids, crate::control::server::now_ms())?;
    Ok(DismissReply {
        dismissed: ids.to_vec(),
    })
}

fn select(all: &BTreeMap<String, Fallen>, args: &Args) -> Result<Vec<Fallen>> {
    if args.all {
        return Ok(all
            .values()
            .filter(|f| f.status == Status::Pending && !f.row.parked && f.held_since.is_none())
            .cloned()
            .collect());
    }
    args.ids
        .iter()
        .map(|id| {
            all.get(id)
                .cloned()
                .with_context(|| format!("unknown fallen dwarf {id}"))
        })
        .collect()
}
fn current(sources: &Sources, args: Option<&Args>, include_settled: bool) -> Result<Plan> {
    let census = super::tracker::refresh(sources);
    let s = Store::new(&sources.data_dir).lock()?;
    let mut warnings = Vec::new();
    let available = &s.state.fallen;
    if let Err(e) = &census {
        warnings.push(format!("Recovery detection is held: {e:#}"));
    }
    if let Ok(c) = &census
        && let Some(error) = &c.detection_error
    {
        warnings.push(format!("Recovery detection is held: {error}"));
    }
    warnings.extend(
        available
            .values()
            .filter(|f| matches!(f.status, Status::Pending | Status::Attempted))
            .filter_map(|f| {
                f.held_reason
                    .as_ref()
                    .map(|r| format!("{}: {r}", f.row.dwarf.label))
            }),
    );
    let rows = match args {
        Some(a) => select(available, a)?,
        None => available
            .values()
            .filter(|f| include_settled || matches!(f.status, Status::Pending | Status::Attempted))
            .cloned()
            .collect(),
    };
    drop(s);
    let worktrees = crate::orca::OrcaClient::new()
        .without_sender_identity()
        .worktree_list()
        .map(|l| if l.truncated { Vec::new() } else { l.worktrees })
        .unwrap_or_default();
    let c = census.unwrap_or_default();
    let mut plan = super::plan::build(
        rows,
        &c,
        &worktrees,
        args.is_some_and(|a| a.retry),
        &super::plan::template(),
    );
    plan.warnings = warnings;
    if let Some(root) = crate::graveyard::default_root().filter(|p| p.is_dir())
        && let Ok(graveyard) = crate::graveyard::Graveyard::open(root)
        && let Ok(ghosts) = graveyard.list()
    {
        for item in &mut plan.rows {
            item.ghost_id = item.fallen.row.session().and_then(|id| {
                ghosts
                    .iter()
                    .find(|g| {
                        g.agent == item.fallen.row.dwarf.agent && g.sessions.iter().any(|s| s == id)
                    })
                    .map(|g| g.ghost_id.clone())
            });
        }
    }
    plan.update_digest();
    Ok(plan)
}
pub fn call(
    method: &str,
    params: &Value,
    launch: Option<&Launcher<'_>>,
) -> Result<Value, ControlError> {
    run(method, params, launch).map_err(|e| ControlError::failed(format!("{e:#}")))
}
fn run(method: &str, params: &Value, launch: Option<&Launcher<'_>>) -> Result<Value> {
    run_with(
        method,
        params,
        launch,
        Instant::now() + crate::control::server::SUMMON_BUDGET,
        &|_| {},
    )
}
fn run_with(
    method: &str,
    params: &Value,
    launch: Option<&Launcher<'_>>,
    deadline: Instant,
    progress: &dyn Fn(Progress),
) -> Result<Value> {
    match method {
        "fallen_dwarves" => {
            #[derive(serde::Deserialize, Default)]
            #[serde(default, deny_unknown_fields)]
            struct Read {
                include_settled: bool,
            }
            let args: Read = read_args(params)?;
            Ok(serde_json::to_value(fallen_with(args.include_settled)?)?)
        }
        "dismiss_fallen" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Dismiss {
                ids: Vec<String>,
            }
            let args: Dismiss = serde_json::from_value(params.clone())?;
            Ok(serde_json::to_value(dismiss(&args.ids)?)?)
        }
        "raise_fallen" => {
            let args: Args = serde_json::from_value(params.clone())?;
            args.validate()?;
            if args.dry_run {
                return Ok(
                    json!({"dry_run":true,"plan":current(&Sources::from_env(),Some(&args),false)?}),
                );
            }
            let launcher = launch
                .context("raising needs the running Stronghold app; dry-run works without it")?;
            Ok(raise(&args, deadline, launcher, progress)?.json())
        }
        _ => anyhow::bail!("unknown recovery method"),
    }
}

pub(super) fn execute(
    sources: &Sources,
    args: &Args,
    deadline: Instant,
    make_plan: &dyn Fn() -> Result<Plan>,
    launcher: &Launcher<'_>,
    progress: &dyn Fn(Progress),
) -> Result<RaiseReply> {
    args.validate()?;
    let Some(_batch) = store::try_summon_lock(&sources.data_dir, "recovery-batch")? else {
        return Ok(RaiseReply::Refused {
            reason: Refusal::BeingRaised,
            plan: None,
        });
    };
    let fresh = make_plan()?;
    if args.plan_digest.as_deref() != Some(&fresh.plan_digest) {
        return Ok(RaiseReply::Refused {
            reason: Refusal::PlanChanged,
            plan: Some(Box::new(fresh)),
        });
    }
    for item in &fresh.rows {
        progress(Progress {
            id: item.fallen.id.clone(),
            phase: Phase::Waiting,
        });
    }
    let mut results = Vec::new();
    for item in fresh.rows {
        let id = item.fallen.id.clone();
        if !item.step.ready() {
            progress(Progress {
                id: id.clone(),
                phase: Phase::Blocked,
            });
            results.push(RowOutcome::skipped(
                id,
                OutcomeStatus::Blocked,
                None,
                Some(item.step),
            ));
            continue;
        }
        if deadline.saturating_duration_since(Instant::now()) < RESERVE + CHECK_BUDGET {
            progress(Progress {
                id: id.clone(),
                phase: Phase::NotStarted,
            });
            results.push(RowOutcome::skipped(
                id,
                OutcomeStatus::NotStarted,
                Some("time budget; dry-run remaining ids again".into()),
                None,
            ));
            continue;
        }
        let outcome = (|| -> Result<RowOutcome> {
            let lock_key = format!(
                "raise:{}:{}",
                item.fallen.row.dwarf.agent.as_str(),
                item.fallen.row.session().unwrap_or(&id)
            );
            let Some(_dwarf) = store::try_summon_lock(&sources.data_dir, &lock_key)? else {
                return Ok(RowOutcome::skipped(
                    id,
                    OutcomeStatus::Blocked,
                    Some("another raise owns this dwarf".into()),
                    None,
                ));
            };
            let mut spawn = crate::spawn::build_plan(&super::plan::request(&item)?)
                .map_err(|e| anyhow::anyhow!(e.0))?;
            let mut s = Store::new(&sources.data_dir).lock()?;
            let f = s
                .state
                .fallen
                .get_mut(&id)
                .context("fallen row disappeared")?;
            ensure!(*f == item.fallen, "fallen row changed; dry-run again");
            f.status = Status::Attempted;
            f.attempts += 1;
            f.error = None;
            let attempt = f.attempts;
            s.save()?;
            drop(s);
            let guard = Guard {
                dir: sources.data_dir.clone(),
                item: item.clone(),
                attempt,
                deadline: deadline - RESERVE,
            };
            spawn
                .steps
                .insert(0, Step::CheckRecoveryFree(Box::new(guard.clone())));
            let created = spawn
                .steps
                .iter()
                .position(|s| matches!(s, Step::CreateTerminal { .. }))
                .context("raise has no terminal creation step")?;
            spawn.steps.insert(
                created + 1,
                Step::RecordRecovery {
                    guard: Box::new(guard.clone()),
                    complete: false,
                },
            );
            spawn.steps.push(Step::RecordRecovery {
                guard: Box::new(guard.clone()),
                complete: true,
            });
            progress(Progress {
                id: id.clone(),
                phase: Phase::Launching,
            });
            let result = launcher(
                Launch { plan: spawn, guard },
                deadline.saturating_duration_since(Instant::now()),
            );
            let mut s = Store::new(&sources.data_dir).lock()?;
            let f = s
                .state
                .fallen
                .get_mut(&id)
                .context("fallen row disappeared")?;
            if let Err(e) = &result {
                f.error = Some(e.message.clone());
            }
            let row = RowOutcome {
                id: id.clone(),
                status: match f.status {
                    Status::Raised => OutcomeStatus::Raised,
                    Status::Attempted => OutcomeStatus::Attempted,
                    _ => OutcomeStatus::NotStarted,
                },
                raised_as: f.raised_as.clone(),
                error: f.error.clone(),
                result: result.ok(),
                step: None,
                reason: None,
            };
            let phase = match f.status {
                Status::Raised => Phase::Raised,
                Status::Pending => Phase::NotStarted,
                _ => Phase::Failed,
            };
            s.save()?;
            progress(Progress { id, phase });
            Ok(row)
        })();
        match outcome {
            Ok(row) => results.push(row),
            Err(error) => {
                let saved = Store::new(&sources.data_dir)
                    .lock()
                    .ok()
                    .and_then(|s| s.state.fallen.get(&item.fallen.id).cloned());
                let mut row = RowOutcome::skipped(
                    item.fallen.id.clone(),
                    match saved.as_ref().map(|f| f.status) {
                        Some(Status::Raised) => OutcomeStatus::Raised,
                        Some(Status::Attempted) => OutcomeStatus::Attempted,
                        _ => OutcomeStatus::NotStarted,
                    },
                    None,
                    None,
                );
                row.raised_as = saved.and_then(|f| f.raised_as);
                row.error = Some(format!("{error:#}"));
                progress(Progress {
                    id: row.id.clone(),
                    phase: Phase::Failed,
                });
                results.push(row);
            }
        }
    }
    Ok(RaiseReply::Completed {
        dry_run: false,
        results,
    })
}

pub fn run_cli(args: &[String]) -> Option<Result<()>> {
    if args.first().map(String::as_str) != Some("fallen") {
        return None;
    }
    Some((|| {
        let mut method = "fallen_dwarves";
        let mut params = json!({});
        let mut i = 1;
        if let Some(s) = args.get(i)
            && matches!(s.as_str(), "raise" | "dismiss")
        {
            method = if s == "raise" {
                "raise_fallen"
            } else {
                "dismiss_fallen"
            };
            i += 1;
        }
        while let Some(arg) = args.get(i) {
            match arg.as_str() {
                "--json" => {}
                "--include-settled" => params["include_settled"] = json!(true),
                "--dry-run" => params["dry_run"] = json!(true),
                "--execute" => params["dry_run"] = json!(false),
                "--all" => params["all"] = json!(true),
                "--retry" => params["retry"] = json!(true),
                "--ids" | "--id" => {
                    i += 1;
                    let v = args.get(i).context("missing ids")?;
                    params["ids"] = json!(v.split(',').collect::<Vec<_>>());
                }
                "--plan-digest" => {
                    i += 1;
                    params["plan_digest"] = json!(args.get(i).context("missing digest")?);
                }
                _ => anyhow::bail!("unknown fallen argument {arg}"),
            }
            i += 1;
        }
        let value = if method == "raise_fallen" && params["dry_run"] == false {
            {
                use crate::mcp::backend::Control;
                crate::mcp::backend::SocketControl::new(crate::control::socket_path())
                    .call(method, params)
                    .map_err(|e| anyhow::anyhow!("{e:?}"))?
            }
        } else {
            run(method, &params, None)?
        };
        println!("{}", serde_json::to_string_pretty(&value)?);
        Ok(())
    })())
}

fn read_args<T: serde::de::DeserializeOwned + Default>(params: &Value) -> Result<T> {
    Ok(if params.is_null() {
        T::default()
    } else {
        serde_json::from_value(params.clone())?
    })
}
#[cfg(test)]
mod argument_tests {
    #[test]
    fn omitted_read_arguments_use_defaults() {
        let args: std::collections::BTreeMap<String, bool> =
            super::read_args(&serde_json::Value::Null).unwrap();
        assert!(args.is_empty());
    }
}
