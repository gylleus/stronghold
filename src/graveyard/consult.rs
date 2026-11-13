//! One question to a dead dwarf, answered from its own transcript by a one-shot run of its CLI
//! with no tools and no saved session: Claude resumes a private temp copy with `--fork-session
//! --no-session-persistence`, Codex forks with `--ephemeral` after its rollouts are restored.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::Value;

use super::manifest::{Agent, Manifest, SessionEntry};
use super::{Ghost, Graveyard, Restore, Sources, capture, scrub, store};

pub const DEFAULT_CLAUDE_MODEL: &str = "sonnet";
/// How long a consultation may take from start to answer, waiting for a burial included.
pub const DEADLINE: Duration = Duration::from_secs(180);
/// Longest answer returned, in characters.
const MAX_ANSWER: usize = 8000;
/// The CLIs' working dir under the data dir: always the same one, so they keep no per-folder
/// state for each consultation.
const HOME_DIR: &str = "graveyard-consult";
/// Codex features that would give the ghost tools or start anything; `hooks` keeps user hooks
/// from running.
const CODEX_OFF: [&str; 12] = [
    "shell_tool",
    "unified_exec",
    "hooks",
    "apps",
    "plugins",
    "multi_agent",
    "browser_use",
    "computer_use",
    "image_generation",
    "view_image",
    "shell_snapshot",
    "worktrees",
];

/// The CLIs a consultation runs, and how long it may take.
#[derive(Debug, Clone)]
pub struct Runner {
    pub claude: Option<PathBuf>,
    pub codex: PathBuf,
    pub deadline: Duration,
}

impl Runner {
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let local = home.map(|h| h.join(".local/bin/codex").to_string_lossy().into_owned());
        let fallbacks: Vec<&str> = local
            .iter()
            .map(String::as_str)
            .chain(["/opt/homebrew/bin/codex", "/usr/local/bin/codex"])
            .collect();
        Self {
            claude: crate::chat::config::find_claude(),
            codex: crate::orca::client::resolve_binary(
                Path::new("codex"),
                std::env::var_os("PATH").as_deref(),
                &fallbacks,
            ),
            deadline: DEADLINE,
        }
    }
}

/// A ghost's answer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Consultation {
    pub ghost_id: String,
    pub name: String,
    pub agent: Agent,
    pub model: Option<String>,
    /// `None` when the soul was pruned and only the epitaph is left.
    pub answer: Option<String>,
    pub pruned: bool,
    /// The epitaph, when the soul was pruned.
    pub epitaph: Option<String>,
    pub cost_usd: Option<f64>,
    /// What the consultation changed outside the graveyard, or should warn about.
    pub notes: Vec<String>,
}

impl Graveyard {
    /// Asks a living ghost `question`; `None` when there is no such ghost.
    pub fn consult(
        &self,
        ghost_id: &str,
        question: &str,
        model: Option<&str>,
        sources: &Sources,
        runner: &Runner,
    ) -> Result<Option<Consultation>> {
        let deadline = Instant::now() + runner.deadline;
        let Some(ghost) = self.get(ghost_id)? else {
            return Ok(None);
        };
        let manifest = &ghost.manifest;
        let pruned = Consultation {
            ghost_id: manifest.ghost_id.clone(),
            name: manifest
                .name
                .clone()
                .unwrap_or_else(|| manifest.label.clone()),
            agent: manifest.agent,
            model: None,
            answer: None,
            pruned: true,
            epitaph: Some(ghost.epitaph.clone()),
            cost_usd: None,
            notes: Vec::new(),
        };
        let Some(main) = manifest.main_session().filter(|_| manifest.soul_kept) else {
            return Ok(Some(pruned));
        };
        let ask = Ask {
            ghost: &ghost,
            main,
            question,
            model,
            sources,
            runner,
            deadline,
        };
        let asked = match main.agent {
            Agent::Claude => self.ask_claude(&ask)?,
            Agent::Codex => self.ask_codex(&ask)?,
            Agent::Unknown => bail!("{ghost_id} was buried by a newer Stronghold"),
        };
        Ok(Some(match asked {
            Some(answer) => Consultation {
                model: answer.model,
                answer: Some(crate::finish::clip(&scrub::scrub(&answer.text), MAX_ANSWER)),
                pruned: false,
                epitaph: None,
                cost_usd: answer.cost_usd,
                notes: answer.notes,
                ..pruned
            },
            None => pruned,
        }))
    }

