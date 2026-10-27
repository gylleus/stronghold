//! Codex maintenance sessions share authentication and rollouts, never user configuration.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const CALLER_ENV: [&str; 5] = [
    "ORCA_TERMINAL_HANDLE",
    "ORCA_PANE_KEY",
    "ORCA_TAB_ID",
    "ORCA_TASK_ID",
    "ORCA_DISPATCH_ID",
];

#[derive(Debug, Serialize, Deserialize)]
pub struct Launch {
    pub data: PathBuf,
    pub model: String,
    pub prompt: String,
    pub system_prompt: PathBuf,
    pub servers: Value,
    /// None gives the Lorekeeper the same unrestricted reads as Claude's Read tool.
    pub read_dir: Option<PathBuf>,
}

pub fn stronghold(executable: &Path, env: Value, tools: &[&str]) -> Value {
    let mut server = policy(tools);
    server["command"] = json!(executable);
    server["args"] = json!(["mcp"]);
    server["env"] = env;
    server["env_vars"] = json!(CALLER_ENV);
    server
}

pub fn ledger(endpoint: &str, tools: &[&str]) -> Value {
    let mut server = policy(tools);
    server["url"] = json!(endpoint);
    server
}

fn policy(tools: &[&str]) -> Value {
    json!({
        "enabled": true,
        "required": true,
        "enabled_tools": tools,
        "disabled_tools": [],
        "default_tools_approval_mode": "approve",
        "tools": tools.iter().map(|name| ((*name).to_owned(), json!({"approval_mode":"approve"})))
            .collect::<serde_json::Map<_, _>>(),
    })
}

impl Launch {
    pub fn command(&self, executable: &Path) -> String {
        // Setup runs in the target terminal, after Orca has created its worktree and identity.
        format!(
            "env {} {} restricted-codex {}",
            super::shell_quote(&format!("STRONGHOLD_DATA_DIR={}", self.data.display())),
            super::shell_quote(&executable.to_string_lossy()),
            super::shell_quote(&serde_json::to_string(self).expect("Codex launch")),
        )
    }

    pub(crate) fn args(&self, cwd: &Path, instructions: &str) -> Result<Vec<String>> {
        let mut args = vec![
            "--no-daemon".into(),
            "--strict-config".into(),
            "-a".into(),
            "never".into(),
        ];
        let instructions = format!(
            "{instructions}\n\nCodex tool mapping: The playbook's Read/Grep/Glob operations use \
             the sandboxed shell in this Codex session. Its prohibition on Bash means no shell \
             work beyond those read operations: use cat, sed, rg or equivalent reads within \
             the permitted filesystem scope. Do not write files or use the shell for network \
             access or other operations. Keep all lookups, corrections, Ledger changes and \
             reporting on the explicitly available MCP tools. All other playbook rules still apply."
        );
        // CLI overrides also beat a trusted project's config. In particular the repo enables
        // bd hooks, which must neither run nor open the hook-review modal in these sessions.
        for feature in [
            "hooks",
            "plugins",
            "apps",
            "worktrees",
            "multi_agent",
            "shell_snapshot",
            "browser_use",
            "computer_use",
            "image_generation",
            "view_image",
        ] {
            args.extend(["--disable".into(), feature.into()]);
        }
        args.extend(["--enable".into(), "skip_host_skill_discovery".into()]);
        for (key, value) in [
            ("check_for_update_on_startup", json!(false)),
            ("project_root_markers", json!([])),
            ("project_doc_max_bytes", json!(0)),
            ("web_search", json!("disabled")),
            ("notify", json!([])),
            (
                "skills",
                json!({"include_instructions":false,"bundled":{"enabled":false}}),
            ),
            ("developer_instructions", json!(instructions)),
            (
                "projects",
                json!({cwd.to_string_lossy(): {"trust_level":"trusted"}}),
            ),
            ("mcp_servers", self.servers.clone()),
            (
                "shell_environment_policy",
                json!({"inherit":"none", "set":{"PATH":"/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin"}}),
            ),
        ] {
            args.extend(["-c".into(), format!("{key}={}", inline_toml(&value))]);
        }
        if let Some(path) = &self.read_dir {
            let permissions = json!({
                "inspector": {
                    "filesystem": inspector_filesystem(path, &std::env::temp_dir())?,
                    "network": {"enabled":false},
                }
            });
            args.extend([
                "-c".into(),
                "default_permissions=\"inspector\"".into(),
                "-c".into(),
                format!("permissions={}", inline_toml(&permissions)),
            ]);
        } else {
            args.extend(["--sandbox".into(), "read-only".into()]);
        }
        if !self.model.trim().is_empty() {
            args.extend(["-m".into(), self.model.trim().into()]);
        }
        Ok(args)
    }
}

