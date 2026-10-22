use std::{env, process::Command, time::SystemTime};

fn git(args: &[&str]) -> String {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}
fn main() {
    for key in ["STRONGHOLD_GIT_COMMIT", "STRONGHOLD_BUILD_REPO"] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    for reference in ["HEAD", "refs/heads/main", "packed-refs"] {
        let path = git(&["rev-parse", "--git-path", reference]);
        if !path.is_empty() {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let branch = git(&["symbolic-ref", "-q", "HEAD"]);
    if !branch.is_empty() {
        println!(
            "cargo:rerun-if-changed={}",
            git(&["rev-parse", "--git-path", &branch])
        );
    }
    let commit = env::var("STRONGHOLD_GIT_COMMIT").unwrap_or_else(|_| git(&["rev-parse", "HEAD"]));
    let repo = env::var("STRONGHOLD_BUILD_REPO")
        .unwrap_or_else(|_| env::var("CARGO_MANIFEST_DIR").unwrap());
    // Keep a durable checkout path even if the worktree used to build is later removed.
    let worktrees = git(&["-C", &repo, "worktree", "list", "--porcelain"]);
    let repo = worktrees
        .split("\n\n")
        .find_map(|block| {
            block
                .lines()
                .any(|line| line == "branch refs/heads/main")
                .then(|| {
                    block
                        .lines()
                        .find_map(|line| line.strip_prefix("worktree "))
                })
                .flatten()
        })
        .unwrap_or(&repo);
    println!("cargo:rustc-env=STRONGHOLD_GIT_COMMIT={commit}");
    println!("cargo:rustc-env=STRONGHOLD_BUILD_REPO={repo}");
    println!(
        "cargo:rustc-env=STRONGHOLD_BUILD_TIME={}",
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    );
}
