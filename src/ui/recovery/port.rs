//! Recovery calls made off the UI thread.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::control::ControlError;
pub use crate::recovery::api::{
    DismissReply, FallenReply, OutcomeStatus, Phase, Progress, RaiseReply, Refusal, RowOutcome,
};
pub use crate::recovery::plan::{Item, Plan, Step};
pub use crate::recovery::{Fallen, Restart, Row, Status};
use crate::recovery::{api, plan::Args};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub ids: Vec<String>,
    pub retry: bool,
}

pub trait RecoveryPort: Send + Sync {
    fn persisted(&self) -> Result<Vec<Fallen>, ControlError>;
    fn fallen(&self) -> Result<FallenReply, ControlError>;
    fn plan(&self, selection: &Selection) -> Result<Plan, ControlError>;
    fn raise(
        &self,
        selection: &Selection,
        digest: &str,
        progress: &dyn Fn(Progress),
    ) -> Result<RaiseReply, ControlError>;
    fn dismiss(&self, ids: &[String]) -> Result<DismissReply, ControlError>;
}

/// Each row goes through the app's spawn queue and keeps the backend's remaining budget.
pub type RecoverySpawn =
    Arc<dyn Fn(api::Launch, Duration) -> Result<serde_json::Value, ControlError> + Send + Sync>;

pub struct LiveRecovery {
    spawn: RecoverySpawn,
}

impl LiveRecovery {
    pub fn new(spawn: RecoverySpawn) -> Self {
        Self { spawn }
    }
}

impl RecoveryPort for LiveRecovery {
    fn persisted(&self) -> Result<Vec<Fallen>, ControlError> {
        api::persisted().map_err(control_error)
    }

    fn fallen(&self) -> Result<FallenReply, ControlError> {
        api::fallen().map_err(control_error)
    }

    fn plan(&self, selection: &Selection) -> Result<Plan, ControlError> {
        api::plan(&selection.ids, selection.retry).map_err(control_error)
    }

    fn raise(
        &self,
        selection: &Selection,
        digest: &str,
        progress: &dyn Fn(Progress),
    ) -> Result<RaiseReply, ControlError> {
        raise_with(selection, digest, &*self.spawn, progress, api::raise)
    }

    fn dismiss(&self, ids: &[String]) -> Result<DismissReply, ControlError> {
        api::dismiss(ids).map_err(control_error)
    }
}

fn raise_with(
    selection: &Selection,
    digest: &str,
    spawn: &api::Launcher<'_>,
    progress: &dyn Fn(Progress),
    raise: impl FnOnce(
        &Args,
        Instant,
        &api::Launcher<'_>,
        &dyn Fn(Progress),
    ) -> anyhow::Result<RaiseReply>,
) -> Result<RaiseReply, ControlError> {
    // The window owns the whole confirmed batch; the MCP client's short cap does not apply.
    let deadline = Instant::now() + Duration::from_secs(30 * 60);
    let args = Args {
        ids: selection.ids.clone(),
        all: false,
        dry_run: false,
        retry: selection.retry,
        plan_digest: Some(digest.to_owned()),
    };
    raise(&args, deadline, spawn, progress).map_err(control_error)
}

fn control_error(error: anyhow::Error) -> ControlError {
    ControlError::failed(format!("{error:#}"))
}

#[cfg(test)]
mod tests {
    use super::super::fixture;
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn live_raise_forwards_confirmation_long_deadline_launcher_and_progress() {
        let selection = Selection {
            ids: vec![fixture::WORKER.into()],
            retry: true,
        };
        let launch = fixture::launch();
        let seen = RefCell::new(Vec::new());
        let began = Instant::now();
        let reply = raise_with(
            &selection,
            "reviewed-digest",
            &|received, budget| {
                assert_eq!(received, launch);
                assert_eq!(budget, Duration::from_secs(275));
                Ok(serde_json::json!({"handle": "term-raised"}))
            },
            &|p| seen.borrow_mut().push(p.phase),
            |args, deadline, spawn, progress| {
                args.validate()?;
                assert_eq!(args.ids, selection.ids);
                assert!(args.retry);
                assert!(!args.all && !args.dry_run);
                assert_eq!(args.plan_digest.as_deref(), Some("reviewed-digest"));
                assert!(deadline >= began + Duration::from_secs(1800));
                assert!(deadline <= Instant::now() + Duration::from_secs(1800));
                assert_eq!(
                    spawn(launch.clone(), Duration::from_secs(275))?["handle"],
                    "term-raised"
                );
                progress(Progress {
                    id: fixture::WORKER.into(),
                    phase: Phase::Raised,
                });
                Ok(RaiseReply::Completed {
                    dry_run: false,
                    results: Vec::new(),
                })
            },
        )
        .unwrap();
        assert!(matches!(
            reply,
            RaiseReply::Completed { dry_run: false, .. }
        ));
        assert_eq!(*seen.borrow(), [Phase::Raised]);
    }
}
