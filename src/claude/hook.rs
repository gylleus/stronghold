//! Claude hooks for terminal-to-session mappings and full pending prompt input.
//! Installation preserves unrelated settings while adding SessionStart, PreToolUse
//! for the two prompt tools, and PermissionRequest recording.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::sessions::HookMappings;

/// The hook script, installed into the data dir by `install-hook`.
pub const HOOK_SCRIPT: &str = include_str!("../../hooks/stronghold-session-hook.sh");
/// File name of the installed script; also how our settings entry is recognised.
pub const HOOK_SCRIPT_NAME: &str = "stronghold-session-hook.sh";
/// The script's name while the app was Myrstack; an entry running it is still ours, and
/// `install-hook` points it at the new script.
const OLD_HOOK_SCRIPT_NAME: &str = "myrstack-session-hook.sh";
/// File the hook appends to, inside the data dir.
pub const SESSION_MAP_FILE: &str = "session-map.jsonl";

const HOOK_EVENT: &str = "SessionStart";
pub const PROMPT_HOOK_SCRIPT_NAME: &str = "stronghold-prompt-hook.sh";
pub const PROMPT_HOOK_SCRIPT: &str = include_str!("../../hooks/stronghold-prompt-hook.sh");
const PROMPT_EVENTS: [(&str, Option<&str>); 2] = [
    ("PreToolUse", Some("AskUserQuestion|ExitPlanMode")),
    ("PermissionRequest", None),
];

/// `$STRONGHOLD_DATA_DIR`, else `<platform data dir>/Stronghold`
/// (`~/Library/Application Support/Stronghold` on macOS, as in the script).
pub fn data_dir() -> PathBuf {
    if let Some(dir) = crate::legacy::env_os("STRONGHOLD_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    directories::BaseDirs::new()
        .map(|b| b.data_dir().to_path_buf())
        .unwrap_or_default()
        .join(crate::APP_NAME)
}

/// Where the hook writes its mappings.
pub fn default_session_map_path() -> PathBuf {
    data_dir().join(SESSION_MAP_FILE)
}

/// `$CLAUDE_CONFIG_DIR/settings.json`, else `~/.claude/settings.json`.
pub fn default_settings_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir).join("settings.json");
    }
    directories::BaseDirs::new()
        .map(|b| b.home_dir().to_path_buf())
        .unwrap_or_default()
        .join(".claude")
        .join("settings.json")
}

/// One line of `session-map.jsonl`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookRecord {
    pub pane_key: Option<String>,
    pub tab_id: Option<String>,
    pub worktree_id: Option<String>,
    pub session_id: String,
    pub transcript_path: Option<PathBuf>,
    pub cwd: Option<String>,
    /// How the session started: `startup`, `clear`, `compact` or `resume`.
    pub source: Option<String>,
    /// Milliseconds, at one-second resolution.
    #[serde(default)]
    pub at: i64,
}

/// Every readable record of a session-map file, in file order; malformed lines are skipped.
pub fn hook_records(text: &str) -> impl Iterator<Item = HookRecord> + '_ {
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
}

/// Reads the hook's jsonl file. The newest record per pane key and per tab id
/// wins (by `at`, later lines winning ties); malformed lines are skipped and a
/// missing file yields empty mappings.
pub fn load_hook_mappings(path: &Path) -> HookMappings {
    let Ok(text) = fs::read_to_string(path) else {
        return HookMappings::default();
    };
    parse_hook_mappings(&text)
}

fn parse_hook_mappings(text: &str) -> HookMappings {
    let mut panes: HashMap<String, (i64, String)> = HashMap::new();
    let mut tabs: HashMap<String, (i64, String)> = HashMap::new();
    let record = |map: &mut HashMap<String, (i64, String)>, key: String, at: i64, id: &str| {
        let entry = map.entry(key).or_insert((at, id.to_owned()));
        if at >= entry.0 {
            *entry = (at, id.to_owned());
        }
    };
    for rec in hook_records(text) {
        if rec.session_id.is_empty() {
            continue;
        }
        if let Some(key) = rec.pane_key.filter(|k| !k.is_empty()) {
            record(&mut panes, key, rec.at, &rec.session_id);
        }
        if let Some(tab) = rec.tab_id.filter(|t| !t.is_empty()) {
            record(&mut tabs, tab, rec.at, &rec.session_id);
        }
    }
    HookMappings {
        by_pane_key: panes.into_iter().map(|(k, (_, id))| (k, id)).collect(),
        by_tab_id: tabs.into_iter().map(|(k, (_, id))| (k, id)).collect(),
    }
}

