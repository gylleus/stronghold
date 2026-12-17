//! The graveyard: where a dead dwarf's soul (its agent session files) is kept, gzipped and
//! checksummed, with a manifest and a deterministic epitaph, so it can be summoned later.
//! See `docs/graveyard-design.md`.
//!
//! ```text
//! <root>/                               0700, with .metadata_never_index
//!   index.jsonl                         one line per change; the last line per ghost wins
//!   YYYY/MM/<date>-<slug>-<id8>/
//!     manifest.json  epitaph.md
//!     soul/claude/<project dir>/<session>.jsonl.gz, <session>/…   (mirrors ~/.claude/projects)
//!     soul/codex/sessions/YYYY/MM/DD/rollout-….jsonl.gz           (mirrors ~/.codex/sessions)
//!     stronghold/                       session-map lines, status, reports, history
//! ```

pub mod api;
mod browse;
mod capture;
mod certify;
mod cli;
mod consult;
pub mod embalm;
mod epitaph;
mod eulogy;
#[cfg(test)]
mod eulogy_tests;
pub mod manifest;
#[cfg(test)]
mod pipeline_tests;
pub mod queue;
pub mod reconcile;
pub mod removal;
mod retention;
pub mod scrub;
pub(crate) mod store;
pub mod summon;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod transcript;
pub mod watch;

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use sha2::Digest;

pub use browse::{Filter, GhostDetail, GhostLine, GhostView, Scope, SessionView, cause_names};
pub use certify::{Evidence, certify};
pub use cli::run_cli;
pub use consult::{Consultation, Runner};
pub use manifest::ArchiveStats;
pub use manifest::{
    Agent, Cause, DeathCertificate, EulogyState, FinishInfo, IndexEntry, Manifest, Rising, Role,
    SessionEntry, SoulFile,
};

use capture::{Finding, Found};
use manifest::{Death, OrcaInfo, WorktreeInfo};
use store::Index;

/// Overrides [`default_root`].
pub const GRAVEYARD_DIR_ENV: &str = "STRONGHOLD_GRAVEYARD_DIR";

/// Longest one-line summary in the index.
const MAX_SUMMARY: usize = 200;

/// `$STRONGHOLD_GRAVEYARD_DIR`, else `<agents dir>/graveyard`.
pub fn default_root() -> Option<PathBuf> {
    std::env::var_os(GRAVEYARD_DIR_ENV)
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| crate::paths::agents_dir().map(|d| d.join("graveyard")))
}

/// Where souls are read from at burial and written back to on restore.
#[derive(Debug, Clone)]
pub struct Sources {
    pub claude_projects: PathBuf,
    pub codex_sessions: PathBuf,
    /// Stronghold's data dir, for the session map, status summaries, reports and history.
    pub data_dir: PathBuf,
}

impl Sources {
    /// The real locations, honouring `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and `STRONGHOLD_DATA_DIR`.
    pub fn from_env() -> Self {
        Self {
            claude_projects: crate::claude::sessions::default_projects_root(),
            codex_sessions: crate::codex::default_sessions_root(),
            data_dir: crate::claude::hook::data_dir(),
        }
    }

    /// The same layout under `base`, for scratch dirs; makes the data dir.
    pub fn under(base: &Path) -> io::Result<Self> {
        let sources = Self {
            claude_projects: base.join("claude/projects"),
            codex_sessions: base.join("codex/sessions"),
            data_dir: base.join("data"),
        };
        fs::create_dir_all(&sources.data_dir)?;
        Ok(sources)
    }
}

/// A burial matched a ghost Karl forgot. Only a `manual` burial brings it back; anything else
/// should drop its certificate rather than retry.
#[derive(Debug, thiserror::Error)]
#[error("ghost {ghost_id} was forgotten; only a manual burial brings it back")]
pub struct Forgotten {
    pub ghost_id: String,
}

/// Every session found for the dwarf already belongs to another ghost, so nothing new is
/// buried; a second, empty ghost would only duplicate it.
#[derive(Debug, thiserror::Error)]
#[error("already buried as {ghost_id}")]
pub struct AlreadyBuried {
    pub ghost_id: String,
}

/// Every session found for the dwarf was an SDK run (`claude -p`): there is no dwarf to bury.
#[derive(Debug, thiserror::Error)]
#[error("only helper sessions (claude -p) were found; nothing to bury")]
pub struct OnlyHelpers;
#[derive(Debug, thiserror::Error)]
#[error("dedicated home sessions are excluded from burial")]
struct DedicatedHome;

/// No living ghost has this id.
#[derive(Debug, thiserror::Error)]
#[error("no ghost {ghost_id}")]
pub struct NoGhost {
    pub ghost_id: String,
}

/// Where a burial went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhostRef {
    pub ghost_id: String,
    pub dir: PathBuf,
    /// The ghost existed already and was updated.
    pub reburied: bool,
}

