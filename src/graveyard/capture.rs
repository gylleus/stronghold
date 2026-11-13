//! Finds a dead dwarf's session files and copies them, gzipped and checksummed, into its ghost
//! dir; also gathers what Stronghold itself knew about the dwarf. Only reads from the Claude
//! projects root, the Codex sessions root and the Stronghold data dir, and never changes them.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use flate2::Compression;
use flate2::write::GzEncoder;
use sha2::{Digest, Sha256};

use super::Sources;
use super::manifest::{Agent, DeathCertificate, ReportLine, Role, SoulFile};
use super::store;
use super::transcript::Facts;
use crate::claude::hook::{HookRecord, SESSION_MAP_FILE, hook_records};
use crate::claude::sessions::{SessionInfo, SessionLocator};
use crate::codex::rollouts::{self, RolloutLocator};

/// Most `forked_from_id` hops followed.
const MAX_LINEAGE: usize = 16;

/// A session file found for a dwarf, not yet copied.
#[derive(Debug, Clone)]
pub(crate) struct Found {
    pub agent: Agent,
    pub id: String,
    pub role: Role,
    pub path: PathBuf,
    /// Where its copy goes, relative to the ghost dir.
    pub ghost_path: String,
    /// Sibling-dir files: original path and ghost path.
    pub companions: Vec<(PathBuf, String)>,
    pub modified_ms: i64,
    pub facts: Facts,
}

impl Found {
    /// Bytes to copy, before compression.
    pub fn bytes(&self) -> u64 {
        std::iter::once(&self.path)
            .chain(self.companions.iter().map(|(p, _)| p))
            .filter_map(|p| fs::metadata(p).ok())
            .map(|m| m.len())
            .sum()
    }
}

/// What capture found for a dwarf.
#[derive(Debug, Default)]
pub struct Finding {
    /// Main first, then older sessions, then lineage.
    pub found: Vec<Found>,
    pub warnings: Vec<String>,
    /// Every session id named for the dwarf (certificate and session map), found or not.
    pub candidate_ids: BTreeSet<String>,
}

/// The dwarf's sessions for its agent.
pub fn find(cert: &DeathCertificate, sources: &Sources) -> Finding {
    let mut finding = match cert.agent {
        Agent::Claude => find_claude(cert, sources),
        Agent::Codex => find_codex(cert, sources),
    };
    finding
        .candidate_ids
        .extend(cert.session_ids.iter().filter(|id| valid_id(id)).cloned());
    finding
}

/// Session ids must be safe as file names.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn find_claude(cert: &DeathCertificate, sources: &Sources) -> Finding {
    let locator = SessionLocator::new(&sources.claude_projects);
    let text = fs::read_to_string(sources.data_dir.join(SESSION_MAP_FILE)).unwrap_or_default();
    let pane = cert.pane_key.as_deref().filter(|k| !k.is_empty());
    let (records, others): (Vec<HookRecord>, Vec<HookRecord>) = hook_records(&text)
        .filter(|r| valid_id(&r.session_id))
        .partition(|r| pane.is_some() && r.pane_key.as_deref() == pane);
    let mut ids: Vec<&str> = Vec::new();
    for id in cert
        .session_ids
        .iter()
        .chain(records.iter().map(|r| &r.session_id))
    {
        if valid_id(id) && !ids.contains(&id.as_str()) {
            ids.push(id);
        }
    }
    let worktree = cert.worktree.as_deref().map(Path::new);
    let named = !ids.is_empty();
    let mut warnings = Vec::new();
    let infos: Vec<SessionInfo> = if named {
        ids.iter()
            .filter_map(|id| {
                let info = locator.find_session(id, worktree);
                if info.is_none() {
                    warnings.push(format!("Claude session {id} not found"));
                }
                info
            })
            .collect()
    } else {
        // Sessions the map gives to another pane belong to another dwarf.
        let elsewhere: BTreeSet<&str> = others
            .iter()
            .filter(|_| pane.is_some())
            .map(|r| r.session_id.as_str())
            .collect();
        worktree
            .map(|w| locator.sessions_for_cwd(w))
            .unwrap_or_default()
            .into_iter()
            .filter(|s| !elsewhere.contains(s.session_id.as_str()))
            .collect()
    };
    let mut found: Vec<Found> = infos
        .into_iter()
        .filter(|info| valid_id(&info.session_id))
        .filter(|info| {
            fs::symlink_metadata(&info.transcript_path).is_ok_and(|m| m.file_type().is_file())
        })
        .filter_map(|info| {
            let facts = match Facts::claude(&info.transcript_path) {
                Ok(facts) => facts,
                Err(e) => {
                    warnings.push(format!("reading {}: {e}", info.transcript_path.display()));
                    return None;
                }
            };
            // SDK runs (`claude -p` helpers) are not the dwarf. A named session only needs
            // to not be one; a guess from the worktree must positively be interactive.
            let keep = match facts.entrypoint.as_deref() {
                Some(entrypoint) if named => !entrypoint.starts_with("sdk"),
                Some(entrypoint) => entrypoint == "cli",
                None => named,
            };
            keep.then(|| claude_found(info, facts))
        })
        .collect();

    // A session's first map record says when it started and why; later ones (resume,
    // compact) reuse its id.
    let mut started: BTreeMap<&str, (i64, Option<&str>)> = BTreeMap::new();
    for r in &records {
        let entry = started
            .entry(r.session_id.as_str())
            .or_insert((r.at, r.source.as_deref()));
        if r.at < entry.0 {
            *entry = (r.at, r.source.as_deref());
        }
    }
    let start_of = |f: &Found| {
        started
            .get(f.id.as_str())
            .map(|s| s.0)
            .or_else(|| f.facts.first_ts.as_deref().and_then(ts_ms))
            .unwrap_or(f.modified_ms)
    };
    found.sort_by_key(|f| std::cmp::Reverse(f.modified_ms));
    let mut by_start: Vec<(i64, String)> =
        found.iter().map(|f| (start_of(f), f.id.clone())).collect();
    by_start.sort();
    for (i, f) in found.iter_mut().enumerate() {
        let next_source = || {
            let k = by_start.iter().position(|(_, id)| *id == f.id)?;
            let (_, next) = by_start.get(k + 1)?;
            started.get(next.as_str())?.1
        };
        f.role = match (i, next_source()) {
            (0, _) => Role::Main,
            (_, Some("clear")) => Role::Cleared,
            (_, Some("compact")) => Role::Compacted,
            _ => Role::Earlier,
        };
    }
    Finding {
        found,
        warnings,
        candidate_ids: ids.into_iter().map(str::to_owned).collect(),
    }
}

