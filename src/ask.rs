//! Agents waiting on the user's answer to a plain question, which no prompt on their screen shows.
//!
//! Two sources, so a question reaches the user even when the agent forgets the tool:
//! - the `ask_user` MCP tool records a [`PendingAsk`] (and notifies the user straight away);
//! - a Claude session whose last turn ended on a question ([`crate::claude::turns`]).
//!
//! Envoy asks live in role-owned reports; unrelated batches never answer those items.
//! Other agents show NeedsInput for either source
//! (see [`crate::model::ClanSnapshot::mark_waiting`]),
//! which the dashboard and the needs-input notification pick up. An ask is answered once the
//! transcript shows a prompt after it; for agents without a Claude transcript (Codex), once
//! the terminal has produced output [`ASK_SETTLE_MS`] after it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clan::ClanData;
use crate::claude::ClaudeData;
use crate::control::ControlError;
use crate::control::protocol::Params;
use crate::finish::{clip, origin_of};
use crate::notify::Severity;
use crate::review::mark::Origin;

/// Output this long after an ask, from an agent whose transcript isn't read, counts as the
/// conversation having moved on.
pub const ASK_SETTLE_MS: i64 = 2 * 60_000;
/// Longest question kept.
pub const MAX_QUESTION_CHARS: usize = 500;
/// Longest context kept.
pub const MAX_CONTEXT_CHARS: usize = 1_000;

/// An `ask_user` call, carried to the app as the control API's `ask` params.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskRequest {
    pub question: String,
    pub context: String,
    pub severity: Severity,
    pub url: Option<String>,
    pub thread: Option<String>,
    /// Envoy only: the item key when there is no Slack thread.
    pub key: Option<String>,
    /// Envoy only: the open item this ask replaces, which keeps its id.
    pub replaces: Option<String>,
    /// Envoy only: the ask expires at this time.
    pub deadline_ms: Option<i64>,
    pub origin: Origin,
}

impl AskRequest {
    pub fn to_params(&self) -> Value {
        json!({
            "question": self.question,
            "context": self.context,
            "severity": self.severity.name(),
            "url": self.url,
            "thread": self.thread,
            "key": self.key,
            "replaces": self.replaces,
            "deadline": self.deadline_ms
                .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
                .map(|t| t.to_string()),
            "origin": self.origin,
        })
    }

    /// Whether it uses a parameter only the Envoy may pass.
    pub fn envoy_only(&self) -> bool {
        self.thread.is_some()
            || self.key.is_some()
            || self.replaces.is_some()
            || self.deadline_ms.is_some()
    }

    pub fn from_params(params: &Value) -> Result<Self, ControlError> {
        let p = Params::new(params);
        let question = clip(p.required_str("question")?, MAX_QUESTION_CHARS);
        if question.is_empty() {
            return Err(ControlError::invalid_params("\"question\" is empty"));
        }
        let severity = match p.str("severity")?.map(str::trim).filter(|s| !s.is_empty()) {
            None => Severity::Warn,
            Some(s) => Severity::parse(s).ok_or_else(|| {
                ControlError::invalid_params(format!(
                    "unknown severity {s:?}; use info, warn or urgent"
                ))
            })?,
        };
        let url = p.str("url")?.map(str::trim).filter(|u| !u.is_empty());
        if let Some(u) = url
            && !(u.starts_with("https://") || u.starts_with("http://"))
        {
            return Err(ControlError::invalid_params(format!(
                "\"url\" {u:?} must be an http(s) link"
            )));
        }
        let thread = p.str("thread")?.map(str::trim);
        if let Some(thread) = thread {
            let valid = thread.split_once(':').is_some_and(|(conversation, ts)| {
                crate::envoy::channel::valid_conversation(conversation).is_ok()
                    && crate::envoy::slack::validate_ts(ts).is_ok()
            });
            if !valid {
                return Err(ControlError::invalid_params(
                    "thread must be <conversation>:<thread_ts>",
                ));
            }
        }
        let key = p.str("key")?.map(str::trim);
        if key.is_some_and(|k| {
            k.is_empty()
                || k.chars().count() > 120
                || !k
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '-'))
        }) {
            return Err(ControlError::invalid_params(
                "key must be 1–120 characters of A–Z, a–z, 0–9 and . _ : / -",
            ));
        }
        let replaces = p.str("replaces")?.map(str::trim);
        if replaces.is_some_and(str::is_empty) {
            return Err(ControlError::invalid_params("\"replaces\" is empty"));
        }
        let deadline_ms = p
            .str("deadline")?
            .map(|d| {
                d.trim()
                    .parse::<jiff::Timestamp>()
                    .map(|t| t.as_millisecond())
                    .map_err(|_| {
                        ControlError::invalid_params(
                            "deadline must be an RFC 3339 time with offset, e.g. 2026-11-10T09:00:00Z",
                        )
                    })
            })
            .transpose()?;
        Ok(Self {
            question,
            context: clip(p.str("context")?.unwrap_or_default(), MAX_CONTEXT_CHARS),
            severity,
            url: url.map(str::to_owned),
            thread: thread.map(str::to_owned),
            key: key.map(str::to_owned),
            replaces: replaces.map(str::to_owned),
            deadline_ms,
            origin: origin_of(params)?,
        })
    }
}

