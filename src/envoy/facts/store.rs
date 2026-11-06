//! One directory per job; the app is the only writer of `job.json`.

use super::{JOB_FILE, Job, MCP_FILE, Status, TRANSCRIPT, valid_id};
use std::path::{Path, PathBuf};

const KEEP_MS: i64 = 14 * 86_400_000;

pub struct Store {
    root: PathBuf,
    jobs: Vec<Job>,
    next: u64,
}

impl Store {
    /// Loads kept jobs; ones a previous run left active become failed and await delivery.
    pub fn load(root: PathBuf, now: i64) -> Self {
        let mut store = Self {
            root,
            jobs: Vec::new(),
            next: 0,
        };
        let entries = std::fs::read_dir(&store.root)
            .into_iter()
            .flatten()
            .flatten();
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !valid_id(&name) {
                continue;
            }
            let _ = std::fs::remove_file(entry.path().join(MCP_FILE));
            match crate::envoy::inbox::load::<Option<Job>>(&entry.path().join(JOB_FILE)) {
                Ok(Some(job)) if job.id == name => store.jobs.push(job),
                _ => {
                    let old = entry
                        .metadata()
                        .and_then(|m| m.modified())
                        .is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_millis() as i64 > KEEP_MS));
                    if old {
                        let _ = std::fs::remove_dir_all(entry.path());
                    }
                }
            }
        }
        store.jobs.sort_by_key(|j| j.created_ms);
        store.prune(now);
        let stale: Vec<String> = store
            .jobs
            .iter()
            .filter(|j| j.status.active())
            .map(|j| j.id.clone())
            .collect();
        for id in stale {
            if let Err(e) = store.finish(&id, now, |j| {
                j.status = Status::Failed;
                j.error = Some("app restarted".into());
            }) {
                log::warn!("envoy fact-finder {id}: {e}");
            }
        }
        store
    }

    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub fn get(&self, id: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    pub fn dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    pub fn transcript(&self, id: &str) -> PathBuf {
        self.dir(id).join(TRANSCRIPT)
    }

    pub fn new_id(&mut self, now: i64) -> String {
        loop {
            self.next += 1;
            let id = format!("ff-{now}-{}", self.next);
            if self.get(&id).is_none() {
                return id;
            }
        }
    }

    pub fn insert(&mut self, job: Job) -> Result<(), String> {
        let dir = self.dir(&job.id);
        std::fs::create_dir_all(dir.join("work"))
            .map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        save(&dir, &job)?;
        self.jobs.push(job);
        Ok(())
    }

    /// Applies `change` unless the job already ended: the first end state wins.
    pub fn finish(
        &mut self,
        id: &str,
        now: i64,
        change: impl FnOnce(&mut Job),
    ) -> Result<bool, String> {
        if !self.get(id).is_some_and(|j| j.status.active()) {
            return Ok(false);
        }
        self.update(id, |job| {
            change(job);
            job.finished_ms = Some(now);
        })?;
        Ok(true)
    }

    pub fn delivered(&mut self, id: &str) -> Result<(), String> {
        self.update(id, |job| job.delivered = true)
    }

    /// Saves the changed job before keeping it, so memory never runs ahead of disk.
    fn update(&mut self, id: &str, change: impl FnOnce(&mut Job)) -> Result<(), String> {
        let dir = self.dir(id);
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return Ok(());
        };
        let mut next = job.clone();
        change(&mut next);
        save(&dir, &next)?;
        *job = next;
        Ok(())
    }

    pub fn prune(&mut self, now: i64) {
        let root = self.root.clone();
        self.jobs.retain(|j| {
            let keep = j.status.active() || now.saturating_sub(j.created_ms) <= KEEP_MS;
            if !keep {
                let _ = std::fs::remove_dir_all(root.join(&j.id));
            }
            keep
        });
    }
}

fn save(dir: &Path, job: &Job) -> Result<(), String> {
    crate::envoy::inbox::save(&dir.join(JOB_FILE), job)
        .map_err(|e| format!("Cannot save fact-finder {}: {e}", job.id))
}

/// The job a helper's MCP process serves, if it is still running.
pub fn running(data_dir: &Path, id: &str) -> Result<Job, String> {
    if !valid_id(id) {
        return Err("Invalid fact-finder run".into());
    }
    let path = super::job_dir(data_dir, id).join(JOB_FILE);
    match crate::envoy::inbox::load::<Option<Job>>(&path) {
        Ok(Some(job)) if job.id == id && job.status.active() => Ok(job),
        Ok(Some(_)) => Err("This fact-finder run has ended".into()),
        _ => Err("Unknown fact-finder run".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envoy::facts::test_job;

    #[test]
    fn restart_fails_active_jobs_once_and_removes_leftover_mcp_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path().into(), 10);
        let mut done = test_job("ff-1-2");
        done.status = Status::Done;
        store.insert(test_job("ff-1-1")).unwrap();
        store.insert(done).unwrap();
        std::fs::write(store.dir("ff-1-1").join(MCP_FILE), "{}").unwrap();
        let store = Store::load(dir.path().into(), 20);
        let failed = store.get("ff-1-1").unwrap();
        assert_eq!(failed.status, Status::Failed);
        assert_eq!(failed.error.as_deref(), Some("app restarted"));
        assert!(!failed.delivered);
        assert_eq!(store.get("ff-1-2").unwrap().status, Status::Done);
        assert!(!store.dir("ff-1-1").join(MCP_FILE).exists());
    }

    #[test]
    fn the_first_end_state_wins() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path().into(), 0);
        store.insert(test_job("ff-1-1")).unwrap();
        assert!(
            store
                .finish("ff-1-1", 5, |j| j.status = Status::Failed)
                .unwrap()
        );
        assert!(
            !store
                .finish("ff-1-1", 6, |j| j.status = Status::Done)
                .unwrap()
        );
        assert_eq!(store.get("ff-1-1").unwrap().status, Status::Failed);
    }

    #[test]
    fn jobs_older_than_two_weeks_are_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(dir.path().into(), 0);
        let mut job = test_job("ff-1-1");
        job.status = Status::Done;
        store.insert(job).unwrap();
        store.prune(KEEP_MS + 2);
        assert!(store.jobs().is_empty());
        assert!(!store.dir("ff-1-1").exists());
    }

    #[test]
    fn the_helper_reads_only_running_jobs() {
        let data = tempfile::tempdir().unwrap();
        let mut store = Store::load(data.path().join(crate::envoy::facts::DIR), 0);
        store.insert(test_job("ff-1-1")).unwrap();
        assert_eq!(running(data.path(), "ff-1-1").unwrap().id, "ff-1-1");
        assert!(running(data.path(), "../ff-1-1").is_err());
        store
            .finish("ff-1-1", 1, |j| j.status = Status::Done)
            .unwrap();
        assert!(running(data.path(), "ff-1-1").is_err());
    }
}
