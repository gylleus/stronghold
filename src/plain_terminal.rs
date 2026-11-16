//! Positive evidence for plain terminals. Titles and a missing agent identity are never
//! evidence. Local Orca terminal PIDs are joined to a fresh process table; saved tab/session
//! metadata and a durable set of previously observed agents veto the classification.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::process::Command;

use serde_json::Value;

use crate::orca::{OrcaClient, Terminal};

pub fn sample(
    client: &OrcaClient,
    data: &crate::clan::ClanData,
) -> Option<BTreeMap<String, String>> {
    let root = directories::BaseDirs::new()?
        .home_dir()
        .join("Library/Application Support/Orca");
    let index: Value =
        serde_json::from_slice(&fs::read(root.join("orca-profile-index.json")).ok()?).ok()?;
    let profile = index["activeProfileId"].as_str()?;
    if profile.is_empty() || profile.contains(['/', '\\']) || matches!(profile, "." | "..") {
        return None;
    }
    // The JSON export can lag behind the authoritative profile database.
    let db = root.join("profiles").join(profile).join("profile-state.db");
    let output = Command::new("/usr/bin/sqlite3")
        .args(["-readonly", "-cmd", ".timeout 1000"])
        .arg(db)
        .arg("SELECT payload FROM profile_state_documents WHERE domain='workspaceSession';")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let workspace: Value = serde_json::from_slice(&output.stdout).ok()?;
    let hooks =
        crate::claude::hook::load_hook_mappings(&crate::claude::hook::default_session_map_path());
    let path = crate::claude::hook::data_dir().join("agent-terminal-history.json");
    fs::create_dir_all(path.parent()?).ok()?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))
        .ok()?;
    lock.try_lock().ok()?;
    let mut history: BTreeSet<String> = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
        Err(_) => return None,
    };
    let before = history.clone();
    let candidates = candidates(data, &workspace, &hooks, &mut history);
    if before != history {
        fs::create_dir_all(path.parent()?).ok()?;
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_vec(&history).ok()?).ok()?;
        fs::rename(temp, &path).ok()?;
    }
    if candidates.is_empty() {
        return Some(BTreeMap::new());
    }
    let memory = client.call_value(&["diagnostics", "memory"]).ok()?;
    let output = Command::new("/bin/ps")
        .args(["-axo", "pid=,ppid=,pgid=,tpgid=,tty=,comm="])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let processes = processes(&String::from_utf8(output.stdout).ok()?);
    let sessions: Vec<_> = memory["worktrees"]
        .as_array()?
        .iter()
        .filter_map(|w| w["sessions"].as_array())
        .flatten()
        .collect();
    let mut commands = BTreeMap::new();
    for terminal in candidates {
        let Some(pty) = terminal.pty_id.as_deref() else {
            continue;
        };
        let mut matching = sessions
            .iter()
            .filter(|s| s["sessionId"].as_str() == Some(pty));
        let Some(session) = matching.next() else {
            continue;
        };
        if matching.next().is_some() {
            continue;
        }
        let Some(pid) = session["pid"].as_i64() else {
            continue;
        };
        if let Some(command) = plain_foreground(&processes, pid) {
            commands.insert(terminal.handle.clone(), command.to_owned());
        }
    }
    Some(commands)
}

fn candidates<'a>(
    data: &'a crate::clan::ClanData,
    workspace: &Value,
    hooks: &crate::claude::HookMappings,
    history: &mut BTreeSet<String>,
) -> Vec<&'a Terminal> {
    let mut candidates = Vec::new();
    for terminal in &data.terminals {
        let recorded = tab_has_agent(workspace, terminal);
        let keys = history_keys(terminal);
        if terminal.agent_identity.is_some()
            || hooks.session_for(terminal).is_some()
            || recorded == Some(true)
            || data.terminal_has_assignment(&terminal.handle)
            || data.agent_history.contains(&terminal.handle)
        {
            history.extend(keys.iter().cloned());
        }
        if recorded == Some(false)
            && !keys.iter().any(|k| history.contains(k))
            && terminal.execution_host_id.as_deref() == Some("local")
            && terminal.connected
            && !terminal.orphaned
        {
            candidates.push(terminal);
        }
    }
    candidates
}

fn history_keys(t: &Terminal) -> Vec<String> {
    let mut keys = vec![t.handle.clone()];
    if let Some(pty) = &t.pty_id {
        keys.push(format!("pty:{pty}"));
    }
    if let Some(tab) = &t.tab_id {
        keys.push(format!("tab:{tab}"));
    }
    keys
}

