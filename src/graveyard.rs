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

mod capture;
mod cli;
mod epitaph;
pub mod manifest;
mod retention;
pub mod scrub;
mod store;
#[cfg(test)]
mod tests;
mod transcript;

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};

pub use cli::run_cli;
pub use manifest::{
    Agent, Cause, DeathCertificate, EulogyState, FinishInfo, IndexEntry, Manifest, Role,
    SessionEntry, SoulFile,
};
pub use retention::{Pruned, RetentionPolicy};

use capture::Found;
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
}

/// A burial matched a ghost Karl forgot. Only a `manual` burial brings it back; anything else
/// should drop its certificate rather than retry.
#[derive(Debug, thiserror::Error)]
#[error("ghost {ghost_id} was forgotten; only a manual burial brings it back")]
pub struct Forgotten {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoredFile {
    pub path: PathBuf,
    pub outcome: Restore,
}

/// What a burial would do; [`Graveyard::bury`] carries it out.
#[derive(Debug, Clone)]
pub(crate) struct Burial {
    pub ghost_id: String,
    /// The ghost dir.
    pub dir: PathBuf,
    pub reburial: bool,
    /// Session files to copy, main first.
    pub found: Vec<Found>,
    pub warnings: Vec<String>,
    rel_dir: String,
    existing: Option<Manifest>,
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

    fn entry(&self, ghost_id: &str) -> Result<IndexEntry> {
        self.list()?
            .into_iter()
            .find(|e| e.ghost_id == ghost_id)
            .with_context(|| format!("no ghost {ghost_id}"))
    }

    /// The ghost's dir, refusing an index entry that points outside the root or at a symlink.
    fn ghost_dir(&self, entry: &IndexEntry) -> Result<PathBuf> {
        let dir = store::inside(&self.root, &entry.dir)?;
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() => Ok(dir),
            Ok(_) => bail!("ghost dir {} is not a plain directory", dir.display()),
            Err(e) => Err(e).with_context(|| format!("ghost dir {}", dir.display())),
        }
    }

    /// The manifest and epitaph of a living ghost; `None` also when its folder is gone.
    pub fn get(&self, ghost_id: &str) -> Result<Option<Ghost>> {
        let Some(entry) = self.list()?.into_iter().find(|e| e.ghost_id == ghost_id) else {
            return Ok(None);
        };
        if fs::symlink_metadata(store::inside(&self.root, &entry.dir)?).is_err() {
            return Ok(None);
        }
        let dir = self.ghost_dir(&entry)?;
        let manifest = read_manifest(&dir)?;
        let epitaph = fs::read_to_string(dir.join("epitaph.md")).unwrap_or_default();
        Ok(Some(Ghost {
            manifest,
            epitaph,
            dir,
        }))
    }

    /// Works out the ghost, its dir and the files a burial would copy, without writing.
    pub(crate) fn plan(&self, cert: &DeathCertificate, sources: &Sources) -> Result<Burial> {
        let mut finding = capture::find(cert, sources);
        let entries: Vec<IndexEntry> = self
            .index()
            .latest()?
            .into_iter()
            .filter(|e| e.agent == cert.agent)
            .collect();
        // Only sessions named for this dwarf (certificate, session map) tie it to a ghost; a
        // session guessed from the worktree may be another dwarf's.
        let named = &finding.candidate_ids;
        let main = finding
            .found
            .iter()
            .find(|f| f.role == Role::Main)
            .map(|f| f.id.clone());
        let target = main
            .as_ref()
            .and_then(|m| {
                let id = format!("{}:{m}", cert.agent.as_str());
                entries.iter().find(|e| {
                    (e.ghost_id == id || e.sessions.contains(m))
                        && (named.contains(m) || e.node_id == cert.node_id)
                })
            })
            .or_else(|| {
                entries
                    .iter()
                    .filter(|e| e.sessions.iter().any(|s| named.contains(s)))
                    .max_by_key(|e| e.died_at_ms)
            })
            .or_else(|| {
                // Only a burial with no session falls back to the node: one with a session
                // gets its own `<agent>:<main>` ghost.
                entries
                    .iter()
                    .filter(|e| main.is_none() && e.node_id == cert.node_id)
                    .max_by_key(|e| e.died_at_ms)
            });
        if let Some(target) = target.filter(|t| t.forgotten)
            && cert.cause != Cause::Manual
        {
            return Err(Forgotten {
                ghost_id: target.ghost_id.clone(),
            }
            .into());
        }

        // A session belongs to one ghost only; lineage may be shared by several forks.
        let target_id = target.map(|t| t.ghost_id.as_str());
        finding.found.retain(|f| {
            let owner = entries.iter().find(|e| {
                f.role != Role::Lineage
                    && Some(e.ghost_id.as_str()) != target_id
                    && e.sessions.contains(&f.id)
            });
            if let Some(owner) = owner {
                finding.warnings.push(format!(
                    "session {} already belongs to {}; left there",
                    f.id, owner.ghost_id
                ));
            }
            owner.is_none()
        });
        if !finding.found.iter().any(|f| f.role == Role::Main)
            && let Some(newest) = finding.found.iter_mut().find(|f| f.role != Role::Lineage)
        {
            newest.role = Role::Main;
        }

        let ghost_id = match (target, finding.found.iter().find(|f| f.role == Role::Main)) {
            (Some(target), _) => target.ghost_id.clone(),
            (None, Some(main)) => format!("{}:{}", cert.agent.as_str(), main.id),
            (None, None) => format!("node:{}:{}", cert.node_id, cert.died_at_ms),
        };
        let (rel_dir, existing) = match target.filter(|t| !t.forgotten) {
            // A ghost dir deleted by hand is recreated where the index says it was.
            Some(entry) if !self.root.join(&entry.dir).exists() => {
                store::inside(&self.root, &entry.dir)?;
                (entry.dir.clone(), None)
            }
            Some(entry) => (
                entry.dir.clone(),
                read_manifest(&self.ghost_dir(entry)?).ok(),
            ),
            None => (self.new_dir(cert, &finding.found, &ghost_id), None),
        };
        Ok(Burial {
            dir: self.root.join(&rel_dir),
            reburial: existing.is_some(),
            ghost_id,
            found: finding.found,
            warnings: finding.warnings,
            rel_dir,
            existing,
        })
    }

