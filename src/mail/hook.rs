//! `stronghold mail-hook <Event>`: the agent hook that hands a dwarf its mail. Claude and Codex
//! send the same payload and read the same output, so one command serves both.
//!
//! The hook must never break the agent: any failure prints the empty answer and exits 0.

use super::{Mailbox, Point};
use serde_json::{Value, json};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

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

/// How long a hook waits for a box another process holds; the mail then waits for the next hook.
const LOCK_WAIT: Duration = Duration::from_secs(3);

/// Marks the mail `event` delivers from `handle`'s box in `dir` delivered and writes it to
/// `out`, putting it back if the answer can't be written. Returns whether it answered (or tried
/// to: after a failed write nothing more may be written). Marking first means a `Stop` that
/// can't record its delivery never blocks the turn again with the same mail.
pub fn deliver(
    dir: &Path,
    handle: &str,
    event: &str,
    payload: &Value,
    now: i64,
    out: &mut impl Write,
) -> io::Result<bool> {
    // A Claude subagent's tool calls carry its id; its context isn't the dwarf's.
    let Some(point) = point(event).filter(|_| payload.get("agent_id").is_none()) else {
        return Ok(false);
    };
    let mut mailbox = Mailbox::open_within(dir, handle, LOCK_WAIT)?;
    let (ids, more) = mailbox.due(point);
    if ids.is_empty() {
        mailbox.refresh_markers()?;
        return Ok(false);
    }
    let due = mailbox.deliver(&ids, point, payload["session_id"].as_str(), now)?;
    let answer = output(event, Some(&super::render(&due, more))).unwrap_or_default();
    if let Err(e) = writeln!(out, "{answer}").and_then(|()| out.flush()) {
        eprintln!("stronghold mail-hook: answering: {e}");
        if let Err(e) = mailbox.undeliver(&ids, now) {
            eprintln!("stronghold mail-hook: putting the mail back: {e}");
        }
    }
    Ok(true)
}

/// Seconds an agent waits for the hook; it only ever waits on one box's lock.
const TIMEOUT_SECS: u64 = 10;
const OURS: &str = " mail-hook ";

/// The fixed shell line for `event`: builtin tests of the box's marker and of Stronghold's
/// binary, starting it only when mail waits, on the same `dir`. Codex trusts a hook by its
/// exact definition, so the line changes only when `dir` or `exe` move.
pub fn command(event: &str, dir: &Path, exe: &Path) -> String {
    let quote = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', r"'\''"));
    let otherwise = if event == "Stop" {
        "echo '{}'"
    } else {
        "exit 0"
    };
    let (dir, exe) = (quote(dir), quote(exe));
    format!(
        "[ -e {dir}/\"${{ORCA_TERMINAL_HANDLE:-}}\".{} ] && [ -x {exe} ] && \
         exec {exe}{OURS}{event} {dir}; {otherwise}",
        marker(event),
    )
}

fn is_ours(hook: &Value) -> bool {
    hook["command"].as_str().is_some_and(|c| c.contains(OURS))
}

/// The binary a mail hook's shell line starts: the single-quoted word after `exec `.
fn exe_in(command: &str) -> Option<PathBuf> {
    let mut rest = command.split_once("exec '")?.1;
    let mut path = String::new();
    loop {
        let (part, after) = rest.split_once('\'')?;
        path.push_str(part);
        match after.strip_prefix(r"\''") {
            Some(next) => {
                path.push('\'');
                rest = next;
            }
            None => return Some(PathBuf::from(path)),
        }
    }
}

