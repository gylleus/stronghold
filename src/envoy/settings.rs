//! The `envoy` section of `settings.json`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvoySettings {
    /// Claude is supported; Codex starts are refused until its MCP tools can be restricted.
    pub agent: String,
    /// `--model` for the Envoy session: an alias or a full id.
    pub model: Option<String>,
    /// Read and draft only: approving records a would-be send and relays are logged, not
    /// delivered. On until the user turns it off.
    pub dry_run: bool,
    /// Channels whose whole feed the Envoy listens to through the bridge.
    pub channels: Vec<String>,
    /// Whose mentions and DMs count as pings to the user. Slack's `auth.test` replaces it at
    /// start; mention and DM polls wait while both are empty. Saved as `karl_user_id` before
    /// the user's name became a setting.
    #[serde(alias = "karl_user_id")]
    pub user_id: String,
    /// GitHub owner of the repos Slack names as `repo#N`; empty turns PR lookups off.
    pub github_owner: String,
    /// How often mentions and DMs are polled with Slack search (the bridge can't see them).
    #[serde(deserialize_with = "poll_secs")]
    pub poll_secs: u64,
    pub policies: Vec<Policy>,
    /// Verbatim dwarf asks in the designated agent channel use a short veto window.
    pub auto_agent_facts: bool,
    pub auto_reply_facts: bool,
    /// A batch typed after this much quiet since the last one starts a fresh context; `0`
    /// resets before every batch. Bursts share one context.
    pub fresh_after_secs: u64,
    /// Reset at the next idle point once this many events went into the context; `0` is off.
    pub reset_after_events: u64,
    /// Reset at the next idle point once the session's context (the last turn's input and
    /// cached tokens) passes this; `0` is off.
    pub reset_after_tokens: u64,
    /// Read-only helpers the Envoy may start for factual questions; off also stops running ones.
    pub fact_finders: bool,
    pub fact_model: String,
    pub fact_effort: String,
    pub fact_timeout_secs: u64,
    pub fact_max_turns: u32,
    /// Per-run `--max-budget-usd` in cents; `0` is off.
    pub fact_budget_cents: u32,
    /// Conversation ids whose events are the user's area even when nobody tags them.
    pub owned_channels: Vec<String>,
    /// An open ask expires after this many days without activity; `0` is off.
    pub ask_idle_days: u32,
    /// Once a day the app asks the Envoy to recheck its open asks.
    pub ask_recheck: bool,
    /// Local hour of the daily recheck; values past 23 mean 23.
    pub ask_recheck_hour: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub destination: String,
    pub mode: ApprovalMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalMode {
    #[default]
    Approve,
    Auto {
        veto_secs: u64,
    },
}

impl EnvoySettings {
    pub fn validate_policies(&self) -> Result<(), String> {
        for channel in &self.owned_channels {
            super::slack::validate_conversation(channel)?;
        }
        let mut seen = std::collections::HashSet::new();
        for policy in &self.policies {
            if !seen.insert(&policy.destination) {
                return Err("Duplicate policy destination".into());
            }
            if policy.destination != "*" && policy.destination != "dm" {
                super::slack::validate_conversation(&policy.destination)?;
            }
            if matches!(policy.mode, ApprovalMode::Auto { veto_secs } if veto_secs > 86400) {
                return Err("Veto window must be at most 86400 seconds".into());
            }
        }
        Ok(())
    }
    pub fn draft_approval(&self, draft: &super::drafts::Draft) -> ApprovalMode {
        if !draft.allows_auto() {
            return ApprovalMode::Approve;
        }
        let Some(conversation) = draft.destination() else {
            return ApprovalMode::Approve;
        };
        if draft.kind == super::drafts::DraftKind::Reply {
            if !self.auto_reply_facts {
                return ApprovalMode::Approve;
            }
            return match self.selected_policy(conversation) {
                Some(ApprovalMode::Approve) => ApprovalMode::Approve,
                Some(ApprovalMode::Auto { veto_secs }) => ApprovalMode::Auto {
                    veto_secs: (*veto_secs).max(15),
                },
                None => ApprovalMode::Auto { veto_secs: 15 },
            };
        }
        // Explicit destination policies retain precedence, including a manual override.
        if self.auto_agent_facts
            && draft.request.as_ref().is_some_and(|r| r.agent)
            && conversation == AGENT_COMMS
            && !self.policies.iter().any(|p| p.destination == conversation)
        {
            return ApprovalMode::Auto { veto_secs: 15 };
        }
        self.approval(conversation)
    }

