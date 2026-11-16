//! Finds a dead dwarf's session files and copies them, gzipped and checksummed, into its ghost
//! dir; also gathers what Stronghold itself knew about the dwarf. Only reads from the Claude
//! projects root, the Codex sessions root and the Stronghold data dir, and never changes them.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

use anyhow::Result;
use flate2::Compression;
use flate2::write::GzEncoder;
use sha2::{Digest, Sha256};

use super::Sources;
use super::manifest::{DeathCertificate, ReportLine, Role, SoulFile};
use super::store;
use super::transcript::Facts;
use crate::claude::hook::{HookRecord, SESSION_MAP_FILE, hook_records};
use crate::claude::sessions::{SessionInfo, SessionLocator};
use crate::codex::rollouts;

/// Most `forked_from_id` hops followed from one rollout.
const MAX_LINEAGE: usize = 16;

/// A session file found for a dwarf, not yet copied.
#[derive(Debug, Clone)]
pub(crate) struct Found {
    pub id: String,
    /// Never `Main` here: the burial picks the main once it knows which sessions are its own.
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
pub(crate) struct Finding {
    /// Newest first, lineage last.
    pub found: Vec<Found>,
    pub warnings: Vec<String>,
    /// Every session id named for the dwarf (certificate and session map), found or not.
    pub named: BTreeSet<String>,
    /// Transcripts left out because an SDK run (`claude -p`) wrote them.
    pub helpers: usize,
    /// Named sessions whose transcript is missing or unreadable, maybe only for now.
    pub unreadable: usize,
}

/// The dwarf's sessions for its agent.
pub(crate) fn find(cert: &DeathCertificate, sources: &Sources) -> Finding {
    let mut named = Vec::new();
    for id in cert.session_ids.iter().filter(|id| valid_id(id)) {
        if !named.contains(id) {
            named.push(id.clone());
        }
    }
    match cert.agent {
        super::Agent::Claude => find_claude(cert, sources, named),
        super::Agent::Codex => find_codex(cert, sources, named),
        super::Agent::Unknown => Finding::default(),
    }
}

/// Session ids must be safe as file names.
pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn find_claude(cert: &DeathCertificate, sources: &Sources, mut named: Vec<String>) -> Finding {
    let locator = SessionLocator::new(&sources.claude_projects);
    let text = fs::read_to_string(sources.data_dir.join(SESSION_MAP_FILE)).unwrap_or_default();
    let pane = cert.pane_key.as_deref().filter(|k| !k.is_empty());
    let (records, others): (Vec<HookRecord>, Vec<HookRecord>) = hook_records(&text)
        .filter(|r| valid_id(&r.session_id))
        .partition(|r| pane.is_some() && r.pane_key.as_deref() == pane);
    for r in &records {
        if !named.contains(&r.session_id) {
            named.push(r.session_id.clone());
        }
    }
    let worktree = cert.worktree.as_deref().map(Path::new);
    let guessed = named.is_empty();
    let mut warnings = Vec::new();
    let mut unreadable = 0;
    let infos: Vec<SessionInfo> = if guessed {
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
    } else {
        named
            .iter()
            .filter_map(|id| {
                let info = locator.find_session(id, worktree);
                if info.is_none() {
                    warnings.push(format!("Claude session {id} not found"));
                    unreadable += 1;
                }
                info
            })
            .collect()
    };
    let mut found: Vec<Found> = Vec::new();
    let mut helpers = 0;
    for info in infos.into_iter().filter(|i| valid_id(&i.session_id)) {
        let path = &info.transcript_path;
        if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
            warnings.push(format!("{} is not a plain file; skipped", path.display()));
            unreadable += 1;
            continue;
        }
        let facts = match Facts::claude(path) {
            Ok(facts) => facts,
            Err(e) => {
                warnings.push(format!("reading {}: {e}", path.display()));
                unreadable += 1;
                continue;
            }
        };
        // SDK runs (`claude -p` helpers) are not the dwarf. A named session only needs to not
        // be one; a guess from the worktree must positively be interactive.
        let keep = match facts.entrypoint.as_deref() {
            Some(entrypoint) if guessed => entrypoint == "cli",
            Some(entrypoint) => !entrypoint.starts_with("sdk"),
            None => !guessed,
        };
        if keep {
            found.push(claude_found(info, facts));
        } else if facts.entrypoint.is_some_and(|e| e.starts_with("sdk")) {
            helpers += 1;
        }
    }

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
    for f in &mut found {
        // How the next session started says how this one ended.
        let next_source = || {
            let k = by_start.iter().position(|(_, id)| *id == f.id)?;
            let (_, next) = by_start.get(k + 1)?;
            started.get(next.as_str())?.1
        };
        f.role = match next_source() {
            Some("clear") => Role::Cleared,
            Some("compact") => Role::Compacted,
            _ => Role::Earlier,
        };
    }
    Finding {
        found,
        warnings,
        named: named.into_iter().collect(),
        helpers,
        unreadable,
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
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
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

fn find_codex(cert: &DeathCertificate, sources: &Sources, named: Vec<String>) -> Finding {
    let root = &sources.codex_sessions;
    let files = rollouts::rollout_files(root);
    let mut warnings = Vec::new();
    let paths: Vec<&PathBuf> = match cert.worktree.as_deref() {
        Some(worktree) if named.is_empty() => files
            .iter()
            .filter(|p| {
                rollouts::session_meta(p)
                    .is_some_and(|m| m.interactive && rollouts::in_worktree(&m.cwd, worktree))
            })
            .collect(),
        _ => named
            .iter()
            .filter_map(|id| {
                let path = rollouts::find_rollout(&files, id);
                if path.is_none() {
                    warnings.push(format!("Codex rollout {id} not found"));
                }
                path
            })
            .collect(),
    };
    let mut found: Vec<Found> = paths
        .into_iter()
        .filter_map(|p| {
            let f = codex_found(root, p, Role::Earlier);
            if f.is_none() {
                warnings.push(format!("{} is not a readable rollout", p.display()));
            }
            f
        })
        .collect();

    // Follow each fork back to its first parent. A found rollout that another one forked from
    // is that fork's lineage, not the dwarf's own session.
    let mut parents: Vec<(String, usize)> = found
        .iter()
        .filter_map(|f| Some((f.facts.forked_from.clone()?, 1)))
        .collect();
    while let Some((parent, depth)) = parents.pop() {
        if !valid_id(&parent) {
            continue;
        }
        if let Some(f) = found.iter_mut().find(|f| f.id == parent) {
            f.role = Role::Lineage;
            continue;
        }
        if depth > MAX_LINEAGE {
            warnings.push(format!(
                "fork lineage longer than {MAX_LINEAGE}; stopped at {parent}"
            ));
            continue;
        }
        match rollouts::find_rollout(&files, &parent)
            .and_then(|p| codex_found(root, p, Role::Lineage))
        {
            Some(f) => {
                parents.extend(f.facts.forked_from.clone().map(|p| (p, depth + 1)));
                found.push(f);
            }
            None => warnings.push(format!(
                "fork parent {parent} not found; the fork can't resume without it"
            )),
        }
    }
    found.sort_by_key(|f| (f.role == Role::Lineage, std::cmp::Reverse(f.modified_ms)));
    Finding {
        found,
        warnings,
        named: named.into_iter().collect(),
        helpers: 0,
        unreadable: 0,
    }
}

fn codex_found(root: &Path, path: &Path, role: Role) -> Option<Found> {
    let id = rollouts::session_meta(path)?.session_id;
    if !valid_id(&id) {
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
        id,
        role,
        ghost_path: format!("soul/codex/sessions/{rel}.gz"),
        path: path.to_path_buf(),
        companions: Vec::new(),
        modified_ms: fs::metadata(path)
            .and_then(|m| m.modified())
            .map_or(0, rollouts::system_time_ms),
        facts,
    })
}

/// An RFC 3339 timestamp in ms.
pub fn ts_ms(ts: &str) -> Option<i64> {
    ts.parse::<jiff::Timestamp>()
        .ok()
        .map(|t| t.as_millisecond())
}

/// Hashes what it reads.
pub struct Hashing<R> {
    inner: R,
    hash: Sha256,
    pub bytes: u64,
}

impl<R: Read> Hashing<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            hash: Sha256::new(),
            bytes: 0,
        }
    }

    /// The sha256 of everything read, in hex.
    pub fn sha256(self) -> String {
        format!("{:x}", self.hash.finalize())
    }
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hash.update(&buf[..n]);
        self.bytes += n as u64;
        Ok(n)
    }
}

