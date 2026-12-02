//! What writes the suggestions: [`Generator`], and its one implementation, a `llama-server`
//! child process that keeps a local model loaded.

use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

/// Longest a model may take to load, and to answer.
const LOAD_TIMEOUT: Duration = Duration::from_secs(60);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(20);
/// Room for twelve words.
const MAX_TOKENS: u32 = 32;

/// Writes one reply from a prompt. Dropping it unloads the model.
pub trait Generator {
    fn generate(&mut self, system: &str, user: &str) -> Result<String>;
}

pub struct LlamaServer {
    child: Child,
    base: String,
    key: String,
}

/// Runs the server until it exits or this pipe closes, so it can't outlive Stronghold even after
/// a crash. Either way the whole process group goes; it must be one of its own.
const WATCHDOG: &str = r#"{ "$@" </dev/null; kill 0; } & cat >/dev/null; kill 0"#;

impl LlamaServer {
    /// Starts `binary` on `model` and waits until it is loaded.
    pub fn start(binary: &Path, model: &Path) -> Result<Self> {
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
            .local_addr()?
            .port();
        let mut secret = [0u8; 16];
        getrandom::fill(&mut secret).map_err(|e| anyhow::anyhow!("random key: {e}"))?;
        let key: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        let child = Command::new("/bin/sh")
            .args(["-c", WATCHDOG, "sh"])
            .arg(binary)
            .arg("--model")
            .arg(model)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .args(["--ctx-size", "2048", "--parallel", "1"])
            // The prompt cache keeps every past prompt: gigabytes, for prompts never seen again.
            .args(["--cache-ram", "0"])
            .args(["--offline", "--no-ui", "--no-slots", "--log-disable"])
            .args(["--reasoning", "off"])
            // Not an argument: those show in `ps`.
            .env("LLAMA_API_KEY", &key)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("start {}", binary.display()))?;
        let mut server = Self {
            child,
            base: format!("http://127.0.0.1:{port}"),
            key,
        };
        let started = Instant::now();
        while !server.healthy() {
            if let Some(exit) = server.child.try_wait()? {
                bail!("llama-server stopped while loading ({exit})");
            }
            if started.elapsed() > LOAD_TIMEOUT {
                bail!("{} did not load in time", model.display());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        log::info!(
            "reply model {} loaded in {:.1} s",
            model.display(),
            started.elapsed().as_secs_f32()
        );
        Ok(server)
    }

    fn agent(timeout: Duration) -> ureq::Agent {
        ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(timeout))
            .build()
            .new_agent()
    }

    fn healthy(&self) -> bool {
        Self::agent(Duration::from_secs(1))
            .get(format!("{}/health", self.base))
            .call()
            .is_ok()
    }
}

impl Generator for LlamaServer {
    fn generate(&mut self, system: &str, user: &str) -> Result<String> {
        let answer: Value = Self::agent(ANSWER_TIMEOUT)
            .post(format!("{}/v1/chat/completions", self.base))
            .header("Authorization", format!("Bearer {}", self.key))
            .send_json(json!({
                "messages": [
                    {"role": "system", "content": system},
                    {"role": "user", "content": user},
                ],
                "temperature": 0,
                "max_tokens": MAX_TOKENS,
            }))?
            .body_mut()
            .read_json()?;
        answer["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_owned)
            .context("no text in the answer")
    }
}

impl Drop for LlamaServer {
    fn drop(&mut self) {
        // The shell and the server share a process group.
        unsafe {
            libc::killpg(self.child.id() as i32, libc::SIGKILL);
        }
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `pid` still runs (a zombie was reaped by `wait`).
    fn alive(pid: &str) -> bool {
        unsafe { libc::kill(pid.trim().parse().unwrap(), 0) == 0 }
    }

    #[test]
    fn the_watchdog_stops_the_server_when_stronghold_goes_away() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let mut child = Command::new("/bin/sh")
            .args(["-c", WATCHDOG, "sh", "/bin/sh", "-c"])
            .arg(format!("echo $$ > '{}'; exec sleep 60", pid_file.display()))
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let wait = |done: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !done() && start.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(done());
        };
        let pid = || std::fs::read_to_string(&pid_file).unwrap_or_default();
        wait(&|| !pid().trim().is_empty());
        assert!(alive(&pid()));
        // What a crash does: the pipe closes without anyone killing the child.
        drop(child.stdin.take());
        child.wait().unwrap();
        wait(&|| !alive(&pid()));
    }

    #[test]
    fn a_server_that_dies_while_loading_is_reported_at_once() {
        let started = Instant::now();
        let err = LlamaServer::start(Path::new("/usr/bin/false"), Path::new("m.gguf")).err();
        assert!(err.unwrap().to_string().contains("stopped while loading"));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// The real thing: `cargo test real_model -- --ignored --nocapture` with the server and
    /// model downloaded (see `install`), or `STRONGHOLD_REPLY_MODELS` naming another folder.
    #[test]
    #[ignore = "needs the downloaded model"]
    fn a_real_model_answers_a_plain_question() {
        use crate::suggest::{install, text};
        let dir = std::env::var_os("STRONGHOLD_REPLY_MODELS")
            .map_or_else(install::dir, std::path::PathBuf::from);
        let model = install::CATALOG[0].file;
        let mut server = LlamaServer::start(
            &install::server_binary(&dir).expect("server"),
            &install::model_file(&dir, model).expect("model"),
        )
        .unwrap();
        for message in [
            "The fix is ready. Should I open the PR against main or release-12? I'd pick main.",
            "Merged, gates green. Shall I push it?",
        ] {
            let at = Instant::now();
            let raw = server
                .generate(
                    &text::system_prompt("Karl"),
                    &text::user_prompt("Karl", message),
                )
                .unwrap();
            println!("{:?} {raw:?}", at.elapsed());
            assert!(text::clean(&raw).is_some(), "{raw:?}");
        }
        let pid = server.child.id().to_string();
        drop(server);
        assert!(!alive(&pid));
    }
}
