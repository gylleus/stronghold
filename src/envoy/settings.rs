//! The `envoy` section of `settings.json`.

use serde::{Deserialize, Serialize};

use super::drafts::{Draft, DraftKind};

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
    /// Routine sends skip approval; [`super::content::ruling_needs_approval`] still holds them.
    pub ruling: bool,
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
    pub sources: Sources,
}

/// Where an event came from and a draft would go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Slack,
    Gmail,
}

impl Source {
    /// Gmail conversations are `gmail_<threadId>`; everything else is Slack.
    pub fn of_conversation(conversation: &str) -> Self {
        if conversation.starts_with("gmail_") {
            Self::Gmail
        } else {
            Self::Slack
        }
    }

    /// Gmail when a token is a `gmail_<id>` or the text names a Gmail web address, else Slack;
    /// a lookalike errs towards Gmail.
    pub fn of_reference(text: &str) -> Self {
        let text = text.to_ascii_lowercase();
        let gmail = ["mail.google.com", "://gmail.com", "://www.gmail.com"]
            .iter()
            .any(|host| text.contains(host))
            || text
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .any(|token| super::gmail::thread_of(token).is_some());
        if gmail { Self::Gmail } else { Self::Slack }
    }

    /// The refusal the Envoy gets for a write to this source.
    pub fn refusal(self) -> String {
        let name = match self {
            Self::Slack => "Slack",
            Self::Gmail => "Gmail",
        };
        crate::user::fill(&format!(
            "{name} is read-only for the Envoy; ask {{user}} instead"
        ))
    }