fn inspector_filesystem(pass: &Path, temp: &Path) -> Result<Value> {
    let mut filesystem = json!({":minimal":"read", pass.to_string_lossy():"read"});
    let temp = temp.canonicalize().unwrap_or_else(|_| temp.to_owned());
    for root in [
        Path::new("/tmp"),
        Path::new("/private/tmp"),
        Path::new("/var/folders"),
        Path::new("/private/var/folders"),
        &temp,
    ] {
        ensure!(
            !pass.starts_with(root),
            "Inspector pass directory must be outside temporary directories"
        );
        filesystem[root.to_string_lossy().as_ref()] = json!("deny");
    }
    Ok(filesystem)
}

// CLI -c parses values as TOML. JSON string escaping is compatible; object separators aren't.
fn inline_toml(value: &Value) -> String {
    match value {
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| format!("{}={}", json!(k), inline_toml(v)))
                .collect::<Vec<_>>()
                .join(",")
        ),
        Value::Array(values) => format!(
            "[{}]",
            values.iter().map(inline_toml).collect::<Vec<_>>().join(",")
        ),
        _ => value.to_string(),
    }
}

fn defaults(source: &Path) -> Result<String> {
    let text = match std::fs::read_to_string(source.join("config.toml")) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let original: toml::Table = toml::from_str(&text).context("Reading Codex defaults")?;
    let mut config = toml::Table::new();
    for key in ["model", "model_reasoning_effort", "service_tier"] {
        if let Some(value) = original.get(key) {
            config.insert(key.into(), value.clone());
        }
    }
    config.insert("check_for_update_on_startup".into(), false.into());
    // Codex 0.162.1 FileAuthStorage saves with truncate/write/create, not atomic rename.
    // Refresh therefore updates the shared target without replacing our auth symlink.
    config.insert("cli_auth_credentials_store".into(), "file".into());
    Ok(toml::to_string(&config)?)
}

fn guard(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.join("launch.lock"))?)
}

fn inherit_lock(lock: &File) -> Result<()> {
    // Keep the lock across exec, so another launch cannot reap this session's private home.
    // SAFETY: lock owns this live descriptor, and F_SETFD only changes its inheritance flag.
    let result = unsafe { libc::fcntl(lock.as_raw_fd(), libc::F_SETFD, 0) };
    ensure!(
        result != -1,
        "Cannot preserve the Codex home lock: {}",
        std::io::Error::last_os_error()
    );
    Ok(())
}

fn private_home(root: &Path, source: &Path) -> Result<(tempfile::TempDir, File)> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)?;
    let setup_lock = guard(root)?;
    setup_lock.lock()?;
    // A killed terminal may skip Drop. Remove only previous, unlocked launch directories.
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() && entry.file_name().to_string_lossy().starts_with("run-") {
            let lock = guard(&entry.path())?;
            if lock.try_lock().is_ok() {
                std::fs::remove_dir_all(entry.path())?;
            }
        }
    }
    let home = tempfile::Builder::new().prefix("run-").tempdir_in(root)?;
    let lock = guard(home.path())?;
    lock.try_lock()?;
    ensure!(
        source.join("auth.json").is_file(),
        "Codex file login is missing; sign in before starting a maintenance session"
    );
    symlink(source.join("auth.json"), home.path().join("auth.json"))?;
    // These are the only files src/codex/{rollouts,history,usage}.rs reads.
    std::fs::create_dir_all(source.join("sessions"))?;
    symlink(source.join("sessions"), home.path().join("sessions"))?;
    std::fs::write(home.path().join("config.toml"), defaults(source)?)?;
    Ok((home, lock))
}

fn validate_servers(list: &Value, expected: &Value) -> Result<()> {
    let rows = list
        .as_array()
        .context("Invalid Codex MCP preflight response")?;
    let expected = expected
        .as_object()
        .context("Invalid maintenance MCP config")?;
    ensure!(
        rows.len() == expected.len(),
        "Restricted Codex refused unexpected MCP servers"
    );
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        let name = row["name"].as_str().context("MCP server has no name")?;
        ensure!(
            seen.insert(name),
            "Restricted Codex refused duplicate MCP servers"
        );
        let server = expected
            .get(name)
            .context("Restricted Codex refused an unexpected MCP server")?;
        ensure!(
            row["enabled"] == true,
            "Required maintenance MCP server is disabled"
        );
        let transport = &row["transport"];
        if server.get("command").is_some() {
            for key in ["command", "args", "env", "env_vars"] {
                ensure!(
                    transport[key] == server[key],
                    "Restricted Codex refused altered MCP {key}"
                );
            }
            ensure!(
                transport["cwd"].is_null(),
                "Restricted Codex refused altered MCP directory"
            );
        } else {
            ensure!(
                transport["url"] == server["url"],
                "Restricted Codex refused altered MCP endpoint"
            );
            for key in [
                "bearer_token_env_var",
                "http_headers",
                "env_http_headers",
                "http_headers_helper",
            ] {
                ensure!(
                    transport[key].is_null(),
                    "Restricted Codex refused inherited MCP HTTP authentication"
                );
            }
        }
    }
    Ok(())
}

