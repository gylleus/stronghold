//! Inspector commands run on the app thread alongside ordinary queue and ask edits.

use serde_json::Value;

use super::{StrongholdApp, now_ms};
use crate::{
    agent_reports::Store,
    control::{ControlError, ErrorCode},
    inspector::{Agent, Corrections, FixRequest, corrections::Stores},
};

fn failed(error: impl std::fmt::Display) -> ControlError {
    ControlError::new(ErrorCode::Failed, error.to_string())
}

pub(super) fn restored_asks() -> crate::ask::Asks {
    let mut asks = crate::ask::Asks::new();
    let path = Corrections::default_path();
    if path.exists() {
        match Corrections::open(&path) {
            Ok(journal) => journal.restore_ask_suppressions(&mut asks),
            Err(error) => log::warn!("restoring Inspector asks: {error}"),
        }
    }
    asks
}

impl StrongholdApp {
    pub(super) fn control_inspector_fix(
        &mut self,
        request: FixRequest,
    ) -> Result<Value, ControlError> {
        let node = self.control_node(&request.agent)?.clone();
        Agent::from_node(&node)
            .map_err(|e| ControlError::new(ErrorCode::Refused, e.to_string()))?;
        let inferred_ask = self
            .claude_data
            .as_ref()
            .and_then(|data| data.turn(node.terminal_handle.as_deref()?))
            .and_then(|turn| turn.question.as_ref())
            .map(|q| crate::ask::PendingAsk {
                question: q.text.clone(),
                at_ms: q.at_ms,
            });
        let now = now_ms();
        let correction = {
            let mut journal = Corrections::open(&Corrections::default_path()).map_err(failed)?;
            let mut reports =
                Store::open(&crate::claude::hook::data_dir().join(crate::agent_reports::FILE))
                    .map_err(failed)?;
            let mut stores = Stores {
                review: &mut self.review.queue,
                review_path: self.review.path.as_deref(),
                reports: &mut reports,
                asks: &mut self.asks,
                inferred_ask,
            };
            journal
                .apply(&node, request, &mut stores, now)
                .map_err(failed)?
        };
        if correction.applied {
            self.overlays_changed = true;
        }
        serde_json::to_value(correction).map_err(failed)
    }

    pub(super) fn control_inspector_undo(&mut self, id: &str) -> Result<Value, ControlError> {
        let correction = {
            let mut journal = Corrections::open(&Corrections::default_path()).map_err(failed)?;
            let correction = journal
                .get(id)
                .ok_or_else(|| ControlError::not_found("correction not found"))?;
            match self.control_node(&correction.agent.terminal_handle) {
                Ok(node) => {
                    Agent::from_node(node)
                        .map_err(|e| ControlError::new(ErrorCode::Refused, e.to_string()))?;
                }
                Err(error) if error.code == ErrorCode::NotFound => {}
                Err(error) => return Err(error),
            }
            let inferred_ask = self
                .claude_data
                .as_ref()
                .and_then(|data| data.turn(&correction.agent.terminal_handle))
                .and_then(|turn| turn.question.as_ref())
                .map(|q| crate::ask::PendingAsk {
                    question: q.text.clone(),
                    at_ms: q.at_ms,
                });
            let mut reports =
                Store::open(&crate::claude::hook::data_dir().join(crate::agent_reports::FILE))
                    .map_err(failed)?;
            journal
                .undo(
                    id,
                    &mut Stores {
                        review: &mut self.review.queue,
                        review_path: self.review.path.as_deref(),
                        reports: &mut reports,
                        asks: &mut self.asks,
                        inferred_ask,
                    },
                    now_ms(),
                )
                .map_err(failed)?
        };
        self.overlays_changed = true;
        serde_json::to_value(correction).map_err(failed)
    }
}