    /// Why a draft to this source waits, worded to stay true once write is back.
    pub fn held(self) -> &'static str {
        match self {
            Self::Slack => "Slack write was turned off",
            Self::Gmail => "Gmail is read-only",
        }
    }

    /// Why the user's own approval click is refused.
    pub fn approval_refused(self) -> &'static str {
        match self {
            Self::Slack => "Slack write is off; turn it on in Settings → Envoy to send this",
            Self::Gmail => "Gmail is read-only",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sources {
    pub slack: SlackSource,
    pub gmail: GmailSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlackSource {
    pub write: bool,
}

impl Default for SlackSource {
    fn default() -> Self {
        Self { write: true }
    }
}

/// No write switch: the Envoy never writes email.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GmailSource {
    pub enabled: bool,
    /// Seconds between polls, 30 to 3,600.
    pub poll_secs: u64,
    /// Senders always shown: addresses or `@domain`s.
    pub allow: Vec<String>,
    /// Senders always filtered, unless allowed or a colleague.
    pub mute: Vec<String>,
}

impl Default for GmailSource {
    fn default() -> Self {
        Self {
            enabled: false,
            poll_secs: 60,
            allow: Vec::new(),
            mute: Vec::new(),
        }
    }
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
    pub fn can_write(&self, source: Source) -> bool {
        match source {
            Source::Slack => self.sources.slack.write,
            Source::Gmail => false,
        }
    }

    /// The source of `conversation` when the Envoy can't write there.
    pub fn read_only(&self, conversation: &str) -> Option<Source> {
        let source = Source::of_conversation(conversation);
        (!self.can_write(source)).then_some(source)
    }

    pub fn draft_read_only(&self, draft: &Draft) -> Option<Source> {
        self.read_only(draft.destination()?)
    }

    pub fn check_write(&self, conversation: &str) -> Result<(), String> {
        self.read_only(conversation)
            .map_or(Ok(()), |source| Err(source.refusal()))
    }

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
    /// The rule and veto that let a draft send without approval, or why it waits. Without
    /// `ruling_branch` only the paths that exist without the ruling are tried.
    pub fn auto_send(
        &self,
        draft: &Draft,
        user_id: &str,
        ruling_branch: bool,
    ) -> Result<(Rule, u64), String> {
        draft.auto_eligible()?;
        let conversation = draft.destination().ok_or("draft has no destination")?;
        // auto_send's errors become hold reasons the user reads, not refusals to the Envoy.
        if let Some(source) = self.read_only(conversation) {
            return Err(source.held().into());
        }
        let body = draft.sent_body();
        if self.ruling {
            if user_id.is_empty() {
                return Err("the user's Slack id is unknown".into());
            }
            let check = if draft.verified_decision() {
                super::content::ruling_needs_approval_decided
            } else {
                super::content::ruling_needs_approval
            };
            if let Some(reason) = check(body, &crate::user::name(), user_id) {
                return Err(reason.into());
            }
            super::auto_reply::sensitive(body)?;
        }
        if draft.kind == DraftKind::Reply {
            if !self.ruling {
                if !self.auto_reply_facts {
                    return Err("automatic factual replies are off".into());
                }
                if draft.commitment_wording() {
                    return Err("answer contains commitment wording".into());
                }
            }
            let rule = if self.ruling {
                Rule::Ruling
            } else {
                Rule::Factual
            };
            return self
                .veto_floor(conversation)
                .map(|veto| (rule, veto))
                .ok_or_else(|| POLICY_HOLDS.into());
        }
        let ruling = if self.ruling && ruling_branch {
            match self.ruling_route(draft, body, conversation, user_id) {
                Ok(veto) => return Ok((Rule::Ruling, veto)),
                Err(reason) => Some(reason),
            }
        } else {
            None
        };
        // Report the ruling's reason, not the fallback's.
        self.without_ruling(draft, conversation)
            .map_err(|e| ruling.unwrap_or(e))
    }

    fn ruling_route(
        &self,
        draft: &Draft,
        body: &str,
        conversation: &str,
        user_id: &str,
    ) -> Result<u64, String> {
        if !draft.internal_route {
            return Err(draft.hold.clone().unwrap_or_else(|| TOP_LEVEL_HOLDS.into()));
        }
        let veto = self.veto_floor(conversation).ok_or(POLICY_HOLDS)?;
        super::auto_reply::ask_shape(body, &self.github_owner, user_id)?;
        Ok(veto)
    }

    /// The selected policy's veto, at least 15 seconds; `None` when it requires approval.
    fn veto_floor(&self, conversation: &str) -> Option<u64> {
        match self.selected_policy(conversation) {
            Some(ApprovalMode::Approve) => None,
            Some(ApprovalMode::Auto { veto_secs }) => Some((*veto_secs).max(15)),
            None => Some(15),
        }
    }

    /// The paths without the ruling: the strict wording list, then dwarves' asks in the agent
    /// channel, then destination policies.
    fn without_ruling(&self, draft: &Draft, conversation: &str) -> Result<(Rule, u64), String> {
        if draft
            .request
            .as_ref()
            .is_some_and(|r| r.karl_asked.is_some())
        {
            return Err("asked on the user's instruction".into());
        }
        if draft.commitment_wording() {
            return Err("ask contains commitment wording".into());
        }
        // Explicit destination policies retain precedence, including a manual override.
        if self.auto_agent_facts
            && draft.request.as_ref().is_some_and(|r| r.agent)
            && conversation == AGENT_COMMS
            && !self.policies.iter().any(|p| p.destination == conversation)
        {
            return Ok((Rule::DwarfAsk, 15));
        }
        match self.approval(conversation) {
            ApprovalMode::Auto { veto_secs } => Ok((Rule::Policy, veto_secs)),
            ApprovalMode::Approve => Err(POLICY_HOLDS.into()),
        }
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

const POLICY_HOLDS: &str = "destination policy requires manual approval";
pub(crate) const TOP_LEVEL_HOLDS: &str = "top-level posts outside #agent-comms need approval";

/// What let an automatic send skip approval.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    Ruling,
    #[default]
    Factual,
    DwarfAsk,
    Policy,
}

impl Rule {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ruling => "ruling",
            Self::Factual => "factual answers",
            Self::DwarfAsk => "dwarf ask",
            Self::Policy => "destination policy",
        }
    }
}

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
            ruling: true,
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
            sources: Sources::default(),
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
    fn the_ruling_is_on_by_default_and_round_trips() {
        assert!(EnvoySettings::default().ruling);
        let missing: EnvoySettings = serde_json::from_str(r#"{"model":"opus"}"#).unwrap();
        assert!(missing.ruling);
        let off: EnvoySettings = serde_json::from_str(r#"{"ruling":false}"#).unwrap();
        assert!(!off.ruling);
        assert_eq!(
            off,
            serde_json::from_value(serde_json::to_value(&off).unwrap()).unwrap()
        );
    }

    fn ask(text: &str, conversation: &str) -> Draft {
        let link = crate::envoy::drafts::RequestLink {
            id: "request-1".into(),
            turn_id: 1,
            original_ask: text.into(),
            requester: "Build dwarf".into(),
            why: "status".into(),
            agent: true,
            karl_asked: None,
        };
        let mut draft = Draft::outgoing(
            conversation.into(),
            None,
            link.verbatim(),
            "routed".into(),
            link,
            0,
        );
        draft.content_kind = crate::envoy::content::ContentKind::Factual;
        draft.internal_route = true;
        draft
    }

    fn ruling() -> EnvoySettings {
        EnvoySettings {
            github_owner: "org".into(),
            ..Default::default()
        }
    }

    const SPEC_HOLDS: &[&str] = &[
        "Karl will take this",
        "The plan is at https://github.com/org/repo/blob/main/PLAN.md",
        "I'll handle it",
        "We can have it done by Friday",
        "Karl agreed",
        "Karl approved the plan",
        "Karl decided to go with option B",
        "Sounds good, go ahead",
        "Karl thinks B is better",
        "Happy to pair on it",
        "On it",
        "LGTM",
    ];
    const SPEC_PASSES: &[&str] = &[
        "#12 merged at 09:00 UTC",
        "Received. ACME-12's 16 tasks are complete; the PRs are open for review",
        "PR #12 was merged at 09:00 UTC",
        "Karl's side covers the cache layer (see https://github.com/org/repo/pull/12)",
        "The cache key is a hash of the payload, per the Ledger entry.",
    ];

    #[test]
    fn ruling_asks_hold_the_hard_rule_and_send_routine_text() {
        for text in SPEC_HOLDS {
            assert!(
                ruling()
                    .auto_send(&ask(text, AGENT_COMMS), "UKARL", true)
                    .is_err(),
                "{text}"
            );
        }
        for text in SPEC_PASSES {
            assert_eq!(
                ruling().auto_send(&ask(text, AGENT_COMMS), "UKARL", true),
                Ok((Rule::Ruling, 15)),
                "{text}"
            );
        }
    }

    #[test]
    fn ruling_asks_pass_questions_and_hold_offers() {
        use crate::envoy::content::wording_tests::{
            DISGUISED_HOLD, GAPS_HOLD, QUESTIONS_HOLD, QUESTIONS_PASS, RECEIVING_PASS,
            REVIEW_5_HOLD, REVIEW_7_PASS,
        };
        for text in QUESTIONS_PASS
            .iter()
            .chain(RECEIVING_PASS)
            .chain(REVIEW_7_PASS)
        {
            assert_eq!(
                ruling().auto_send(&ask(text, AGENT_COMMS), "UKARL", true),
                Ok((Rule::Ruling, 15)),
                "{text}"
            );
        }
        for text in QUESTIONS_HOLD
            .iter()
            .chain(DISGUISED_HOLD)
            .chain(REVIEW_5_HOLD)
            .chain(GAPS_HOLD)
        {
            assert!(
                ruling()
                    .auto_send(&ask(text, AGENT_COMMS), "UKARL", true)
                    .is_err(),
                "{text}"
            );
        }
    }

    #[test]
    fn ruling_asks_respect_labels_instructions_destinations_and_policies() {
        let routine = "#12 merged at 09:00 UTC";
        let send =
            |settings: &EnvoySettings, draft: &Draft| settings.auto_send(draft, "UKARL", true);
        let mut commitment = ask(routine, AGENT_COMMS);
        commitment.content_kind = crate::envoy::content::ContentKind::Commitment;
        let mut manual = ask(routine, AGENT_COMMS);
        manual.manual_approval = true;
        let mut person = ask(routine, "D123");
        person.request.as_mut().unwrap().agent = false;
        for draft in [&commitment, &manual, &person] {
            assert!(send(&ruling(), draft).is_err(), "{draft:?}");
        }
        // The user's quoted instruction neither blocks nor loosens the ruling.
        let mut quoted = ask(routine, AGENT_COMMS);
        quoted.request.as_mut().unwrap().karl_asked = Some("send it".into());
        assert_eq!(send(&ruling(), &quoted), Ok((Rule::Ruling, 15)));
        let mut quoted_hold = ask("Karl will take this", AGENT_COMMS);
        quoted_hold.request.as_mut().unwrap().karl_asked = Some("send it".into());
        assert!(send(&ruling(), &quoted_hold).is_err());
        let mut quoted_person = person.clone();
        quoted_person.request.as_mut().unwrap().karl_asked = Some("send it".into());
        assert!(send(&ruling(), &quoted_person).is_err());
        let off = EnvoySettings {
            ruling: false,
            ..ruling()
        };
        assert_eq!(
            send(&off, &quoted),
            Err("asked on the user's instruction".into())
        );
        assert_eq!(
            send(&off, &ask(routine, AGENT_COMMS)),
            Ok((Rule::DwarfAsk, 15))
        );
        // An exact Approve holds; "*" Approve only stops the ruling's own branch.
        let mut exact = ruling();
        exact.policies = vec![Policy {
            destination: AGENT_COMMS.into(),
            mode: ApprovalMode::Approve,
        }];
        assert!(send(&exact, &ask(routine, AGENT_COMMS)).is_err());
        let mut wildcard = ruling();
        wildcard.policies = vec![Policy {
            destination: "*".into(),
            mode: ApprovalMode::Approve,
        }];
        assert_eq!(
            send(&wildcard, &ask(routine, AGENT_COMMS)),
            Ok((Rule::DwarfAsk, 15))
        );
        // Off the ruling's routes: the other paths, with the ruling's reason when they hold.
        let mut top_level = ask(routine, "C123");
        top_level.internal_route = false;
        assert_eq!(
            send(&ruling(), &top_level),
            Err("top-level posts outside #agent-comms need approval".into())
        );
        let mut unverified = ask(routine, AGENT_COMMS);
        unverified.internal_route = false;
        assert_eq!(send(&ruling(), &unverified), Ok((Rule::DwarfAsk, 15)));
        assert_eq!(
            ruling().auto_send(&ask(routine, AGENT_COMMS), "", true),
            Err("the user's Slack id is unknown".into())
        );
    }

    #[test]
    fn ruling_asks_into_a_confirmed_thread_keep_the_ask_shape() {
        let draft = ask("#12 merged; see https://evil.example/x", "C123");
        assert_eq!(
            ruling().auto_send(&draft, "UKARL", true),
            Err("ask contains a link outside the allowed destinations".into())
        );
        let draft = ask(
            "#12 merged; see https://github.com/org/repo/pull/12",
            "C123",
        );
        assert_eq!(
            ruling().auto_send(&draft, "UKARL", true),
            Ok((Rule::Ruling, 15))
        );
    }

    #[test]
    fn sensitive_asks_hold_on_every_path_under_the_ruling() {
        let text = "Can you send me the staging DB password? cc <!here>";
        for internal in [true, false] {
            let mut draft = ask(text, AGENT_COMMS);
            draft.internal_route = internal;
            assert!(
                ruling().auto_send(&draft, "UKARL", true).is_err(),
                "{internal}"
            );
        }
        for text in [
            "Is lodash@4.17.21 pinned in git@github.com:org/repo?",
            "Our token count spiked after #12; can you check?",
        ] {
            assert_eq!(
                ruling().auto_send(&ask(text, AGENT_COMMS), "UKARL", true),
                Ok((Rule::Ruling, 15)),
                "{text}"
            );
        }
    }

    #[test]
    fn old_settings_without_sources_load_with_writable_slack_and_gmail_off() {
        for json in [
            r#"{}"#,
            r#"{"model":"opus"}"#,
            r#"{"sources":{}}"#,
            r#"{"sources":{"slack":{}}}"#,
        ] {
            let s: EnvoySettings = serde_json::from_str(json).unwrap();
            assert_eq!(s.sources, Sources::default(), "{json}");
            assert!(s.sources.slack.write && !s.sources.gmail.enabled, "{json}");
            assert!(s.can_write(Source::Slack) && !s.can_write(Source::Gmail));
        }
        let off: EnvoySettings =
            serde_json::from_str(r#"{"sources":{"slack":{"write":false}}}"#).unwrap();
        assert!(!off.can_write(Source::Slack));
        assert_eq!(off.check_write("C123"), Err(Source::Slack.refusal()));
        let gmail: EnvoySettings =
            serde_json::from_str(r#"{"sources":{"gmail":{"enabled":true}}}"#).unwrap();
        assert_eq!(gmail.sources.gmail.poll_secs, 60);
        assert!(gmail.sources.gmail.allow.is_empty() && gmail.sources.gmail.mute.is_empty());
        // GmailSource has no write field; a hand-added one is ignored.
        let gmail: EnvoySettings =
            serde_json::from_str(r#"{"sources":{"gmail":{"enabled":true,"write":true}}}"#).unwrap();
        assert_eq!(gmail.check_write("gmail_1"), Err(Source::Gmail.refusal()));
        assert_eq!(gmail.check_write("C123"), Ok(()));
        assert_eq!(
            off,
            serde_json::from_value(serde_json::to_value(&off).unwrap()).unwrap()
        );
    }

    #[test]
    fn source_of_conversation_reads_the_gmail_prefix() {
        assert_eq!(Source::of_conversation("gmail_18c0ffee"), Source::Gmail);
        for slack in ["C123", "D123", "G123", "", "gmail", "gmailx_1", "Cgmail_1"] {
            assert_eq!(Source::of_conversation(slack), Source::Slack, "{slack}");
        }
    }

    #[test]
    fn source_of_reference_finds_mail_anywhere_and_errs_towards_gmail() {
        for gmail in [
            "gmail_18c0ffee",
            "gmail_18c0ffee:1790000000.000001",
            "https://mail.google.com/mail/?authuser=a%40example.com#all/18c0ffee",
            "<https://MAIL.google.com/mail/#all/18c0ffee>",
            "mail.google.com/mail/#all/18c0ffee",
            "Thread (gmail_18c0ffee) asked for it",
            "https://mail.google.com.example.com/x",
            "http://example.com/?next=mail.google.com",
            "https://www.gmail.com/mail/u/0/#inbox/18c0ffee",
        ] {
            assert_eq!(Source::of_reference(gmail), Source::Gmail, "{gmail}");
        }
        for slack in [
            "https://example.slack.com/archives/C123/p1790000000000001",
            "request envoy-request-7",
            "C123:1790000000.000001",
            "the gmail_client module",
            "avery@gmail.com",
            "gmail_",
            "",
        ] {
            assert_eq!(Source::of_reference(slack), Source::Slack, "{slack}");
        }
    }

    fn verified_reply(text: &str, decided: bool) -> Draft {
        let mut draft = Draft::reply(
            crate::envoy::drafts::ReplyTo {
                conversation: "C123".into(),
                ts: "1.000001".into(),
            },
            Some("1.000001".into()),
            text.into(),
            "Checked".into(),
            0,
        );
        draft.content_kind = crate::envoy::content::ContentKind::Factual;
        draft.auto_reply = Some(crate::envoy::auto_reply::Request {
            decided,
            verified: Some(crate::envoy::auto_reply::Verified {
                revision: draft.revision,
                thread: draft.thread_ts.clone(),
            }),
            ..Default::default()
        });
        draft
    }

    #[test]
    fn auto_send_refuses_read_only_destinations_on_every_rule() {
        let decision = format!("{} chose read-only.", crate::user::name());
        let drafts = [
            ask("#12 merged at 09:00 UTC", AGENT_COMMS),
            verified_reply("The cache works by hashing keys.", false),
            verified_reply(&decision, true),
        ];
        let mut passed = [false; 3];
        for ruling_on in [true, false] {
            for facts in [true, false] {
                for wildcard in [true, false] {
                    let mut on = ruling();
                    on.ruling = ruling_on;
                    on.auto_reply_facts = facts;
                    if wildcard {
                        on.policies = vec![Policy {
                            destination: "*".into(),
                            mode: ApprovalMode::Auto { veto_secs: 0 },
                        }];
                    }
                    let mut off = on.clone();
                    off.sources.slack.write = false;
                    for (i, draft) in drafts.iter().enumerate() {
                        let case = (ruling_on, facts, wildcard, i);
                        let allowed = on.auto_send(draft, "UKARL", true);
                        assert_ne!(allowed, Err(Source::Slack.held().into()), "{case:?}");
                        passed[i] |= allowed.is_ok();
                        assert_eq!(
                            off.auto_send(draft, "UKARL", true),
                            Err(Source::Slack.held().into()),
                            "{case:?}"
                        );
                    }
                }
            }
        }
        assert_eq!(
            passed, [true; 3],
            "each draft sends on some rule with write on"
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
