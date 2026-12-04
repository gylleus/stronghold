use super::*;
use crate::envoy::drafts::TaskProposer;

impl AppEnvoy {
    pub(super) fn propose_task(&mut self, args: &Value, who: Requester) -> Result<Value, String> {
        let mut draft = Draft::proposal(
            required(args, "summary")?.into(),
            Some(required(args, "repo")?.into()),
            required(args, "why")?.into(),
            String::new(),
            now_ms(),
        );
        draft.slack_link = None;
        draft.manual_approval = true;
        draft.proposer = Some(TaskProposer {
            requester: who,
            url: optional(args, "url")?.map(str::to_owned),
        });
        Ok(json!({"draft": self.queue()?.create(draft)?}))
    }
}

impl StrongholdApp {
    pub(super) fn forward_task_outcomes(&mut self) {
        if self.envoy_core.settings.dry_run || self.envoy_core.dispatch_blocked {
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let outcomes = self
            .envoy_core
            .drafts
            .as_ref()
            .map(|q| q.task_outcomes().to_vec())
            .unwrap_or_default();
        for outcome in outcomes {
            let Some(target) =
                gateway::reply_target(snapshot, self.data.as_ref(), &outcome.requester)
            else {
                continue;
            };
            if !self.envoy_target_ready(&target)
                || self.envoy_core.gateway_actions.values().any(|a| match a {
                    GatewayAction::TaskOutcome { draft, target: t } => {
                        *draft == outcome.draft_id || *t == target
                    }
                    GatewayAction::Reply { target: t, .. } => *t == target,
                    _ => false,
                })
            {
                continue;
            }
            let id = self.actions.submit(Action::Send {
                handle: target.clone(),
                input: TerminalInput::line(gateway::safe_line(&outcome.text)),
            });
            self.envoy_core.gateway_actions.insert(
                id,
                GatewayAction::TaskOutcome {
                    draft: outcome.draft_id,
                    target,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests;
