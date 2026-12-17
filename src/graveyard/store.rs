//! The graveyard on disk: a private root that is never cloud-synced or indexed by Spotlight,
//! and files only the user can read.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use tempfile::NamedTempFile;

use super::manifest::IndexEntry;

pub const INDEX_FILE: &str = "index.jsonl";
/// Spotlight skips a folder holding this file.
pub const NEVER_INDEX: &str = ".metadata_never_index";
/// Held exclusively while ghost dirs change, shared while a soul is read back.
const GHOSTS_LOCK: &str = "ghosts.lock";

/// Folders under the home dir that sync to a cloud.
const SYNCED: [&str; 2] = ["Library/Mobile Documents", "Library/CloudStorage"];
/// iCloud Drive; with "Desktop & Documents" on, those two folders appear inside it.
const ICLOUD_DRIVE: &str = "Library/Mobile Documents/com~apple~CloudDocs";

/// Fails when `root`, after following symlinks, is inside a cloud-synced folder of `home`, or
/// inside `~/Documents` or `~/Desktop` while iCloud syncs that folder.
pub fn refuse_synced(root: &Path, home: &Path) -> Result<()> {
    if root.components().any(|c| c == Component::ParentDir) {
        bail!(
            "the graveyard root must not contain `..`: {}",
            root.display()
        );
    }
    let root = resolve(root);
    for home in [home.to_path_buf(), resolve(home)] {
        let mut synced: Vec<PathBuf> = SYNCED.iter().map(|s| home.join(s)).collect();
        for folder in ["Documents", "Desktop"] {
            if home.join(ICLOUD_DRIVE).join(folder).exists() {
                synced.push(home.join(folder));
            }
        }
        if let Some(cloud) = synced.iter().find(|s| root.starts_with(s)) {
            bail!(
                "refusing to keep the graveyard at {}: {} syncs to the cloud. Set \
                 STRONGHOLD_GRAVEYARD_DIR to a local folder.",
                root.display(),
                cloud.display()
            );
        }
    }
    Ok(())
}