/// Shell command for the settings entry; quoted because the data dir usually
/// contains a space.
pub fn hook_command(script: &Path) -> String {
    let s = script.to_string_lossy();
    if s.contains(['"', '\\', '$', '`']) {
        format!("'{}'", s.replace('\'', r"'\''"))
    } else {
        format!("\"{s}\"")
    }
}

fn is_our_hook(hook: &Value) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains(HOOK_SCRIPT_NAME) || c.contains(OLD_HOOK_SCRIPT_NAME))
}

/// Whether `settings` has our `SessionStart` entry.
pub fn session_hook_installed(settings: &Value) -> bool {
    settings
        .pointer("/hooks/SessionStart")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|group| group.get("hooks").and_then(Value::as_array))
        .flatten()
        .any(is_our_hook)
}

/// Mapping, pending-text and mail hooks must all be present after an upgrade.
pub fn hook_installed(settings: &Value) -> bool {
    session_hook_installed(settings)
        && prompt_hook_installed(settings)
        && crate::mail::hook::installed(settings)
}

pub fn prompt_hook_installed(settings: &Value) -> bool {
    PROMPT_EVENTS.iter().all(|(event, matcher)| {
        settings["hooks"][event]
            .as_array()
            .into_iter()
            .flatten()
            .any(|group| {
                group["matcher"].as_str() == *matcher
                    && group["hooks"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(is_prompt_hook)
            })
    })
}

fn is_prompt_hook(hook: &Value) -> bool {
    hook["command"]
        .as_str()
        .is_some_and(|c| c.contains(PROMPT_HOOK_SCRIPT_NAME))
}

pub fn install_prompt_hook_entries(settings: &mut Value, command: &str) -> Result<bool> {
    let before = settings.clone();
    let hooks = settings_object(settings)?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("settings hooks is not an object")?;
    for (event, matcher) in PROMPT_EVENTS {
        let groups = hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .context("hook event is not an array")?;
        // Relocate only our commands; an Orca wildcard group keeps its own hooks and matcher.
        groups.retain_mut(|group| {
            let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let had_ours = list.iter().any(is_prompt_hook);
            list.retain(|hook| !is_prompt_hook(hook));
            !had_ours || !list.is_empty()
        });
        let mut group = json!({"hooks":[{"type":"command","command":command}]});
        if let Some(matcher) = matcher {
            group["matcher"] = json!(matcher);
        }
        groups.push(group);
    }
    Ok(*settings != before)
}

fn settings_object(settings: &mut Value) -> Result<&mut Map<String, Value>> {
    if settings.is_null() {
        *settings = Value::Object(Map::new());
    }
    settings
        .as_object_mut()
        .context("settings JSON is not an object")
}

/// Adds our `SessionStart` entry running `command`. Returns whether anything
/// changed: an existing entry is left alone, or has its command updated when
/// the script moved. Other keys and hooks are untouched.
pub fn install_hook_entry(settings: &mut Value, command: &str) -> Result<bool> {
    let root = settings_object(settings)?;
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .context("settings \"hooks\" is not an object")?;
    let groups = hooks
        .entry(HOOK_EVENT)
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .context("settings \"hooks.SessionStart\" is not an array")?;

    let mut found = false;
    let mut changed = false;
    for group in groups.iter_mut() {
        let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
            continue;
        };
        for hook in list.iter_mut().filter(|h| is_our_hook(h)) {
            found = true;
            if hook.get("command").and_then(Value::as_str) != Some(command) {
                hook["command"] = Value::String(command.to_owned());
                changed = true;
            }
        }
    }
    if !found {
        groups.push(json!({ "hooks": [ { "type": "command", "command": command } ] }));
        changed = true;
    }
    Ok(changed)
}

/// Removes our session and prompt hooks, dropping groups and event keys only
/// when our removal emptied them.
/// Returns whether anything changed.
pub fn uninstall_hook_entry(settings: &mut Value) -> Result<bool> {
    let Some(root) = settings.as_object_mut() else {
        return Ok(false);
    };
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    let mut changed = false;
    for event in [HOOK_EVENT, "PreToolUse", "PermissionRequest"] {
        let Some(groups) = hooks.get_mut(event).and_then(Value::as_array_mut) else {
            continue;
        };
        let mut event_changed = false;
        groups.retain_mut(|group| {
            let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let before = list.len();
            list.retain(|h| !is_our_hook(h) && !is_prompt_hook(h));
            if list.len() == before {
                return true;
            }
            event_changed = true;
            !list.is_empty()
        });
        if event_changed && groups.is_empty() {
            hooks.shift_remove(event);
        }
        changed |= event_changed;
    }
    if changed && hooks.is_empty() {
        root.shift_remove("hooks");
    }
    Ok(changed)
}

