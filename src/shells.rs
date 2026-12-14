//! Bare-shell inventory and pane-only cleanup. Missing agent metadata is never evidence.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::orca::{OrcaClient, Terminal};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shell {
    pub handle: String,
    pub worktree: String,
    pub title: Option<String>,
    pub pty_id: String,
    pub incarnation_id: String,
    pub shell_pid: u32,
    pub tty: String,
}

#[derive(Debug)]
struct Process {
    pid: u32,
    parent: u32,
    group: i64,
    foreground: i64,
    tty: String,
    state: String,
    command: String,
    args: Vec<String>,
}

fn processes(text: &str) -> Result<Vec<Process>, String> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut f = line.split_whitespace();
            let mut next = || f.next().ok_or("incomplete process row");
            Ok(Process {
                pid: next()?.parse().map_err(|_| "invalid pid")?,
                parent: next()?.parse().map_err(|_| "invalid parent pid")?,
                group: next()?.parse().map_err(|_| "invalid process group")?,
                foreground: next()?.parse().map_err(|_| "invalid foreground group")?,
                tty: next()?.into(),
                state: next()?.into(),
                command: next()?.into(),
                args: f.map(str::to_owned).collect(),
            })
        })
        .collect()
}

fn shell_process(root: u32, ps: &[Process]) -> Option<&Process> {
    let root = ps.iter().find(|p| p.pid == root)?;
    fn name(p: &Process) -> &str {
        Path::new(&p.command)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
    }
    let shell = if name(root) == "login" {
        let mut children = ps.iter().filter(|p| p.parent == root.pid);
        let child = children.next()?;
        if children.next().is_some() {
            return None;
        }
        child
    } else {
        root
    };
    if !matches!(name(shell), "zsh" | "bash" | "sh" | "fish" | "dash" | "ksh")
        || shell.tty == "??"
        || shell.tty == "?"
        || shell.group <= 0
        || shell.group != shell.foreground
        || root.foreground != shell.foreground
        || shell.state.contains(['T', 'Z', 'X'])
        || shell.args.is_empty()
        || shell.args.iter().skip(1).any(|a| {
            !matches!(
                a.as_str(),
                "-l" | "-i" | "-il" | "-li" | "--login" | "--interactive"
            )
        })
    {
        return None;
    }
    // Include detached/reparented jobs on this tty, and children with a different tty.
    if ps.iter().any(|p| {
        p.pid != root.pid && p.pid != shell.pid && (p.tty == shell.tty || p.parent == shell.pid)
    }) {
        return None;
    }
    Some(shell)
}

#[derive(Deserialize)]
struct Diagnostics {
    worktrees: Vec<Worktree>,
}
#[derive(Deserialize)]
struct Worktree {
    sessions: Vec<Session>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    session_id: String,
    pid: u32,
}

/// Strict read: an unreadable/corrupt parking file must block cleanup, not unpark everyone.
fn parked() -> Result<BTreeSet<String>, String> {
    let path = crate::park::Parking::default_path();
    let entries: Vec<crate::park::ParkedAgent> = match std::fs::read(&path) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|e| format!("reading parked agents: {e}"))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("reading parked agents: {e}")),
    };
    Ok(entries.into_iter().map(|e| e.handle).collect())
}

fn classify(
    terminals: &[Terminal],
    roots: &BTreeMap<String, u32>,
    ps: &[Process],
    parked: &BTreeSet<String>,
) -> Vec<Shell> {
    terminals
        .iter()
        .filter_map(|t| {
            if !t.connected
                || !t.writable
                || t.execution_host_id.as_deref() != Some("local")
                || parked.contains(&t.handle)
                || t.title
                    .as_deref()
                    .is_some_and(|s| s.to_lowercase().contains("setup"))
            {
                return None;
            }
            let pty = t.pty_id.as_ref()?;
            let incarnation = t.incarnation_id.as_ref().filter(|s| !s.is_empty())?;
            let worktree = t.worktree_id.as_ref().filter(|s| !s.is_empty())?;
            let shell = shell_process(*roots.get(pty)?, ps)?;
            Some(Shell {
                handle: t.handle.clone(),
                worktree: worktree.clone(),
                title: t.title.clone(),
                pty_id: pty.clone(),
                incarnation_id: incarnation.clone(),
                shell_pid: shell.pid,
                tty: shell.tty.clone(),
            })
        })
        .collect()
}

