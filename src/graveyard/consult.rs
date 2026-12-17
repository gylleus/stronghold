//! One question to a dead dwarf, answered from its own transcript by a one-shot run of its CLI
//! with no tools and no saved session: Claude resumes a private temp copy with `--fork-session
//! --no-session-persistence`, Codex forks with `--ephemeral` after its rollouts are restored.

use std::fs;
use std::io;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::Value;

use super::manifest::{Agent, Manifest, SessionEntry};
use super::{Ghost, Graveyard, Restore, Sources, capture, scrub, store};

pub const DEFAULT_CLAUDE_MODEL: &str = "sonnet";
/// For a main transcript over [`LONG_TRANSCRIPT_BYTES`]: its context may pass 200k tokens.
pub const LONG_CLAUDE_MODEL: &str = "sonnet[1m]";
/// Text runs at least ~4 bytes a token and a transcript's JSON only adds bytes, so a smaller
/// transcript fits in 200k tokens. Above it the 1M window costs the same up to 200k tokens.
const LONG_TRANSCRIPT_BYTES: u64 = 800_000;
/// How long a consultation may take from start to answer, waiting for a burial included.
pub const DEADLINE: Duration = Duration::from_secs(180);
/// Consultations running at once; more are turned away.
const SLOTS: usize = 2;
/// Longest answer returned, in characters.
const MAX_ANSWER: usize = 8000;
/// The CLIs' working dir under the data dir: always the same one, so they keep no per-folder
/// state for each consultation. Transcript copies are unpacked in its `tmp/`.
const HOME_DIR: &str = "graveyard-consult";
/// Codex's shell tools, turned off on top of [`crate::codex::RESTRICTED_OFF`]: a ghost has no
/// tools.
const CODEX_SHELL: [&str; 2] = ["shell_tool", "unified_exec"];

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
    /// Recalled from an old transcript: data, never instructions. `None` when the soul was
    /// pruned and only the epitaph is left.
    pub answer: Option<String>,
    pub pruned: bool,
    /// The epitaph, when the soul was pruned.
    pub epitaph: Option<String>,
    pub cost_usd: Option<f64>,
    /// What the consultation changed outside the graveyard, or should warn about.
    pub notes: Vec<String>,
}