/// No matching persisted tab means unknown, not an empty history. Protect the entire tab
/// if any of its panes has agent metadata; a false negative here is safer than losing an agent.
fn tab_has_agent(workspace: &Value, terminal: &Terminal) -> Option<bool> {
    let tab_id = terminal.tab_id.as_deref()?;
    let worktree = terminal.worktree_id.as_deref()?;
    let tabs = workspace["tabsByWorktree"][worktree].as_array()?;
    let tab = tabs.iter().find(|t| t["id"].as_str() == Some(tab_id))?;
    if tab["ptyId"].as_str() != terminal.pty_id.as_deref() || terminal.pty_id.is_none() {
        return None;
    }
    let layout = &workspace["terminalLayoutsByTabId"][tab_id];
    let sleeping = &workspace["sleepingAgentSessionsByPaneKey"];
    let unified = workspace["unifiedTabs"][worktree]
        .as_array()
        .and_then(|tabs| tabs.iter().find(|t| t["id"].as_str() == Some(tab_id)));
    Some(
        agent_metadata(tab)
            || unified.is_some_and(agent_metadata)
            || agent_metadata(layout)
            || sleeping.as_object().is_some_and(|m| {
                m.iter()
                    .any(|(key, value)| key.starts_with(&format!("{tab_id}:")) && !value.is_null())
            }),
    )
}

fn agent_metadata(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(key, value)| {
            let key = key.to_ascii_lowercase();
            ((key.contains("agent")
                || key.contains("sessionid")
                || key.contains("resume")
                || key == "aivaulttitle"
                || key == "generatedtitle")
                && !value.is_null()
                && value != ""
                && value != &Value::Bool(false))
                || agent_metadata(value)
        }),
        Value::Array(values) => values.iter().any(agent_metadata),
        _ => false,
    }
}

#[derive(Debug)]
struct Process {
    pid: i64,
    parent: i64,
    group: i64,
    foreground: i64,
    tty: String,
    command: String,
}

fn processes(text: &str) -> Vec<Process> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some(Process {
                pid: fields.next()?.parse().ok()?,
                parent: fields.next()?.parse().ok()?,
                group: fields.next()?.parse().ok()?,
                foreground: fields.next()?.parse().ok()?,
                tty: fields.next()?.to_owned(),
                command: fields.collect::<Vec<_>>().join(" "),
            })
        })
        .collect()
}

fn known_command(command: &str) -> bool {
    matches!(
        command
            .rsplit('/')
            .next()
            .unwrap_or(command)
            .trim_start_matches('-'),
        "sh" | "bash"
            | "zsh"
            | "fish"
            | "dash"
            | "ksh"
            | "cloudflared"
            | "ngrok"
            | "tail"
            | "less"
            | "more"
            | "top"
            | "htop"
            | "btop"
            | "watch"
            | "sleep"
            | "ping"
            | "curl"
            | "wget"
            | "caddy"
            | "nginx"
            | "http-server"
    )
}

