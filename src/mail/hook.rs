//! `stronghold mail-hook <Event>`: the agent hook that hands a dwarf its mail. Claude and Codex
//! send the same payload and read the same output, so one command serves both.
//!
//! The hook must never break the agent: any failure prints the empty answer and exits 0.

use super::{Mailbox, Point};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const EVENTS: [&str; 4] = ["PostToolUse", "Stop", "UserPromptSubmit", "SessionStart"];

fn point(event: &str) -> Option<Point> {
    match event {
        "PostToolUse" => Some(Point::ToolCall),
        "Stop" => Some(Point::TurnEnd),
        "UserPromptSubmit" => Some(Point::Prompt),
        "SessionStart" => Some(Point::SessionStart),
        _ => None,
    }
}

/// The marker a hook's shell line tests before starting Stronghold.
pub fn marker(event: &str) -> &'static str {
    if event == "PostToolUse" { "now" } else { "any" }
}

/// What the hook prints: mail as context, or for `Stop` a block that hands it over. Codex
/// requires JSON from `Stop` even when there is nothing to say.
pub fn output(event: &str, text: Option<&str>) -> Option<Value> {
    match (event, text) {
        ("Stop", Some(text)) => Some(json!({"decision": "block", "reason": text})),
        ("Stop", None) => Some(json!({})),
        (_, Some(text)) => Some(json!({
            "hookSpecificOutput": {"hookEventName": event, "additionalContext": text}
        })),
        (_, None) => None,
    }
}

/// The mail `event` delivers to `handle`'s box in `dir`, rendered; `None` when nothing waits.
pub fn deliver(
    dir: &std::path::Path,
    handle: &str,
    event: &str,
    payload: &Value,
    now: i64,
) -> std::io::Result<Option<String>> {
    let Some(point) = point(event) else {
        return Ok(None);
    };
    let session = payload["session_id"].as_str();
    let (taken, more) = Mailbox::open(dir, handle)?.take(point, session, now)?;
    Ok((!taken.is_empty()).then(|| super::render(&taken, more)))
}

/// Seconds an agent waits for the hook; it only ever waits on one box's lock.
const TIMEOUT_SECS: u64 = 10;
const OURS: &str = " mail-hook ";

/// The fixed shell line for `event`: a builtin test of the box's marker, starting Stronghold
/// only when mail waits. Codex trusts a hook by its exact definition, so the line changes only
/// when `dir` or `exe` move.
pub fn command(event: &str, dir: &Path, exe: &Path) -> String {
    let quote = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', r"'\''"));
    let otherwise = if event == "Stop" {
        "echo '{}'"
    } else {
        "exit 0"
    };
    format!(
        "[ -e {}/\"${{ORCA_TERMINAL_HANDLE:-}}\".{} ] && exec {}{OURS}{event}; {otherwise}",
        quote(dir),
        marker(event),
        quote(exe)
    )
}

fn is_ours(hook: &Value) -> bool {
    hook["command"].as_str().is_some_and(|c| c.contains(OURS))
}

/// Whether `settings` (Claude's settings or Codex's `hooks.json`) has a mail hook per event.
pub fn installed(settings: &Value) -> bool {
    EVENTS.iter().all(|event| {
        settings["hooks"][event]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|group| group["hooks"].as_array())
            .flatten()
            .any(is_ours)
    })
}

/// Adds or updates the mail hooks in `settings`, leaving other hooks and their order alone
/// (Codex keys trust by a hook's position). Returns whether anything changed.
pub fn install_entries(settings: &mut Value, dir: &Path, exe: &Path) -> anyhow::Result<bool> {
    use anyhow::Context;
    if settings.is_null() {
        *settings = json!({});
    }
    let hooks = settings
        .as_object_mut()
        .context("settings JSON is not an object")?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("settings hooks is not an object")?;
    let mut changed = false;
    for event in EVENTS {
        let command = command(event, dir, exe);
        let groups = hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .context("hook event is not an array")?;
        let mut found = false;
        for hook in groups
            .iter_mut()
            .filter_map(|g| g.get_mut("hooks").and_then(Value::as_array_mut))
            .flatten()
            .filter(|h| is_ours(h))
        {
            found = true;
            if hook["command"] != command.as_str() {
                hook["command"] = json!(command);
                changed = true;
            }
        }
        if !found {
            groups.push(json!({"hooks": [
                {"type": "command", "command": command, "timeout": TIMEOUT_SECS}
            ]}));
            changed = true;
        }
    }
    Ok(changed)
}

/// Removes the mail hooks, dropping groups and events only when that emptied them.
pub fn uninstall_entries(settings: &mut Value) -> bool {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return false;
    };
    let mut changed = false;
    for event in EVENTS {
        let Some(groups) = hooks.get_mut(event).and_then(Value::as_array_mut) else {
            continue;
        };
        let before = groups.len();
        groups.retain_mut(|group| {
            let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let had = list.len();
            list.retain(|h| !is_ours(h));
            changed |= list.len() != had;
            list.len() == had || !list.is_empty()
        });
        if groups.is_empty() && before > 0 {
            hooks.shift_remove(event);
        }
    }
    if changed && hooks.is_empty() {
        settings
            .as_object_mut()
            .map(|root| root.shift_remove("hooks"));
    }
    changed
}