fn read_settings(path: &Path) -> Result<Option<Value>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(Some(Value::Object(Map::new())));
    }
    serde_json::from_str(&text)
        .map(Some)
        .with_context(|| format!("parsing {}", path.display()))
}

fn unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Writes `contents` to `path` via a temp file in the same dir and a rename.
fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let name = path.file_name().context("path has no file name")?;
    let tmp = dir.join(format!(
        ".{}.stronghold-tmp-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        if let Ok(meta) = fs::metadata(path) {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.with_context(|| format!("writing {}", path.display()))
}

/// Backs up `path` to `<path>.stronghold-bak-<unix ms>` (never overwriting an
/// earlier backup) and writes `settings`.
fn save_settings(path: &Path, settings: &Value) -> Result<Option<PathBuf>> {
    let backup = if path.exists() {
        let stamp = unix_millis();
        let backup = (0..)
            .map(|n| {
                let mut name = path.as_os_str().to_owned();
                name.push(format!(".stronghold-bak-{stamp}"));
                if n > 0 {
                    name.push(format!("-{n}"));
                }
                PathBuf::from(name)
            })
            .find(|p| !p.exists())
            .context("no free backup name")?;
        fs::copy(path, &backup).with_context(|| format!("backing up to {}", backup.display()))?;
        Some(backup)
    } else {
        None
    };
    let mut text = serde_json::to_string_pretty(settings)?;
    text.push('\n');
    write_atomic(path, text.as_bytes())?;
    Ok(backup)
}

/// Options shared by `install-hook` and `uninstall-hook`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookCliOptions {
    pub settings: PathBuf,
    /// Codex's `hooks.json` for the mail hooks; `None` when Codex isn't set up here, or when
    /// `--settings` names other Claude settings without `--codex-hooks`.
    pub codex_hooks: Option<PathBuf>,
    pub dry_run: bool,
}

fn parse_options(args: &[String]) -> Result<HookCliOptions> {
    let mut settings = None;
    let mut codex_hooks = None;
    let mut dry_run = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_owned())),
            None => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| it.next().cloned())
                .map(PathBuf::from)
                .with_context(|| format!("{flag} needs a path"))
        };
        match flag {
            "--dry-run" if inline.is_none() => dry_run = true,
            "--settings" => settings = Some(value()?),
            "--codex-hooks" => codex_hooks = Some(value()?),
            _ => bail!("unknown argument {arg:?}"),
        }
    }
    Ok(HookCliOptions {
        codex_hooks: codex_hooks.or_else(|| {
            settings
                .is_none()
                .then(crate::mail::hook::codex_hooks_path)
                .flatten()
        }),
        settings: settings.unwrap_or_else(default_settings_path),
        dry_run,
    })
}

/// Installs both scripts into `data_dir`, their three event entries and the mail hooks, in
/// Claude's settings and Codex's `hooks.json`.
pub fn install(opts: &HookCliOptions, data_dir: &Path) -> Result<()> {
    let script = data_dir.join(HOOK_SCRIPT_NAME);
    let command = hook_command(&script);
    let mut settings = read_settings(&opts.settings)?.unwrap_or(Value::Object(Map::new()));
    let prompt_script = data_dir.join(PROMPT_HOOK_SCRIPT_NAME);
    let mail_dir = data_dir.join(crate::mail::DIR);
    // Without its own path Stronghold can't write the mail hooks; the others still go in.
    let exe = std::env::current_exe()
        .and_then(|e| e.canonicalize())
        .inspect_err(|e| eprintln!("warning: mail hooks skipped, binary not found: {e}"))
        .ok();
    let mut changed = install_hook_entry(&mut settings, &command)?
        | install_prompt_hook_entries(&mut settings, &hook_command(&prompt_script))?;
    if let Some(exe) = &exe {
        changed |= crate::mail::hook::install_entries(&mut settings, &mail_dir, exe)?;
    }

    if opts.dry_run {
        println!(
            "[dry run] would write hook scripts to {} and {}",
            script.display(),
            prompt_script.display()
        );
        if changed {
            println!("[dry run] would update {}:", opts.settings.display());
            println!("{}", serde_json::to_string_pretty(&settings)?);
        } else {
            println!("[dry run] {} already has the hook", opts.settings.display());
        }
        if let Some(exe) = &exe {
            codex_warning(install_codex_mail(opts, &mail_dir, exe));
        }
        return Ok(());
    }

    fs::create_dir_all(data_dir).with_context(|| format!("creating {}", data_dir.display()))?;
    write_atomic(&script, HOOK_SCRIPT.as_bytes())?;
    write_atomic(&prompt_script, PROMPT_HOOK_SCRIPT.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&prompt_script, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("chmod {}", prompt_script.display()))?;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("chmod {}", script.display()))?;
    }
    println!(
        "Installed hook scripts at {} and {}",
        script.display(),
        prompt_script.display()
    );
    if changed {
        if let Some(backup) = save_settings(&opts.settings, &settings)? {
            println!("Backed up settings to {}", backup.display());
        }
        println!(
            "Added session, prompt and mail hooks to {}",
            opts.settings.display()
        );
    } else {
        println!("{} already has the hook", opts.settings.display());
    }
    if let Some(exe) = &exe {
        codex_warning(install_codex_mail(opts, &mail_dir, exe));
    }
    Ok(())
}