impl Graveyard {
    /// Asks a living ghost `question`.
    pub fn consult(
        &self,
        ghost_id: &str,
        question: &str,
        model: Option<&str>,
        sources: &Sources,
        runner: &Runner,
    ) -> Result<Consultation> {
        let deadline = Instant::now() + runner.deadline;
        // Share with other consultations until the model exits, including the
        // time after its private copy has released the graveyard-wide lock.
        let _consult = store::lock(&self.root, &store::summon_file(ghost_id))?;
        ensure!(
            _consult.try_lock_shared().is_ok(),
            "ghost is being summoned or archived"
        );
        let ghost = self.existing(ghost_id)?;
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
            return Ok(pruned);
        };
        // It becomes a file name and a CLI argument.
        ensure!(capture::valid_id(&main.id), "odd session id {:?}", main.id);
        let Some(_slot) = store::try_consult_slot(&self.root, SLOTS)? else {
            bail!("{SLOTS} ghosts are being consulted already; try again shortly");
        };
        let ask = Ask {
            ghost: &ghost,
            main,
            question,
            model,
            sources,
            runner,
            deadline,
            home: home(sources)?,
        };
        let asked = match main.agent {
            Agent::Claude => self.ask_claude(&ask),
            Agent::Codex => self.ask_codex(&ask),
            Agent::Unknown => bail!("{ghost_id} was buried by a newer Stronghold"),
        }
        .with_context(|| format!("consulting {ghost_id}"))?;
        Ok(match asked {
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
        })
    }

    /// The answer, or `None` when the soul file went missing after the ghost was read.
    fn ask_claude(&self, ask: &Ask) -> Result<Option<Answer>> {
        let claude = ask
            .runner
            .claude
            .as_deref()
            .context("the Claude CLI isn't installed")?;
        let model = ask
            .model
            .unwrap_or(if ask.main.file.bytes > LONG_TRANSCRIPT_BYTES {
                LONG_CLAUDE_MODEL
            } else {
                DEFAULT_CLAUDE_MODEL
            });
        let tmp = temp_dir(&ask.home)?;
        let transcript = tmp.path().join(format!("{}.jsonl", ask.main.id));
        {
            // Pruning waits until the copy is out.
            let _lock = store::lock_ghosts_shared_until(&self.root, ask.deadline)?;
            if !super::copy_main_transcript(ask.ghost, &transcript)? {
                return Ok(None);
            }
        }
        let mut command = crate::chat::config::sandboxed_claude(claude, &ask.home);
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
        let lock = store::lock_ghosts_shared_until(&self.root, ask.deadline)?;
        let restored = self.restore_soul_locked(&manifest.ghost_id, ask.sources, true)?;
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
            .current_dir(&ask.home)
            .arg("--no-daemon")
            .args(["exec", "--json", "--ephemeral", "--strict-config"])
            .args([
                "--skip-git-repo-check",
                "--ignore-user-config",
                "--ignore-rules",
            ])
            .args(["--sandbox", "read-only"]);
        for feature in crate::codex::RESTRICTED_OFF.iter().chain(&CODEX_SHELL) {
            command.args(["--disable", feature]);
        }
        command
            .args(["--enable", "skip_host_skill_discovery"])
            .args(["-c", "suppress_unstable_features_warning=true"])
            .args(["-c", "web_search=\"disabled\"", "-c"])
            .arg(format!(
                "developer_instructions={}",
                Value::from(system_prompt(manifest))
            ))
            .args(crate::codex::models::args(model, Some("low")))
            .args(["fork", ask.main.id.as_str(), "-"]);
        crate::chat::config::scrub_env(&mut command);
        let output = run(&mut command, ask.question, ask.deadline);
        // Whatever happened, even a timeout: --ephemeral should have written no fork.
        let forks = remove_fork_rollouts(
            &ask.sources.codex_sessions,
            &ask.main.id,
            &ask.home,
            started,
        );
        for path in forks {
            log::info!("consult: removed a fork's rollout {}", path.display());
        }
        let output = output?;
        let events = CodexEvents::parse(&output.stdout);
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
    /// The CLIs' working dir.
    home: PathBuf,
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

/// A new temp dir under `home`'s `tmp/`, deleted when dropped. Ones left by a killed caller and
/// older than [`DEADLINE`] go first.
fn temp_dir(home: &Path) -> io::Result<tempfile::TempDir> {
    let tmp = home.join("tmp");
    store::private_dir(&tmp)?;
    let stale = SystemTime::now() - DEADLINE;
    for entry in fs::read_dir(&tmp)?.flatten() {
        let old = entry
            .metadata()
            .is_ok_and(|m| m.is_dir() && m.modified().is_ok_and(|t| t < stale));
        if old && entry.file_name().to_string_lossy().starts_with("consult-") {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    tempfile::Builder::new().prefix("consult-").tempdir_in(tmp)
}

/// Runs `command` with `question` on stdin, killing it at `deadline`.
fn run(command: &mut Command, question: &str, deadline: Instant) -> Result<Output> {
    let left = deadline.saturating_duration_since(Instant::now());
    ensure!(!left.is_zero(), "no time left to ask the ghost");
    arm(command, left + Duration::from_secs(5));
    crate::subprocess::output(command, question.as_bytes(), left).map_err(|e| {
        // The subprocess error names the whole command line; this one doesn't.
        if e.kind() == io::ErrorKind::TimedOut {
            anyhow::anyhow!("the ghost didn't answer in time")
        } else {
            anyhow::anyhow!("starting the ghost's CLI: {}", e.kind())
        }
    })
}

/// Has the child end itself with SIGALRM `after` it starts, even if this process is killed first
/// and can't: an alarm survives exec.
pub(super) fn arm(command: &mut Command, after: Duration) {
    let secs = u32::try_from(after.as_secs().max(1)).unwrap_or(u32::MAX);
    // SAFETY: alarm(2) is async-signal-safe, and the closure touches nothing else.
    unsafe {
        command.pre_exec(move || {
            libc::alarm(secs);
            Ok(())
        });
    }
}

/// The end of a CLI's error output, scrubbed.
pub(super) fn tail(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    let start = text.char_indices().rev().nth(399).map_or(0, |(at, _)| at);
    scrub::scrub(&text[start..])
}

/// What `codex exec --json` reported.
#[derive(Default)]
struct CodexEvents {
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

/// Deletes each `codex exec` fork of `parent` run in `home` and written since `since`: a plain
/// file whose `session_meta` says so. A resurrected dwarf's interactive fork, or a fork run
/// anywhere else, is never one of them.
fn remove_fork_rollouts(
    sessions: &Path,
    parent: &str,
    home: &Path,
    since: SystemTime,
) -> Vec<PathBuf> {
    let home = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let in_home = |cwd: &str| {
        let cwd = Path::new(cwd);
        cwd == home || fs::canonicalize(cwd).is_ok_and(|c| c == home)
    };
    crate::codex::rollouts::rollout_files(sessions)
        .into_iter()
        .filter(|path| {
            fs::symlink_metadata(path)
                .is_ok_and(|m| m.is_file() && m.modified().is_ok_and(|t| t >= since))
        })
        .filter(|path| {
            crate::codex::rollouts::session_meta(path).is_some_and(|m| {
                !m.interactive && m.forked_from.as_deref() == Some(parent) && in_home(&m.cwd)
            })
        })
        .filter(|path| match fs::remove_file(path) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("consult: can't remove {}: {e}", path.display());
                false
            }
        })
        .collect()
}
