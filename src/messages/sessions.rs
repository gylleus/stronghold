//! Delivery never uses the display heuristic. Share one directory listing
//! with the Claude worker and repeat the proof just before typing.
use super::*;
use crate::{
    claude::{HookMappings, hook},
    codex::{
        Rollout,
        rollouts::{in_worktree, system_time_ms},
    },
    orca::{AgentIdentity, Terminal},
};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    sync::Arc,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sessions {
    pub verified: HashMap<String, (String, PathBuf)>,
    pub ambiguous: HashSet<String>,
    pub(super) recent: Arc<Vec<Rollout>>,
}

impl Sessions {
    pub fn scan(terms: &[Terminal], map: &Path, recent: Vec<Rollout>) -> Self {
        let hooks = fs::read_to_string(map).unwrap_or_default();
        let mut records: Vec<_> = hook::hook_records(&hooks).collect();
        records.sort_by_key(|r| r.at);
        let mut result = Self::default();
        for t in terms.iter().filter(|t| t.connected) {
            let Some(start) = t.agent_started_ms else {
                continue;
            };
            match t.effective_identity() {
                Some(AgentIdentity::Claude) => {
                    if let Some(session) = interactive(&records, t, start) {
                        result.verified.insert(t.handle.clone(), session);
                    }
                }
                Some(AgentIdentity::Codex) => {
                    let Some(cwd) = t.worktree_path.as_deref().filter(|p| !p.is_empty()) else {
                        continue;
                    };
                    let mut eligible = recent
                        .iter()
                        .filter(|r| in_worktree(&r.cwd, cwd) && active_since(r, start));
                    let Some(first) = eligible.next() else {
                        continue;
                    };
                    if eligible.next().is_some()
                        || terms.iter().any(|other| {
                            other.connected
                                && other.handle != t.handle
                                && other.effective_identity() == Some(&AgentIdentity::Codex)
                                && other.worktree_path == t.worktree_path
                        })
                    {
                        result.ambiguous.insert(t.handle.clone());
                    } else {
                        result.verified.insert(
                            t.handle.clone(),
                            (first.session_id.clone(), first.path.clone()),
                        );
                    }
                }
                _ => {}
            }
        }
        result.recent = Arc::new(recent);
        result
    }
}

fn interactive(
    records: &[hook::HookRecord],
    t: &Terminal,
    start: i64,
) -> Option<(String, PathBuf)> {
    let pane = HookMappings::pane_key(t)?;
    // Timestamps are truncated to seconds. A nested claude -p inherits the
    // pane key and may have no transcript at all. Skip it and keep looking.
    records
        .iter()
        .rev()
        .filter(|r| r.pane_key.as_ref() == Some(&pane) && r.at >= start / 1000 * 1000)
        .find_map(|r| {
            let path = r.transcript_path.as_ref()?;
            if path.file_stem()?.to_str()? != r.session_id {
                return None;
            }
            (r.source.as_deref() == Some("clear") || cli(path, &r.session_id)?)
                .then(|| (r.session_id.clone(), path.clone()))
        })
}

fn cli(path: &Path, session: &str) -> Option<bool> {
    let file = fs::File::open(path).ok()?;
    for line in BufReader::new(file.take(1024 * 1024))
        .lines()
        .map_while(Result::ok)
    {
        if !line.contains("\"entrypoint\"") {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(&line).ok()?;
        if v["sessionId"] == session {
            return Some(v["entrypoint"].as_str()? == "cli");
        }
    }
    None
}

// A resumed rollout may have an arbitrarily long turn after task_started.
// Grow the lookback until a complete matching record or the start of the file.
// A long image/tool record crossing the boundary needs no special treatment.
fn active_since(r: &Rollout, start: i64) -> bool {
    if r.modified_ms < start {
        return false;
    }
    let Ok(mut file) = fs::File::open(&r.path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if meta.created().is_ok_and(|at| system_time_ms(at) >= start) {
        return true;
    }
    let mut window = 64 * 1024;
    loop {
        let from = meta.len().saturating_sub(window);
        if file.seek(SeekFrom::Start(from)).is_err() {
            return false;
        }
        let mut reader = BufReader::new(&mut file);
        if from > 0 && reader.skip_until(b'\n').is_err() {
            return false;
        }
        for line in reader.lines().map_while(Result::ok) {
            if !line.contains("\"task_started\"") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            if v["type"] == "event_msg"
                && v["payload"]["type"] == "task_started"
                && v["timestamp"]
                    .as_str()
                    .and_then(crate::orca::parse_timestamp_ms)
                    .is_some_and(|at| at >= start)
            {
                return true;
            }
        }
        if from == 0 {
            return false;
        }
        window = window.saturating_mul(2);
    }
}