/// A Codex problem never stops the Claude hooks; it is reported and left for Karl to fix.
fn codex_warning(result: Result<()>) {
    if let Err(e) = result {
        eprintln!("warning: Codex mail hooks not changed: {e:#}");
    }
}

/// Codex trusts each new hook only after Karl approves it with `/hooks`.
fn install_codex_mail(opts: &HookCliOptions, mail_dir: &Path, exe: &Path) -> Result<()> {
    let Some(path) = &opts.codex_hooks else {
        return Ok(());
    };
    let mut hooks = read_settings(path)?.unwrap_or(Value::Object(Map::new()));
    if !crate::mail::hook::install_entries(&mut hooks, mail_dir, exe)? {
        println!("{} already has the mail hooks", path.display());
    } else if opts.dry_run {
        println!("[dry run] would add the mail hooks to {}", path.display());
    } else {
        if let Some(backup) = save_settings(path, &hooks)? {
            println!("Backed up Codex hooks to {}", backup.display());
        }
        println!(
            "Added mail hooks to {}; approve them once in Codex with /hooks",
            path.display()
        );
    }
    Ok(())
}

fn uninstall_codex_mail(opts: &HookCliOptions) -> Result<()> {
    if let Some(path) = &opts.codex_hooks
        && let Some(mut hooks) = read_settings(path)?
        && crate::mail::hook::uninstall_entries(&mut hooks)
    {
        if opts.dry_run {
            println!(
                "[dry run] would remove the mail hooks from {}",
                path.display()
            );
        } else {
            save_settings(path, &hooks)?;
            println!("Removed mail hooks from {}", path.display());
        }
    }
    Ok(())
}

/// Removes our event entries and mail hooks; the installed scripts are left in place.
pub fn uninstall(opts: &HookCliOptions) -> Result<()> {
    codex_warning(uninstall_codex_mail(opts));
    let Some(mut settings) = read_settings(&opts.settings)? else {
        println!("{} does not exist; nothing to do", opts.settings.display());
        return Ok(());
    };
    let mail = crate::mail::hook::uninstall_entries(&mut settings);
    if !(uninstall_hook_entry(&mut settings)? | mail) {
        println!("{} has no Stronghold hook", opts.settings.display());
        return Ok(());
    }
    if opts.dry_run {
        println!("[dry run] would update {}:", opts.settings.display());
        println!("{}", serde_json::to_string_pretty(&settings)?);
        return Ok(());
    }
    if let Some(backup) = save_settings(&opts.settings, &settings)? {
        println!("Backed up settings to {}", backup.display());
    }
    println!(
        "Removed session, prompt and mail hooks from {}",
        opts.settings.display()
    );
    Ok(())
}

