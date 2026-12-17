//! PTY-scoped process evidence, independent of Orca's pane metadata and Claude's install path.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::{AgentIdentity, OrcaClient, OrcaError, Terminal};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AgentProcess {
    #[default]
    Unknown,
    Absent,
    Running {
        agent: AgentIdentity,
        foreground: bool,
    },
}

impl AgentProcess {
    pub fn agent(&self) -> Option<&AgentIdentity> {
        match self {
            Self::Running { agent, .. } => Some(agent),
            _ => None,
        }
    }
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

struct Process {
    pid: u32,
    parent: u32,
    group: i64,
    foreground_group: i64,
    command: String,
}

fn parse_processes(text: &str) -> Vec<Process> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some(Process {
                pid: fields.next()?.parse().ok()?,
                parent: fields.next()?.parse().ok()?,
                group: fields.next()?.parse().ok()?,
                foreground_group: fields.next()?.parse().ok()?,
                command: fields.collect::<Vec<_>>().join(" "),
            })
        })
        .collect()
}

fn identity(command: &str) -> Option<AgentIdentity> {
    let path = Path::new(command.strip_suffix(" (deleted)").unwrap_or(command));
    match path.file_name()?.to_str()? {
        "claude" => Some(AgentIdentity::Claude),
        "codex" => Some(AgentIdentity::Codex),
        version
            if path.parent()?.ends_with("claude/versions")
                && version.split('.').count() >= 3
                && version.chars().all(|c| c.is_ascii_digit() || c == '.') =>
        {
            Some(AgentIdentity::Claude)
        }
        _ => None,
    }
}

#[cfg(test)]
fn presence(root: u32, processes: &[Process]) -> AgentProcess {
    observation(root, processes).0
}

pub type Observation = (AgentProcess, Option<i64>);

#[cfg(target_os = "macos")]
fn started_ms(pid: u32) -> Option<i64> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of_val(&info) as i32;
    // SAFETY: the buffer matches PROC_PIDTBSDINFO and is used only after a full write.
    let info = unsafe {
        if libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        ) != size
        {
            return None;
        }
        info.assume_init()
    };
    (info.pbi_pid == pid)
        .then_some((info.pbi_start_tvsec * 1000 + info.pbi_start_tvusec / 1000) as i64)
}

#[cfg(not(target_os = "macos"))]
fn started_ms(_: u32) -> Option<i64> {
    None
}

fn observation(root: u32, processes: &[Process]) -> Observation {
    let Some(root_process) = processes.iter().find(|p| p.pid == root) else {
        return (AgentProcess::Unknown, None);
    };
    let mut descendants = BTreeSet::from([root]);
    loop {
        let before = descendants.len();
        for p in processes {
            if descendants.contains(&p.parent) {
                descendants.insert(p.pid);
            }
        }
        if descendants.len() == before {
            break;
        }
    }
    processes
        .iter()
        .filter(|p| descendants.contains(&p.pid))
        .filter_map(|p| {
            identity(&p.command).map(|agent| {
                (
                    p.pid,
                    agent,
                    p.group > 0
                        && p.group == root_process.foreground_group
                        && p.foreground_group == root_process.foreground_group,
                )
            })
        })
        .max_by_key(|(_, _, foreground)| *foreground)
        .map_or((AgentProcess::Absent, None), |(pid, agent, foreground)| {
            (AgentProcess::Running { agent, foreground }, started_ms(pid))
        })
}

/// How many agent processes (Claude or Codex) are `pid` or above it: two or more means the
/// agent at `pid` runs inside another agent's session.
pub fn agents_above(pid: u32) -> std::io::Result<usize> {
    let output = Command::new("ps")
        .args(["-axo", "pid=,ppid=,pgid=,tpgid=,comm="])
        .output()?;
    if !output.status.success() {
        return Err(std::io::Error::other("process scan failed"));
    }
    Ok(count_agents_above(
        pid,
        &parse_processes(&String::from_utf8_lossy(&output.stdout)),
    ))
}

fn count_agents_above(pid: u32, processes: &[Process]) -> usize {
    let mut agents = 0;
    let mut seen = BTreeSet::new();
    let mut at = pid;
    while seen.insert(at) {
        let Some(process) = processes.iter().find(|p| p.pid == at) else {
            break;
        };
        agents += usize::from(identity(&process.command).is_some());
        at = process.parent;
    }
    agents
}