    pub fn approval(&self, conversation: &str) -> ApprovalMode {
        self.selected_policy(conversation)
            .cloned()
            .unwrap_or_default()
    }
    fn selected_policy(&self, conversation: &str) -> Option<&ApprovalMode> {
        for selector in [
            conversation,
            if conversation.starts_with('D') {
                "dm"
            } else {
                ""
            },
            "*",
        ] {
            if let Some(policy) = self.policies.iter().find(|p| p.destination == selector) {
                return Some(&policy.mode);
            }
        }
        None
    }
}

pub const AGENT_COMMS: &str = "C0BHZLG3X63";

pub const MIN_POLL_SECS: u64 = 30;

fn poll_secs<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    Ok(u64::deserialize(deserializer)?.max(MIN_POLL_SECS))
}

impl Default for EnvoySettings {
    fn default() -> Self {
        Self {
            agent: "claude".into(),
            model: Some("sonnet".into()),
            dry_run: true,
            channels: Vec::new(),
            user_id: String::new(),
            github_owner: String::new(),
            poll_secs: 120,
            policies: Vec::new(),
            auto_agent_facts: true,
            auto_reply_facts: false,
            fresh_after_secs: 300,
            reset_after_events: 40,
            reset_after_tokens: 80_000,
            fact_finders: true,
            fact_model: "sonnet".into(),
            fact_effort: "low".into(),
            fact_timeout_secs: 480,
            fact_max_turns: 50,
            fact_budget_cents: 200,
            owned_channels: Vec::new(),
            ask_idle_days: 3,
            ask_recheck: true,
            ask_recheck_hour: 7,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_member_id_key_still_loads() {
        let s: EnvoySettings = serde_json::from_str(r#"{"karl_user_id":"U1"}"#).unwrap();
        assert_eq!(s.user_id, "U1");
        assert!(
            serde_json::to_string(&s)
                .unwrap()
                .contains(r#""user_id":"U1""#)
        );
    }

    #[test]
    fn missing_fields_take_safe_defaults() {
        let s: EnvoySettings = serde_json::from_str(r#"{"model":"opus"}"#).unwrap();
        assert_eq!(s.model.as_deref(), Some("opus"));
        assert!(s.dry_run);
        assert!(s.auto_agent_facts);
        assert!(!s.auto_reply_facts);
        let disabled: EnvoySettings =
            serde_json::from_str(r#"{"auto_agent_facts":false}"#).unwrap();
        assert!(!disabled.auto_agent_facts);
        assert_eq!(
            disabled,
            serde_json::from_value(serde_json::to_value(&disabled).unwrap()).unwrap()
        );
        assert!(s.channels.is_empty());
        assert!(s.user_id.is_empty());
        assert!(s.github_owner.is_empty());
        assert_eq!(s.fresh_after_secs, 300);
        assert_eq!(s.reset_after_events, 40);
        assert_eq!(s.reset_after_tokens, 80_000);
        assert!(s.fact_finders && s.owned_channels.is_empty());
        assert_eq!(s.ask_idle_days, 3);
        assert!(s.ask_recheck);
        assert_eq!(s.ask_recheck_hour, 7);
        assert_eq!(
            (s.fact_model.as_str(), s.fact_effort.as_str()),
            ("sonnet", "low")
        );
        assert_eq!(
            (s.fact_timeout_secs, s.fact_max_turns, s.fact_budget_cents),
            (480, 50, 200)
        );
        let s: EnvoySettings = serde_json::from_str(
            r#"{"fresh_after_secs":0,"reset_after_events":0,"reset_after_tokens":0}"#,
        )
        .unwrap();
        assert_eq!(
            (
                s.fresh_after_secs,
                s.reset_after_events,
                s.reset_after_tokens
            ),
            (0, 0, 0),
            "zero is a valid setting: every batch, or a guard off"
        );
    }

    #[test]
    fn loaded_poll_interval_has_a_thirty_second_floor() {
        for (input, expected) in [(0, 30), (1, 30), (29, 30), (30, 30), (120, 120)] {
            let settings: EnvoySettings =
                serde_json::from_value(serde_json::json!({"poll_secs":input})).unwrap();
            assert_eq!(settings.poll_secs, expected);
        }
    }
}
