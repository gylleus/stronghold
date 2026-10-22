//! Read-only update probes, plus installation requested only by the window's button.
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Build {
    pub commit: String,
    pub repo: PathBuf,
    pub built_at: u64,
}
impl Build {
    pub fn current() -> Self {
        Self {
            commit: env!("STRONGHOLD_GIT_COMMIT").into(),
            repo: env!("STRONGHOLD_BUILD_REPO").into(),
            built_at: env!("STRONGHOLD_BUILD_TIME").parse().unwrap_or(0),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub installed_binary: PathBuf,
    pub installed_mtime: Option<u64>,
    pub installed_commit: Option<String>,
    pub restart_ready: bool,
    pub main_checkout: Option<PathBuf>,
    pub main_commit: Option<String>,
    pub merges: Vec<String>,
    pub commits_behind: usize,
    pub error: Option<String>,
}
impl Snapshot {
    pub fn label(&self) -> Option<String> {
        if self.restart_ready {
            Some("Update ready · Restart".into())
        } else if !self.merges.is_empty() {
            Some(format!(
                "{} {} not installed",
                self.merges.len(),
                if self.merges.len() == 1 {
                    "merge"
                } else {
                    "merges"
                }
            ))
        } else if self.commits_behind > 0 {
            Some(format!(
                "{} {} not installed",
                self.commits_behind,
                if self.commits_behind == 1 {
                    "commit"
                } else {
                    "commits"
                }
            ))
        } else {
            None
        }
    }
}

pub fn installed_bundle() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.home_dir().join("Applications/Stronghold.app"))
}
fn manifest(bundle: &Path) -> Option<Build> {
    serde_json::from_slice(&std::fs::read(bundle.join("Contents/Resources/build.json")).ok()?).ok()
}
pub fn newer(running: &Build, installed: &Build) -> bool {
    !installed.commit.is_empty()
        && installed.commit != running.commit
        && installed.built_at > running.built_at
}
fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().into())
}
fn main_checkout(repo: &Path) -> Result<PathBuf, String> {
    let list = git(repo, &["worktree", "list", "--porcelain"])?;
    for block in list.split("\n\n") {
        if block.lines().any(|l| l == "branch refs/heads/main")
            && let Some(path) = block.lines().find_map(|l| l.strip_prefix("worktree "))
        {
            return Ok(path.into());
        }
    }
    Err("The build's repository has no main checkout".into())
}

pub fn probe(running: &Build, bundle: &Path) -> Snapshot {
    let binary = bundle.join("Contents/MacOS/stronghold");
    let mtime = std::fs::metadata(&binary)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|t| t.as_secs());
    let installed = manifest(bundle).filter(|_| mtime.is_some());
    let mut result = Snapshot {
        installed_binary: binary,
        installed_mtime: mtime,
        installed_commit: installed.as_ref().map(|b| b.commit.clone()),
        restart_ready: installed.as_ref().is_some_and(|b| newer(running, b)),
        ..Default::default()
    };
    // Prefer ancestry to timestamps: reinstalling an older commit is not an update.
    // If the source checkout disappeared, the recorded build times still let Restart work.
    if let Some(installed) = &installed
        && !running.commit.is_empty()
        && !installed.commit.is_empty()
        && git(
            &running.repo,
            &["cat-file", "-e", &format!("{}^{{commit}}", running.commit)],
        )
        .is_ok()
        && git(
            &running.repo,
            &[
                "cat-file",
                "-e",
                &format!("{}^{{commit}}", installed.commit),
            ],
        )
        .is_ok()
    {
        result.restart_ready = running.commit != installed.commit
            && git(
                &running.repo,
                &[
                    "merge-base",
                    "--is-ancestor",
                    &running.commit,
                    &installed.commit,
                ],
            )
            .is_ok();
    }
    let scan = || -> Result<(PathBuf, String, Vec<String>, usize), String> {
        let repo = main_checkout(&running.repo)?;
        let head = git(&repo, &["rev-parse", "main"])?;
        // Once a newer build is on disk, count only work not included in that build.
        let base = if result.restart_ready {
            &installed.as_ref().unwrap().commit
        } else {
            &running.commit
        };
        if base.is_empty() {
            return Err("This window has no recorded build commit".into());
        }
        git(&repo, &["cat-file", "-e", &format!("{base}^{{commit}}")])?;
        let range = format!("{base}..{head}");
        let merges = git(
            &repo,
            &["log", "--first-parent", "--merges", "--format=%s", &range],
        )?
        .lines()
        .map(str::to_owned)
        .collect();
        let count = git(&repo, &["rev-list", "--count", &range])?
            .parse()
            .map_err(|_| "Invalid commit count")?;
        Ok((repo, head, merges, count))
    };
    match scan() {
        Ok((repo, head, merges, count)) => {
            result.main_checkout = Some(repo);
            result.main_commit = Some(head);
            result.merges = merges;
            result.commits_behind = count;
        }
        Err(e) => result.error = Some(e),
    }
    result
}

