use crate::orca::{OrcaClient, Terminal};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    process::Command,
};

#[derive(Debug, Clone, Default)]
pub struct Tree {
    pub sampled: bool,
    pub commands: Vec<String>,
    pub cwds: Vec<PathBuf>,
}

pub fn sample(client: &OrcaClient, terminals: &[Terminal]) -> Option<BTreeMap<String, Tree>> {
    let memory = client.call_value(&["diagnostics", "memory"]).ok()?;
    let uid = unsafe { libc::geteuid() }.to_string();
    let ps = Command::new("/bin/ps")
        .args(["-U", &uid, "-ww", "-o", "pid=,ppid=,args="])
        .output()
        .ok()?;
    if !ps.status.success() {
        return None;
    }
    let processes = parse(&String::from_utf8_lossy(&ps.stdout));
    let output = Command::new("/usr/sbin/lsof")
        .args(["-a", "-u", &uid, "-d", "cwd", "-F", "pn"])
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
    let sessions: Vec<_> = memory["worktrees"]
        .as_array()?
        .iter()
        .filter_map(|w| w["sessions"].as_array())
        .flatten()
        .collect();
    Some(
        terminals
            .iter()
            .filter_map(|t| {
                if t.execution_host_id.as_deref() != Some("local") {
                    return None;
                }
                let pty = t.pty_id.as_deref()?;
                let mut matches = sessions
                    .iter()
                    .filter(|s| s["sessionId"].as_str() == Some(pty));
                let pid = u32::try_from(matches.next()?["pid"].as_u64()?).ok()?;
                if matches.next().is_some() {
                    return None;
                }
                Some((t.handle.clone(), tree(pid, &processes, &cwds)))
            })
            .collect(),
    )
}

struct Process {
    pid: u32,
    parent: u32,
    command: String,
}
fn parse(text: &str) -> Vec<Process> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some(Process {
                pid: fields.next()?.parse().ok()?,
                parent: fields.next()?.parse().ok()?,
                command: fields.collect::<Vec<_>>().join(" "),
            })
        })
        .collect()
}
fn tree(root: u32, processes: &[Process], cwds: &BTreeMap<u32, PathBuf>) -> Tree {
    if !processes.iter().any(|p| p.pid == root) {
        return Tree::default();
    }
    let mut ids = BTreeSet::from([root]);
    loop {
        let before = ids.len();
        for p in processes {
            if ids.contains(&p.parent) {
                ids.insert(p.pid);
            }
        }
        if ids.len() == before {
            break;
        }
    }
    Tree {
        sampled: ids.iter().all(|id| cwds.contains_key(id)),
        commands: processes
            .iter()
            .filter(|p| ids.contains(&p.pid))
            .map(|p| p.command.clone())
            .collect(),
        cwds: ids.iter().filter_map(|id| cwds.get(id).cloned()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn samples_only_descendants_and_requires_cwds() {
        let processes = parse("1 0 /bin/zsh\n2 1 codex resume full-id\n3 8 claude --resume other");
        let mut cwds = BTreeMap::from([(1, PathBuf::from("/work"))]);
        assert!(!tree(1, &processes, &cwds).sampled);
        cwds.insert(2, PathBuf::from("/work/sub"));
        let t = tree(1, &processes, &cwds);
        assert!(t.sampled);
        assert_eq!(t.commands, vec!["/bin/zsh", "codex resume full-id"]);
        assert_eq!(t.cwds.len(), 2);
        assert!(!tree(99, &processes, &cwds).sampled);
    }
}
