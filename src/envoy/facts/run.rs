//! One helper run: MCP file in, transcript out, facts checked against the transcript.

use super::command::Launch;
use super::{Fact, Job, MCP_FILE, Status, TRANSCRIPT};
use crate::envoy::channel::InboundEvent;
use crate::envoy::settings::EnvoySettings;
use crate::subprocess::Ended;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

const TRANSCRIPT_BYTES: u64 = 20 * 1024 * 1024;

pub struct Request {
    pub job: Job,
    pub thread: Vec<InboundEvent>,
    pub settings: EnvoySettings,
    pub claude: PathBuf,
    pub stronghold: PathBuf,
    pub data_dir: PathBuf,
    pub home: PathBuf,
}

impl Request {
    fn launch(&self) -> Launch<'_> {
        Launch {
            stronghold: &self.stronghold,
            data_dir: &self.data_dir,
            home: &self.home,
            job: &self.job,
            settings: &self.settings,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub status: Status,
    pub error: Option<String>,
    pub answer: String,
    pub facts: Vec<Fact>,
    pub unknowns: Vec<String>,
    pub cost_usd: Option<f64>,
}

impl Outcome {
    /// Records the run's result on its job.
    pub fn apply(self, job: &mut Job) {
        job.status = self.status;
        job.error = self.error;
        job.answer = self.answer;
        job.facts = self.facts;
        job.unknowns = self.unknowns;
        job.cost_usd = self.cost_usd;
    }

    fn failed(status: Status, error: impl Into<String>) -> Self {
        Self {
            status,
            error: Some(error.into()),
            answer: String::new(),
            facts: Vec::new(),
            unknowns: Vec::new(),
            cost_usd: None,
        }
    }
}

/// Stops a run from any thread, including when the app is about to exit.
#[derive(Clone, Default)]
pub struct Control {
    cancel: Arc<AtomicBool>,
    pid: Arc<AtomicI32>,
}

impl Control {
    pub fn kill(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        let pid = self.pid.load(Ordering::SeqCst);
        if pid > 0 {
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
        }
    }
}

pub fn spawn(
    request: Request,
    control: Control,
    done: impl FnOnce(String, Outcome) + Send + 'static,
) {
    std::thread::Builder::new()
        .name(format!("envoy-{}", request.job.id))
        .spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                execute(&request, &control)
            }))
            .unwrap_or_else(|_| Outcome::failed(Status::Failed, "fact-finder crashed"));
            done(request.job.id.clone(), outcome);
        })
        .expect("spawn fact-finder thread");
}

struct RemoveOnDrop(PathBuf);
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn execute(request: &Request, control: &Control) -> Outcome {
    let launch = request.launch();
    if let Err(e) = launch.check() {
        return Outcome::failed(Status::Failed, e);
    }
    let dir = launch.job_dir();
    let user_config = std::fs::read(request.home.join(".claude.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or_default();
    let config = launch.mcp_config(&user_config);
    log::info!(
        "envoy fact-finder {}: servers {:?}",
        request.job.id,
        config["mcpServers"]
            .as_object()
            .map(|o| o.keys().collect::<Vec<_>>())
    );
    let mcp = RemoveOnDrop(dir.join(MCP_FILE));
    if let Err(e) = write_private(&mcp.0, config.to_string().as_bytes()) {
        return Outcome::failed(Status::Failed, format!("cannot write the MCP file: {e}"));
    }
    let mut command = std::process::Command::new(&request.claude);
    command.env("PATH", crate::login_path::path());
    command.args(launch.args()).current_dir(dir.join("work"));
    for key in super::command::scrubbed_env() {
        command.env_remove(key);
    }
    let transcript = dir.join(TRANSCRIPT);
    let checkouts = super::repos::local(&request.home, &request.job.github_owner);
    let ended = crate::subprocess::run_logged(
        &mut command,
        super::prompt::input(&request.job, &request.thread, &checkouts).as_bytes(),
        &transcript,
        TRANSCRIPT_BYTES,
        Duration::from_secs(request.settings.fact_timeout_secs.max(1)),
        &control.cancel,
        &control.pid,
    );
    match ended {
        Err(e) => Outcome::failed(
            Status::Failed,
            format!("could not run claude: {}", e.kind()),
        ),
        Ok(Ended::Cancelled) => Outcome::failed(Status::Failed, "stopped"),
        Ok(Ended::TimedOut) => Outcome::failed(
            Status::Timeout,
            format!("timed out after {} s", request.settings.fact_timeout_secs),
        ),
        Ok(Ended::Overflow) => Outcome::failed(Status::Failed, "transcript passed 20 MiB"),
        Ok(Ended::Exited(_)) => {
            let text = std::fs::read_to_string(&transcript).unwrap_or_default();
            finish(&text, &launch.roots())
        }
    }
}

/// The outcome a finished transcript supports.
pub fn finish(transcript: &str, roots: &[PathBuf]) -> Outcome {
    let parsed = super::verify::parse(transcript);
    let answer = match parsed.subtype.as_deref() {
        Some("success") => parsed.structured.as_ref().and_then(super::prompt::answer),
        _ => None,
    };
    let Some((answer, mut facts, unknowns)) = answer else {
        let why = match parsed.subtype.as_deref() {
            Some("error_max_budget_usd") => "budget reached",
            Some("error_max_turns") => "turn limit reached",
            _ => "helper ended without an answer",
        };
        return Outcome {
            cost_usd: parsed.cost_usd,
            ..Outcome::failed(Status::Failed, why)
        };
    };
    super::verify::verify(&mut facts, &parsed.calls, roots);
    let delivered = std::iter::once(answer.as_str())
        .chain(
            facts
                .iter()
                .flat_map(|f| [f.claim.as_str(), f.reference.as_str(), f.quote.as_str()]),
        )
        .chain(unknowns.iter().map(String::as_str));
    for text in delivered {
        if crate::envoy::secrets::scan(text).is_err() {
            return Outcome {
                cost_usd: parsed.cost_usd,
                ..Outcome::failed(
                    Status::Failed,
                    "helper output contained a secret-shaped value",
                )
            };
        }
    }
    Outcome {
        status: Status::Done,
        error: None,
        answer,
        facts,
        unknowns,
        cost_usd: parsed.cost_usd,
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(bytes)
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