    /// The answer, or `None` when the soul file went missing after the ghost was read.
    fn ask_claude(&self, ask: &Ask) -> Result<Option<Answer>> {
        let claude = ask
            .runner
            .claude
            .as_deref()
            .context("the Claude CLI isn't installed")?;
        let model = ask.model.unwrap_or(DEFAULT_CLAUDE_MODEL);
        let name = format!("{}.jsonl", ask.main.id);
        ensure!(
            capture::valid_id(&ask.main.id),
            "odd session id {:?}",
            ask.main.id
        );
        let tmp = private_temp()?;
        let transcript = tmp.path().join(name);
        {
            // Pruning waits until the copy is out.
            let _lock = store::lock_ghosts_shared_until(&self.root, ask.deadline)?;
            let soul = store::inside(&ask.ghost.dir, &ask.main.file.ghost_path)?;
            if !soul.is_file() {
                return Ok(None);
            }
            gunzip(&soul, &transcript, &ask.main.file.sha256)?;
        }
        let mut command = crate::status_summary::sandboxed_claude(claude, &home(ask.sources)?);
        command
            .args(["--resume".as_ref(), transcript.as_os_str()])
            .args(["--fork-session", "--model", model])
            .args(["--output-format", "json", "--max-turns", "1"])
            .args(["--system-prompt", &system_prompt(&ask.ghost.manifest)]);
        let output = run(&mut command, ask.question, ask.deadline)?;
        tmp.close()?;
        let value: Value = serde_json::from_slice(&output.stdout)
            .with_context(|| format!("claude answered no JSON: {}", tail(&output.stderr)))?;
        let text = value["result"].as_str().unwrap_or_default().trim();
        if !output.status.success() || value["is_error"] == true || text.is_empty() {
            let why = if text.is_empty() {
                tail(&output.stderr)
            } else {
                tail(text.as_bytes())
            };
            bail!("claude failed ({}): {why}", output.status);
        }
        Ok(Some(Answer {
            text: text.to_owned(),
            model: Some(model.to_owned()),
            cost_usd: value["total_cost_usd"].as_f64(),
            notes: Vec::new(),
        }))
    }

    /// The answer, or `None` when the ghost has no copy of its rollout.
    fn ask_codex(&self, ask: &Ask) -> Result<Option<Answer>> {
        let manifest = &ask.ghost.manifest;
        // Held across `restore_soul`, so its own shared lock comes at once: no burial can take
        // the lock in between and outlast the budget.
        let lock = store::lock_ghosts_shared_until(&self.root, ask.deadline)?;
        let restored = self.restore_soul(&manifest.ghost_id, ask.sources)?;
        drop(lock);
        let mut notes = Vec::new();
        let put_back = restored
            .iter()
            .filter(|r| r.outcome == Restore::Restored)
            .count();
        if put_back > 0 {
            notes.push(format!(
                "Put {put_back} missing Codex rollout file(s) back at their original paths."
            ));
        }
        match restored
            .iter()
            .find(|r| r.path == ask.main.file.original_path)
            .map(|r| r.outcome)
        {
            Some(Restore::Missing) => return Ok(None),
            Some(Restore::Conflict) => notes.push(
                "The live rollout changed after the burial; the ghost answered from the live copy."
                    .into(),
            ),
            _ => {}
        }
        let model = ask.model.or(manifest.model.as_deref());
        let started = SystemTime::now();
        let mut command = Command::new(&ask.runner.codex);
        command
            .current_dir(home(ask.sources)?)
            .args(["exec", "--json", "--ephemeral", "--skip-git-repo-check"])
            .args(["--ignore-user-config", "--sandbox", "read-only"]);
        for feature in CODEX_OFF {
            command.args(["--disable", feature]);
        }
        command
            .args(["-c", "web_search=\"disabled\"", "-c"])
            .arg(format!(
                "developer_instructions={}",
                Value::from(system_prompt(manifest))
            ))
            .args(crate::codex::models::args(model, Some("low")))
            .args(["fork", ask.main.id.as_str(), "-"]);
        crate::status_summary::scrub_env(&mut command);
        let output = run(&mut command, ask.question, ask.deadline)?;
        let events = CodexEvents::parse(&output.stdout);
        if let Some(thread) = events
            .thread_id
            .as_deref()
            .filter(|t| capture::valid_id(t) && !manifest.sessions.iter().any(|s| s.id == *t))
            && let Some(path) = remove_fork_rollout(&ask.sources.codex_sessions, thread, started)
        {
            log::info!("consult: removed the fork's rollout {}", path.display());
        }
        let answer = events.answer.filter(|t| !t.trim().is_empty());
        let (Some(text), None, true) = (answer, &events.error, output.status.success()) else {
            let why = events.error.unwrap_or_else(|| tail(&output.stderr));
            bail!("codex failed ({}): {why}", output.status);
        };
        Ok(Some(Answer {
            text: text.trim().to_owned(),
            model: model.map(str::to_owned),
            cost_usd: None,
            notes,
        }))
    }
}