/// Gzips `src` to `ghost_path` under `dir` (0600, through a temp file). The size and sha256
/// are of the bytes actually read, so they match the copy even if `src` grew meanwhile.
pub fn copy_gz(src: &Path, dir: &Path, ghost_path: &str) -> Result<SoulFile> {
    let dest = store::inside(dir, ghost_path)?;
    let parent = dest.parent().unwrap_or(dir);
    store::private_dir(parent)?;
    let mut tmp = store::temp_in(parent)?;
    let mut reader = Hashing::new(BufReader::new(File::open(src)?));
    let mut gz = GzEncoder::new(tmp.as_file_mut(), Compression::default());
    io::copy(&mut reader, &mut gz)?;
    store::flush(gz.finish()?)?;
    tmp.persist(&dest)?;
    Ok(SoulFile {
        original_path: src.to_path_buf(),
        ghost_path: ghost_path.to_owned(),
        bytes: reader.bytes,
        sha256: reader.sha256(),
    })
}

/// sha256 of a file's bytes, in hex.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

/// What Stronghold knew about the dwarf, copied under `stronghold/`.
#[derive(Debug, Default)]
pub(crate) struct Extras {
    /// Written files, relative to the ghost dir.
    pub files: Vec<String>,
    pub reports: Vec<ReportLine>,
    pub last_status: Option<String>,
    pub warnings: Vec<String>,
}

/// Best effort: each piece that can't be read becomes a warning.
pub(crate) fn extras(cert: &DeathCertificate, sources: &Sources, ghost_dir: &Path) -> Extras {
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
        crate::envoy::inbox::load(&data.join(crate::agent_reports::FILE)).unwrap_or_else(|e| {
            out.warnings.push(format!("reading reports: {e}"));
            Vec::new()
        });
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
