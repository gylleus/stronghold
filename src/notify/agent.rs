//! A notification an agent sends the user: the `notify` MCP tool's arguments plus the caller's
//! Orca identity, carried to the app as the control API's `notify` params.

use serde_json::{Value, json};

use crate::control::ControlError;
use crate::control::protocol::Params;
use crate::review::mark::Origin;

use super::dispatch::{Incoming, Outcome, Source};
use super::settings::Severity;

/// Longest title kept.
pub const MAX_TITLE_CHARS: usize = 120;
/// Longest message kept.
pub const MAX_MESSAGE_CHARS: usize = 1_000;
/// Longest link accepted.
const MAX_URL_CHARS: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentNotice {
    pub title: String,
    /// Reports carry a badge and fallback name separately, resolved again at delivery.
    pub report_badge: Option<String>,
    pub agent_label: Option<String>,
    pub message: String,
    pub severity: Severity,
    /// A web or local file link the user can open from the notification.
    pub url: Option<String>,
    /// The node it is about (node id, terminal handle or label), when not the caller's own.
    pub agent: Option<String>,
    /// The caller's Orca identity.
    pub origin: Origin,
}

impl AgentNotice {
    /// Validates and trims the fields.
    pub fn new(
        title: &str,
        message: Option<&str>,
        severity: Option<&str>,
        url: Option<&str>,
        agent: Option<&str>,
        origin: Origin,
    ) -> Result<Self, String> {
        let title = clip(title.trim(), MAX_TITLE_CHARS);
        if title.is_empty() {
            return Err("\"title\" is empty".into());
        }
        let severity = match severity.map(str::trim).filter(|s| !s.is_empty()) {
            None => Severity::Info,
            Some(s) => Severity::parse(s)
                .ok_or_else(|| format!("unknown severity {s:?}; use info, warn or urgent"))?,
        };
        let url = match url.map(str::trim).filter(|u| !u.is_empty()) {
            None => None,
            Some(u) if crate::links::resolve(u, None).is_none() => {
                return Err(format!(
                    "\"url\" {u:?} must be an http(s) link or local file path"
                ));
            }
            Some(u) if u.chars().count() > MAX_URL_CHARS => {
                return Err("\"url\" is too long".into());
            }
            Some(u) => Some(u.to_owned()),
        };
        Ok(Self {
            title,
            report_badge: None,
            agent_label: None,
            message: clip(message.unwrap_or_default().trim(), MAX_MESSAGE_CHARS),
            severity,
            url,
            agent: agent
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .map(str::to_owned),
            origin,
        })
    }

    /// The control API `notify` params.
    pub fn to_params(&self) -> Value {
        let mut params = json!({
            "title": self.title,
            "message": self.message,
            "severity": self.severity.name(),
            "origin": self.origin,
        });
        if let Some(badge) = &self.report_badge {
            params["report_badge"] = json!(badge);
            params["agent_label"] = json!(self.agent_label);
        }
        if let Some(url) = &self.url {
            params["url"] = json!(url);
        }
        if let Some(agent) = &self.agent {
            params["agent"] = json!(agent);
        }
        params
    }

    /// Parses `notify` params.
    pub fn from_params(params: &Value) -> Result<Self, ControlError> {
        let p = Params::new(params);
        let origin = match params.get("origin") {
            None | Some(Value::Null) => Origin::default(),
            Some(o) => serde_json::from_value(o.clone()).map_err(|e| {
                ControlError::invalid_params(format!("\"origin\" must be an object: {e}"))
            })?,
        };
        let mut notice = Self::new(
            p.required_str("title")?,
            p.str("message")?,
            p.str("severity")?,
            p.str("url")?,
            p.str("agent")?,
            origin,
        )
        .map_err(ControlError::invalid_params)?;
        notice.report_badge = p
            .str("report_badge")?
            .map(|badge| clip(badge.trim(), MAX_TITLE_CHARS))
            .filter(|badge| !badge.is_empty());
        notice.agent_label = p
            .str("agent_label")?
            .and_then(crate::model::label::display_label)
            .map(str::to_owned);
        Ok(notice)
    }

    /// Who sent it, for the per-agent limit: the caller's terminal, else its pane, else the
    /// node it names.
    pub fn sender(&self) -> Option<String> {
        self.origin
            .terminal_handle
            .clone()
            .or_else(|| self.origin.pane_key.clone())
            .or_else(|| self.origin.tab_id.clone())
            .or_else(|| self.agent.clone())
    }
}

impl AgentNotice {
    /// The notification to dispatch, about `node` (id, label) when it resolved, else the
    /// caller's terminal.
    pub fn incoming(&self, node: Option<(&str, &str)>) -> Incoming {
        let handle = self.origin.terminal_handle.clone();
        let label = node
            .map(|(_, label)| label)
            .and_then(crate::model::label::display_label)
            .or(self
                .agent_label
                .as_deref()
                .and_then(crate::model::label::display_label))
            .unwrap_or("Dwarf");
        let badge = self
            .report_badge
            .as_deref()
            .or_else(|| legacy_report_badge(&self.title, self.sender().as_deref()));
        Incoming {
            report_badge: badge.map(str::to_owned),
            source: Source::Agent,
            severity: self.severity,
            title: badge.map_or_else(|| self.title.clone(), |b| format!("{b} {label}")),
            message: self.message.clone(),
            url: self.url.clone(),
            target: node.map(|(id, _)| id.to_owned()).or_else(|| handle.clone()),
            sender: self.sender(),
            agent_label: Some(label.to_owned()),
        }
    }
}