fn claude_found(info: SessionInfo, facts: Facts) -> Found {
    let project = info
        .transcript_path
        .parent()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let base = format!("soul/claude/{project}/{}", info.session_id);
    let companions = info
        .dir
        .iter()
        .flat_map(|dir| files_under(dir).into_iter().map(move |path| (dir, path)))
        .filter_map(|(dir, path)| {
            let rel = path.strip_prefix(dir).ok()?.to_string_lossy().into_owned();
            Some((path.clone(), format!("{base}/{rel}.gz")))
        })
        .collect();
    Found {
        agent: Agent::Claude,
        id: info.session_id,
        role: Role::Earlier,
        ghost_path: format!("{base}.jsonl.gz"),
        path: info.transcript_path,
        companions,
        modified_ms: info.modified_ms,
        facts,
    }
}

/// Regular files under `dir`, recursively, never following symlinks, sorted.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(t) if t.is_dir() => stack.push(entry.path()),
                Ok(t) if t.is_file() => out.push(entry.path()),
                _ => {}
            }
        }
    }
    out.sort();
    out
}

fn find_codex(cert: &DeathCertificate, sources: &Sources) -> Finding {
    let root = &sources.codex_sessions;
    let files = rollouts::rollout_files(root);
    let mut warnings = Vec::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    for id in cert.session_ids.iter().filter(|id| valid_id(id)) {
        match rollouts::find_rollout(&files, id) {
            Some(path) => paths.push(path.clone()),
            None => warnings.push(format!("Codex rollout {id} not found")),
        }
    }
    if cert.session_ids.is_empty()
        && let Some(worktree) = cert.worktree.as_deref()
    {
        paths = RolloutLocator::new(root)
            .recent(0)
            .into_iter()
            .filter(|r| rollouts::in_worktree(&r.cwd, worktree))
            .map(|r| r.path)
            .collect();
    }
    let mut found: Vec<Found> = paths
        .iter()
        .filter_map(|p| codex_found(root, p, Role::Earlier))
        .collect();

    // Follow every fork back to its first parent.
    let mut parents: Vec<String> = found
        .iter()
        .filter_map(|f| f.facts.forked_from.clone())
        .collect();
    let mut hops = 0;
    while let Some(parent) = parents.pop() {
        if !valid_id(&parent) || found.iter().any(|f| f.id == parent) {
            continue;
        }
        hops += 1;
        if hops > MAX_LINEAGE {
            warnings.push(format!(
                "fork lineage longer than {MAX_LINEAGE}; stopped at {parent}"
            ));
            break;
        }
        match rollouts::find_rollout(&files, &parent)
            .and_then(|p| codex_found(root, p, Role::Lineage))
        {
            Some(f) => {
                parents.extend(f.facts.forked_from.clone());
                found.push(f);
            }
            None => warnings.push(format!(
                "fork parent {parent} not found; the fork can't resume without it"
            )),
        }
    }
    // A found rollout that another one forked from is that fork's lineage, not the dwarf's.
    let forked_from: BTreeMap<String, String> = found
        .iter()
        .filter_map(|f| Some((f.id.clone(), f.facts.forked_from.clone()?)))
        .collect();
    let ancestors: BTreeSet<String> = found
        .iter()
        .flat_map(|f| {
            std::iter::successors(forked_from.get(&f.id), |id| forked_from.get(*id))
                .take(MAX_LINEAGE)
                .cloned()
        })
        .collect();
    for f in found.iter_mut().filter(|f| ancestors.contains(&f.id)) {
        f.role = Role::Lineage;
    }
    found.sort_by_key(|f| (f.role == Role::Lineage, std::cmp::Reverse(f.modified_ms)));
    if let Some(main) = found.first_mut().filter(|f| f.role != Role::Lineage) {
        main.role = Role::Main;
    }
    Finding {
        found,
        warnings,
        candidate_ids: BTreeSet::new(),
    }
}