impl OrcaClient {
    /// One host sweep, used on the slow poll cadence. Remote PIDs are never compared to local PIDs.
    pub fn agent_processes(
        &self,
        terminals: &[Terminal],
    ) -> Result<BTreeMap<String, AgentProcess>, OrcaError> {
        Ok(self
            .agent_observations(terminals)?
            .into_iter()
            .map(|(h, (p, _))| (h, p))
            .collect())
    }

    pub fn agent_observations(
        &self,
        terminals: &[Terminal],
    ) -> Result<BTreeMap<String, Observation>, OrcaError> {
        let diagnostics: Diagnostics = self.call(&["diagnostics", "memory"])?;
        let output = Command::new("ps")
            .args(["-axo", "pid=,ppid=,pgid=,tpgid=,comm="])
            .output()?;
        if !output.status.success() {
            return Err(std::io::Error::other("agent process scan failed").into());
        }
        let processes = parse_processes(&String::from_utf8_lossy(&output.stdout));
        let roots: BTreeMap<_, _> = diagnostics
            .worktrees
            .into_iter()
            .flat_map(|w| w.sessions)
            .map(|s| (s.session_id, s.pid))
            .collect();
        Ok(terminals
            .iter()
            .filter(|t| t.execution_host_id.as_deref() == Some("local"))
            .filter_map(|t| {
                let root = roots.get(t.pty_id.as_deref()?)?;
                Some((t.handle.clone(), observation(*root, &processes)))
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_update_paths_and_deleted_binaries_keep_identity() {
        for command in [
            "claude",
            "/home/u/.local/bin/claude",
            "/home/u/.local/share/claude/versions/2.1.300",
            "/home/u/.local/share/claude/versions/2.1.301 (deleted)",
        ] {
            let ps = parse_processes(&format!(
                "1 0 1 3 /usr/bin/login\n2 1 2 3 /bin/zsh\n3 2 3 3 {command}"
            ));
            assert_eq!(
                presence(1, &ps),
                AgentProcess::Running {
                    agent: AgentIdentity::Claude,
                    foreground: true
                }
            );
        }
        assert_eq!(identity("/tmp/2.1.300"), None);
        assert_eq!(identity("claude-helper"), None);
    }

    #[test]
    fn agents_above_count_the_session_an_agent_was_started_in() {
        let ps = parse_processes(
            "1 0 1 1 /sbin/launchd\n2 1 2 2 /bin/zsh\n3 2 3 3 claude\n\
             4 3 4 4 /bin/zsh\n5 4 5 5 codex\n6 5 6 6 /bin/sh",
        );
        assert_eq!(count_agents_above(3, &ps), 1);
        assert_eq!(count_agents_above(5, &ps), 2);
        assert_eq!(count_agents_above(6, &ps), 2);
        assert_eq!(count_agents_above(2, &ps), 0);
        assert_eq!(count_agents_above(99, &ps), 0);
    }

    #[test]
    fn child_with_its_own_foreground_tty_cannot_receive_parent_input() {
        let ps = parse_processes("1 0 1 2 /usr/bin/login\n2 1 2 2 /bin/zsh\n3 2 3 3 claude");
        assert_eq!(
            presence(1, &ps),
            AgentProcess::Running {
                agent: AgentIdentity::Claude,
                foreground: false
            }
        );
    }

    #[test]
    fn exited_background_and_unrelated_agents_are_distinct() {
        let ps = parse_processes("1 0 1 2 /usr/bin/login\n2 1 2 2 /bin/zsh\n3 9 3 3 claude");
        assert_eq!(presence(1, &ps), AgentProcess::Absent);
        assert_eq!(presence(999, &ps), AgentProcess::Unknown);
        let ps = parse_processes("1 0 1 2 /usr/bin/login\n2 1 2 2 /bin/zsh\n3 2 3 2 claude");
        assert_eq!(
            presence(1, &ps),
            AgentProcess::Running {
                agent: AgentIdentity::Claude,
                foreground: false
            }
        );
    }
}