/// Whether `settings` (Claude's settings or Codex's `hooks.json`) has a mail hook per event
/// whose binary is still there.
pub fn installed(settings: &Value) -> bool {
    EVENTS.iter().all(|event| {
        settings["hooks"][event]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|group| group["hooks"].as_array())
            .flatten()
            .filter(|h| is_ours(h))
            .filter_map(|h| exe_in(h["command"].as_str()?))
            .any(|exe| exe.is_file())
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
    let _ = io::stdin().take(1 << 20).read_to_string(&mut input);
    let payload: Value = serde_json::from_str(&input).unwrap_or_default();
    let handle = std::env::var("ORCA_TERMINAL_HANDLE").unwrap_or_default();
    // The dir the shell line tested, so the box read is the one whose marker started this.
    let dir = rest.get(1).map(PathBuf::from).or_else(super::default_dir);
    let wrote = match dir {
        // An agent a dwarf started from its shell inherits the dwarf's handle but not its mail.
        Some(dir) if super::valid_name(&handle) && !nested() => deliver(
            &dir,
            &handle,
            event,
            &payload,
            crate::control::server::now_ms(),
            &mut io::stdout().lock(),
        )
        .unwrap_or_else(|e| {
            eprintln!("stronghold mail-hook: {e}");
            false
        }),
        _ => false,
    };
    if !wrote && let Some(out) = output(event, None) {
        println!("{out}");
    }
    Some(Ok(()))
}

/// Whether the agent running this process (its parent) was started inside another agent's
/// session, which inherits the dwarf's handle but not its mail.
pub fn nested() -> bool {
    crate::orca::processes::agents_above(std::os::unix::process::parent_id())
        .is_ok_and(|agents| agents > 1)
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
        let run = |event: &str, payload: &Value| {
            let mut out = Vec::new();
            let wrote = deliver(dir.path(), "term_a", event, payload, 2, &mut out).unwrap();
            assert_eq!(wrote, !out.is_empty());
            (!out.is_empty()).then(|| serde_json::from_slice::<Value>(&out).unwrap())
        };

        assert_eq!(run("PostToolUse", &payload), None);
        assert_eq!(output("PostToolUse", None), None);
        let subagent = json!({"session_id": "s1", "agent_id": "a1"});
        assert_eq!(run("Stop", &subagent), None, "a subagent's turn end");
        let stop = run("Stop", &payload).unwrap();
        assert_eq!(stop["decision"], "block");
        assert!(stop["reason"].as_str().unwrap().contains("from Karl: fyi"));
        assert_eq!(run("Stop", &payload), None, "delivered once");
        let mailbox = Mailbox::open(dir.path(), "term_a").unwrap();
        let delivered = mailbox.messages[0].delivered.as_ref().unwrap();
        assert_eq!(
            (delivered.via.as_str(), delivered.session.as_deref()),
            ("turn_end", Some("s1"))
        );
        drop(mailbox);
        assert_eq!(output("Stop", None), Some(json!({})));
        let context = output("SessionStart", Some("m")).unwrap();
        assert_eq!(
            context["hookSpecificOutput"]["hookEventName"],
            "SessionStart"
        );
        assert_eq!(context["hookSpecificOutput"]["additionalContext"], "m");
        assert_eq!(run("Bogus", &payload), None);
    }

    #[test]
    fn mail_stays_waiting_when_the_answer_cannot_be_written() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        Mailbox::open(dir.path(), "term_a")
            .unwrap()
            .post(Message::new("Karl", None, Deliver::Now, "x", 1))
            .unwrap();
        let payload = json!({});
        assert!(deliver(dir.path(), "term_a", "Stop", &payload, 2, &mut Broken).unwrap());
        assert!(Mailbox::open(dir.path(), "term_a").unwrap().messages[0].waiting());
    }

    #[test]
    fn install_appends_once_keeps_other_hooks_and_updates_in_place() {
        let other = json!({"hooks":[{"type":"command","command":"orca hook"}]});
        let mut settings = json!({"hooks":{"PostToolUse":[other.clone()]}});
        let (dir, exe) = (Path::new("/data/mail"), Path::new("/bin/echo"));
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
        assert!(!installed(&settings), "the binary is gone");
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
        let at = format!(" {}\n", mail.display());
        assert_eq!(run("Stop"), format!("mail-hook Stop{at}"));
        std::fs::write(mail.join("term_a.now"), "").unwrap();
        assert_eq!(run("PostToolUse"), format!("mail-hook PostToolUse{at}"));

        let gone = std::process::Command::new("sh")
            .arg("-c")
            .arg(command("Stop", &mail, Path::new("/gone/stronghold")))
            .env("ORCA_TERMINAL_HANDLE", "term_a")
            .output()
            .unwrap();
        assert!(gone.status.success());
        assert_eq!(gone.stdout, b"{}\n", "a missing binary still answers Stop");
    }

    #[test]
    fn the_binary_is_read_back_from_the_shell_line() {
        let exe = Path::new("/Users/o'neil/bin/stronghold");
        let line = command("Stop", Path::new("/d"), exe);
        assert_eq!(exe_in(&line).as_deref(), Some(exe));
        assert_eq!(exe_in("orca hook"), None);
    }

    #[test]
    fn markers_match_what_each_event_takes() {
        assert_eq!(marker("PostToolUse"), "now");
        for event in ["Stop", "UserPromptSubmit", "SessionStart"] {
            assert_eq!(marker(event), "any");
        }
    }
}
