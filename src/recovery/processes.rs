use crate::orca::{OrcaClient, Terminal};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, Default)]
pub struct Tree {
    pub sampled: bool,
    pub commands: Vec<String>,
    pub cwds: Vec<PathBuf>,
}
#[derive(Debug, Clone, Default)]
pub struct UserProcess {
    pub pid: u32,
    pub command: String,
    pub cwd: Option<PathBuf>,
    pub terminal: Option<String>,
}
#[derive(Debug, Clone, Default)]
pub struct Sample {
    pub trees: BTreeMap<String, Tree>,
    pub user: Vec<UserProcess>,
}

fn ps(uid: u32) -> Option<Vec<Process>> {
    let output = Command::new("/bin/ps")
        .args(["-U", &uid.to_string(), "-ww", "-o", "pid=,ppid=,uid=,args="])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| parse(&String::from_utf8_lossy(&output.stdout)))
}
pub fn sample(client: &OrcaClient, terminals: &[Terminal]) -> Option<Sample> {
    let memory = client.call_value(&["diagnostics", "memory"]).ok()?;
    let uid = unsafe { libc::geteuid() };
    let processes = ps(uid)?;
    let output = Command::new("/usr/sbin/lsof")
        .args(["-a", "-u", &uid.to_string(), "-d", "cwd", "-F", "pn"])
        .output()
        .ok()?;
    let mut cwds = BTreeMap::new();
    let mut pid = None;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.parse::<u32>().ok();
        }
        if let (Some(pid), Some(path)) = (pid, line.strip_prefix('n')) {
            cwds.insert(pid, PathBuf::from(path));
        }
    }
    let surviving: BTreeSet<_> = ps(uid)?.into_iter().map(|p| p.pid).collect();
    let sessions: Vec<_> = memory["worktrees"]
        .as_array()?
        .iter()
        .filter_map(|w| w["sessions"].as_array())
        .flatten()
        .collect();
    let mut sample = Sample::default();
    let mut owned = BTreeMap::new();
    for terminal in terminals
        .iter()
        .filter(|t| t.execution_host_id.as_deref() == Some("local"))
    {
        let Some(pty) = terminal.pty_id.as_deref() else {
            continue;
        };
        let mut matches = sessions
            .iter()
            .filter(|s| s["sessionId"].as_str() == Some(pty));
        let Some(pid) = matches
            .next()
            .and_then(|s| s["pid"].as_u64())
            .and_then(|n| u32::try_from(n).ok())
        else {
            continue;
        };
        if matches.next().is_some() {
            continue;
        }
        let ids = descendants(pid, &processes);
        owned.extend(ids.iter().map(|pid| (*pid, terminal.handle.clone())));
        sample.trees.insert(
            terminal.handle.clone(),
            tree(pid, &processes, &cwds, &surviving, uid),
        );
    }
    sample.user = processes
        .iter()
        .filter(|p| p.uid == uid && surviving.contains(&p.pid))
        .map(|p| UserProcess {
            pid: p.pid,
            command: p.command.clone(),
            cwd: cwds.get(&p.pid).cloned(),
            terminal: owned.get(&p.pid).cloned(),
        })
        .collect();
    Some(sample)
}
struct Process {
    pid: u32,
    parent: u32,
    uid: u32,
    command: String,
}
fn parse(text: &str) -> Vec<Process> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some(Process {
                pid: fields.next()?.parse().ok()?,
                parent: fields.next()?.parse().ok()?,
                uid: fields.next()?.parse().ok()?,
                command: fields.collect::<Vec<_>>().join(" "),
            })
        })
        .collect()
}
fn descendants(root: u32, processes: &[Process]) -> BTreeSet<u32> {
    let mut ids = BTreeSet::from([root]);
    loop {
        let before = ids.len();
        for p in processes {
            if ids.contains(&p.parent) {
                ids.insert(p.pid);
            }
        }
        if ids.len() == before {
            return ids;
        }
    }
}
fn tree(
    root: u32,
    processes: &[Process],
    cwds: &BTreeMap<u32, PathBuf>,
    surviving: &BTreeSet<u32>,
    uid: u32,
) -> Tree {
    if !processes.iter().any(|p| p.pid == root) {
        return Tree::default();
    }
    let ids = descendants(root, processes);
    let relevant: Vec<_> = processes
        .iter()
        .filter(|p| ids.contains(&p.pid) && p.uid == uid && surviving.contains(&p.pid))
        .collect();
    Tree {
        sampled: relevant.iter().all(|p| cwds.contains_key(&p.pid)),
        commands: relevant.iter().map(|p| p.command.clone()).collect(),
        cwds: relevant
            .iter()
            .filter_map(|p| cwds.get(&p.pid).cloned())
            .collect(),
    }
}
pub fn names_session(command: &str, id: &str) -> bool {
    command
        .split_whitespace()
        .any(|arg| arg == id || arg.strip_prefix("--resume=") == Some(id))
}
pub fn agent(command: &str) -> bool {
    let first = command.split_whitespace().next().unwrap_or_default();
    matches!(
        Path::new(first).file_name().and_then(|p| p.to_str()),
        Some("claude" | "codex")
    ) || first.contains("/claude/versions/")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn root_login_needs_no_cwd_and_exited_children_do_not_poison_the_sample() {
        let processes = parse(
            "1 0 0 /usr/bin/login\n2 1 501 /bin/zsh\n3 2 501 codex resume full-id\n4 2 501 gone\n5 8 501 claude --resume other",
        );
        let cwds = BTreeMap::from([(2, PathBuf::from("/work")), (3, PathBuf::from("/work/sub"))]);
        let surviving = BTreeSet::from([1, 2, 3, 5]);
        let t = tree(1, &processes, &cwds, &surviving, 501);
        assert!(t.sampled);
        assert_eq!(t.commands, vec!["/bin/zsh", "codex resume full-id"]);
        assert_eq!(t.cwds.len(), 2);
        assert!(!tree(1, &processes, &BTreeMap::new(), &surviving, 501).sampled);
        assert!(!tree(99, &processes, &cwds, &surviving, 501).sampled);
        assert!(names_session(&t.commands[1], "full-id"));
        assert!(!names_session(&t.commands[1], "full"));
        let mut row = crate::recovery::tests::row("/synthetic");
        row.dwarf.agent = crate::graveyard::Agent::Codex;
        let census = crate::recovery::live::Census {
            runtime_started_ms: Some(i64::MAX),
            terminals: vec![Terminal {
                handle: "other".into(),
                worktree_path: Some("/elsewhere".into()),
                agent_identity: Some(crate::orca::AgentIdentity::Codex),
                ..Default::default()
            }],
            processes: BTreeMap::from([("other".into(), t)]),
            ..Default::default()
        };
        assert!(census.uncertainty(&row).is_none());
        row.identity.as_mut().unwrap().id = "full-id".into();
        assert!(census.uncertainty(&row).is_some());
        row.identity.as_mut().unwrap().id = "unrelated".into();
        row.dwarf.worktree = Some("/work".into());
        assert!(census.uncertainty(&row).is_some());
    }
}