/// One consultation's inputs.
struct Ask<'a> {
    ghost: &'a Ghost,
    main: &'a SessionEntry,
    question: &'a str,
    model: Option<&'a str>,
    sources: &'a Sources,
    runner: &'a Runner,
    deadline: Instant,
}

struct Answer {
    text: String,
    model: Option<String>,
    cost_usd: Option<f64>,
    notes: Vec<String>,
}

fn system_prompt(m: &Manifest) -> String {
    let name = m.name.as_deref().unwrap_or(&m.label);
    let user = crate::user::name();
    format!(
        "You are the ghost of {name}, a dwarf of {user}'s clan whose session has ended. {user} \
         asks you one question through Stronghold. Answer from your own memory of this \
         conversation only: you have no tools and cannot look anything up or act now. If you \
         don't remember, say so. Answer briefly, in plain text."
    )
}

/// The CLIs' working dir, created 0700.
fn home(sources: &Sources) -> io::Result<PathBuf> {
    let dir = sources.data_dir.join(HOME_DIR);
    store::private_dir(&dir)?;
    Ok(dir)
}

/// A 0700 temp dir, deleted when dropped.
fn private_temp() -> io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix("stronghold-consult-")
        .tempdir()
}

/// Decompresses `src` into a new 0600 file `dest`, which must match `sha256`.
fn gunzip(src: &Path, dest: &Path, sha256: &str) -> Result<()> {
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dest)?;
    let mut gz = capture::Hashing::new(flate2::read::GzDecoder::new(BufReader::new(File::open(
        src,
    )?)));
    io::copy(&mut gz, &mut out)?;
    ensure!(
        gz.sha256() == sha256,
        "the ghost's copy of its transcript fails its checksum"
    );
    Ok(())
}

/// Runs `command` with `question` on stdin, killing it at `deadline`.
fn run(command: &mut Command, question: &str, deadline: Instant) -> Result<Output> {
    let left = deadline.saturating_duration_since(Instant::now());
    ensure!(!left.is_zero(), "no time left to ask the ghost");
    crate::subprocess::output(command, question.as_bytes(), left).map_err(|e| {
        // The subprocess error names the whole command line; this one doesn't.
        if e.kind() == io::ErrorKind::TimedOut {
            anyhow::anyhow!("the ghost didn't answer in time")
        } else {
            anyhow::anyhow!("starting the ghost's CLI: {}", e.kind())
        }
    })
}

/// The end of a CLI's error output, scrubbed.
fn tail(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    let start = text.char_indices().rev().nth(399).map_or(0, |(at, _)| at);
    scrub::scrub(&text[start..])
}

/// What `codex exec --json` reported.
#[derive(Debug, Default, PartialEq, Eq)]
struct CodexEvents {
    thread_id: Option<String>,
    /// The last agent message.
    answer: Option<String>,
    error: Option<String>,
}

impl CodexEvents {
    fn parse(stdout: &[u8]) -> Self {
        let mut events = Self::default();
        for value in stdout
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        {
            let text = |v: &Value| v.as_str().map(str::to_owned);
            match value["type"].as_str() {
                Some("thread.started") => events.thread_id = text(&value["thread_id"]),
                Some("item.completed") if value["item"]["type"] == "agent_message" => {
                    events.answer = text(&value["item"]["text"]);
                }
                Some("turn.failed") => events.error = text(&value["error"]["message"]),
                Some("error") => events.error = text(&value["message"]),
                _ => {}
            }
        }
        events
    }
}

/// Deletes the rollout of fork `thread` if this consultation wrote one (a plain file modified
/// since `since`).
fn remove_fork_rollout(sessions: &Path, thread: &str, since: SystemTime) -> Option<PathBuf> {
    let files = crate::codex::rollouts::rollout_files(sessions);
    let path = crate::codex::rollouts::find_rollout(&files, thread)?;
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.modified().ok()? < since {
        return None;
    }
    match fs::remove_file(path) {
        Ok(()) => Some(path.clone()),
        Err(e) => {
            log::warn!("consult: can't remove {}: {e}", path.display());
            None
        }
    }
}
