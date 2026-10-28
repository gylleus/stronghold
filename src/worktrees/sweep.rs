//! A renewable sweep lease. The short OS lock serializes acquisition, renewal and release;
//! atomic marker replacement keeps UI readers from seeing partial JSON. A process crash
//! releases the OS lock, so the next sweep can preserve and replace its abandoned marker.
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Serialize};

const HEARTBEAT: Duration = Duration::from_secs(5);
const STALE_MS: i64 = 60_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SweepMarker {
    #[serde(default)]
    pub owner_pid: Option<u32>,
    #[serde(default)]
    pub lease: String,
    pub started_at_ms: i64,
    /// Heartbeat, including while rechecking or archiving a large worktree.
    pub updated_at_ms: i64,
    pub total: usize,
    pub done: usize,
    pub current: Option<String>,
    #[serde(default)]
    pub current_id: Option<String>,
    #[serde(default)]
    pub phase: Option<String>,
}

fn owner_alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    // Signal zero probes existence without sending a signal. EPERM also means alive.
    unsafe {
        libc::kill(pid, 0) == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

fn read(path: &Path) -> Option<SweepMarker> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub fn running_sweep(path: &Path, now_ms: i64) -> Option<SweepMarker> {
    let marker = read(path)?;
    (now_ms.saturating_sub(marker.updated_at_ms) < STALE_MS
        && marker.owner_pid.is_none_or(owner_alive))
    .then_some(marker)
}

// Never unlink this file: all contenders must lock the same inode.
fn lock(path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))
        .map_err(|e| e.to_string())?;
    for _ in 0..100 {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(5)),
            Err(error) => return Err(format!("sweep marker lock: {error}")),
        }
    }
    Err("cleanup already running (marker update)".into())
}

pub(super) fn write_marker(path: &Path, marker: &SweepMarker) -> Result<(), String> {
    let temp = path.with_extension("json.tmp");
    fs::write(
        &temp,
        serde_json::to_vec(marker).map_err(|e| e.to_string())?,
    )
    .and_then(|()| fs::rename(&temp, path))
    .map_err(|e| e.to_string())
}

pub(super) struct SweepGuard {
    path: PathBuf,
    lease: String,
    stop: mpsc::Sender<()>,
    heartbeat: Option<JoinHandle<()>>,
}

impl SweepGuard {
    pub fn acquire(path: &Path, total: usize, now: i64) -> Result<Self, String> {
        Self::acquire_with_interval(path, total, now, HEARTBEAT)
    }