fn codex_found(root: &Path, path: &Path, role: Role) -> Option<Found> {
    let meta = rollouts::session_meta(path)?;
    if !valid_id(&meta.session_id) {
        return None;
    }
    let facts = Facts::codex(path).ok()?;
    let rel = path
        .strip_prefix(root)
        .ok()
        .map(|rel| rel.to_string_lossy().into_owned())
        .filter(|rel| store::is_safe_rel(rel))
        .or_else(|| Some(path.file_name()?.to_string_lossy().into_owned()))?;
    Some(Found {
        agent: Agent::Codex,
        id: meta.session_id,
        role,
        ghost_path: format!("soul/codex/sessions/{rel}.gz"),
        path: path.to_path_buf(),
        companions: Vec::new(),
        modified_ms: mtime_ms(path),
        facts,
    })
}

fn mtime_ms(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// An RFC 3339 timestamp in ms.
pub fn ts_ms(ts: &str) -> Option<i64> {
    ts.parse::<jiff::Timestamp>()
        .ok()
        .map(|t| t.as_millisecond())
}

/// Hashes what it reads.
struct Hashing<R> {
    inner: R,
    hash: Sha256,
    bytes: u64,
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hash.update(&buf[..n]);
        self.bytes += n as u64;
        Ok(n)
    }
}

