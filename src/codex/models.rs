//! Model catalog from `codex app-server`'s `model/list`, refreshed off the UI thread.
//! `models.json` is the visible catalog captured from codex-cli 0.162.1 on 2026-10-28.
//! To update the fallback, initialize app-server, then save the result of model/list
//! (includeHidden=false). Keep model, displayName and supportedReasoningEfforts.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock, RwLock, mpsc};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub model: String,
    pub display_name: String,
    #[serde(default)]
    pub hidden: bool,
    pub supported_reasoning_efforts: Vec<Effort>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Effort {
    pub reasoning_effort: String,
    pub description: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    data: Vec<Model>,
    next_cursor: Option<String>,
}

fn parse_page(value: Value) -> Option<Page> {
    let mut page: Page = serde_json::from_value(value).ok()?;
    page.data
        .retain(|m| !m.hidden && !m.model.trim().is_empty());
    Some(page)
}

pub fn fallback() -> Vec<Model> {
    parse_page(serde_json::from_str(include_str!("models.json")).expect("bundled catalog JSON"))
        .expect("bundled model catalog")
        .data
}

/// First access returns the bundled catalog immediately; discovery never blocks rendering.
pub fn catalog() -> Vec<Model> {
    static MODELS: OnceLock<Arc<RwLock<Vec<Model>>>> = OnceLock::new();
    MODELS
        .get_or_init(|| {
            let models = Arc::new(RwLock::new(fallback()));
            #[cfg(not(test))]
            {
                let updated = models.clone();
                std::thread::spawn(move || {
                    let mut command = Command::new("codex");
                    command.env("PATH", crate::login_path::path());
                    command.args(["--no-daemon", "app-server", "--listen", "stdio://"]);
                    if let Some(found) = discover(&mut command, Duration::from_secs(10)) {
                        *updated.write().unwrap() = found;
                    }
                });
            }
            models
        })
        .read()
        .unwrap()
        .clone()
}

fn discover(command: &mut Command, timeout: Duration) -> Option<Vec<Model>> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let result = (|| {
        let mut input = child.stdin.take()?;
        let output = child.stdout.take()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                if let Ok(value) = serde_json::from_str::<Value>(&line)
                    && tx.send(value).is_err()
                {
                    break;
                }
            }
        });
        let deadline = Instant::now() + timeout;
        let mut send = |value: Value| writeln!(input, "{value}").ok();
        let receive = |id: u64| -> Option<Value> {
            loop {
                let value = rx
                    .recv_timeout(deadline.checked_duration_since(Instant::now())?)
                    .ok()?;
                if value["id"] == id {
                    return value.get("result").cloned();
                }
            }
        };
        send(
            json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"stronghold","version":env!("CARGO_PKG_VERSION")}}}),
        )?;
        receive(1)?;
        send(json!({"method":"initialized"}))?;
        let mut cursor: Option<String> = None;
        let mut models = Vec::new();
        for id in 2..102 {
            send(
                json!({"id":id,"method":"model/list","params":{"includeHidden":false,"cursor":cursor}}),
            )?;
            let page = parse_page(receive(id)?)?;
            models.extend(page.data);
            cursor = page.next_cursor;
            if cursor.is_none() {
                return (!models.is_empty()).then_some(models);
            }
        }
        None
    })();
    // Reap our short-lived server even after a timeout or protocol error.
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// CLI flags shared by ordinary and restricted launches. Values are separate argv entries.
pub fn args(model: Option<&str>, effort: Option<&str>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) {
        args.extend(["--model".into(), model.into()]);
    }
    if let Some(effort) = effort.map(str::trim).filter(|e| !e.is_empty()) {
        args.extend([
            "-c".into(),
            format!("model_reasoning_effort={}", json!(effort)),
        ]);
    }
    args
}

/// Accept future effort names as opaque CLI values, without shell or TOML interpolation.
/// Support is model-specific; the picker only offers the catalog's values.
pub fn valid_effort(effort: &str) -> bool {
    !effort.is_empty() && effort.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_handles_pages_errors_and_deadline() {
        let page = serde_json::to_string(&json!({"id":2,"result":{"data":[{
            "model":"custom-live", "displayName":"Live model", "supportedReasoningEfforts":[]
        }],"nextCursor":"second"}}))
        .unwrap();
        let script = format!(
            r#"
            read -r init
            printf '%s\n' '{{"id":1,"result":{{}}}}'
            read -r initialized
            read -r list
            printf '%s\n' '{page}'
            read -r next
            printf '%s\n' '{{"id":3,"result":{{"data":[],"nextCursor":null}}}}'
        "#
        );
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &script]);
        let models = discover(&mut command, Duration::from_secs(2)).unwrap();
        assert_eq!(models[0].model, "custom-live");
        assert!(models[0].supported_reasoning_efforts.is_empty());
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "read -r init; printf '%s\n' '{\"id\":1,\"error\":{}}'",
        ]);
        assert!(discover(&mut command, Duration::from_secs(2)).is_none());
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "read -r init; read -r never_sent"]);
        let start = Instant::now();
        assert!(discover(&mut command, Duration::from_millis(50)).is_none());
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn catalog_parses_supported_efforts_and_filters_hidden_models() {
        let mut value: Value = serde_json::from_str(include_str!("models.json")).unwrap();
        value["data"][0]["hidden"] = json!(true);
        value["nextCursor"] = json!("page2");
        let page = parse_page(value).unwrap();
        assert_eq!(page.next_cursor.as_deref(), Some("page2"));
        assert_eq!(page.data.len(), 7);
        let all = fallback();
        assert_eq!(all.len(), 8);
        assert!(
            all[0]
                .supported_reasoning_efforts
                .iter()
                .any(|e| e.reasoning_effort == "ultra")
        );
        assert!(
            !all.iter()
                .find(|m| m.model == "gpt-6-luna")
                .unwrap()
                .supported_reasoning_efforts
                .iter()
                .any(|e| e.reasoning_effort == "ultra")
        );
        assert!(parse_page(json!({"data":[{"model":"bad"}]})).is_none());
    }

    #[test]
    fn flags_preserve_custom_ids_and_default_is_empty() {
        assert!(args(None, None).is_empty());
        assert!(args(Some(" "), Some("")).is_empty());
        assert_eq!(
            args(Some(" custom/id:v2 "), Some("ultra")),
            [
                "--model",
                "custom/id:v2",
                "-c",
                "model_reasoning_effort=\"ultra\""
            ]
        );
    }
}