    fn acquire_with_interval(
        path: &Path,
        total: usize,
        now: i64,
        interval: Duration,
    ) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let _lock = lock(path)?;
        if path.exists() {
            let previous = read(path);
            let fresh_unreadable = previous.is_none()
                && fs::metadata(path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age < Duration::from_millis(STALE_MS as u64));
            if running_sweep(path, now).is_some() || fresh_unreadable {
                return Err(format!("cleanup already running: {}", path.display()));
            }
            let stale = path.with_file_name(format!(
                "{}.stale-{}",
                path.file_name().unwrap().to_string_lossy(),
                unique_id()
            ));
            fs::rename(path, &stale).map_err(|e| format!("preserve stale sweep: {e}"))?;
            log::warn!(
                "Recovered interrupted cleanup: {:?}; preserved marker at {}",
                previous,
                stale.display()
            );
        }
        let lease = unique_id();
        let marker = SweepMarker {
            owner_pid: Some(std::process::id()),
            lease: lease.clone(),
            started_at_ms: now,
            updated_at_ms: now,
            total,
            done: 0,
            current: None,
            current_id: None,
            phase: None,
        };
        write_marker(path, &marker)?;
        let (stop, rx) = mpsc::channel();
        let mut guard = Self {
            path: path.to_owned(),
            lease,
            stop,
            heartbeat: None,
        };
        drop(_lock);
        let heartbeat_path = guard.path.clone();
        let heartbeat_lease = guard.lease.clone();
        guard.heartbeat = Some(
            thread::Builder::new()
                .name("worktree-sweep-heartbeat".into())
                .spawn(move || {
                    while rx.recv_timeout(interval) == Err(mpsc::RecvTimeoutError::Timeout) {
                        let Ok(_lock) = lock(&heartbeat_path) else {
                            continue;
                        };
                        let Some(mut marker) =
                            read(&heartbeat_path).filter(|m| m.lease == heartbeat_lease)
                        else {
                            break;
                        };
                        marker.updated_at_ms = crate::control::server::now_ms();
                        if let Err(error) = write_marker(&heartbeat_path, &marker) {
                            log::warn!("Sweep heartbeat: {error}");
                        }
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(guard)
    }

    pub fn progress(
        &self,
        done: usize,
        entry: &super::PlanEntry,
        phase: &str,
    ) -> Result<(), String> {
        let _lock = lock(&self.path)?;
        let mut marker = self.owned()?;
        marker.done = done;
        marker.current = Some(entry.name.clone());
        marker.current_id = Some(entry.id.clone());
        marker.phase = Some(phase.into());
        marker.updated_at_ms = crate::control::server::now_ms();
        log::info!("Cleanup {}: {phase}", entry.path);
        write_marker(&self.path, &marker)
    }

    fn owned(&self) -> Result<SweepMarker, String> {
        read(&self.path)
            .filter(|m| m.lease == self.lease)
            .ok_or_else(|| "cleanup lease was recovered by another sweep; worktree kept".into())
    }

    pub fn check(&self) -> Result<(), String> {
        self.owned().map(|_| ())
    }
}

impl Drop for SweepGuard {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.heartbeat.take() {
            let _ = thread.join();
        }
        if let Ok(_lock) = lock(&self.path) {
            if self.owned().is_ok()
                && let Err(error) = fs::remove_file(&self.path)
            {
                log::warn!("Release sweep marker {}: {error}", self.path.display());
            }
        } else {
            log::warn!(
                "Could not release sweep marker {}; it will expire",
                self.path.display()
            );
        }
    }
}

fn unique_id() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heartbeat_keeps_a_long_step_alive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(super::super::SWEEP_FILE);
        let guard =
            SweepGuard::acquire_with_interval(&path, 1, 0, Duration::from_millis(10)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while read(&path).unwrap().updated_at_ms == 0 && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(running_sweep(&path, crate::control::server::now_ms()).is_some());
        assert!(SweepGuard::acquire(&path, 1, crate::control::server::now_ms()).is_err());
        drop(guard);
        assert!(!path.exists());
    }

    #[test]
    fn competing_acquisitions_have_one_owner() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(super::super::SWEEP_FILE);
        thread::scope(|scope| {
            let contenders: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| SweepGuard::acquire(&path, 1, crate::control::server::now_ms()))
                })
                .collect();
            let results: Vec<_> = contenders.into_iter().map(|t| t.join().unwrap()).collect();
            assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        });
        assert!(!path.exists());
    }

    #[test]
    fn error_and_panic_release_marker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(super::super::SWEEP_FILE);
        let fail = || -> Result<(), String> {
            let _guard = SweepGuard::acquire(&path, 1, 0)?;
            Err("recheck failed".into())
        };
        assert!(fail().is_err());
        assert!(!path.exists());
        assert!(
            std::panic::catch_unwind(|| {
                let _guard = SweepGuard::acquire(&path, 1, 0).unwrap();
                panic!("unexpected cleanup failure");
            })
            .is_err()
        );
        assert!(!path.exists());
    }

    #[test]
    fn old_guard_cannot_remove_recovered_lease() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(super::super::SWEEP_FILE);
        let first = SweepGuard::acquire(&path, 1, 0).unwrap();
        let second = SweepGuard::acquire(&path, 1, STALE_MS + 1).unwrap();
        assert!(first.check().is_err());
        drop(first);
        assert!(second.check().is_ok());
        drop(second);
        assert!(!path.exists());
    }
}
