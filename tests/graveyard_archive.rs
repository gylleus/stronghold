//! Exercise the real CLI against private fixtures, with no network or app.
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;
use stronghold::graveyard::{Graveyard, IndexEntry, Manifest};

fn snapshot(dir: &Path) -> Vec<(PathBuf, std::time::SystemTime, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(snapshot(&path));
        }
        let bytes = if path.is_file() {
            fs::read(&path).unwrap()
        } else {
            vec![]
        };
        out.push((
            path.clone(),
            path.metadata().unwrap().modified().unwrap(),
            bytes,
        ));
    }
    out.sort();
    out
}

#[test]
fn cli_dry_run_never_writes_and_only_the_current_digest_can_enable_daily_archiving() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().canonicalize().unwrap();
    let root = data.join("graveyard");
    let rel = "2026/01/test";
    let dir = root.join(rel);
    fs::create_dir_all(&dir).unwrap();
    let m: Manifest = serde_json::from_value(json!({
        "schema":1,"ghost_id":"node:dead","label":"test","agent":"claude","repo":"demo",
        "worktree":{"path":data.join("removed"),"branch":"topic"},
        "orca":{"node_id":"term:dead"},"links":{"prs":[],"beads":[],"ledger_notes":[]},
        "death":{"at_ms":1,"cause":"closed"},"sessions":[],"soul_kept":false,
        "soul_bytes":0,"pinned":false,"summary":"","buried_at_ms":1,"captured_by":"fixture"
    }))
    .unwrap();
    fs::write(dir.join("manifest.json"), serde_json::to_vec(&m).unwrap()).unwrap();
    fs::write(
        root.join("index.jsonl"),
        serde_json::to_vec(&IndexEntry::of(&m, rel)).unwrap(),
    )
    .unwrap();
    let script = |name: &str, body: &str| {
        let path = data.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    };
    script(
        "orca",
        r#"case "$1" in
terminal) echo '{"ok":true,"result":{"terminals":[{"handle":"other"}]}}';;
repo) echo '{"ok":true,"result":{"repos":[{"id":"demo","path":"/tmp/demo"}]}}';;
*) exit 1;;
esac"#,
    );
    script("git", "echo git@github.com:demo/app.git");
    script("gh", "echo '[[]]'");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_stronghold"))
            .args(["graveyard", "archive"])
            .args(args)
            .env("PATH", &data)
            .env("STRONGHOLD_GH_BIN", data.join("gh"))
            .env("STRONGHOLD_DATA_DIR", &data)
            .env("STRONGHOLD_GRAVEYARD_DIR", &root)
            .output()
            .unwrap()
    };
    let before = snapshot(&data);
    let dry = run(&["--dry-run"]);
    assert!(dry.status.success());
    assert_eq!(before, snapshot(&data));
    let stdout = String::from_utf8(dry.stdout).unwrap();
    assert!(stdout.contains("Would archive 1 dwarves"));
    let digest = stdout.split_whitespace().last().unwrap();
    assert!(!run(&[]).status.success());
    script("gh", "exit 1");
    assert!(!run(&["--plan-digest", digest]).status.success());
    assert!(!root.join("daily-archive-v1").exists());
    script("gh", "echo '[[]]'");
    assert!(run(&["--plan-digest", digest]).status.success());
    assert!(root.join("daily-archive-v1").exists());
    assert!(
        Graveyard::open(&root).unwrap().list().unwrap()[0]
            .archived_at_ms
            .is_some()
    );
}