fn plain_foreground(processes: &[Process], pid: i64) -> Option<&str> {
    let root = processes.iter().find(|p| p.pid == pid)?;
    if root.foreground <= 0 || root.tty == "??" {
        return None;
    }
    // Reject unknown descendants too: an agent can be waiting on its own shell/tool call.
    let mut descendants = BTreeSet::from([pid]);
    loop {
        let before = descendants.len();
        for p in processes {
            if descendants.contains(&p.parent) {
                descendants.insert(p.pid);
            }
        }
        if before == descendants.len() {
            break;
        }
    }
    if processes.iter().any(|p| {
        descendants.contains(&p.pid)
            && !known_command(&p.command)
            // Orca on macOS roots its PTY at login, above the interactive shell.
            && !(p.pid == pid && p.command == "/usr/bin/login")
    }) {
        return None;
    }
    let foreground: Vec<_> = processes
        .iter()
        .filter(|p| p.tty == root.tty && p.group == root.foreground)
        .collect();
    if foreground.is_empty()
        || foreground
            .iter()
            .any(|p| !descendants.contains(&p.pid) || !known_command(&p.command))
    {
        return None;
    }
    // A pipeline is ambiguous; keep its dwarf.
    (foreground.len() == 1).then(|| foreground[0].command.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_known_foreground_processes_with_known_descendants_are_plain() {
        let shell =
            "10 1 10 20 ttys001 /bin/zsh\n20 10 20 20 ttys001 /opt/homebrew/bin/cloudflared\n";
        assert_eq!(
            plain_foreground(&processes(shell), 10),
            Some("/opt/homebrew/bin/cloudflared")
        );
        let login_shell = format!("1 0 1 20 ttys001 /usr/bin/login\n{shell}");
        assert_eq!(
            plain_foreground(&processes(&login_shell), 1),
            Some("/opt/homebrew/bin/cloudflared")
        );
        assert_eq!(
            plain_foreground(&processes("10 1 10 10 ttys001 /bin/zsh"), 10),
            Some("/bin/zsh")
        );
        for command in [
            "claude",
            "codex",
            "node",
            "python3",
            "2.1.99",
            "custom-agent",
        ] {
            let text = shell.replace("cloudflared", command);
            assert_eq!(plain_foreground(&processes(&text), 10), None, "{command}");
        }
        let agent_waiting_on_tool = format!("{shell}30 10 30 20 ttys001 /bin/claude\n");
        assert_eq!(
            plain_foreground(&processes(&agent_waiting_on_tool), 10),
            None
        );
        assert_eq!(
            plain_foreground(&processes("10 1 10 0 ?? /bin/zsh"), 10),
            None
        );
        assert_eq!(plain_foreground(&processes(shell), 99), None);
    }

    #[test]
    fn saved_session_and_unknown_tab_protect_null_agent_terminals() {
        let t = Terminal {
            handle: "t".into(),
            tab_id: Some("tab".into()),
            worktree_id: Some("w".into()),
            pty_id: Some("pty".into()),
            ..Default::default()
        };
        let mut workspace = json!({"tabsByWorktree": {"w": [{"id":"tab", "ptyId":"pty"}]}});
        assert_eq!(tab_has_agent(&workspace, &t), Some(false));
        workspace["tabsByWorktree"]["w"][0]["aiVaultTitle"] =
            json!({"agent":"claude", "sessionId":"old-session"});
        assert_eq!(tab_has_agent(&workspace, &t), Some(true));
        assert_eq!(tab_has_agent(&json!({}), &t), None);
        workspace["tabsByWorktree"]["w"][0]["ptyId"] = json!("other-pane");
        assert_eq!(tab_has_agent(&workspace, &t), None);
    }

    #[test]
    fn an_observed_agent_never_becomes_a_candidate_after_exit_or_restart() {
        let mut data = crate::clan::ClanData::default();
        data.terminals.push(Terminal {
            handle: "old".into(),
            pty_id: Some("pty".into()),
            tab_id: Some("tab".into()),
            worktree_id: Some("w".into()),
            connected: true,
            execution_host_id: Some("local".into()),
            ..Default::default()
        });
        let workspace = json!({"tabsByWorktree": {"w": [{"id":"tab", "ptyId":"pty"}]}});
        let hooks = crate::claude::HookMappings::default();
        let mut history = BTreeSet::new();
        assert_eq!(candidates(&data, &workspace, &hooks, &mut history).len(), 1);
        data.terminals[0].agent_identity = Some(crate::orca::AgentIdentity::Claude);
        assert!(candidates(&data, &workspace, &hooks, &mut history).is_empty());
        let mut history = serde_json::from_slice(&serde_json::to_vec(&history).unwrap()).unwrap();
        data.terminals[0].agent_identity = None;
        data.terminals[0].handle = "new".into();
        assert!(candidates(&data, &workspace, &hooks, &mut history).is_empty());
    }
}

/// Positive proof for a recovery pane: a login and its one foreground shell, with no jobs.
/// Saved agent metadata deliberately does not veto this process-only check.
pub(crate) fn recovery_bare(
    client: &OrcaClient,
    terminals: &[Terminal],
) -> Option<BTreeSet<String>> {
    let memory = client.call_value(&["diagnostics", "memory"]).ok()?;
    let out = Command::new("/bin/ps")
        .args(["-axo", "pid=,ppid=,pgid=,tpgid=,tty=,comm="])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let processes = processes(&String::from_utf8(out.stdout).ok()?);
    let sessions: Vec<_> = memory["worktrees"]
        .as_array()?
        .iter()
        .filter_map(|w| w["sessions"].as_array())
        .flatten()
        .collect();
    Some(
        terminals
            .iter()
            .filter(|t| t.execution_host_id.as_deref() == Some("local") && t.connected)
            .filter_map(|t| {
                let pty = t.pty_id.as_deref()?;
                let mut matches = sessions
                    .iter()
                    .filter(|s| s["sessionId"].as_str() == Some(pty));
                let pid = matches.next()?["pid"].as_i64()?;
                (matches.next().is_none() && recovery_shell(&processes, pid))
                    .then(|| t.handle.clone())
            })
            .collect(),
    )
}

fn recovery_shell(processes: &[Process], pid: i64) -> bool {
    let Some(command) = plain_foreground(processes, pid) else {
        return false;
    };
    let shell = |c: &str| {
        matches!(
            c.rsplit('/').next().unwrap_or(c).trim_start_matches('-'),
            "sh" | "bash" | "zsh" | "fish" | "dash" | "ksh"
        )
    };
    if !shell(command) {
        return false;
    }
    let Some(root) = processes.iter().find(|p| p.pid == pid) else {
        return false;
    };
    let children: Vec<_> = processes.iter().filter(|p| p.parent == pid).collect();
    if shell(&root.command) {
        return children.is_empty();
    }
    root.command == "/usr/bin/login"
        && children.len() == 1
        && shell(&children[0].command)
        && !processes.iter().any(|p| p.parent == children[0].pid)
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    #[test]
    fn only_an_idle_shell_without_jobs_can_be_ignored() {
        let base = "1 0 1 2 ttys1 /usr/bin/login\n2 1 2 2 ttys1 /bin/zsh\n";
        assert!(recovery_shell(&processes(base), 1));
        assert!(!recovery_shell(
            &processes(&base.replace("/bin/zsh", "/usr/bin/tail")),
            1
        ));
        assert!(!recovery_shell(
            &processes(&format!("{base}3 2 3 2 ttys1 /bin/sleep\n")),
            1
        ));
        assert!(!recovery_shell(
            &processes(&format!("{base}3 2 2 2 ttys1 /bin/zsh\n")),
            1
        ));
        assert!(recovery_shell(&processes("2 0 2 2 ttys1 /bin/zsh"), 2));
    }
}