/// `path` with its longest existing ancestor canonicalised, so symlinks along the way count.
fn resolve(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut base = path;
    loop {
        if let Ok(canonical) = fs::canonicalize(base) {
            return rest.iter().rev().fold(canonical, |p, c| p.join(c));
        }
        match (base.parent(), base.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                base = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Creates `dir` and missing parents as 0700.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// Creates the root (0700, even if it existed) with its Spotlight marker.
pub fn prepare_root(root: &Path) -> io::Result<()> {
    private_dir(root)?;
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
    let marker = root.join(NEVER_INDEX);
    if !marker.exists() {
        write_private(&marker, b"")?;
    }
    Ok(())
}

/// A new 0600 temp file in `dir`, created exclusively under a random dot-name, so no symlink
/// or concurrent writer can be in its place. It is deleted unless persisted.
pub fn temp_in(dir: &Path) -> io::Result<NamedTempFile> {
    tempfile::Builder::new().prefix(".").tempfile_in(dir)
}

/// Flushes `file` to the drive with `fsync`, without the drive-cache flush `sync_all` does on
/// macOS: soul copies are many and their sources stay in place.
pub fn flush(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: `file` owns an open descriptor for the duration of the call.
    if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Writes `bytes` to `path` (0600) through a temp file and a rename.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = temp_in(path.parent().unwrap_or(Path::new(".")))?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

/// A non-empty relative path made only of plain names: no root, `.` or `..`.
pub fn is_safe_rel(rel: &str) -> bool {
    !rel.is_empty()
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// An index entry's dir: `YYYY/MM/<name>`.
pub fn is_ghost_dir(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    is_safe_rel(rel) && parts.len() == 3 && digits(parts[0], 4) && digits(parts[1], 2)
}

/// `rel` under `dir`, refusing anything that could point outside it.
pub fn inside(dir: &Path, rel: &str) -> Result<PathBuf> {
    if !is_safe_rel(rel) {
        bail!("unsafe path in the graveyard: {rel:?}");
    }
    Ok(dir.join(rel))
}

/// A lock file under the root.
pub(super) fn lock(root: &Path, name: &str) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(root.join(name))
}

/// Held while ghost dirs change.
pub fn lock_ghosts(root: &Path) -> io::Result<File> {
    let file = lock(root, GHOSTS_LOCK)?;
    file.lock()?;
    Ok(file)
}

/// Held while a soul is read back, so pruning can't delete it halfway.
pub fn lock_ghosts_shared(root: &Path) -> io::Result<Option<File>> {
    if !root.join(GHOSTS_LOCK).exists() {
        return Ok(None);
    }
    let file = lock(root, GHOSTS_LOCK)?;
    file.lock_shared()?;
    Ok(Some(file))
}

/// [`lock_ghosts_shared`], giving up at `deadline` while a burial or prune holds the lock.
pub fn lock_ghosts_shared_until(root: &Path, deadline: Instant) -> Result<Option<File>> {
    if !root.join(GHOSTS_LOCK).exists() {
        return Ok(None);
    }
    let file = lock(root, GHOSTS_LOCK)?;
    loop {
        match file.try_lock_shared() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(TryLockError::WouldBlock) => bail!("the graveyard is busy with a burial or prune"),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

/// How long a lock that seems taken is tried again. A child forked by another thread holds a
/// copy of every open lock until it execs, so a lock just released can seem taken a moment.
const BRIEFLY: Duration = Duration::from_millis(300);
const RETRY_EVERY: Duration = Duration::from_millis(10);

/// The first of `files` whose exclusive lock is free, or comes free within [`BRIEFLY`], held.
pub fn first_free(mut files: Vec<File>) -> io::Result<Option<File>> {
    let deadline = Instant::now() + BRIEFLY;
    loop {
        for n in 0..files.len() {
            match files[n].try_lock() {
                Ok(()) => return Ok(Some(files.swap_remove(n))),
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(e)) => return Err(e),
            }
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(RETRY_EVERY);
    }
}

/// The lock held while `ghost_id` is being summoned; `None` while another summon holds it (for
/// [`BRIEFLY`]: see there).
pub fn try_summon_lock(root: &Path, ghost_id: &str) -> io::Result<Option<File>> {
    first_free(vec![lock(root, &summon_file(ghost_id))?])
}

pub(super) fn summon_file(ghost_id: &str) -> String {
    use sha2::Digest as _;
    let hash = format!("{:x}", sha2::Sha256::digest(ghost_id));
    format!("summon-{}.lock", &hash[..16])
}

/// One of `slots` consult slots under the root, held for a consultation; `None` while every
/// slot stays taken for [`BRIEFLY`].
pub fn try_consult_slot(root: &Path, slots: usize) -> io::Result<Option<File>> {
    let files = (1..=slots)
        .map(|n| lock(root, &format!("consult-{n}.lock")))
        .collect::<io::Result<_>>()?;
    first_free(files)
}

/// `index.jsonl` under its own lock, so listing never waits on a long copy.
pub struct Index {
    path: PathBuf,
}

impl Index {
    pub fn new(root: &Path) -> Self {
        Self {
            path: root.join(INDEX_FILE),
        }
    }

    fn lock(&self) -> io::Result<File> {
        lock(self.path.parent().unwrap_or(Path::new(".")), "index.lock")
    }

    /// Every readable line in order; a torn line is skipped.
    fn read_all(&self) -> Result<Vec<IndexEntry>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        // Reading (including archive --dry-run) must never create a lock.
        let lock = match File::open(self.path.with_file_name("index.lock")) {
            Ok(file) => Some(file),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        if let Some(lock) = &lock {
            lock.lock_shared()?;
        }
        let bytes =
            fs::read(&self.path).with_context(|| format!("reading {}", self.path.display()))?;
        Ok(bytes
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice(line).ok())
            .collect())
    }

    /// The last line per ghost, forgotten ones included, newest death first.
    pub fn latest(&self) -> Result<Vec<IndexEntry>> {
        let mut latest: BTreeMap<String, IndexEntry> = BTreeMap::new();
        for entry in self.read_all()? {
            latest.insert(entry.ghost_id.clone(), entry);
        }
        let mut latest: Vec<IndexEntry> = latest.into_values().collect();
        latest.sort_by(|a, b| {
            b.died_at_ms
                .cmp(&a.died_at_ms)
                .then_with(|| a.ghost_id.cmp(&b.ghost_id))
        });
        Ok(latest)
    }

    pub fn append(&self, entry: &IndexEntry) -> Result<()> {
        let lock = self.lock()?;
        lock.lock()?;
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)?;
        let mut line = serde_json::to_vec(entry)?;
        line.push(b'\n');
        // Keep a torn last line from swallowing this one.
        let mut last = [0u8];
        let len = file.metadata()?.len();
        if len > 0 {
            use std::io::{Seek, SeekFrom};
            file.seek(SeekFrom::Start(len - 1))?;
            file.read_exact(&mut last)?;
            if last[0] != b'\n' {
                line.insert(0, b'\n');
            }
        }
        file.write_all(&line)?;
        file.sync_all()?;
        File::open(self.path.parent().unwrap_or(Path::new(".")))?.sync_all()?;
        Ok(())
    }
}