    /// `YYYY/MM/<date>-<slug>-<id8>`, suffixed if another ghost already has that folder.
    fn new_dir(&self, cert: &DeathCertificate, found: &[Found], ghost_id: &str) -> String {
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
            None => capture::hex(&<sha2::Sha256 as sha2::Digest>::digest(ghost_id))[..8].to_owned(),
        };
        let base = format!(
            "{}/{}-{slug}-{short}",
            when.strftime("%Y/%m"),
            when.strftime("%Y-%m-%d")
        );
        // A folder without a manifest is left from a burial that failed; reuse it.
        let free = |dir: &str| {
            let path = self.root.join(dir);
            read_manifest(&path).map_or(true, |m| m.ghost_id == ghost_id)
        };
        std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base}-{n}")))
            .find(|dir| free(dir))
            .unwrap_or(base)
    }

    /// Buries a dwarf: copies its soul, writes its manifest and epitaph, and indexes it. Burying
    /// the same dwarf again updates its ghost.
    pub fn bury(&self, cert: &DeathCertificate, sources: &Sources) -> Result<GhostRef> {
        store::prepare_root(&self.root)?;
        let _lock = store::lock_ghosts(&self.root)?;
        let burial = self.plan(cert, sources)?;
        self.carry_out(cert, sources, burial)
    }

    fn carry_out(
        &self,
        cert: &DeathCertificate,
        sources: &Sources,
        burial: Burial,
    ) -> Result<GhostRef> {
        let dir = &burial.dir;
        store::private_dir(dir)?;
        let now = crate::control::server::now_ms();
        let mut warnings = burial.warnings.clone();
        let existing = burial.existing.as_ref();
        let mut sessions: Vec<SessionEntry> =
            existing.map(|m| m.sessions.clone()).unwrap_or_default();
        for f in &burial.found {
            let copied = store::inside(dir, &f.ghost_path)
                .and_then(|dest| Ok(capture::copy_gz(&f.path, &dest, &f.ghost_path)?));
            let file = match copied {
                Ok(file) => file,
                Err(e) => {
                    warnings.push(format!("copying {}: {e:#}", f.path.display()));
                    continue;
                }
            };
            let old = sessions
                .iter()
                .position(|s| s.id == f.id && s.agent == f.agent);
            let mut companions = old
                .map(|i| sessions[i].companions.clone())
                .unwrap_or_default();
            for (src, ghost_path) in &f.companions {
                let copied = store::inside(dir, ghost_path)
                    .and_then(|dest| Ok(capture::copy_gz(src, &dest, ghost_path)?));
                match copied {
                    Ok(c) => {
                        companions.retain(|o| o.original_path != c.original_path);
                        companions.push(c);
                    }
                    Err(e) => warnings.push(format!("copying {}: {e:#}", src.display())),
                }
            }
            let entry = SessionEntry {
                agent: f.agent,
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
            if entry.role == Role::Main {
                for s in sessions.iter_mut().filter(|s| s.role == Role::Main) {
                    s.role = Role::Earlier;
                }
            }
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

        let extras = capture::extras(cert, sources, dir);
        warnings.extend(extras.warnings);
        let own: Vec<&Found> = burial
            .found
            .iter()
            .filter(|f| f.role != Role::Lineage)
            .collect();
        let raw_kickoff = kickoff_of(&burial.found);
        let main = own.iter().find(|f| f.role == Role::Main);
        let last_words = main
            .and_then(|f| f.facts.last_words.as_deref())
            .map(quote_text);
        let mut links = existing.map(|m| m.links.clone()).unwrap_or_default();
        for f in &own {
            merge(&mut links.prs, &f.facts.prs);
            merge(&mut links.beads, &f.facts.beads);
            merge(&mut links.ledger_notes, &f.facts.ledger_notes);
        }
        if let Some(pr) = cert.finish.as_ref().and_then(|f| f.pr_url.clone()) {
            merge(&mut links.prs, &[pr]);
        }
        links.ledger_notes = links.ledger_notes.iter().map(|n| scrub::scrub(n)).collect();

        let soul_bytes = dir_size(&dir.join("soul"));
        let pick = |new: Option<String>, old: fn(&Manifest) -> Option<String>| {
            new.or_else(|| existing.and_then(old))
        };
        // A dwarf's kickoff never changes, even when its first transcript is gone.
        let kickoff = existing
            .and_then(|m| m.kickoff.clone())
            .or_else(|| raw_kickoff.map(quote_text));
        let name = cert
            .name
            .clone()
            .or_else(|| existing.and_then(|m| m.name.clone()))
            .or_else(|| raw_kickoff.and_then(epitaph::name_from_kickoff));
        let finish = cert
            .finish
            .clone()
            .map(|f| FinishInfo {
                summary: scrub::scrub(&f.summary),
                ..f
            })
            .or_else(|| existing.and_then(|m| m.death.finish.clone()));
        let last_status = cert
            .last_status
            .clone()
            .or(extras.last_status)
            .map(|s| scrub::scrub(&s))
            .or_else(|| existing.and_then(|m| m.death.last_status.clone()));
        let reports = if extras.reports.is_empty() {
            existing.map(|m| m.reports.clone()).unwrap_or_default()
        } else {
            let recent = &extras.reports[extras.reports.len().saturating_sub(3)..];
            recent
                .iter()
                .map(|r| manifest::ReportLine {
                    summary: scrub::scrub(&r.summary),
                    ..r.clone()
                })
                .collect()
        };
        let summary = finish
            .as_ref()
            .map(|f| f.summary.clone())
            .or_else(|| {
                kickoff
                    .as_deref()
                    .and_then(|k| k.lines().next())
                    .map(str::to_owned)
            })
            .map(|s| epitaph::shorten(&s, MAX_SUMMARY))
            .unwrap_or_default();
        let mut extra_files = existing.map(|m| m.extras.clone()).unwrap_or_default();
        merge(&mut extra_files, &extras.files);
        let worktree = WorktreeInfo {
            path: pick(cert.worktree.clone(), |m| m.worktree.path.clone()),
            orca_id: pick(cert.orca_worktree_id.clone(), |m| {
                m.worktree.orca_id.clone()
            }),
            branch: pick(cert.branch.clone(), |m| m.worktree.branch.clone()),
            head: pick(cert.head.clone(), |m| m.worktree.head.clone()),
            archive: pick(cert.archive.clone(), |m| m.worktree.archive.clone()),
        };
        let manifest = Manifest {
            schema: manifest::SCHEMA,
            ghost_id: burial.ghost_id.clone(),
            name,
            label: Some(cert.label.clone())
                .filter(|l| !l.is_empty())
                .or_else(|| existing.map(|m| m.label.clone()))
                .unwrap_or_default(),
            agent: cert.agent,
            model: pick(main.and_then(|f| f.facts.model.clone()), |m| {
                m.model.clone()
            }),
            effort: pick(main.and_then(|f| f.facts.effort.clone()), |m| {
                m.effort.clone()
            }),
            kind: cert.kind.or_else(|| existing.and_then(|m| m.kind)),
            repo: pick(cert.repo.clone(), |m| m.repo.clone())
                .or_else(|| worktree.path.as_deref().and_then(crate::model::repo_of)),
            worktree,
            orca: OrcaInfo {
                node_id: existing.map_or_else(|| cert.node_id.clone(), |m| m.orca.node_id.clone()),
                handle: pick(cert.handle.clone(), |m| m.orca.handle.clone()),
                pane_key: pick(cert.pane_key.clone(), |m| m.orca.pane_key.clone()),
                run_id: pick(cert.run_id.clone(), |m| m.orca.run_id.clone()),
                task_id: pick(cert.task_id.clone(), |m| m.orca.task_id.clone()),
                dispatch_id: pick(cert.dispatch_id.clone(), |m| m.orca.dispatch_id.clone()),
            },
            links,
            death: Death {
                at_ms: cert.died_at_ms,
                cause: cert.cause,
                finish,
                last_status,
            },
            kickoff,
            last_words: pick(last_words, |m| m.last_words.clone()),
            reports,
            sessions,
            extras: extra_files,
            warnings,
            previous_ghost: pick(cert.previous_ghost.clone(), |m| m.previous_ghost.clone()),
            pinned: existing.is_some_and(|m| m.pinned),
            soul_kept: soul_bytes > 0,
            soul_bytes,
            eulogy: EulogyState::Pending,
            summary,
            buried_at_ms: existing.map_or(now, |m| m.buried_at_ms),
            reburied_at_ms: existing
                .map(|m| {
                    let mut at = m.reburied_at_ms.clone();
                    at.push(now);
                    at
                })
                .unwrap_or_default(),
            captured_by: format!("stronghold {}", crate::update::Build::current().commit),
        };
        self.save(dir, &burial.rel_dir, &manifest)?;
        Ok(GhostRef {
            ghost_id: burial.ghost_id,
            dir: burial.dir,
            reburied: burial.reburial,
        })
    }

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
        let entry = self.entry(ghost_id)?;
        let dir = self.ghost_dir(&entry)?;
        let mut manifest = read_manifest(&dir)?;
        edit(&dir, &mut manifest)?;
        self.save(&dir, &entry.dir, &manifest)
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
        if keep_epitaph {
            return self.update(ghost_id, drop_soul);
        }
        let _lock = store::lock_ghosts(&self.root)?;
        let entry = self.entry(ghost_id)?;
        let dir = store::inside(&self.root, &entry.dir)?;
        if fs::symlink_metadata(&dir).is_ok() {
            let dir = self.ghost_dir(&entry)?;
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
        let entry = self.entry(ghost_id)?;
        if !entry.soul_kept {
            bail!("the soul of {ghost_id} was pruned; summon it by séance");
        }
        let dir = self.ghost_dir(&entry)?;
        let manifest = read_manifest(&dir)?;
        let roots = [&sources.claude_projects, &sources.codex_sessions];
        let mut sessions: Vec<&SessionEntry> = manifest.sessions.iter().collect();
        sessions.sort_by_key(|s| s.role != Role::Lineage);
        let files: Vec<&SoulFile> = sessions
            .iter()
            .flat_map(|s| std::iter::once(&s.file).chain(&s.companions))
            .collect();
        if let Some(bad) = files.iter().map(|f| &f.original_path).find(|path| {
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
            .map(|file| {
                Ok(RestoredFile {
                    path: file.original_path.clone(),
                    outcome: restore_file(&dir, file)?,
                })
            })
            .collect()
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

fn restore_file(dir: &Path, file: &SoulFile) -> Result<Restore> {
    let ghost = store::inside(dir, &file.ghost_path)?;
    if !ghost.is_file() {
        return Ok(Restore::Missing);
    }
    let target = &file.original_path;
    let present = |target: &Path| -> Result<Restore> {
        Ok(if capture::sha256_file(target)? == file.sha256 {
            Restore::AlreadyPresent
        } else {
            Restore::Conflict
        })
    };
    if fs::symlink_metadata(target).is_ok() {
        return present(target);
    }
    if let Some(parent) = target.parent() {
        store::private_dir(parent)?;
    }
    let tmp = store::temp_path(target);
    let result = (|| -> Result<Restore> {
        let mut gz = flate2::read::GzDecoder::new(io::BufReader::new(fs::File::open(&ghost)?));
        let mut out = store::private_file(&tmp)?;
        io::copy(&mut gz, &mut out)?;
        out.sync_all()?;
        if capture::sha256_file(&tmp)? != file.sha256 {
            bail!("ghost copy {} fails its checksum", ghost.display());
        }
        // A hard link never replaces a file that appeared meanwhile.
        match fs::hard_link(&tmp, target) {
            Ok(()) => Ok(Restore::Restored),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => present(target),
            Err(e) => Err(e.into()),
        }
    })();
    let _ = fs::remove_file(&tmp);
    result
}

fn read_manifest(dir: &Path) -> Result<Manifest> {
    let path = dir.join("manifest.json");
    let bytes = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))
}

/// Bytes of the regular files under `dir`.
fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            match entry.metadata() {
                Ok(m) if m.is_dir() => stack.push(entry.path()),
                Ok(m) if m.is_file() => total += m.len(),
                _ => {}
            }
        }
    }
    total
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
    epitaph::shorten(&scrub::scrub(text), epitaph::MAX_QUOTE)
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