/// The control API's `notify` reply: what became of the notification, the node it is filed
/// under, whether quiet mode held it back, and the `agent` that matched no node.
pub fn reply(
    outcome: &Outcome,
    notice: &AgentNotice,
    node: Option<(&str, &str)>,
    unknown_agent: Option<&str>,
    quiet: bool,
) -> Value {
    let mut reply = outcome_reply(outcome, notice.severity, node, quiet);
    if let Some(agent) = unknown_agent {
        reply["unknown_agent"] = json!(agent);
    }
    reply
}

/// The reply about a notification an agent raised: what became of it and how it was delivered.
pub fn outcome_reply(
    outcome: &Outcome,
    severity: Severity,
    node: Option<(&str, &str)>,
    quiet: bool,
) -> Value {
    let mut reply = json!({
        "outcome": outcome.name(),
        "id": outcome.id(),
        "severity": severity.name(),
        "agent": node.map(|(id, label)| json!({ "id": id, "label": label })),
        "quiet": quiet,
    });
    match outcome {
        Outcome::Delivered { delivery, .. } => {
            reply["delivery"] = json!({
                "native": delivery.native,
                "in_app": delivery.in_app,
                "sound": delivery.sound.is_some(),
            });
        }
        Outcome::Collapsed { count, .. } => reply["count"] = json!(count),
        Outcome::RateLimited { retry_after_ms } => {
            reply["retry_after_ms"] = json!(retry_after_ms);
        }
        Outcome::Folded { .. } | Outcome::Cooldown => {}
    }
    reply
}

/// Whether `url` is an http or https link.
pub fn is_web_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    ["http://", "https://"].iter().any(|scheme| {
        lower
            .strip_prefix(scheme)
            .is_some_and(|rest| !rest.is_empty())
    }) && !url.chars().any(char::is_whitespace)
}

fn clip(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

/// Old reports froze their handle into the title. Ordinary agent-written titles stay intact.
pub(crate) fn legacy_report_badge<'a>(title: &'a str, sender: Option<&str>) -> Option<&'a str> {
    let (badge, label) = title.split_once(' ')?;
    (matches!(badge, "✓" | "?" | "!")
        && (label.starts_with("term_") || label.starts_with("term:") || Some(label) == sender))
        .then_some(badge)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin() -> Origin {
        Origin {
            terminal_handle: Some("term_a".into()),
            ..Origin::default()
        }
    }

    #[test]
    fn notices_validate_and_round_trip() {
        let n = AgentNotice::new(
            "  Need a decision ",
            Some("Which schema?"),
            Some("WARN"),
            Some("https://github.com/o/r/pull/3"),
            Some(" "),
            origin(),
        )
        .unwrap();
        assert_eq!(n.title, "Need a decision");
        assert_eq!(n.severity, Severity::Warn);
        assert_eq!(n.agent, None);
        assert_eq!(n.sender().as_deref(), Some("term_a"));
        let params = n.to_params();
        assert_eq!(params["severity"], "warn");
        assert_eq!(params["origin"], json!({"terminal_handle": "term_a"}));
        assert_eq!(AgentNotice::from_params(&params).unwrap(), n);

        let plain = AgentNotice::new("t", None, None, None, None, Origin::default()).unwrap();
        assert_eq!(
            (plain.severity, plain.message.as_str()),
            (Severity::Info, "")
        );
        assert_eq!(plain.sender(), None);
    }

    #[test]
    fn report_badges_round_trip_without_coupling_notifications_to_report_kinds() {
        let mut notice = AgentNotice::new("☐", None, None, None, None, origin()).unwrap();
        notice.report_badge = Some("☐".into());
        notice.agent_label = Some("Named dwarf".into());
        let parsed = AgentNotice::from_params(&notice.to_params()).unwrap();
        assert_eq!(parsed.incoming(None).title, "☐ Named dwarf");
        let legacy = AgentNotice::new(
            "? tab:leaf",
            None,
            None,
            None,
            None,
            Origin {
                pane_key: Some("tab:leaf".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(legacy.incoming(None).title, "? Dwarf");
    }

    #[test]
    fn bad_notices_are_refused() {
        let new = |title: &str, severity: Option<&str>, url: Option<&str>| {
            AgentNotice::new(title, None, severity, url, None, origin())
        };
        assert!(new("  ", None, None).unwrap_err().contains("title"));
        assert!(
            new("t", Some("loud"), None)
                .unwrap_err()
                .contains("severity")
        );
        for url in [
            "file://remote/etc/passwd",
            "javascript:alert(1)",
            "x-apple.systempreferences:",
            "https://",
            "https://a b",
        ] {
            assert!(new("t", None, Some(url)).is_err(), "{url}");
        }
        assert!(new("t", None, Some("HTTP://example.com/x")).is_ok());
        assert!(AgentNotice::from_params(&json!({"message": "m"})).is_err());
        assert!(AgentNotice::from_params(&json!({"title": "t", "origin": 3})).is_err());
    }

    #[test]
    fn long_texts_are_clipped() {
        let long = "x".repeat(MAX_TITLE_CHARS + 5);
        let n =
            AgentNotice::new(&long, Some(&"y".repeat(5_000)), None, None, None, origin()).unwrap();
        assert_eq!(n.title.chars().count(), MAX_TITLE_CHARS + 1);
        assert_eq!(n.message.chars().count(), MAX_MESSAGE_CHARS + 1);
    }
}