/// A question an agent asked the user with `ask_user`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingAsk {
    pub question: String,
    pub at_ms: i64,
}

/// Open asks by terminal handle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asks {
    by_handle: BTreeMap<String, PendingAsk>,
    suppressed_through: BTreeMap<String, i64>,
}

impl Asks {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `ask` for `handle`, replacing an older one.
    pub fn insert(&mut self, handle: &str, ask: PendingAsk) {
        self.suppressed_through.remove(handle);
        self.by_handle.insert(handle.to_owned(), ask);
    }

    /// Ends the ask of `handle` (its session finished).
    pub fn remove(&mut self, handle: &str) {
        self.by_handle.remove(handle);
    }

    /// Suppress the same transcript question as well as the explicit ask.
    pub fn clear_stale(&mut self, handle: &str, at_ms: i64) {
        self.by_handle.remove(handle);
        self.suppressed_through.insert(handle.to_owned(), at_ms);
    }

    pub fn suppressed_through(&self, handle: &str) -> Option<i64> {
        self.suppressed_through.get(handle).copied()
    }

    /// Refuses to overwrite a question raised after the correction.
    pub fn restore(&mut self, handle: &str, ask: PendingAsk) -> bool {
        if self.by_handle.contains_key(handle) {
            return false;
        }
        self.insert(handle, ask);
        true
    }

    pub fn get(&self, handle: &str) -> Option<&PendingAsk> {
        self.by_handle.get(handle)
    }

    pub fn is_empty(&self) -> bool {
        self.by_handle.is_empty()
    }

    /// Drops answered asks and those whose terminal is gone; `true` when any was dropped.
    pub fn prune(&mut self, data: &ClanData, claude: Option<&ClaudeData>) -> bool {
        let before = self.by_handle.len();
        self.by_handle
            .retain(|handle, ask| !answered(handle, ask, data, claude));
        self.by_handle.len() != before
    }

    /// Every terminal waiting on the user, with its question: the open asks, then the Claude
    /// sessions whose last turn ended on a question.
    pub fn waiting(
        &self,
        data: &ClanData,
        claude: Option<&ClaudeData>,
    ) -> BTreeMap<String, String> {
        let mut out: BTreeMap<String, String> = self
            .by_handle
            .iter()
            .map(|(h, a)| (h.clone(), a.question.clone()))
            .collect();
        if let Some(claude) = claude {
            for terminal in &data.terminals {
                if let Some(q) = claude
                    .turn(&terminal.handle)
                    .and_then(|t| t.question.as_ref())
                    .filter(|q| {
                        self.suppressed_through
                            .get(&terminal.handle)
                            .is_none_or(|at| q.at_ms > *at)
                    })
                {
                    out.entry(terminal.handle.clone())
                        .or_insert_with(|| q.text.clone());
                }
            }
        }
        out
    }
}