/// A ghost as stored.
#[derive(Debug, Clone)]
pub struct Ghost {
    pub manifest: Manifest,
    pub epitaph: String,
    pub dir: PathBuf,
}

impl Ghost {
    fn at(dir: PathBuf, manifest: Manifest) -> Self {
        let mut epitaph = fs::read_to_string(dir.join("epitaph.md")).unwrap_or_default();
        // Keep the historical file intact, but never offer its stale resume command.
        if manifest.archived_at_ms.is_some()
            && let Some(at) = epitaph.rfind("\n## How to summon\n")
        {
            epitaph.truncate(at);
            epitaph.push_str(
                "\n## How to summon\n\nOnly by séance, from this epitaph and the eulogy.\n",
            );
        }
        Self {
            epitaph,
            manifest,
            dir,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Restore {
    /// Written back to its original path.
    Restored,
    /// The original path already holds the same bytes.
    AlreadyPresent,
    /// The original path holds different bytes; it was left alone.
    Conflict,
    /// The ghost has no copy of this file (pruned or never captured).
    Missing,
}

impl Restore {
    /// What restoring did, or in a plan would do, to the file.
    pub fn label(self) -> &'static str {
        match self {
            Self::Restored => "put back",
            Self::AlreadyPresent => "already there",
            Self::Conflict => "left as is: the file there differs",
            Self::Missing => "missing from the ghost",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RestoredFile {
    pub path: PathBuf,
    pub outcome: Restore,
}

/// What a burial would do; [`Graveyard::bury`] carries it out.
#[derive(Debug, Clone)]
pub(crate) struct Burial {
    pub ghost_id: String,
    /// The ghost dir, relative to the root.
    pub rel_dir: String,
    /// Session files to copy: main first, lineage last.
    pub found: Vec<Found>,
    pub warnings: Vec<String>,
    /// The ghost's manifest, when this burial updates it.
    pub existing: Option<Manifest>,
}

/// The graveyard at one root.
#[derive(Debug, Clone)]
pub struct Graveyard {
    root: PathBuf,
}

impl Graveyard {
    /// Opens the graveyard at `root`; refuses a root inside iCloud Drive or CloudStorage.
    /// Nothing is created until something is written.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
        Self::open_with_home(root.into(), home.as_deref())
    }

    fn open_with_home(root: PathBuf, home: Option<&Path>) -> Result<Self> {
        if !root.is_absolute() {
            bail!("the graveyard root must be absolute: {}", root.display());
        }
        if let Some(home) = home {
            store::refuse_synced(&root, home)?;
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn index(&self) -> Index {
        Index::new(&self.root)
    }

    /// Living ghosts, latest line each, newest death first.
    pub fn list(&self) -> Result<Vec<IndexEntry>> {
        Ok(self
            .index()
            .latest()?
            .into_iter()
            .filter(|e| !e.forgotten)
            .collect())
    }

    /// The latest line of every ghost, forgotten ones included.
    pub(crate) fn all_entries(&self) -> Result<Vec<IndexEntry>> {
        self.index().latest()
    }

    fn entry(&self, ghost_id: &str) -> Result<IndexEntry> {
        self.list()?
            .into_iter()
            .find(|e| e.ghost_id == ghost_id)
            .ok_or_else(|| {
                NoGhost {
                    ghost_id: ghost_id.to_owned(),
                }
                .into()
            })
    }

    /// A living ghost's dir, or `None` when its folder is gone. Refuses an index entry whose dir
    /// isn't `YYYY/MM/<name>` under the root or isn't a plain directory.
    fn ghost_dir(&self, entry: &IndexEntry) -> Result<Option<PathBuf>> {
        if !store::is_ghost_dir(&entry.dir) {
            bail!(
                "the index gives {} the odd dir {:?}",
                entry.ghost_id,
                entry.dir
            );
        }
        let dir = self.root.join(&entry.dir);
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => bail!("ghost dir {} is not a plain directory", dir.display()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("ghost dir {}", dir.display())),
        }
        // A symlinked `YYYY` or `MM` above the plain leaf could still lead outside the root.
        let dir = fs::canonicalize(&dir)?;
        if !dir.starts_with(fs::canonicalize(&self.root)?) {
            bail!("ghost dir {} lies outside the graveyard", dir.display());
        }
        Ok(Some(dir))
    }

    /// A living ghost's dir and manifest, or `None` when its folder is gone. Refuses what
    /// [`Self::ghost_dir`] refuses, and a manifest that is unreadable or another ghost's.
    fn load(&self, entry: &IndexEntry) -> Result<Option<(PathBuf, Manifest)>> {
        let Some(dir) = self.ghost_dir(entry)? else {
            return Ok(None);
        };
        let manifest = manifest_of(&dir, entry)?;
        Ok(Some((dir, manifest)))
    }

    /// A living ghost's dir and manifest, which must still exist.
    fn load_existing(&self, ghost_id: &str) -> Result<(IndexEntry, PathBuf, Manifest)> {
        let entry = self.entry(ghost_id)?;
        let (dir, manifest) = self
            .load(&entry)?
            .with_context(|| format!("the folder of {ghost_id} is gone"))?;
        Ok((entry, dir, manifest))
    }

    /// The manifest and epitaph of a living ghost; `None` also when its folder is gone.
    pub fn get(&self, ghost_id: &str) -> Result<Option<Ghost>> {
        let Some(entry) = self.list()?.into_iter().find(|e| e.ghost_id == ghost_id) else {
            return Ok(None);
        };
        Ok(self.load(&entry)?.map(|(dir, m)| Ghost::at(dir, m)))
    }

    /// The manifest and epitaph of a living ghost, failing with [`NoGhost`] for an unknown id
    /// and with an error when its folder is gone.
    fn existing(&self, ghost_id: &str) -> Result<Ghost> {
        let (_, dir, manifest) = self.load_existing(ghost_id)?;
        Ok(Ghost::at(dir, manifest))
    }

    /// Matches what capture found to a ghost and picks the session to resume, without writing.
    pub(crate) fn resolve(&self, cert: &DeathCertificate, finding: Finding) -> Result<Burial> {
        if [
            cert.worktree.as_deref(),
            cert.branch.as_deref(),
            cert.orca_worktree_id.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(certify::is_home)
            || finding
                .found
                .iter()
                .any(|f| f.facts.cwd.as_deref().is_some_and(certify::is_home))
        {
            return Err(DedicatedHome.into());
        }
        let Finding {
            mut found,
            mut warnings,
            named,
            helpers,
            unreadable,
        } = finding;
        if found.is_empty() && helpers > 0 && unreadable == 0 {
            return Err(OnlyHelpers.into());
        }
        let all = self.index().latest()?;
        let entries: Vec<&IndexEntry> = all.iter().filter(|e| e.agent == cert.agent).collect();
        // Only sessions named for this dwarf (certificate, session map) tie it to a ghost; a
        // session guessed from the worktree may be another dwarf's.
        let newest = found
            .iter()
            .find(|f| f.role != Role::Lineage)
            .map(|f| f.id.clone());
        let mut target = newest
            .as_ref()
            .and_then(|m| {
                let id = format!("{}:{m}", cert.agent.as_str());
                entries.iter().copied().find(|e| {
                    (e.ghost_id == id || e.sessions.contains(m))
                        && (named.contains(m) || e.node_id == cert.node_id)
                })
            })
            .or_else(|| {
                entries
                    .iter()
                    .copied()
                    .filter(|e| e.sessions.iter().any(|s| named.contains(s)))
                    .max_by_key(|e| e.died_at_ms)
            });

        // A session belongs to one ghost only; lineage may be shared by several forks.
        let mut owners = Vec::new();
        found.retain(|f| {
            let owner = entries.iter().find(|e| {
                (f.role != Role::Lineage || e.archived_at_ms.is_some())
                    && Some(e.ghost_id.as_str()) != target.map(|t| t.ghost_id.as_str())
                    && e.sessions.contains(&f.id)
            });
            if let Some(owner) = owner {
                warnings.push(format!(
                    "session {} already belongs to {}; left there",
                    f.id, owner.ghost_id
                ));
                owners.push(owner.ghost_id.clone());
            }
            owner.is_none()
        });
        if target.is_none() && !found.iter().any(|f| f.role != Role::Lineage) {
            if let Some(owner) = owners.into_iter().next() {
                return Err(AlreadyBuried { ghost_id: owner }.into());
            }
            // A dwarf with no session at all is known by its node.
            target = entries
                .iter()
                .copied()
                .filter(|e| e.node_id == cert.node_id)
                .max_by_key(|e| e.died_at_ms);
        }
        if let Some(target) = target.filter(|t| t.forgotten)
            && cert.cause != Cause::Manual
        {
            return Err(Forgotten {
                ghost_id: target.ghost_id.clone(),
            }
            .into());
        }
        // The newest own session left is the one to resume.
        if let Some(main) = found.iter_mut().find(|f| f.role != Role::Lineage) {
            main.role = Role::Main;
        }

        let ghost_id = match (target, found.first().filter(|f| f.role == Role::Main)) {
            (Some(target), _) => target.ghost_id.clone(),
            (None, Some(main)) => format!("{}:{}", cert.agent.as_str(), main.id),
            (None, None) => format!("node:{}:{}", cert.node_id, cert.died_at_ms),
        };
        let (rel_dir, existing) = match target.filter(|t| !t.forgotten) {
            // A ghost folder deleted by hand is recreated where the index says it was. An
            // unreadable manifest is an error, never a reason to start the ghost afresh.
            Some(entry) => (
                entry.dir.clone(),
                self.load(entry)?.map(|(_, manifest)| manifest),
            ),
            None => self.new_dir(cert, &found, &ghost_id, &all)?,
        };
        // The session ids remain owned even if Codex can still supply its original.
        // Check both records in case the previous archive stopped between writes.
        if target.is_some_and(|e| e.archived_at_ms.is_some())
            || existing
                .as_ref()
                .is_some_and(|m| m.archived_at_ms.is_some())
        {
            return Err(AlreadyBuried { ghost_id }.into());
        }
        Ok(Burial {
            ghost_id,
            rel_dir,
            found,
            warnings,
            existing,
        })
    }

    /// `YYYY/MM/<date>-<slug>-<id8>`, suffixed when another ghost has that folder, with the
    /// manifest already there if a burial of this ghost got that far before its index line.
    fn new_dir(
        &self,
        cert: &DeathCertificate,
        found: &[Found],
        ghost_id: &str,
        index: &[IndexEntry],
    ) -> Result<(String, Option<Manifest>)> {
        let when = jiff::Timestamp::from_millisecond(cert.died_at_ms)
            .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
            .to_zoned(jiff::tz::TimeZone::system());
        let name = cert
            .name
            .clone()
            .or_else(|| kickoff_of(found).and_then(epitaph::name_from_kickoff));
        let slug = slug(
            name.as_deref()
                .or(Some(cert.label.as_str()).filter(|l| !l.is_empty()))
                .or(cert.handle.as_deref())
                .unwrap_or_default(),
        );
        let short: String = match found.iter().find(|f| f.role == Role::Main) {
            Some(main) => main.id.chars().take(8).collect(),
            None => format!("{:x}", sha2::Sha256::digest(ghost_id))[..8].to_owned(),
        };
        let base = format!(
            "{}/{}-{slug}-{short}",
            when.strftime("%Y/%m"),
            when.strftime("%Y-%m-%d")
        );
        // A folder the index gives another ghost, or whose manifest is someone else's or
        // unreadable, is taken. One with no manifest was left by a failed burial: reuse it.
        for dir in std::iter::once(base.clone()).chain((2..100).map(|n| format!("{base}-{n}"))) {
            if index.iter().any(|e| e.dir == dir && e.ghost_id != ghost_id) {
                continue;
            }
            match read_manifest(&self.root.join(&dir)) {
                Ok(None) => return Ok((dir, None)),
                Ok(Some(m)) if m.ghost_id == ghost_id => return Ok((dir, Some(m))),
                _ => {}
            }
        }
        bail!(
            "no free folder for {ghost_id} under {}",
            self.root.join(&base).display()
        )
    }

    /// Buries a dwarf: copies its soul, writes its manifest and epitaph, and indexes it. Burying
    /// the same dwarf again updates its ghost.
    pub fn bury(&self, cert: &DeathCertificate, sources: &Sources) -> Result<GhostRef> {
        self.bury_found(cert, sources, capture::find(cert, sources))
    }

    /// Buries what capture already found. Reading the sessions can take a while, so only
    /// matching and writing hold the lock.
    pub(crate) fn bury_found(
        &self,
        cert: &DeathCertificate,
        sources: &Sources,
        finding: Finding,
    ) -> Result<GhostRef> {
        store::prepare_root(&self.root)?;
        let _lock = store::lock_ghosts(&self.root)?;
        let Burial {
            ghost_id,
            rel_dir,
            found,
            mut warnings,
            existing,
        } = self.resolve(cert, finding)?;
        let dir = self.root.join(&rel_dir);
        store::private_dir(&dir)?;
        let sessions = copy_souls(&dir, existing.as_ref(), &found, cert.agent, &mut warnings);
        let extras = capture::extras(cert, sources, &dir);
        warnings.extend(extras.warnings.iter().cloned());
        let soul_bytes = dir_size(&dir.join("soul"));
        let mut manifest = Manifest {
            ghost_id: ghost_id.clone(),
            soul_kept: soul_bytes > 0,
            soul_bytes,
            warnings,
            ..build_manifest(cert, existing.as_ref(), &found, sessions, extras)
        };
        // A reburial with nothing new buys no new tries at a eulogy.
        if let Some(old) = &existing
            && old.eulogy_key.as_deref() == Some(eulogy::context_key(&manifest).as_str())
        {
            manifest.eulogy_attempts = old.eulogy_attempts;
        }
        self.save(&dir, &rel_dir, &manifest)?;
        Ok(GhostRef {
            ghost_id,
            dir,
            reburied: existing.is_some(),
        })
    }

    /// Writes the epitaph and manifest, then indexes the ghost.
    fn save(&self, dir: &Path, rel_dir: &str, manifest: &Manifest) -> Result<()> {
        store::write_private(
            &dir.join("epitaph.md"),
            epitaph::render(manifest).as_bytes(),
        )?;
        store::write_private(
            &dir.join("manifest.json"),
            &serde_json::to_vec_pretty(manifest)?,
        )?;
        self.index().append(&IndexEntry::of(manifest, rel_dir))
    }

    /// Changes a living ghost's manifest under the ghosts lock and indexes the change.
    fn update(
        &self,
        ghost_id: &str,
        edit: impl FnOnce(&Path, &mut Manifest) -> Result<()>,
    ) -> Result<()> {
        let _lock = store::lock_ghosts(&self.root)?;
        let (entry, dir, mut manifest) = self.load_existing(ghost_id)?;
        edit(&dir, &mut manifest)?;
        self.save(&dir, &entry.dir, &manifest)
    }

    /// Records that the ghost was summoned.
    pub fn record_rising(&self, ghost_id: &str, rising: manifest::Rising) -> Result<()> {
        self.update(ghost_id, |_, m| {
            m.risings.push(rising);
            Ok(())
        })
    }

    pub fn set_pinned(&self, ghost_id: &str, pinned: bool) -> Result<()> {
        self.update(ghost_id, |_, m| {
            m.pinned = pinned;
            Ok(())
        })
    }

    /// Deletes a ghost's soul. With `keep_epitaph` false the whole ghost goes, and the index
    /// remembers it was forgotten so automatic burials don't bring it back.
    pub fn forget(&self, ghost_id: &str, keep_epitaph: bool) -> Result<()> {
        let _summoning = store::try_summon_lock(&self.root, ghost_id)?
            .ok_or_else(|| anyhow::anyhow!("{ghost_id} is being summoned"))?;
        if keep_epitaph {
            return self.update(ghost_id, drop_soul);
        }
        let _lock = store::lock_ghosts(&self.root)?;
        let entry = self.entry(ghost_id)?;
        if let Some((dir, _)) = self.load(&entry)? {
            fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
        }
        self.index().append(&IndexEntry {
            forgotten: true,
            soul_kept: false,
            soul_bytes: 0,
            ..entry
        })
    }

    /// Copies each soul file back to its original path, lineage first, never overwriting.
    /// Original paths must lie under `sources`' Claude or Codex roots.
    pub fn restore_soul(&self, ghost_id: &str, sources: &Sources) -> Result<Vec<RestoredFile>> {
        let _lock = store::lock_ghosts_shared(&self.root)?;
        self.restore_soul_locked(ghost_id, sources, true)
    }

    /// What [`Self::restore_soul`] would do, writing nothing: `Restored` means it would put
    /// that file back.
    pub fn restore_plan(&self, ghost_id: &str, sources: &Sources) -> Result<Vec<RestoredFile>> {
        let _lock = store::lock_ghosts_shared(&self.root)?;
        self.restore_soul_locked(ghost_id, sources, false)
    }

    /// [`Self::restore_soul`] (or with `apply` false, [`Self::restore_plan`]) for a caller
    /// holding the shared ghosts lock.
    fn restore_soul_locked(
        &self,
        ghost_id: &str,
        sources: &Sources,
        apply: bool,
    ) -> Result<Vec<RestoredFile>> {
        let (entry, dir, manifest) = self.load_existing(ghost_id)?;
        if !entry.soul_kept || manifest.archived_at_ms.is_some() {
            bail!("the soul of {ghost_id} was pruned; summon it by séance");
        }
        let roots = [&sources.claude_projects, &sources.codex_sessions];
        let mut sessions: Vec<&SessionEntry> = manifest.sessions.iter().collect();
        sessions.sort_by_key(|s| s.role != Role::Lineage);
        // Companions take their session's time too: only transcripts' times are read.
        let files: Vec<(&SoulFile, i64)> = sessions
            .iter()
            .flat_map(|s| {
                std::iter::once(&s.file)
                    .chain(&s.companions)
                    .map(|f| (f, s.modified_ms))
            })
            .collect();
        if let Some(bad) = files.iter().map(|(f, _)| &f.original_path).find(|path| {
            !path.is_absolute()
                || path.components().any(|c| matches!(c, Component::ParentDir))
                || !roots.iter().any(|r| path.starts_with(r))
        }) {
            bail!(
                "refusing to restore outside the session roots: {}",
                bad.display()
            );
        }
        files
            .into_iter()
            .map(|(file, modified_ms)| {
                let outcome = restore_file(&dir, file, modified_ms, apply)
                    .with_context(|| format!("restoring {ghost_id}"))?;
                Ok(RestoredFile {
                    path: file.original_path.clone(),
                    outcome,
                })
            })
            .collect()
    }
}

/// Copies what capture found into `dir`, merged into the ghost's earlier sessions. A file
/// whose source hasn't changed since the last burial keeps its copy.
fn copy_souls(
    dir: &Path,
    existing: Option<&Manifest>,
    found: &[Found],
    agent: Agent,
    warnings: &mut Vec<String>,
) -> Vec<SessionEntry> {
    let mut sessions = existing.map(|m| m.sessions.clone()).unwrap_or_default();
    let mut copy = |src: &Path, ghost_path: &str, kept: Option<SoulFile>| {
        kept.map(Ok)
            .unwrap_or_else(|| capture::copy_gz(src, dir, ghost_path))
            .map_err(|e| warnings.push(format!("copying {}: {e:#}", src.display())))
            .ok()
    };
    for f in found {
        let old = sessions.iter().position(|s| s.id == f.id);
        let kept = old
            .map(|i| &sessions[i])
            .filter(|s| s.modified_ms == f.modified_ms)
            .and_then(|s| unchanged(dir, &s.file));
        let Some(file) = copy(&f.path, &f.ghost_path, kept) else {
            continue;
        };
        let mut companions = old
            .map(|i| sessions[i].companions.clone())
            .unwrap_or_default();
        for (src, ghost_path) in &f.companions {
            let kept = companions
                .iter()
                .find(|c| &c.original_path == src)
                .and_then(|c| unchanged(dir, c));
            if let Some(c) = copy(src, ghost_path, kept) {
                companions.retain(|o| o.original_path != c.original_path);
                companions.push(c);
            }
        }
        if f.role == Role::Main {
            for s in sessions.iter_mut().filter(|s| s.role == Role::Main) {
                s.role = Role::Earlier;
            }
        }
        let entry = SessionEntry {
            agent,
            id: f.id.clone(),
            role: f.role,
            file,
            modified_ms: f.modified_ms,
            first_ts: f.facts.first_ts.clone(),
            last_ts: f.facts.last_ts.clone(),
            cwd: f.facts.cwd.clone(),
            cli_version: f.facts.version.clone(),
            forked_from: f.facts.forked_from.clone(),
            companions,
        };
        match old {
            Some(i) => sessions[i] = entry,
            None => sessions.push(entry),
        }
    }
    sessions.sort_by_key(|s| {
        (
            s.role == Role::Lineage,
            s.role != Role::Main,
            std::cmp::Reverse(s.modified_ms),
        )
    });
    sessions
}

/// `file` again when its source still has the size it was copied at and the copy is there.
fn unchanged(dir: &Path, file: &SoulFile) -> Option<SoulFile> {
    let same_size = fs::metadata(&file.original_path).is_ok_and(|m| m.len() == file.bytes);
    let copied = store::inside(dir, &file.ghost_path).is_ok_and(|p| p.is_file());
    (same_size && copied).then(|| file.clone())
}

/// The manifest for this burial, with the ghost's earlier facts where this one has none.
/// The caller fills in the ghost id, soul size and warnings.
fn build_manifest(
    cert: &DeathCertificate,
    existing: Option<&Manifest>,
    found: &[Found],
    sessions: Vec<SessionEntry>,
    extras: capture::Extras,
) -> Manifest {
    let now = crate::control::server::now_ms();
    let raw_kickoff = kickoff_of(found);
    let main = found.iter().find(|f| f.role == Role::Main);
    let stand_in = !cert.node_id.starts_with("term:")
        && existing.is_some_and(|m| m.orca.node_id.starts_with("term:"));
    // An older death (an aging burial dated to the last write) never replaces a newer one.
    // Nor does a worktree cleanup days after a real death: it only adds the archive and HEAD.
    let latest_death = existing.map(|m| &m.death).filter(|d| {
        d.at_ms > cert.died_at_ms
            || cert.cause == Cause::WorktreeRemoved
                && matches!(d.cause, Cause::Closed | Cause::Finished | Cause::Vanished)
    });
    let old_worktree = existing.map(|m| m.worktree.clone()).unwrap_or_default();
    let old_orca = existing.map(|m| m.orca.clone()).unwrap_or_default();

    let mut links = existing.map(|m| m.links.clone()).unwrap_or_default();
    for f in found.iter().filter(|f| f.role != Role::Lineage) {
        merge(&mut links.prs, &f.facts.prs);
        merge(&mut links.beads, &f.facts.beads);
        merge(&mut links.ledger_notes, &f.facts.ledger_notes);
    }
    if let Some(pr) = cert.finish.as_ref().and_then(|f| f.pr_url.clone()) {
        merge(&mut links.prs, &[pr]);
    }
    for list in [&mut links.prs, &mut links.ledger_notes] {
        *list = list.iter().map(|s| scrub::scrub(s)).collect();
    }

    // A dwarf's kickoff never changes, even when its first transcript is gone.
    let kickoff = existing
        .and_then(|m| m.kickoff.clone())
        .or_else(|| raw_kickoff.map(quote_text));
    let finish = cert
        .finish
        .clone()
        .map(|f| FinishInfo {
            summary: scrub::scrub(&f.summary),
            pr_url: f.pr_url.map(|u| scrub::scrub(&u)),
            ..f
        })
        .or_else(|| existing.and_then(|m| m.death.finish.clone()));
    let reports = if extras.reports.is_empty() {
        existing.map(|m| m.reports.clone()).unwrap_or_default()
    } else {
        let recent = &extras.reports[extras.reports.len().saturating_sub(3)..];
        recent
            .iter()
            .map(|r| manifest::ReportLine {
                summary: scrub::scrub(&r.summary),
                url: r.url.as_deref().map(scrub::scrub),
                ..r.clone()
            })
            .collect()
    };
    let summary = finish
        .as_ref()
        .map(|f| f.summary.as_str())
        .or_else(|| kickoff.as_deref().and_then(|k| k.lines().next()))
        .map(|s| crate::finish::clip(s, MAX_SUMMARY))
        .unwrap_or_default();
    let mut extra_files = existing.map(|m| m.extras.clone()).unwrap_or_default();
    merge(&mut extra_files, &extras.files);
    let worktree = WorktreeInfo {
        path: cert.worktree.clone().or(old_worktree.path),
        orca_id: cert.orca_worktree_id.clone().or(old_worktree.orca_id),
        branch: cert.branch.clone().or(old_worktree.branch),
        head: cert.head.clone().or(old_worktree.head),
        archive: cert.archive.clone().or(old_worktree.archive),
    };
    Manifest {
        schema: manifest::SCHEMA,
        ghost_id: String::new(),
        name: cert
            .name
            .clone()
            .or_else(|| existing.and_then(|m| m.name.clone()))
            .or_else(|| raw_kickoff.and_then(epitaph::name_from_kickoff)),
        // A pane's or worktree's certificate only stands in for the terminal's; its label (a
        // folder name) doesn't replace the dwarf's.
        label: Some(cert.label.clone())
            .filter(|l| !l.is_empty() && !stand_in)
            .or_else(|| existing.map(|m| m.label.clone()))
            .unwrap_or_else(|| cert.label.clone()),
        agent: cert.agent,
        model: main
            .and_then(|f| f.facts.model.clone())
            .or_else(|| existing.and_then(|m| m.model.clone())),
        effort: main
            .and_then(|f| f.facts.effort.clone())
            .or_else(|| existing.and_then(|m| m.effort.clone())),
        kind: cert.kind.or_else(|| existing.and_then(|m| m.kind)),
        repo: cert
            .repo
            .clone()
            .or_else(|| existing.and_then(|m| m.repo.clone()))
            .or_else(|| worktree.path.as_deref().and_then(crate::model::repo_of)),
        worktree,
        orca: OrcaInfo {
            // A terminal's node id beats a pane's or a worktree's, which only stand in for it.
            node_id: existing
                .map(|m| m.orca.node_id.clone())
                .filter(|old| old.starts_with("term:") || !cert.node_id.starts_with("term:"))
                .unwrap_or_else(|| cert.node_id.clone()),
            handle: cert.handle.clone().or(old_orca.handle),
            pane_key: cert.pane_key.clone().or(old_orca.pane_key),
            run_id: cert.run_id.clone().or(old_orca.run_id),
            task_id: cert.task_id.clone().or(old_orca.task_id),
            dispatch_id: cert.dispatch_id.clone().or(old_orca.dispatch_id),
        },
        links,
        death: Death {
            at_ms: latest_death.map_or(cert.died_at_ms, |d| d.at_ms),
            cause: latest_death.map_or(cert.cause, |d| d.cause),
            finish,
            last_status: cert
                .last_status
                .clone()
                .or(extras.last_status)
                .map(|s| scrub::scrub(&s))
                .or_else(|| existing.and_then(|m| m.death.last_status.clone())),
            note: latest_death
                .and_then(|d| d.note.clone())
                .or_else(|| cert.note.as_deref().map(scrub::scrub))
                .or_else(|| existing.and_then(|m| m.death.note.clone())),
        },
        kickoff,
        last_words: main
            .and_then(|f| f.facts.last_words.as_deref())
            .map(quote_text)
            .or_else(|| existing.and_then(|m| m.last_words.clone())),
        reports,
        sessions,
        extras: extra_files,
        warnings: Vec::new(),
        previous_ghost: cert
            .previous_ghost
            .clone()
            .or_else(|| existing.and_then(|m| m.previous_ghost.clone())),
        archived_at_ms: None,
        stats: None,
        pinned: existing.is_some_and(|m| m.pinned),
        soul_kept: false,
        soul_bytes: 0,
        eulogy: EulogyState::Pending,
        eulogy_attempts: 0,
        eulogy_burial: existing.and_then(|m| m.eulogy_burial),
        eulogy_key: existing.and_then(|m| m.eulogy_key.clone()),
        summary,
        buried_at_ms: existing.map_or(now, |m| m.buried_at_ms),
        reburied_at_ms: existing
            .map(|m| [m.reburied_at_ms.as_slice(), &[now]].concat())
            .unwrap_or_default(),
        risings: existing.map(|m| m.risings.clone()).unwrap_or_default(),
        captured_by: format!("stronghold {}", crate::update::Build::current().commit),
    }
}

/// Deletes `soul/` and records that the soul is gone.
fn drop_soul(dir: &Path, manifest: &mut Manifest) -> Result<()> {
    let soul = dir.join("soul");
    if fs::symlink_metadata(&soul).is_ok() {
        fs::remove_dir_all(&soul).with_context(|| format!("removing {}", soul.display()))?;
    }
    manifest.soul_kept = false;
    manifest.soul_bytes = 0;
    Ok(())
}

/// Puts `file` back with the mtime it had at burial, so the restored session doesn't look like
/// the newest one in its folder and get mapped onto a live terminal there.
fn restore_file(dir: &Path, file: &SoulFile, modified_ms: i64, apply: bool) -> Result<Restore> {
    if !store::inside(dir, &file.ghost_path)?.is_file() {
        return Ok(Restore::Missing);
    }
    let target = &file.original_path;
    // Anything already at the target stays; only a plain file with the same bytes matches.
    let present = || -> Result<Restore> {
        let meta = fs::symlink_metadata(target)?;
        let same = meta.is_file()
            && meta.len() == file.bytes
            && capture::sha256_file(target)? == file.sha256;
        Ok(if same {
            Restore::AlreadyPresent
        } else {
            Restore::Conflict
        })
    };
    if fs::symlink_metadata(target).is_ok() {
        return present();
    }
    if !apply {
        return Ok(Restore::Restored);
    }
    let parent = target
        .parent()
        .with_context(|| format!("{} has no parent", target.display()))?;
    store::private_dir(parent)?;
    let mut tmp = store::temp_in(parent)?;
    unpack(dir, file, tmp.as_file_mut())?;
    if let Ok(ms) = u64::try_from(modified_ms) {
        tmp.as_file()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms))?;
    }
    store::flush(tmp.as_file())?;
    match tmp.persist_noclobber(target) {
        Ok(_) => Ok(Restore::Restored),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => present(),
        Err(e) => Err(e.error.into()),
    }
}

/// Writes the ghost's own copy of its main transcript to a new 0600 file `to`; `false` when the
/// ghost has none. The caller holds the shared ghosts lock.
fn copy_main_transcript(ghost: &Ghost, to: &Path) -> Result<bool> {
    let Some(main) = ghost.manifest.main_session() else {
        return Ok(false);
    };
    if !store::inside(&ghost.dir, &main.file.ghost_path)?.is_file() {
        return Ok(false);
    }
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)?;
    unpack(&ghost.dir, &main.file, &mut out)?;
    Ok(true)
}

/// Writes the original bytes of `file`, gzipped in ghost dir `dir`, to `out`; fails unless they
/// match its checksum. Errors name the copy by its path inside the ghost dir.
fn unpack(dir: &Path, file: &SoulFile, out: &mut impl io::Write) -> Result<()> {
    let copy = store::inside(dir, &file.ghost_path)?;
    let mut gz = capture::Hashing::new(flate2::read::GzDecoder::new(io::BufReader::new(
        fs::File::open(copy).with_context(|| format!("opening {}", file.ghost_path))?,
    )));
    io::copy(&mut gz, out).with_context(|| format!("unpacking {}", file.ghost_path))?;
    if gz.sha256() != file.sha256 {
        bail!("{} fails its checksum", file.ghost_path);
    }
    Ok(())
}

/// The manifest in a ghost dir, which must be there and be `entry`'s.
fn manifest_of(dir: &Path, entry: &IndexEntry) -> Result<Manifest> {
    let manifest =
        read_manifest(dir)?.with_context(|| format!("{} has no manifest", dir.display()))?;
    if manifest.ghost_id != entry.ghost_id {
        bail!(
            "{} holds {}, not {}",
            dir.display(),
            manifest.ghost_id,
            entry.ghost_id
        );
    }
    Ok(manifest)
}

/// The manifest in `dir`, `None` when there is none. Any other failure is an error.
fn read_manifest(dir: &Path) -> Result<Option<Manifest>> {
    let path = dir.join("manifest.json");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .with_context(|| format!("parsing {}", path.display()))
}

/// Bytes of the regular files under `dir`.
fn dir_size(dir: &Path) -> u64 {
    capture::files_under(dir)
        .iter()
        .filter_map(|p| fs::symlink_metadata(p).ok())
        .map(|m| m.len())
        .sum()
}

/// The kickoff of the dwarf's earliest own session, in full.
fn kickoff_of(found: &[Found]) -> Option<&str> {
    found
        .iter()
        .filter(|f| f.role != Role::Lineage && f.facts.kickoff.is_some())
        .min_by_key(|f| {
            f.facts
                .first_ts
                .as_deref()
                .and_then(capture::ts_ms)
                .unwrap_or(f.modified_ms)
        })
        .and_then(|f| f.facts.kickoff.as_deref())
}

/// Scrubbed and shortened.
fn quote_text(text: &str) -> String {
    crate::finish::clip(&scrub::scrub(text), epitaph::MAX_QUOTE)
}

fn merge(list: &mut Vec<String>, more: &[String]) {
    let mut seen: BTreeSet<String> = list.iter().cloned().collect();
    list.extend(more.iter().filter(|m| seen.insert((*m).clone())).cloned());
}

/// Lowercase ASCII letters and digits joined by single dashes, at most 40 characters.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(40);
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "dwarf".into()
    } else {
        out.into()
    }
}
