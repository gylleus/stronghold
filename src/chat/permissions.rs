//! Which tool calls the chat runs without asking, and how a call is summarised on its card.

use std::collections::HashSet;

use serde_json::Value;

/// Prefix of the tools of the `stronghold` MCP server as Claude Code names them.
pub const STRONGHOLD_PREFIX: &str = "mcp__stronghold__";
/// The same tools under a registration made while the app was Myrstack; Claude Code names them
/// after the registration, so they keep this prefix until the server is added as `stronghold`.
pub const OLD_PREFIX: &str = "mcp__myrstack__";

/// The bare name of one of the app's own MCP tools, under either registration name.
pub fn own_tool(tool: &str) -> Option<&str> {
    tool.strip_prefix(STRONGHOLD_PREFIX)
        .or_else(|| tool.strip_prefix(OLD_PREFIX))
}

/// Tool content that belongs in the conversation rather than a technical detail row.
pub fn conversation_tool(name: &str) -> bool {
    let name = name.rsplit(['.', ':']).next().unwrap_or(name);
    let name = name.rsplit("__").next().unwrap_or(name);
    matches!(
        name,
        "AskUserQuestion"
            | "ExitPlanMode"
            | "request_user_input"
            | "request_user_input_async"
            | "ask_user"
            | "report_to_karl"
    )
}

/// Stronghold MCP tools that only read state or move the dashboard's view; they run without a
/// prompt. Everything else, including every tool that sends to agents, asks.
pub const READ_ONLY_TOOLS: &[&str] = &[
    "mcp_status",
    "clan_status",
    "attention_queue",
    "list_agents",
    "get_agent",
    "whip_status",
    "alerts",
    "quotas",
    "review_queue",
    "king_inbox",
    "gates",
    "standup",
    "quick_commands",
    "automations",
    "board",
    "get_playbook",
    "list_playbook",
    "attendant_brief",
    "kickoff",
    "focus_agent",
    "open_line",
    "set_filter",
    "open_whip_settings",
    "graveyard",
    "get_ghost",
];

/// Stronghold tools whose effect reaches agents or the whip; the chat's settings mark them
/// `ask` so no allow rule elsewhere can skip the card.
pub const DESTRUCTIVE_TOOLS: &[&str] = &[
    "send_to_agent",
    "press_key",
    "close_agents",
    "clean_shells",
    "broadcast_to_coordinators",
    "resolve_gate",
    "set_whip",
    "spawn_session",
    "run_quick_command",
    "run_lorekeeper",
    "run_automation",
    "create_automation",
    "pin_ghost",
    "forget_ghost",
    "summon_ghost",
];

/// Whether `tool` (as named in a `can_use_tool` request) runs without asking.
pub fn is_auto_approved(tool: &str) -> bool {
    own_tool(tool).is_some_and(|name| READ_ONLY_TOOLS.contains(&name))
}

/// How a `can_use_tool` request is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Show a card and wait for the user.
    Ask,
    /// Allowed without a card: a read-only Stronghold tool, or one the user always-allowed.
    Allow,
    /// Allowed without a card only because auto mode is on.
    Auto,
}

/// Per-chat permission memory: the auto-approve list, tools the user allowed for the rest of
/// the chat, and auto mode (every tool call runs without asking: Stronghold actions, built-ins
/// like Read or WebFetch outside the chat directory, and other MCP servers' tools).
#[derive(Debug, Default, Clone)]
pub struct PermissionPolicy {
    always: HashSet<String>,
    auto: bool,
}

impl PermissionPolicy {
    pub fn verdict(&self, tool: &str) -> Verdict {
        if is_auto_approved(tool) || self.always.contains(tool) {
            Verdict::Allow
        } else if self.auto {
            Verdict::Auto
        } else {
            Verdict::Ask
        }
    }

    pub fn allows(&self, tool: &str) -> bool {
        self.verdict(tool) != Verdict::Ask
    }

    pub fn always_allow(&mut self, tool: &str) {
        self.always.insert(tool.to_owned());
    }

    pub fn set_auto(&mut self, on: bool) {
        self.auto = on;
    }

    pub fn auto(&self) -> bool {
        self.auto
    }

    /// Forgets the "always allow" choices (a new chat); auto mode is a setting and stays.
    pub fn reset(&mut self) {
        self.always.clear();
    }
}

/// `--settings` JSON for the chat session: the destructive Stronghold tools always ask, so no
/// allow rule elsewhere skips the host. Every prompt reaches the host as a `can_use_tool`
/// request, which is where auto mode answers all of them; the settings never change with it.
pub fn session_settings() -> String {
    let ask: Vec<String> = [STRONGHOLD_PREFIX, OLD_PREFIX]
        .iter()
        .flat_map(|prefix| {
            DESTRUCTIVE_TOOLS
                .iter()
                .map(move |t| format!("{prefix}{t}"))
        })
        .collect();
    serde_json::json!({"permissions": {"ask": ask}}).to_string()
}

/// A tool name for display: `mcp__stronghold__clan_status` → `clan_status`,
/// `mcp__other__x` → `other: x`.
pub fn short_tool_name(tool: &str) -> String {
    if let Some(name) = own_tool(tool) {
        return name.to_owned();
    }
    if let Some(rest) = tool.strip_prefix("mcp__")
        && let Some((server, name)) = rest.split_once("__")
    {
        return format!("{server}: {name}");
    }
    tool.to_owned()
}