pub trait ShellIo {
    fn scan(&mut self) -> Result<Vec<Shell>, String>;
    fn close_pane(&mut self, handle: &str) -> Result<(), String>;
}

impl OrcaClient {
    pub(crate) fn scan_shells(&self, launching: Option<&str>) -> Result<Vec<Shell>, String> {
        let terminals = terminals(self)?;
        let diagnostics: Diagnostics = self
            .call(&["diagnostics", "memory"])
            .map_err(|e| e.to_string())?;
        let output = Command::new("ps")
            .args(["-axo", "pid=,ppid=,pgid=,tpgid=,tty=,stat=,comm=,args="])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err("process scan failed".into());
        }
        let ps = processes(&String::from_utf8(output.stdout).map_err(|e| e.to_string())?)?;
        let roots = diagnostics
            .worktrees
            .into_iter()
            .flat_map(|w| w.sessions)
            .map(|s| (s.session_id, s.pid))
            .collect();
        let mut protected = parked()?;
        for t in &terminals {
            if Some(t.handle.as_str()) != launching && launch_reserved(&t.handle)? {
                protected.insert(t.handle.clone());
            }
        }
        Ok(classify(&terminals, &roots, &ps, &protected))
    }
}

impl ShellIo for OrcaClient {
    fn scan(&mut self) -> Result<Vec<Shell>, String> {
        self.scan_shells(None)
    }
    fn close_pane(&mut self, handle: &str) -> Result<(), String> {
        let receipt = self
            .terminal_close(handle, false)
            .map_err(|e| e.to_string())?;
        if matches!(
            receipt.pty_stop_verdict.as_deref(),
            Some("live" | "unverifiable")
        ) {
            return Err(receipt.summary());
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct Closure {
    pub shell: Shell,
    pub closed: bool,
    pub reason: String,
}

/// Recheck every selected pane immediately before closing; never close a whole split tab.
pub fn close(io: &mut dyn ShellIo, selected: &[Shell]) -> Vec<Closure> {
    selected
        .iter()
        .map(|shell| {
            let result = io.scan().and_then(|fresh| {
                if !fresh.iter().any(|s| s == shell) {
                    return Err("no longer the same unparked bare shell; kept".into());
                }
                io.close_pane(&shell.handle)
            });
            Closure {
                shell: shell.clone(),
                closed: result.is_ok(),
                reason: result
                    .err()
                    .unwrap_or_else(|| "closed bare shell pane".into()),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    const BARE: &str =
        "10 1 10 11 ttys001 Ss /usr/bin/login login -pf user\n11 10 11 11 ttys001 S+ /bin/zsh -zsh";
    fn terminal() -> Terminal {
        Terminal {
            handle: "t".into(),
            pty_id: Some("p".into()),
            incarnation_id: Some("i".into()),
            worktree_id: Some("w".into()),
            execution_host_id: Some("local".into()),
            connected: true,
            writable: true,
            ..Default::default()
        }
    }
    fn inventory(text: &str) -> Vec<Shell> {
        classify(
            &[terminal()],
            &BTreeMap::from([("p".into(), 10)]),
            &processes(text).unwrap(),
            &BTreeSet::new(),
        )
    }
    #[test]
    fn only_a_foreground_interactive_shell_with_no_jobs_is_empty() {
        assert_eq!(inventory(BARE).len(), 1);
        for child in [
            "12 11 12 12 ttys001 S+ /usr/bin/vim vim",
            "12 11 12 11 ttys001 S /bin/sleep sleep 100",
            "12 11 12 11 ttys001 T /bin/claude claude",
            "12 1 12 11 ttys001 S /bin/job job",
            "12 11 12 12 ttys002 S+ /bin/codex codex",
        ] {
            assert!(inventory(&format!("{BARE}\n{child}")).is_empty(), "{child}");
        }
        for text in [
            BARE.replace("-zsh", "zsh script.sh"),
            BARE.replace("11 11 ttys001", "11 99 ttys001"),
            BARE.replace("S+", "T"),
            BARE.replace("ttys001", "??"),
        ] {
            assert!(inventory(&text).is_empty(), "{text}");
        }
    }
    #[test]
    fn unknown_remote_setup_and_parked_are_not_candidates() {
        let roots = BTreeMap::from([("p".into(), 10)]);
        let ps = processes(BARE).unwrap();
        let mut t = terminal();
        assert!(classify(&[t.clone()], &roots, &ps, &BTreeSet::from(["t".into()])).is_empty());
        t.execution_host_id = Some("remote".into());
        assert!(classify(&[t.clone()], &roots, &ps, &BTreeSet::new()).is_empty());
        t = terminal();
        t.title = Some("Setup".into());
        assert!(classify(&[t], &roots, &ps, &BTreeSet::new()).is_empty());
        assert!(classify(&[terminal()], &BTreeMap::new(), &ps, &BTreeSet::new()).is_empty());
    }
    struct Fake {
        fresh: Result<Vec<Shell>, String>,
        closed: Vec<String>,
    }
    impl ShellIo for Fake {
        fn scan(&mut self) -> Result<Vec<Shell>, String> {
            self.fresh.clone()
        }
        fn close_pane(&mut self, h: &str) -> Result<(), String> {
            self.closed.push(h.into());
            Ok(())
        }
    }
    #[test]
    fn close_rechecks_processes_parking_and_incarnation_and_only_closes_named_pane() {
        let selected = inventory(BARE);
        let mut replacement = selected.clone();
        replacement[0].incarnation_id = "new".into();
        for fresh in [Ok(vec![]), Err("scan failed".into()), Ok(replacement)] {
            let mut io = Fake {
                fresh,
                closed: vec![],
            };
            assert!(!close(&mut io, &selected)[0].closed);
            assert!(io.closed.is_empty());
        }
        let mut io = Fake {
            fresh: Ok(selected.clone()),
            closed: vec![],
        };
        assert!(close(&mut io, &selected)[0].closed);
        assert_eq!(io.closed, ["t"]);
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Owned {
    handle: String,
    pty_id: Option<String>,
    incarnation_id: Option<String>,
    #[serde(default)]
    root_pid: Option<u32>,
    /// Agent exits return here; only an explicit clean_shells may close this live shell.
    #[serde(default)]
    keep_shell: bool,
    at_ms: i64,
}

fn owned_dir() -> std::path::PathBuf {
    crate::claude::hook::data_dir().join("owned-terminals")
}
fn owned_path(handle: &str) -> Result<std::path::PathBuf, String> {
    if handle.is_empty()
        || !handle
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("invalid terminal handle".into());
    }
    Ok(owned_dir().join(format!("{handle}.json")))
}

/// Called after a spawn settles. Existing/reused agent terminals never reach this path.
pub fn track(
    client: &OrcaClient,
    handle: Option<&str>,
    startup_worktree: Option<&str>,
    keep_shell: bool,
) -> Result<(), String> {
    if handle.is_none() && startup_worktree.is_none() {
        return Ok(());
    }
    let terminals = terminals(client)?;
    let diagnostics: Diagnostics = client
        .call(&["diagnostics", "memory"])
        .map_err(|e| e.to_string())?;
    let roots: BTreeMap<_, _> = diagnostics
        .worktrees
        .into_iter()
        .flat_map(|w| w.sessions)
        .map(|s| (s.session_id, s.pid))
        .collect();
    std::fs::create_dir_all(owned_dir()).map_err(|e| e.to_string())?;
    for terminal in terminals.into_iter().filter(|t| {
        Some(t.handle.as_str()) == handle
            || startup_worktree.is_some_and(|w| t.worktree_id.as_deref() == Some(w))
    }) {
        // Enroll terminals from this newly created worktree even while initialization is
        // busy; the sweeper must later prove them bare before it can close anything.
        if terminal.execution_host_id.as_deref() != Some("local")
            || terminal
                .title
                .as_deref()
                .is_some_and(|s| s.to_lowercase().contains("setup"))
        {
            continue;
        }
        let path = owned_path(&terminal.handle)?;
        let previous = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Owned>(&bytes).ok())
            .filter(|p| p.pty_id == terminal.pty_id && p.incarnation_id == terminal.incarnation_id);
        let root_pid = terminal
            .pty_id
            .as_ref()
            .and_then(|p| roots.get(p).copied())
            .or_else(|| previous.as_ref().and_then(|p| p.root_pid));
        let bytes = serde_json::to_vec(&Owned {
            root_pid,
            keep_shell: (keep_shell && handle == Some(terminal.handle.as_str()))
                || previous.is_some_and(|p| p.keep_shell),
            handle: terminal.handle,
            pty_id: terminal.pty_id,
            incarnation_id: terminal.incarnation_id,
            at_ms: crate::control::server::now_ms(),
        })
        .map_err(|e| e.to_string())?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, bytes)
            .and_then(|_| std::fs::rename(&tmp, &path))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Only Stronghold-owned terminals are swept automatically; pre-existing shells need clean_shells.
/// Two consecutive scans and a grace period keep startup/transition shells from being closed.
#[derive(Default)]
pub struct Sweeper {
    previous: Vec<Shell>,
}
impl Sweeper {
    pub fn tick(&mut self, client: &mut OrcaClient) -> Result<(), String> {
        discover_startup_shells(client)?;
        let entries = match std::fs::read_dir(owned_dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        let owned: Vec<_> = entries
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .map(|e| {
                std::fs::read(e.path())
                    .map_err(|e| e.to_string())
                    .and_then(|b| {
                        serde_json::from_slice::<Owned>(&b)
                            .map(|o| (e.path(), o))
                            .map_err(|e| e.to_string())
                    })
            })
            .collect::<Result<_, _>>()?;
        if owned.is_empty() {
            self.previous.clear();
            return Ok(());
        }
        let terminals = terminals(client)?;
        let now = crate::control::server::now_ms();
        let shells = client.scan()?;
        let mut selected = Vec::new();
        for (path, owner) in owned {
            let same = terminals.iter().any(|t| {
                t.handle == owner.handle
                    && t.pty_id == owner.pty_id
                    && t.incarnation_id == owner.incarnation_id
            });
            if !same {
                std::fs::remove_file(path).map_err(|e| e.to_string())?;
                continue;
            }
            if now.saturating_sub(owner.at_ms) >= 30_000
                && terminals
                    .iter()
                    .any(|t| t.handle == owner.handle && !t.connected && !t.writable)
                && close_exited(client, &owner.handle)?
            {
                std::fs::remove_file(path).map_err(|e| e.to_string())?;
                continue;
            }
            if let Some(shell) = owned_shell(&owner, &shells, &self.previous, now) {
                selected.push(shell.clone());
            }
        }
        self.previous = shells;
        for outcome in close(client, &selected) {
            log::info!(
                "owned terminal cleanup: {}: {}",
                outcome.shell.handle,
                outcome.reason
            );
            if outcome.closed {
                let _ = std::fs::remove_file(owned_path(&outcome.shell.handle)?);
            }
        }
        Ok(())
    }
}

fn launch_reserved(handle: &str) -> Result<bool, String> {
    match std::fs::read(owned_path(handle)?.with_extension("launching")) {
        Ok(bytes) => {
            let at: i64 = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            Ok(crate::control::server::now_ms().saturating_sub(at) < 10 * 60_000)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

pub(crate) fn reserve_launch(client: &OrcaClient, handle: &str) -> Result<(), String> {
    track(client, Some(handle), None, true)?;
    std::fs::write(
        owned_path(handle)?.with_extension("launching"),
        serde_json::to_vec(&crate::control::server::now_ms()).unwrap(),
    )
    .map_err(|e| e.to_string())
}

pub(crate) fn release_launch(handle: &str) -> Result<(), String> {
    match std::fs::remove_file(owned_path(handle)?.with_extension("launching")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[derive(Serialize, Deserialize)]
struct StartupWorktree {
    id: String,
    until_ms: i64,
}
fn startup_dir() -> std::path::PathBuf {
    owned_dir().join("startup-worktrees")
}

pub(crate) fn track_startup_worktree(id: &str) -> Result<(), String> {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut hash);
    std::fs::create_dir_all(startup_dir()).map_err(|e| e.to_string())?;
    let path = startup_dir().join(format!("{:x}.json", hash.finish()));
    let bytes = serde_json::to_vec(&StartupWorktree {
        id: id.into(),
        until_ms: crate::control::server::now_ms() + 120_000,
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

fn discover_startup_shells(client: &mut OrcaClient) -> Result<(), String> {
    let entries = match std::fs::read_dir(startup_dir()) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let now = crate::control::server::now_ms();
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        let record: StartupWorktree =
            serde_json::from_slice(&std::fs::read(&path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if now > record.until_ms {
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
            continue;
        }
        for terminal in terminals(client)?
            .into_iter()
            .filter(|t| t.worktree_id.as_deref() == Some(record.id.as_str()))
        {
            if !owned_path(&terminal.handle)?.exists() {
                track(client, Some(&terminal.handle), None, false)?;
            }
        }
    }
    Ok(())
}

fn owned_shell<'a>(
    owner: &Owned,
    shells: &'a [Shell],
    previous: &[Shell],
    now: i64,
) -> Option<&'a Shell> {
    if owner.keep_shell || now.saturating_sub(owner.at_ms) < 30_000 {
        return None;
    }
    shells.iter().find(|s| {
        s.handle == owner.handle
            && Some(&s.pty_id) == owner.pty_id.as_ref()
            && Some(&s.incarnation_id) == owner.incarnation_id.as_ref()
            && previous.contains(s)
    })
}

#[cfg(test)]
mod managed_tests {
    use super::*;
    #[test]
    fn exited_owned_agent_requires_two_bare_scans_grace_and_same_incarnation() {
        let shell = Shell {
            handle: "t".into(),
            worktree: "w".into(),
            title: None,
            pty_id: "p".into(),
            incarnation_id: "i".into(),
            shell_pid: 10,
            tty: "ttys001".into(),
        };
        let owner = Owned {
            handle: "t".into(),
            pty_id: Some("p".into()),
            incarnation_id: Some("i".into()),
            root_pid: Some(9),
            keep_shell: false,
            at_ms: 0,
        };
        let shells = vec![shell.clone()];
        assert!(owned_shell(&owner, &shells, &[], 60_000).is_none());
        assert!(owned_shell(&owner, &shells, &shells, 10_000).is_none());
        assert!(owned_shell(&owner, &[], &shells, 60_000).is_none());
        assert!(owned_shell(&owner, &shells, &shells, 60_000).is_some());
        // The policy survives app restarts and repeated scans after an agent exits.
        let kept = Owned {
            keep_shell: true,
            ..owner
        };
        let kept: Owned = serde_json::from_slice(&serde_json::to_vec(&kept).unwrap()).unwrap();
        assert!(owned_shell(&kept, &shells, &shells, 60_000).is_none());
        let owner = Owned {
            keep_shell: false,
            ..kept
        };
        let mut changed = shell;
        changed.incarnation_id = "replacement".into();
        assert!(owned_shell(&owner, &[changed.clone()], &[changed], 60_000).is_none());
    }
}

/// An exec'ed CLI can leave an exited Orca pane. Only close it when its owned login PID
/// is gone, both current metadata and a fresh terminal read say exited, and it is unparked.
pub(crate) fn close_exited(client: &OrcaClient, handle: &str) -> Result<bool, String> {
    let path = owned_path(handle)?;
    let owner: Owned = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.to_string()),
    };
    let Some(pid) = owner.root_pid else {
        return Ok(false);
    };
    let terminals = terminals(client)?;
    let Some(t) = terminals.iter().find(|t| t.handle == handle) else {
        return Ok(true);
    };
    if !exited_identity(&owner, t) || parked()?.contains(handle) || launch_reserved(handle)? {
        return Ok(false);
    }
    if client
        .terminal_read_screen(handle)
        .map_err(|e| e.to_string())?
        .status
        != Some(crate::orca::TerminalStatus::Exited)
    {
        return Ok(false);
    }
    let ps = Command::new("ps")
        .args(["-axo", "pid="])
        .output()
        .map_err(|e| e.to_string())?;
    if !ps.status.success() {
        return Err("could not verify exited login PID".into());
    }
    let pids = String::from_utf8(ps.stdout)
        .map_err(|e| e.to_string())?
        .split_whitespace()
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if pids.contains(&pid) {
        return Ok(false);
    }
    client.clone().close_pane(handle)?;
    log::info!("owned terminal cleanup: {handle}: closed exited pane (login PID {pid} gone)");
    Ok(true)
}

fn exited_identity(owner: &Owned, t: &Terminal) -> bool {
    owner.root_pid.is_some()
        && !t.connected
        && !t.writable
        && t.execution_host_id.as_deref() == Some("local")
        && t.handle == owner.handle
        && t.pty_id == owner.pty_id
        && t.incarnation_id == owner.incarnation_id
        && owner.pty_id.is_some()
        && owner.incarnation_id.is_some()
}

#[cfg(test)]
mod exited_tests {
    use super::*;
    #[test]
    fn only_the_owned_disconnected_local_incarnation_can_be_closed_as_exited() {
        let owner = Owned {
            handle: "owned".into(),
            pty_id: Some("p".into()),
            incarnation_id: Some("i".into()),
            root_pid: Some(99),
            keep_shell: false,
            at_ms: 0,
        };
        let t = Terminal {
            handle: "owned".into(),
            pty_id: Some("p".into()),
            incarnation_id: Some("i".into()),
            execution_host_id: Some("local".into()),
            ..Default::default()
        };
        assert!(exited_identity(&owner, &t));
        for changed in [
            Terminal {
                connected: true,
                ..t.clone()
            },
            Terminal {
                writable: true,
                ..t.clone()
            },
            Terminal {
                incarnation_id: Some("new".into()),
                ..t.clone()
            },
            Terminal {
                execution_host_id: Some("remote".into()),
                ..t.clone()
            },
        ] {
            assert!(!exited_identity(&owner, &changed));
        }
        assert!(!exited_identity(
            &Owned {
                root_pid: None,
                ..owner
            },
            &t
        ));
    }
}

fn terminals(client: &OrcaClient) -> Result<Vec<Terminal>, String> {
    let list = client.terminal_list().map_err(|e| e.to_string())?;
    if list.truncated
        || list
            .total_count
            .is_some_and(|n| n > list.terminals.len() as u64)
    {
        return Err("Orca terminal list is incomplete; cleanup refused".into());
    }
    Ok(list.terminals)
}