/// Bounded tail even when cargo writes a large log.
fn tail(file: &mut std::fs::File) -> String {
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = file.seek(SeekFrom::Start(len.saturating_sub(8192)));
    let mut bytes = Vec::new();
    let _ = file.take(8192).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Execute a script without shell interpolation; the test supplies a harmless stub.
fn run_install(repo: &Path, script: &Path, mut progress: impl FnMut(String)) -> Result<(), String> {
    let log_path = std::env::temp_dir().join(format!(
        "stronghold-install-{}-{}.log",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let log = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&log_path)
        .map_err(|e| format!("Cannot create {}: {e}", log_path.display()))?;
    let result = (|| {
        let mut reader = std::fs::File::open(&log_path).map_err(|e| e.to_string())?;
        let mut paths = Vec::new();
        if let Some(home) = directories::BaseDirs::new() {
            paths.push(home.home_dir().join(".cargo/bin"));
        }
        paths.extend([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ]);
        paths.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        let mut child = Command::new("/bin/bash")
            .arg(script)
            .current_dir(repo)
            .env(
                "PATH",
                std::env::join_paths(paths).map_err(|e| e.to_string())?,
            )
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log)
            .spawn()
            .map_err(|e| e.to_string())?;
        loop {
            progress(tail(&mut reader));
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                let output = tail(&mut reader);
                progress(output.clone());
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("Installer {status}"))
                };
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    })();
    let _ = std::fs::remove_file(log_path);
    result
}
fn install(repo: &Path, bundle: &Path, progress: impl FnMut(String)) -> Result<(), String> {
    if git(repo, &["branch", "--show-current"])? != "main" {
        return Err("Install requires the main checkout".into());
    }
    if !git(
        repo,
        &["diff", "HEAD", "--name-only", "--", ".", ":(exclude).beads"],
    )?
    .is_empty()
    {
        return Err("Main has uncommitted source changes; commit them before installing".into());
    }
    let expected = git(repo, &["rev-parse", "HEAD"])?;
    run_install(repo, &repo.join("scripts/install.sh"), progress)?;
    if manifest(bundle).is_none_or(|b| b.commit != expected) {
        return Err(
            "Installed build does not match main when installation started; check again".into(),
        );
    }
    Ok(())
}

static RESTART: OnceLock<PathBuf> = OnceLock::new();
/// Called by the UI only. main opens this bundle after run_native has saved and dropped the app.
pub fn request_restart(bundle: PathBuf) {
    let _ = RESTART.set(bundle);
}
pub fn reopen_after_exit() -> std::io::Result<()> {
    if let Some(bundle) = RESTART.get() {
        let status = restart_command(bundle).status()?;
        if !status.success() {
            return Err(std::io::Error::other(format!("open failed: {status}")));
        }
    }
    Ok(())
}
fn restart_command(bundle: &Path) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command.arg("-n").arg(bundle);
    command
}

pub enum Event {
    Checked(Snapshot),
    Progress(String),
    Installed(Result<(), String>),
}
enum Request {
    Check,
    Install(PathBuf),
}
pub struct Worker {
    requests: crossbeam_channel::Sender<Request>,
    pub events: crossbeam_channel::Receiver<Event>,
}
impl Worker {
    pub fn spawn(ctx: eframe::egui::Context, bundle: PathBuf) -> Self {
        let (requests, rx) = crossbeam_channel::unbounded();
        let (tx, events) = crossbeam_channel::unbounded();
        std::thread::spawn(move || {
            let build = Build::current();
            let send = |event| {
                let _ = tx.send(event);
                ctx.request_repaint();
            };
            loop {
                send(Event::Checked(probe(&build, &bundle)));
                match rx.recv_timeout(Duration::from_secs(60)) {
                    Ok(Request::Install(repo)) => {
                        send(Event::Installed(install(&repo, &bundle, |s| {
                            send(Event::Progress(s))
                        })));
                    }
                    Ok(Request::Check) | Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    Err(_) => break,
                }
            }
        });
        Self { requests, events }
    }
    pub fn check(&self) {
        let _ = self.requests.try_send(Request::Check);
    }
    pub fn install(&self, repo: PathBuf) -> bool {
        self.requests.try_send(Request::Install(repo)).is_ok()
    }
}

#[cfg(test)]
mod tests;