fn preflight(command: &mut Command, home: &Path) -> Result<Value> {
    let out = home.join("preflight.json");
    let err = home.join("preflight.log");
    // Codex can emit harmless warnings on stderr. Never mix them into its JSON response.
    let mut child = command
        .stdout(File::create(&out)?)
        .stderr(File::create(&err)?)
        .spawn()?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Codex MCP isolation preflight timed out");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if !status.success() {
        let mut message = Vec::new();
        File::open(err)?.take(2000).read_to_end(&mut message)?;
        anyhow::bail!(
            "Codex MCP isolation preflight failed ({status}): {}",
            String::from_utf8_lossy(&message).trim()
        );
    }
    let mut bytes = Vec::new();
    File::open(out)?
        .take(256 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 256 * 1024,
        "Codex MCP preflight response exceeds 256 KiB"
    );
    serde_json::from_slice(&bytes).context("Invalid Codex MCP preflight JSON")
}

pub fn run_cli(args: &[String]) -> Option<Result<()>> {
    (args.first()?.as_str() == "restricted-codex").then(|| {
        ensure!(
            args.len() == 2,
            "Expected one restricted Codex launch specification"
        );
        let mut launch: Launch = serde_json::from_str(&args[1])?;
        if let Some(path) = &mut launch.read_dir {
            *path = std::fs::canonicalize(&*path).context("Inspector pass directory is missing")?;
        }
        let cwd = std::env::current_dir()?.canonicalize()?;
        let source = crate::codex::default_sessions_root()
            .parent()
            .unwrap()
            .canonicalize()?;
        let (home, lock) = private_home(&launch.data.join("restricted-codex"), &source)?;
        let instructions = std::fs::read_to_string(&launch.system_prompt)?;
        let options = launch.args(&cwd, &instructions)?;
        let mut command = Command::new("codex");
        command
            .env("CODEX_HOME", home.path())
            .current_dir(&cwd)
            // 0.162.1 accepts strict config on the TUI, but rejects it on `mcp list`.
            .args(
                options
                    .iter()
                    .filter(|arg| arg.as_str() != "--strict-config"),
            );
        // -c mcp_servers={} merges rather than replacing inherited tables. Check the same
        // trusted cwd and options the TUI will use, before any model or MCP server starts.
        command.args(["mcp", "list", "--json"]);
        validate_servers(&preflight(&mut command, home.path())?, &launch.servers)?;
        inherit_lock(&lock)?;
        // Orca identifies the foreground process. Waiting on a child here hides Codex behind
        // Stronghold and breaks state/rollout detection. exec also keeps the terminal identity.
        // The home survives exec and is reaped, once unlocked, by the next maintenance launch.
        let error = Command::new("codex")
            .env("CODEX_HOME", home.path())
            .current_dir(cwd)
            .args(options)
            .arg(&launch.prompt)
            .exec();
        Err(error).context("Could not start restricted Codex")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch() -> Launch {
        Launch {
            data: "/scratch data".into(),
            model: " custom model ".into(),
            prompt: "Maintain".into(),
            system_prompt: "/scratch data/system.md".into(),
            read_dir: None,
            servers: json!({"stronghold":stronghold(Path::new("/bin/stronghold"), json!({"STRONGHOLD_DATA_DIR":"/scratch data"}), &["finish_session"])}),
        }
    }

    #[test]
    fn config_values_preserve_paths_quotes_and_instructions() {
        let value = json!({"/a.b/it's here": {"text":"line 1\n\"line 2\"", "tools":["report"]}});
        let decoded: toml::Table =
            toml::from_str(&format!("value={}", inline_toml(&value))).unwrap();
        assert_eq!(serde_json::to_value(&decoded["value"]).unwrap(), value);
        let args = launch()
            .args(Path::new("/a.b/it's here"), "instructions\nnext")
            .unwrap();
        assert!(args.windows(2).any(|pair| pair == ["-m", "custom model"]));
        for feature in [
            "hooks",
            "plugins",
            "apps",
            "worktrees",
            "multi_agent",
            "view_image",
        ] {
            assert!(args.windows(2).any(|pair| pair == ["--disable", feature]));
        }
        assert!(args.contains(&"--strict-config".into()));
        assert!(args.contains(&"notify=[]".into()));
        let skills: toml::Table =
            toml::from_str(args.iter().find(|a| a.starts_with("skills=")).unwrap()).unwrap();
        assert_eq!(
            skills["skills"]["include_instructions"].as_bool(),
            Some(false)
        );
        assert_eq!(
            skills["skills"]["bundled"]["enabled"].as_bool(),
            Some(false)
        );
    }

    #[test]
    fn fresh_home_shares_auth_and_rollouts_but_never_user_servers_or_hooks() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("user");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("auth.json"), "synthetic auth").unwrap();
        std::fs::write(source.join("hooks.json"), "synthetic hooks").unwrap();
        std::fs::write(source.join("config.toml"), "model='my-model'\nmodel_reasoning_effort='high'\nservice_tier='fast'\n[mcp_servers.future_prod]\ncommand='must-not-run'\n[features]\nhooks=true\n").unwrap();
        let root = temp.path().join("private");
        let (first, _first_lock) = private_home(&root, &source).unwrap();
        let (second, second_lock) = private_home(&root, &source).unwrap();
        assert!(
            first.path().exists(),
            "another live launch must survive cleanup"
        );
        assert_eq!(
            std::fs::read_link(first.path().join("auth.json")).unwrap(),
            source.join("auth.json")
        );
        assert_eq!(
            std::fs::read_link(first.path().join("sessions")).unwrap(),
            source.join("sessions")
        );
        assert!(!first.path().join("hooks.json").exists());
        let config: toml::Table =
            toml::from_str(&std::fs::read_to_string(first.path().join("config.toml")).unwrap())
                .unwrap();
        assert_eq!(config["model"].as_str(), Some("my-model"));
        assert_eq!(config["model_reasoning_effort"].as_str(), Some("high"));
        assert_eq!(config["service_tier"].as_str(), Some("fast"));
        assert_eq!(config["check_for_update_on_startup"].as_bool(), Some(false));
        assert!(!config.contains_key("mcp_servers"));
        let stale = second.keep();
        drop(second_lock);
        let (_third, _third_lock) = private_home(&root, &source).unwrap();
        assert!(!stale.exists());
        assert!(source.join("auth.json").exists());
    }

    #[test]
    fn preflight_fails_closed_for_added_disabled_or_altered_servers() {
        let launch = launch();
        let config = &launch.servers["stronghold"];
        let row = json!({"name":"stronghold","enabled":true,"transport":{"type":"stdio","command":config["command"],"args":config["args"],"env":config["env"],"env_vars":config["env_vars"],"cwd":null}});
        assert!(validate_servers(&json!([row]), &launch.servers).is_ok());
        assert!(
            validate_servers(
                &json!([row, {"name":"future-prod","enabled":false}]),
                &launch.servers
            )
            .is_err()
        );
        let mut changed = row.clone();
        changed["transport"]["env"]["UNEXPECTED"] = json!("value");
        assert!(validate_servers(&json!([changed]), &launch.servers).is_err());
        let mut changed = row;
        changed["enabled"] = json!(false);
        assert!(validate_servers(&json!([changed]), &launch.servers).is_err());
    }

    #[test]
    fn inspector_denies_temp_roots_and_refuses_passes_inside_them() {
        let fs = inspector_filesystem(Path::new("/data/pass"), Path::new("/other/temp")).unwrap();
        for root in [
            "/tmp",
            "/private/tmp",
            "/var/folders",
            "/private/var/folders",
            "/other/temp",
        ] {
            assert_eq!(fs[root], "deny");
            assert!(
                inspector_filesystem(&Path::new(root).join("pass"), Path::new("/other/temp"))
                    .is_err()
            );
        }
        assert_eq!(fs["/data/pass"], "read");
    }

    #[test]
    fn preflight_keeps_stderr_separate_and_reports_failures() {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "printf 'warning\\n' >&2; printf '[]\\n'"]);
        assert_eq!(preflight(&mut cmd, dir.path()).unwrap(), json!([]));
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "printf 'configuration rejected\\n' >&2; exit 1"]);
        assert!(
            preflight(&mut cmd, dir.path())
                .unwrap_err()
                .to_string()
                .contains("configuration rejected")
        );
    }

    #[test]
    fn home_lock_survives_process_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let lock = guard(dir.path()).unwrap();
        lock.lock().unwrap();
        inherit_lock(&lock).unwrap();
        assert!(
            Command::new("/bin/sh")
                .args(["-c", &format!("test -f /dev/fd/{}", lock.as_raw_fd())])
                .status()
                .unwrap()
                .success()
        );
    }
}