/// Gzips `src` into `dest` (0600, through a temp file). The size and sha256 are of the bytes
/// actually read, so they match the copy even if `src` grew meanwhile.
pub fn copy_gz(src: &Path, dest: &Path, ghost_path: &str) -> io::Result<SoulFile> {
    if let Some(parent) = dest.parent() {
        store::private_dir(parent)?;
    }
    let tmp = store::temp_path(dest);
    let result = (|| {
        let mut reader = Hashing {
            inner: BufReader::new(File::open(src)?),
            hash: Sha256::new(),
            bytes: 0,
        };
        let mut gz = GzEncoder::new(store::private_file(&tmp)?, Compression::default());
        io::copy(&mut reader, &mut gz)?;
        gz.finish()?.sync_all()?;
        fs::rename(&tmp, dest)?;
        Ok(SoulFile {
            original_path: src.to_path_buf(),
            ghost_path: ghost_path.to_owned(),
            bytes: reader.bytes,
            sha256: hex(&reader.hash.finalize()),
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// sha256 of a file's bytes.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut reader = Hashing {
        inner: BufReader::new(File::open(path)?),
        hash: Sha256::new(),
        bytes: 0,
    };
    io::copy(&mut reader, &mut io::sink())?;
    Ok(hex(&reader.hash.finalize()))
}

/// What Stronghold knew about the dwarf, copied under `stronghold/`.
#[derive(Debug, Default)]
pub struct Extras {
    /// Written files, relative to the ghost dir.
    pub files: Vec<String>,
    pub reports: Vec<ReportLine>,
    pub last_status: Option<String>,
    pub warnings: Vec<String>,
}

/// Best effort: each piece that can't be read becomes a warning.
pub fn extras(cert: &DeathCertificate, sources: &Sources, ghost_dir: &Path) -> Extras {
    let mut out = Extras::default();
    let data = &sources.data_dir;
    let write = |out: &mut Extras, name: &str, bytes: &[u8]| {
        let rel = format!("stronghold/{name}");
        let result = store::private_dir(&ghost_dir.join("stronghold"))
            .and_then(|()| store::write_private(&ghost_dir.join(&rel), bytes));
        match result {
            Ok(()) => out.files.push(rel),
            Err(e) => out.warnings.push(format!("writing {rel}: {e}")),
        }
    };

    if let Some(key) = cert.pane_key.as_deref().filter(|k| !k.is_empty()) {
        let text = fs::read_to_string(data.join(SESSION_MAP_FILE)).unwrap_or_default();
        let lines: String = text
            .lines()
            .filter(|line| hook_records(line).any(|r| r.pane_key.as_deref() == Some(key)))
            .map(|line| format!("{line}\n"))
            .collect();
        if !lines.is_empty() {
            write(&mut out, "session-map.jsonl", lines.as_bytes());
        }
    }

    if let Some(handle) = cert.handle.as_deref() {
        let root = data.join("status-summaries");
        match crate::status_summary::file(&root, handle).map(|p| fs::read(&p)) {
            Ok(Ok(bytes)) => {
                if let Ok(cached) = serde_json::from_slice::<crate::status_summary::Cached>(&bytes)
                {
                    out.last_status = [cached.explicit, cached.automatic]
                        .into_iter()
                        .flatten()
                        .max_by_key(|s| s.updated_at_ms)
                        .map(|s| s.text);
                }
                write(&mut out, "status-summary.json", &bytes);
            }
            Ok(Err(e)) if e.kind() == io::ErrorKind::NotFound => {}
            Ok(Err(e)) => out
                .warnings
                .push(format!("reading the status summary: {e}")),
            Err(e) => out.warnings.push(format!("status summary: {e}")),
        }
    }

    let mut reports: Vec<crate::agent_reports::Report> =
        match fs::read(data.join(crate::agent_reports::FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                out.warnings.push(format!("reading reports: {e}"));
                Vec::new()
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                out.warnings.push(format!("reading reports: {e}"));
                Vec::new()
            }
        };
    let dwarves = dwarf_ids(cert);
    reports.retain(|r| report_of(r, cert, &dwarves));
    let history = crate::history::History::new(data);
    let events: Vec<crate::history::Event> = match history.read() {
        Ok(snapshot) => snapshot
            .events
            .into_iter()
            .filter(|e| e.visible())
            .filter(|e| {
                dwarves.contains(&e.dwarf)
                    || e.report
                        .as_ref()
                        .is_some_and(|r| report_of(r, cert, &dwarves))
            })
            .collect(),
        Err(e) => {
            out.warnings.push(format!("reading history: {e}"));
            Vec::new()
        }
    };
    for report in events.iter().filter_map(|e| e.report.as_ref()) {
        if !reports.iter().any(|r| r.id == report.id) {
            reports.push(report.clone());
        }
    }
    reports.sort_by_key(|r| r.at_ms);
    if !reports.is_empty() {
        match serde_json::to_vec_pretty(&reports) {
            Ok(bytes) => write(&mut out, "reports.json", &bytes),
            Err(e) => out.warnings.push(format!("reports: {e}")),
        }
    }
    out.reports = reports
        .iter()
        .map(|r| ReportLine {
            at_ms: r.at_ms,
            kind: r.kind.clone(),
            summary: r.summary.clone(),
            url: r.url.clone(),
        })
        .collect();
    if !events.is_empty() {
        let lines: String = events
            .iter()
            .filter_map(|e| serde_json::to_string(e).ok())
            .map(|l| format!("{l}\n"))
            .collect();
        write(&mut out, "history.jsonl", lines.as_bytes());
    }
    out
}

/// The ids reports and history use for this dwarf: its node, `term:<handle>` and
/// `report:pane:<pane key>`.
fn dwarf_ids(cert: &DeathCertificate) -> BTreeSet<String> {
    let mut ids = BTreeSet::from([cert.node_id.clone()]);
    ids.extend(cert.handle.as_ref().map(|h| format!("term:{h}")));
    ids.extend(cert.pane_key.as_ref().map(|p| format!("report:pane:{p}")));
    ids
}

/// Whether a report came from this dwarf.
fn report_of(
    r: &crate::agent_reports::Report,
    cert: &DeathCertificate,
    dwarves: &BTreeSet<String>,
) -> bool {
    let o = &r.origin;
    dwarves.contains(&r.node_id)
        || cert
            .handle
            .as_ref()
            .is_some_and(|h| o.terminal_handle.as_ref() == Some(h))
        || cert
            .pane_key
            .as_ref()
            .is_some_and(|p| o.pane_key.as_ref() == Some(p))
        || cert.dispatch_id.as_ref().is_some_and(|d| {
            o.dispatch_id.as_ref() == Some(d)
                || r.node_id
                    .strip_prefix("dispatch:")
                    .and_then(|id| id.rsplit_once(':'))
                    .is_some_and(|(_, id)| id == d)
        })
}