/// Handles `install-hook` / `uninstall-hook` if `args` (argv without the
/// program name) starts with one; returns `None` otherwise.
pub fn run_cli(args: &[String]) -> Option<Result<()>> {
    let (cmd, rest) = args.split_first()?;
    match cmd.as_str() {
        "install-hook" => Some(parse_options(rest).and_then(|o| install(&o, &data_dir()))),
        "uninstall-hook" => Some(parse_options(rest).and_then(|o| uninstall(&o))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    const CMD: &str = "\"/data/Stronghold/stronghold-session-hook.sh\"";

    fn line(pane: &str, tab: &str, session: &str, at: i64) -> String {
        format!(
            r#"{{"paneKey":"{pane}","tabId":"{tab}","worktreeId":"w","sessionId":"{session}","transcriptPath":"/t","cwd":"/c","source":"startup","at":{at}}}"#
        )
    }

    #[test]
    fn prompt_install_preserves_wildcard_hooks_and_uninstalls_only_ours() {
        let orca = json!({"matcher":"*","hooks":[{"type":"command","command":"orca hook"}]});
        let mut settings =
            json!({"hooks":{"PreToolUse":[orca.clone()],"PermissionRequest":[orca.clone()]}});
        install_hook_entry(&mut settings, CMD).unwrap();
        assert!(!prompt_hook_installed(&settings));
        assert!(install_prompt_hook_entries(&mut settings, "stronghold-prompt-hook.sh").unwrap());
        assert!(prompt_hook_installed(&settings) && !hook_installed(&settings));
        assert!(!install_prompt_hook_entries(&mut settings, "stronghold-prompt-hook.sh").unwrap());
        for event in ["PreToolUse", "PermissionRequest"] {
            assert_eq!(settings["hooks"][event][0], orca);
        }
        uninstall_hook_entry(&mut settings).unwrap();
        assert_eq!(
            settings,
            json!({"hooks":{"PreToolUse":[orca.clone()],"PermissionRequest":[orca]}})
        );
    }

    #[test]
    fn prompt_install_keeps_unrelated_malformed_groups() {
        let unrelated = json!([{"matcher":"*","extra":1}, "unexpected"]);
        let mut settings = json!({"hooks":{"PreToolUse":unrelated.clone()}});
        install_prompt_hook_entries(&mut settings, "stronghold-prompt-hook.sh").unwrap();
        assert_eq!(
            &settings["hooks"]["PreToolUse"].as_array().unwrap()[..2],
            unrelated.as_array().unwrap()
        );
    }

    #[test]
    fn prompt_script_is_silent_private_atomic_and_ignores_bad_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("hooks")
            .join(PROMPT_HOOK_SCRIPT_NAME);
        let run = |payload: &str| {
            let mut child = Command::new("sh")
                .arg(&script)
                .env("STRONGHOLD_DATA_DIR", dir.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload.as_bytes())
                .unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
        };
        let first = r#"{"tool_name":"AskUserQuestion","session_id":"sample","tool_input":{"questions":[]}}"#;
        run(first);
        let path = dir.path().join("pending-prompts/sample.json");
        assert_eq!(fs::read_to_string(&path).unwrap(), first);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let next = first.replace("AskUserQuestion", "ExitPlanMode");
        run(&next);
        assert_eq!(fs::read_to_string(&path).unwrap(), next);
        let foreign = dir.path().join("pending-prompts/foreign.json");
        fs::write(&foreign, "{}").unwrap();
        fs::File::open(&foreign)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(90_000))
            .unwrap();
        run(first);
        assert!(!foreign.exists());
        run(r#"{"session_id":"../../escape"}"#);
        run("not JSON");
        assert_eq!(
            fs::read_dir(dir.path().join("pending-prompts"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn newest_record_per_pane_and_tab_wins() {
        let text = [
            line("t1:a", "t1", "s1", 100),
            "not json".into(),
            line("t1:b", "t1", "s2", 200),
            r#"{"paneKey":"t9:x"}"#.into(),
            String::new(),
            line("t1:a", "t1", "s3", 300),
            line("t2:a", "t2", "old", 50),
            line("t2:a", "t2", "same-at-later-line", 50),
            line("t3:a", "t3", "new", 500),
            line("t3:a", "t3", "stale", 400),
        ]
        .join("\n");
        let m = parse_hook_mappings(&text);
        assert_eq!(m.by_pane_key["t1:a"], "s3");
        assert_eq!(m.by_pane_key["t1:b"], "s2");
        assert_eq!(m.by_pane_key["t2:a"], "same-at-later-line");
        assert_eq!(m.by_pane_key["t3:a"], "new");
        assert!(!m.by_pane_key.contains_key("t9:x"));
        assert_eq!(m.by_tab_id["t1"], "s3");
        assert_eq!(m.by_tab_id["t3"], "new");
        assert_eq!(m.by_pane_key.len(), 4);
    }

    #[test]
    fn load_reads_file_and_tolerates_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_MAP_FILE);
        assert!(load_hook_mappings(&path).is_empty());
        fs::write(&path, format!("{}\n{{broken\n", line("t:l", "t", "s", 1))).unwrap();
        let m = load_hook_mappings(&path);
        assert_eq!(m.by_pane_key["t:l"], "s");
        assert_eq!(m.by_tab_id["t"], "s");
    }

    #[test]
    fn hook_command_quotes_paths() {
        assert_eq!(
            hook_command(Path::new("/a/Application Support/x.sh")),
            "\"/a/Application Support/x.sh\""
        );
        assert_eq!(hook_command(Path::new("/a/$b/x.sh")), "'/a/$b/x.sh'");
        assert_eq!(hook_command(Path::new("/a/it's$/x")), r"'/a/it'\''s$/x'");
    }

    #[test]
    fn install_into_empty_settings() {
        let mut v = Value::Null;
        assert!(install_hook_entry(&mut v, CMD).unwrap());
        assert_eq!(
            v,
            json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": CMD}]}]}})
        );
        let mut v = json!({});
        assert!(install_hook_entry(&mut v, CMD).unwrap());
        assert_eq!(v["hooks"]["SessionStart"][0]["hooks"][0]["command"], CMD);
    }

    #[test]
    fn install_keeps_other_keys_and_hooks_in_order() {
        let mut v = json!({
            "model": "opus",
            "hooks": {
                "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "x"}]}],
                "SessionStart": [{"hooks": [{"type": "command", "command": "orca-hook.sh"}]}]
            },
            "permissions": {"allow": ["Bash(ls)"]}
        });
        let original = v.clone();
        assert!(install_hook_entry(&mut v, CMD).unwrap());
        let keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["model", "hooks", "permissions"]);
        assert_eq!(v["hooks"]["PreToolUse"], original["hooks"]["PreToolUse"]);
        let start = v["hooks"]["SessionStart"].as_array().unwrap();
        assert_eq!(start.len(), 2);
        assert_eq!(start[0], original["hooks"]["SessionStart"][0]);
        assert_eq!(start[1]["hooks"][0]["command"], CMD);
    }

    #[test]
    fn install_is_idempotent_and_updates_moved_script() {
        let mut v = json!({});
        install_hook_entry(&mut v, CMD).unwrap();
        let once = v.clone();
        assert!(!install_hook_entry(&mut v, CMD).unwrap());
        assert_eq!(v, once);

        let moved = "\"/elsewhere/stronghold-session-hook.sh\"";
        assert!(install_hook_entry(&mut v, moved).unwrap());
        let start = v["hooks"]["SessionStart"].as_array().unwrap();
        assert_eq!(start.len(), 1);
        assert_eq!(start[0]["hooks"][0]["command"], moved);
    }

    #[test]
    fn install_takes_over_the_entry_from_before_the_rename() {
        let old = "\"/data/Myrstack/myrstack-session-hook.sh\"";
        let mut settings = json!({"hooks": {"SessionStart": [
            {"hooks": [{"type": "command", "command": old}]}
        ]}});
        assert!(session_hook_installed(&settings));
        let new = "\"/data/Stronghold/stronghold-session-hook.sh\"";
        assert!(install_hook_entry(&mut settings, new).unwrap());
        assert_eq!(
            settings,
            json!({"hooks": {"SessionStart": [
                {"hooks": [{"type": "command", "command": new}]}
            ]}})
        );
    }

    #[test]
    fn install_rejects_unexpected_shapes() {
        assert!(install_hook_entry(&mut json!([]), CMD).is_err());
        assert!(install_hook_entry(&mut json!({"hooks": []}), CMD).is_err());
        assert!(install_hook_entry(&mut json!({"hooks": {"SessionStart": {}}}), CMD).is_err());
    }

    #[test]
    fn session_hook_installed_finds_our_entry_only() {
        let mut settings = json!({"hooks": {"SessionStart": [
            {"hooks": [{"type": "command", "command": "other.sh"}]}
        ]}});
        assert!(!session_hook_installed(&settings));
        assert!(!session_hook_installed(&Value::Null));
        install_hook_entry(&mut settings, "\"/x/stronghold-session-hook.sh\"").unwrap();
        assert!(session_hook_installed(&settings));
    }

    #[test]
    fn uninstall_removes_only_ours() {
        let other = json!({"hooks": [{"type": "command", "command": "orca-hook.sh"}]});
        let mut v = json!({
            "hooks": {
                "PreToolUse": [{"hooks": [{"type": "command", "command": "x"}]}],
                "SessionStart": [
                    other.clone(),
                    {"matcher": "startup", "hooks": [
                        {"type": "command", "command": "keep-me"},
                        {"type": "command", "command": CMD}
                    ]}
                ]
            }
        });
        install_hook_entry(&mut v, CMD).unwrap();
        assert!(uninstall_hook_entry(&mut v).unwrap());
        let start = v["hooks"]["SessionStart"].as_array().unwrap();
        assert_eq!(start.len(), 2);
        assert_eq!(start[0], other);
        assert_eq!(
            start[1],
            json!({"matcher": "startup", "hooks": [{"type": "command", "command": "keep-me"}]})
        );
        assert!(!uninstall_hook_entry(&mut v).unwrap());
    }

    #[test]
    fn uninstall_cleans_up_what_install_created() {
        let mut v = json!({"model": "opus", "theme": "dark"});
        install_hook_entry(&mut v, CMD).unwrap();
        v["zzz"] = json!(1);
        assert!(uninstall_hook_entry(&mut v).unwrap());
        let keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["model", "theme", "zzz"]);

        let mut v = json!({"hooks": {"SessionStart": []}});
        assert!(!uninstall_hook_entry(&mut v).unwrap());
        assert_eq!(v, json!({"hooks": {"SessionStart": []}}));
        assert!(!uninstall_hook_entry(&mut json!(null)).unwrap());
    }

    fn opts(settings: &Path, dry_run: bool) -> HookCliOptions {
        HookCliOptions {
            codex_hooks: None,
            settings: settings.to_path_buf(),
            dry_run,
        }
    }

    fn backups(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains(".stronghold-bak-"))
            .collect()
    }

    #[test]
    fn install_and_uninstall_files() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data dir");
        let settings = dir.path().join("claude").join("settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        let original = "{\n  \"zeta\": 1,\n  \"alpha\": {\"b\": 2, \"a\": 1}\n}\n";
        fs::write(&settings, original).unwrap();

        install(&opts(&settings, true), &data).unwrap();
        assert_eq!(fs::read_to_string(&settings).unwrap(), original);
        assert!(!data.exists());

        install(&opts(&settings, false), &data).unwrap();
        let script = data.join(HOOK_SCRIPT_NAME);
        assert_eq!(fs::read_to_string(&script).unwrap(), HOOK_SCRIPT);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&script).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
        let text = fs::read_to_string(&settings).unwrap();
        assert!(text.find("zeta").unwrap() < text.find("alpha").unwrap());
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            v["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            hook_command(&script)
        );
        let baks = backups(settings.parent().unwrap());
        assert_eq!(baks.len(), 1);
        assert_eq!(fs::read_to_string(&baks[0]).unwrap(), original);

        install(&opts(&settings, false), &data).unwrap();
        assert_eq!(fs::read_to_string(&settings).unwrap(), text);

        uninstall(&opts(&settings, true)).unwrap();
        assert_eq!(fs::read_to_string(&settings).unwrap(), text);
        uninstall(&opts(&settings, false)).unwrap();
        assert_eq!(backups(settings.parent().unwrap()).len(), 2);
        let v: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(v, serde_json::from_str::<Value>(original).unwrap());
    }

    #[test]
    fn install_creates_missing_settings_and_handles_empty_file() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("new").join("settings.json");
        install(&opts(&settings, false), &dir.path().join("d")).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert!(v["hooks"]["SessionStart"].is_array());

        let empty = dir.path().join("empty.json");
        fs::write(&empty, "  \n").unwrap();
        install(&opts(&empty, false), &dir.path().join("d")).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&empty).unwrap()).unwrap();
        assert!(v["hooks"]["SessionStart"].is_array());

        let bad = dir.path().join("bad.json");
        fs::write(&bad, "{not json").unwrap();
        assert!(install(&opts(&bad, false), &dir.path().join("d")).is_err());
        assert_eq!(fs::read_to_string(&bad).unwrap(), "{not json");
    }

    #[test]
    fn install_adds_mail_hooks_after_codex_hooks_and_uninstall_restores_them() {
        let dir = tempfile::tempdir().unwrap();
        let codex = dir.path().join("hooks.json");
        let original = json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":"orca"}]}]}});
        fs::write(&codex, original.to_string()).unwrap();
        let settings = dir.path().join("settings.json");
        let opts = HookCliOptions {
            codex_hooks: Some(codex.clone()),
            ..opts(&settings, false)
        };
        install(&opts, &dir.path().join("d")).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&codex).unwrap()).unwrap();
        assert!(crate::mail::hook::installed(&v));
        assert_eq!(v["hooks"]["Stop"][0], original["hooks"]["Stop"][0]);
        let claude: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert!(hook_installed(&claude));

        uninstall(&opts).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&codex).unwrap()).unwrap();
        assert_eq!(v, original);
    }

    #[test]
    fn a_broken_codex_file_leaves_the_claude_hooks_installed() {
        let dir = tempfile::tempdir().unwrap();
        let codex = dir.path().join("hooks.json");
        fs::write(&codex, "{not json").unwrap();
        let settings = dir.path().join("settings.json");
        let opts = HookCliOptions {
            codex_hooks: Some(codex.clone()),
            ..opts(&settings, false)
        };
        install(&opts, &dir.path().join("d")).unwrap();
        let claude: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert!(hook_installed(&claude));
        assert_eq!(fs::read_to_string(&codex).unwrap(), "{not json");
        uninstall(&opts).unwrap();
        let claude: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert!(!crate::mail::hook::installed(&claude));
    }

    #[test]
    fn parses_cli_options() {
        let args = |s: &[&str]| s.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let o = parse_options(&args(&["--settings", "/x.json", "--dry-run"])).unwrap();
        assert_eq!(o, opts(Path::new("/x.json"), true));
        let o = parse_options(&args(&["--settings=/y.json"])).unwrap();
        assert_eq!(o, opts(Path::new("/y.json"), false));
        assert!(parse_options(&args(&["--settings"])).is_err());
        assert!(parse_options(&args(&["--bogus"])).is_err());
        assert!(parse_options(&args(&["--dry-run=x"])).is_err());
        let o = parse_options(&args(&["--settings=/y.json", "--codex-hooks", "/c.json"])).unwrap();
        assert_eq!(o.codex_hooks.as_deref(), Some(Path::new("/c.json")));
        assert!(run_cli(&args(&["something-else"])).is_none());
        assert!(run_cli(&[]).is_none());
    }

    fn run_script(data: &Path, env: &[(&str, &str)], stdin: &str) -> std::process::Output {
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("hooks")
            .join(HOOK_SCRIPT_NAME);
        let mut cmd = Command::new("sh");
        cmd.arg(script)
            .env("STRONGHOLD_DATA_DIR", data)
            .env_remove("ORCA_PANE_KEY")
            .env_remove("ORCA_TAB_ID")
            .env_remove("ORCA_WORKTREE_ID")
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    const PAYLOAD: &str = r#"{"session_id":"sess-1","transcript_path":"/Users/x/.claude/projects/-w/sess-1.jsonl","cwd":"/Users/x/a \"q\" b","hook_event_name":"SessionStart","source":"clear"}"#;

    #[test]
    fn script_appends_parseable_line_silently() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data dir");
        let env = [
            ("ORCA_PANE_KEY", "tab-1:leaf-1"),
            ("ORCA_TAB_ID", "tab-1"),
            ("ORCA_WORKTREE_ID", "wt\"1"),
        ];
        let out = run_script(&data, &env, PAYLOAD);
        assert!(out.status.success());
        assert!(out.stdout.is_empty());
        assert!(out.stderr.is_empty());

        let text = fs::read_to_string(data.join(SESSION_MAP_FILE)).unwrap();
        let v: Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(v["paneKey"], "tab-1:leaf-1");
        assert_eq!(v["tabId"], "tab-1");
        assert_eq!(v["worktreeId"], "wt\"1");
        assert_eq!(v["sessionId"], "sess-1");
        assert_eq!(
            v["transcriptPath"],
            "/Users/x/.claude/projects/-w/sess-1.jsonl"
        );
        assert_eq!(v["cwd"], "/Users/x/a \"q\" b");
        assert_eq!(v["source"], "clear");
        assert!(v["at"].as_i64().unwrap() > 1_600_000_000_000);

        let second = PAYLOAD.replace("sess-1", "sess-2");
        assert!(run_script(&data, &env, &second).status.success());
        let m = load_hook_mappings(&data.join(SESSION_MAP_FILE));
        assert_eq!(m.by_pane_key["tab-1:leaf-1"], "sess-2");
        assert_eq!(m.by_tab_id["tab-1"], "sess-2");
    }

    #[test]
    fn script_is_a_noop_outside_orca_or_without_session() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_script(dir.path(), &[], PAYLOAD);
        assert!(out.status.success() && out.stdout.is_empty());
        let out = run_script(dir.path(), &[("ORCA_PANE_KEY", "t:l")], "garbage");
        assert!(out.status.success() && out.stdout.is_empty());
        let out = run_script(dir.path(), &[("ORCA_PANE_KEY", "t:l")], "");
        assert!(out.status.success() && out.stdout.is_empty());
        assert!(!dir.path().join(SESSION_MAP_FILE).exists());

        let unwritable = dir.path().join("file");
        fs::write(&unwritable, "").unwrap();
        let out = run_script(&unwritable, &[("ORCA_PANE_KEY", "t:l")], PAYLOAD);
        assert!(out.status.success() && out.stdout.is_empty());
    }

    #[test]
    fn script_caps_file_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_MAP_FILE);
        let filler = line("old:pane", "old", &"x".repeat(400), 1);
        let text: String = (0..3000).map(|_| format!("{filler}\n")).collect();
        assert!(text.len() > 1_048_576);
        fs::write(&path, text).unwrap();

        let out = run_script(dir.path(), &[("ORCA_PANE_KEY", "t:l")], PAYLOAD);
        assert!(out.status.success());
        let kept = fs::read_to_string(&path).unwrap();
        assert_eq!(kept.lines().count(), 2000);
        assert_eq!(load_hook_mappings(&path).by_pane_key["t:l"], "sess-1");
    }
}