/// One-line-per-field summary of a tool input: `key: value` with strings unquoted and long
/// values cut to `max_chars`.
pub fn summarize_input(input: &Value, max_chars: usize) -> Vec<(String, String)> {
    let Some(map) = input.as_object() else {
        return if input.is_null() {
            Vec::new()
        } else {
            vec![(String::new(), truncate(&input.to_string(), max_chars))]
        };
    };
    map.iter()
        .map(|(key, value)| {
            let text = match value {
                Value::String(s) => s.clone(),
                Value::Array(items) if items.iter().all(Value::is_string) => items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                other => other.to_string(),
            };
            (key.clone(), truncate(&text, max_chars))
        })
        .collect()
}

/// `text` cut to `max_chars` characters with an ellipsis.
pub fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn read_only_stronghold_tools_are_auto_approved() {
        for tool in READ_ONLY_TOOLS {
            assert!(
                is_auto_approved(&format!("mcp__stronghold__{tool}")),
                "{tool}"
            );
        }
        for tool in DESTRUCTIVE_TOOLS {
            assert!(
                !is_auto_approved(&format!("mcp__stronghold__{tool}")),
                "{tool}"
            );
        }
        // A registration from before the rename names the same tools `mcp__myrstack__*`.
        assert!(is_auto_approved("mcp__myrstack__clan_status"));
        assert!(!is_auto_approved("mcp__myrstack__send_to_agent"));
        assert!(!is_auto_approved("clan_status"));
        assert!(!is_auto_approved("mcp__other__clan_status"));
        assert!(!is_auto_approved("Bash"));
        assert!(!is_auto_approved("Write"));
    }

    #[test]
    fn always_allow_is_per_policy_and_resets() {
        let mut policy = PermissionPolicy::default();
        assert!(!policy.allows("mcp__stronghold__send_to_agent"));
        policy.always_allow("mcp__stronghold__send_to_agent");
        assert!(policy.allows("mcp__stronghold__send_to_agent"));
        assert!(!policy.allows("Bash"));
        policy.reset();
        assert!(!policy.allows("mcp__stronghold__send_to_agent"));
        assert!(policy.allows("mcp__stronghold__clan_status"));
    }

    /// Auto mode on/off × read-only Stronghold tool / destructive Stronghold tool / built-in tool /
    /// another MCP server's tool: off asks for everything but the read-only list, on asks for
    /// nothing.
    #[test]
    fn decision_table() {
        use Verdict::{Allow, Ask, Auto};
        let read = "mcp__stronghold__clan_status";
        let built_ins = [
            "Read",
            "Grep",
            "Glob",
            "ToolSearch",
            "WebFetch",
            "WebSearch",
            "Bash",
            "Edit",
            "Write",
            "Task",
        ];
        let other_mcp = [
            "mcp__linear__save_issue",
            "mcp__stronghold_evil__send_to_agent",
        ];
        let destructive: Vec<String> = DESTRUCTIVE_TOOLS
            .iter()
            .chain(&["whip_agents", "some_future_tool"])
            .map(|t| format!("{STRONGHOLD_PREFIX}{t}"))
            .collect();
        let asked: Vec<&str> = destructive
            .iter()
            .map(String::as_str)
            .chain(built_ins)
            .chain(other_mcp)
            .chain([STRONGHOLD_PREFIX])
            .collect();

        let mut policy = PermissionPolicy::default();
        assert!(!policy.auto());
        assert_eq!(policy.verdict(read), Allow);
        for tool in &asked {
            assert_eq!(policy.verdict(tool), Ask, "{tool}");
        }

        policy.set_auto(true);
        assert_eq!(
            policy.verdict(read),
            Allow,
            "read-only needs no auto marker"
        );
        for tool in &asked {
            assert_eq!(policy.verdict(tool), Auto, "{tool}");
            assert!(policy.allows(tool));
        }

        // Always-allowed stays a plain allow; a new chat keeps auto mode.
        policy.always_allow("mcp__stronghold__send_to_agent");
        assert_eq!(policy.verdict("mcp__stronghold__send_to_agent"), Allow);
        policy.reset();
        assert!(policy.auto());
        assert_eq!(policy.verdict("mcp__stronghold__send_to_agent"), Auto);
        assert_eq!(policy.verdict("WebFetch"), Auto);

        policy.set_auto(false);
        for tool in &asked {
            assert_eq!(policy.verdict(tool), Ask, "{tool}");
        }
    }

    #[test]
    fn settings_mark_destructive_tools_ask() {
        let settings: Value = serde_json::from_str(&session_settings()).unwrap();
        let ask = settings["permissions"]["ask"].as_array().unwrap();
        assert!(ask.contains(&json!("mcp__stronghold__send_to_agent")));
        assert!(ask.contains(&json!("mcp__stronghold__broadcast_to_coordinators")));
        assert!(ask.contains(&json!("mcp__myrstack__send_to_agent")));
        assert!(ask.contains(&json!("mcp__stronghold__run_quick_command")));
        assert_eq!(ask.len(), 2 * DESTRUCTIVE_TOOLS.len());
    }

    #[test]
    fn names_and_summaries_read_well() {
        assert_eq!(short_tool_name("mcp__stronghold__get_agent"), "get_agent");
        assert_eq!(short_tool_name("mcp__myrstack__get_agent"), "get_agent");
        assert_eq!(
            short_tool_name("mcp__linear__get_issue"),
            "linear: get_issue"
        );
        assert_eq!(short_tool_name("Write"), "Write");
        let input =
            json!({"agent": "term:term_1", "text": "x".repeat(50), "keys": ["a", "b"], "n": 2});
        let summary = summarize_input(&input, 10);
        assert_eq!(
            summary,
            vec![
                ("agent".into(), "term:term…".into()),
                ("text".into(), "xxxxxxxxx…".into()),
                ("keys".into(), "a, b".into()),
                ("n".into(), "2".into()),
            ]
        );
        assert!(summarize_input(&Value::Null, 10).is_empty());
    }
}