/// Whether `ask` no longer stands: its terminal left, the user answered in the transcript, or (with
/// no transcript to read) the terminal went on well after it.
pub(crate) fn answered(
    handle: &str,
    ask: &PendingAsk,
    data: &ClanData,
    claude: Option<&ClaudeData>,
) -> bool {
    let Some(terminal) = data.terminal(handle) else {
        return true;
    };
    if let Some(turn) = claude.and_then(|c| c.turn(handle)) {
        return turn.last_prompt_ms.is_some_and(|p| p > ask.at_ms);
    }
    terminal
        .last_output_at
        .as_ref()
        .and_then(|t| t.epoch_ms())
        .is_some_and(|out| out > ask.at_ms + ASK_SETTLE_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::{OpenQuestion, SessionInfo, SessionMatch, Turn};
    use crate::orca::{Terminal, Timestamp};

    const AT: i64 = 1_790_000_000_000;

    fn data(handles: &[(&str, Option<i64>)]) -> ClanData {
        ClanData {
            terminals: handles
                .iter()
                .map(|(h, out)| Terminal {
                    handle: (*h).to_owned(),
                    last_output_at: out.map(Timestamp::Millis),
                    ..Terminal::default()
                })
                .collect(),
            ..ClanData::default()
        }
    }

    fn claude(handle: &str, turn: Turn) -> ClaudeData {
        let session = SessionInfo {
            session_id: "s1".into(),
            transcript_path: "/p/s1.jsonl".into(),
            dir: None,
            modified_ms: 0,
            cwd_from_transcript: None,
        };
        ClaudeData {
            session_by_handle: [(handle.to_owned(), SessionMatch::Unique(session))]
                .into_iter()
                .collect(),
            turns: [("s1".to_owned(), turn)].into_iter().collect(),
            ..ClaudeData::default()
        }
    }

    fn ask() -> PendingAsk {
        PendingAsk {
            question: "Which DB?".into(),
            at_ms: AT,
        }
    }

    #[test]
    fn an_ask_stands_until_karl_prompts_the_session() {
        let mut asks = Asks::new();
        asks.insert("t1", ask());
        let data = data(&[("t1", Some(AT + 10 * ASK_SETTLE_MS))]);
        // The agent's own output after the ask doesn't answer it; only a prompt does.
        let before = claude(
            "t1",
            Turn {
                last_prompt_ms: Some(AT - 1),
                question: None,
            },
        );
        assert!(!asks.prune(&data, Some(&before)));
        assert_eq!(asks.waiting(&data, Some(&before))["t1"], "Which DB?");
        let after = claude(
            "t1",
            Turn {
                last_prompt_ms: Some(AT + 1),
                question: None,
            },
        );
        assert!(asks.prune(&data, Some(&after)));
        assert!(asks.waiting(&data, Some(&after)).is_empty());
    }

    #[test]
    fn without_a_transcript_later_output_answers_it() {
        let mut asks = Asks::new();
        asks.insert("t1", ask());
        assert!(!asks.prune(&data(&[("t1", Some(AT + 1_000))]), None));
        assert!(asks.prune(&data(&[("t1", Some(AT + ASK_SETTLE_MS + 1))]), None));
    }

    #[test]
    fn an_ask_ends_with_its_terminal() {
        let mut asks = Asks::new();
        asks.insert("t1", ask());
        assert!(asks.prune(&data(&[]), None));
    }

    #[test]
    fn a_turn_ending_on_a_question_is_waiting_too() {
        let claude = claude(
            "t1",
            Turn {
                last_prompt_ms: None,
                question: Some(OpenQuestion {
                    text: "Merge now?".into(),
                    at_ms: AT,
                }),
            },
        );
        let waiting = Asks::new().waiting(&data(&[("t1", None)]), Some(&claude));
        assert_eq!(waiting["t1"], "Merge now?");
        // An explicit ask's wording wins.
        let mut asks = Asks::new();
        asks.insert("t1", ask());
        assert_eq!(
            asks.waiting(&data(&[("t1", None)]), Some(&claude))["t1"],
            "Which DB?"
        );
    }

    #[test]
    fn envoy_transcript_questions_and_old_explicit_asks_do_not_mark_waiting() {
        use crate::model::{ClanSnapshot, NodeId, NodeKind, NodeState};
        let mut data = data(&[("t1", None)]);
        data.terminals[0].connected = true;
        let transcript = claude(
            "t1",
            Turn {
                last_prompt_ms: None,
                question: Some(OpenQuestion {
                    text: "Should tartine go live?".into(),
                    at_ms: AT,
                }),
            },
        );
        for explicit in [false, true] {
            let mut asks = Asks::new();
            if explicit {
                asks.insert("t1", ask());
            }
            let waiting = asks.waiting(&data, Some(&transcript));
            assert!(waiting.contains_key("t1"));
            let mut snapshot = ClanSnapshot::build(&data, AT);
            snapshot
                .nodes
                .iter_mut()
                .find(|n| n.id == NodeId::terminal("t1"))
                .unwrap()
                .kind = NodeKind::Envoy;
            snapshot.mark_waiting(&waiting);
            assert_eq!(
                snapshot.node(&NodeId::terminal("t1")).unwrap().state,
                NodeState::Idle
            );
            assert_eq!(snapshot.king().unwrap().state, NodeState::Idle);
        }
    }
}

#[cfg(test)]
mod envoy_param_tests {
    use super::*;

    #[test]
    fn mail_threads_are_ask_threads() {
        let parse = |thread: &str| {
            AskRequest::from_params(&json!({"question": "Reply to Avery?", "thread": thread,
                "origin": {"terminal_handle": "envoy"}}))
        };
        let ask = parse("gmail_18c0a0:1791300000.000000").unwrap();
        assert_eq!(
            ask.thread.as_deref(),
            Some("gmail_18c0a0:1791300000.000000")
        );
        assert!(parse("C123:1791300000.000000").is_ok());
        for bad in [
            "gmail_18C0:1.0",
            "gmail_../x:1.0",
            "gmail_a:b:c",
            "gmail_:1.0",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn keys_replaces_and_deadlines_are_validated() {
        let parse = |extra: Value| {
            let mut params = json!({"question":"Deploy?", "origin":{"terminal_handle":"envoy"}});
            params
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            AskRequest::from_params(&params)
        };
        for extra in [
            json!({"key":""}),
            json!({"key":"has space"}),
            json!({"key":"x".repeat(121)}),
            json!({"key":"é"}),
            json!({"replaces":"  "}),
            json!({"deadline":"2026-11-10T09:00:00"}),
            json!({"deadline":"tomorrow"}),
        ] {
            assert!(parse(extra.clone()).is_err(), "{extra}");
        }
        let ask = parse(
            json!({"key":"REQ-1/a_b.c:d", "replaces":"card", "deadline":"2026-11-10T09:00:00Z"}),
        )
        .unwrap();
        assert_eq!(ask.key.as_deref(), Some("REQ-1/a_b.c:d"));
        assert_eq!(ask.replaces.as_deref(), Some("card"));
        assert!(ask.envoy_only());
        assert!(parse(json!({"key":"x".repeat(120)})).is_ok());
        assert!(!parse(json!({})).unwrap().envoy_only());
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;

    #[test]
    fn clearing_suppresses_only_the_old_transcript_question_and_restore_reopens_it() {
        let mut asks = Asks::new();
        let old = PendingAsk {
            question: "Which branch?".into(),
            at_ms: 1,
        };
        asks.insert("t1", old.clone());
        let data = ClanData {
            terminals: vec![crate::orca::Terminal {
                handle: "t1".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut claude = ClaudeData {
            session_by_handle: [(
                "t1".into(),
                crate::claude::SessionMatch::Unique(crate::claude::SessionInfo {
                    session_id: "s1".into(),
                    transcript_path: "/tmp/s1.jsonl".into(),
                    dir: None,
                    modified_ms: 0,
                    cwd_from_transcript: None,
                }),
            )]
            .into(),
            turns: [(
                "s1".into(),
                crate::claude::Turn {
                    last_prompt_ms: None,
                    question: Some(crate::claude::OpenQuestion {
                        text: old.question.clone(),
                        at_ms: 2,
                    }),
                },
            )]
            .into(),
            ..Default::default()
        };
        assert_eq!(asks.waiting(&data, Some(&claude))["t1"], old.question);
        asks.clear_stale("t1", 10);
        assert!(asks.waiting(&data, Some(&claude)).is_empty());
        claude.turns.get_mut("s1").unwrap().question = Some(crate::claude::OpenQuestion {
            text: "A new question?".into(),
            at_ms: 11,
        });
        assert_eq!(asks.waiting(&data, Some(&claude))["t1"], "A new question?");
        assert!(asks.restore("t1", old.clone()));
        assert_eq!(asks.get("t1"), Some(&old));
        assert!(!asks.suppressed_through.contains_key("t1"));
        assert!(!asks.restore(
            "t1",
            PendingAsk {
                question: "older".into(),
                at_ms: 0
            }
        ));
    }
}