/// `$CODEX_HOME/hooks.json`, else `~/.codex/hooks.json`; `None` when Codex has no home here.
pub fn codex_hooks_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let home = std::env::var_os("CODEX_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| directories::BaseDirs::new().map(|b| b.home_dir().join(".codex")))?;
    home.is_dir().then(|| home.join("hooks.json"))
}

pub fn run_cli(args: &[String]) -> Option<anyhow::Result<()>> {
    let (cmd, rest) = args.split_first()?;
    if cmd != "mail-hook" {
        return None;
    }
    let event = rest.first().map(String::as_str).unwrap_or_default();
    let mut input = String::new();
    let _ = std::io::stdin().take(1 << 20).read_to_string(&mut input);
    let payload: Value = serde_json::from_str(&input).unwrap_or_default();
    let handle = std::env::var("ORCA_TERMINAL_HANDLE").unwrap_or_default();
    let text = match super::default_dir() {
        Some(dir) if super::valid_name(&handle) => deliver(
            &dir,
            &handle,
            event,
            &payload,
            crate::control::server::now_ms(),
        )
        .unwrap_or_else(|e| {
            eprintln!("stronghold mail-hook: {e}");
            None
        }),
        _ => None,
    };
    if let Some(out) = output(event, text.as_deref()) {
        println!("{out}");
    }
    Some(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::{Deliver, Message};

    #[test]
    fn hooks_deliver_by_event_in_the_shape_both_agents_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut mailbox = Mailbox::open(dir.path(), "term_a").unwrap();
        mailbox
            .post(Message::new("Karl", None, Deliver::Later, "fyi", 1))
            .unwrap();
        drop(mailbox);
        let payload = json!({"session_id": "s1"});

        assert_eq!(
            deliver(dir.path(), "term_a", "PostToolUse", &payload, 2).unwrap(),
            None
        );
        assert_eq!(output("PostToolUse", None), None);
        let text = deliver(dir.path(), "term_a", "Stop", &payload, 2)
            .unwrap()
            .unwrap();
        assert!(text.contains("from Karl: fyi"));
        assert_eq!(output("Stop", Some(&text)).unwrap()["decision"], "block");
        assert_eq!(output("Stop", None), Some(json!({})));
        let context = output("SessionStart", Some("m")).unwrap();
        assert_eq!(
            context["hookSpecificOutput"]["hookEventName"],
            "SessionStart"
        );
        assert_eq!(context["hookSpecificOutput"]["additionalContext"], "m");
        assert_eq!(
            deliver(dir.path(), "term_a", "Bogus", &payload, 2).unwrap(),
            None
        );
    }

    #[test]
    fn install_appends_once_keeps_other_hooks_and_updates_in_place() {
        let other = json!({"hooks":[{"type":"command","command":"orca hook"}]});
        let mut settings = json!({"hooks":{"PostToolUse":[other.clone()]}});
        let (dir, exe) = (Path::new("/data/mail"), Path::new("/bin/stronghold"));
        assert!(install_entries(&mut settings, dir, exe).unwrap());
        assert!(installed(&settings));
        assert!(!install_entries(&mut settings, dir, exe).unwrap());
        assert_eq!(settings["hooks"]["PostToolUse"][0], other);
        assert!(install_entries(&mut settings, dir, Path::new("/moved/stronghold")).unwrap());
        let ours = &settings["hooks"]["PostToolUse"][1]["hooks"][0];
        assert!(
            ours["command"]
                .as_str()
                .unwrap()
                .contains("'/moved/stronghold' mail-hook")
        );
        assert_eq!(
            settings["hooks"]["PostToolUse"].as_array().unwrap().len(),
            2
        );

        assert!(uninstall_entries(&mut settings));
        assert_eq!(settings, json!({"hooks":{"PostToolUse":[other]}}));
        assert!(!uninstall_entries(&mut settings));
    }

    #[test]
    fn the_shell_line_starts_stronghold_only_when_the_marker_exists() {
        let dir = tempfile::tempdir().unwrap();
        let mail = dir.path().join("it's mail");
        std::fs::create_dir(&mail).unwrap();
        let run = |event: &str| {
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(command(event, &mail, Path::new("/bin/echo")))
                .env("ORCA_TERMINAL_HANDLE", "term_a")
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(run("PostToolUse"), "");
        assert_eq!(run("Stop"), "{}\n");
        std::fs::write(mail.join("term_a.any"), "").unwrap();
        assert_eq!(
            run("PostToolUse"),
            "",
            "later mail waits for the turn to end"
        );
        assert_eq!(run("Stop"), "mail-hook Stop\n");
        std::fs::write(mail.join("term_a.now"), "").unwrap();
        assert_eq!(run("PostToolUse"), "mail-hook PostToolUse\n");
    }

    #[test]
    fn markers_match_what_each_event_takes() {
        assert_eq!(marker("PostToolUse"), "now");
        for event in ["Stop", "UserPromptSubmit", "SessionStart"] {
            assert_eq!(marker(event), "any");
        }
    }
}
