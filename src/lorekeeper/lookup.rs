//! Fixed read operations for code and pull-request evidence.

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const LIMIT: usize = 256 * 1024;

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Lookup {
    PrView {
        repo: String,
        number: u32,
    },
    PrList {
        repo: String,
        search: String,
    },
    GitFetch {
        repo: String,
    },
    GitLog {
        repo: String,
        limit: Option<u8>,
        path: Option<String>,
    },
    GitShow {
        repo: String,
        path: String,
    },
    GitGrep {
        repo: String,
        pattern: String,
        path: Option<String>,
    },
    /// A file at GitHub's current default branch, headed `{repo}@{branch}:{path}`.
    GhFile {
        repo: String,
        path: String,
    },
}

pub(crate) fn github_repo(repo: &str) -> bool {
    repo.len() <= 200
        && repo.split_once('/').is_some_and(|(owner, name)| {
            [owner, name].iter().all(|s| {
                !s.is_empty()
                    && *s != "."
                    && *s != ".."
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
            })
        })
}

/// Only `[A-Za-z0-9._/-]`, in segments other than empty, `.` and `..`, so the path needs no
/// escaping and can't add a query.
fn api_path(path: &str) -> Result<&str> {
    let segment = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    ensure!(
        path.len() <= 1024 && path.split('/').all(segment),
        "Expected a repository file path of letters, digits and ._/-; read other paths with git_show"
    );
    Ok(path)
}

/// A branch name safe to put in a query and a `{repo}@{branch}:{path}` header.
fn branch_name(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 200
        && branch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
}

/// The branch in `{full_name} {default_branch}`, only for `repo` itself: GitHub redirects a
/// renamed or transferred repository to another name.
fn default_branch<'a>(repo: &str, found: &'a str) -> Result<&'a str> {
    let (name, branch) = found.trim().split_once(' ').unwrap_or_default();
    ensure!(
        branch_name(branch),
        "Default branch lookup failed: {}",
        found.trim()
    );
    ensure!(
        name.eq_ignore_ascii_case(repo),
        "{repo} now resolves to {name}; read {name} by its own name"
    );
    Ok(branch)
}

/// The path GitHub read (a symlink resolves to its target), then the file.
const FILE_JQ: &str = r#"if type != "object" or .type != "file" then error("not a file") elif .encoding != "base64" then error("file too large to read; search it with git_grep") else .path + "\n" + (.content | @base64d) end"#;

fn github_file(repo: &str, path: &str) -> Result<String> {
    ensure!(github_repo(repo), "Expected owner/name");
    api_path(path)?;
    let (status, found) = run(
        gh().args([
            "api",
            &format!("repos/{repo}"),
            "--jq",
            r#".full_name + " " + .default_branch"#,
        ]),
        Duration::from_secs(45),
    )?;
    ensure!(
        status.success(),
        "Default branch lookup failed: {}",
        found.trim()
    );
    let branch = default_branch(repo, &found)?;
    let (status, output) = run(
        gh().args([
            "api",
            &format!("repos/{repo}/contents/{path}?ref={branch}"),
            "--jq",
            FILE_JQ,
        ]),
        Duration::from_secs(45),
    )
    .map_err(|e| {
        if format!("{e:#}").contains("256 KiB") {
            anyhow::anyhow!("File exceeds 256 KiB; search it with git_grep")
        } else {
            e
        }
    })?;
    ensure!(
        status.success(),
        "File read failed (status {status}): {output}"
    );
    headed(repo, branch, path, &output)
}

/// `{repo}@{branch}:{path}` over the file `FILE_JQ` printed, whose path must be the one asked for.
fn headed(repo: &str, branch: &str, path: &str, output: &str) -> Result<String> {
    let (read, content) = output.split_once('\n').unwrap_or((output, ""));
    ensure!(
        read == path,
        "{path} resolves to {read}; read {read} by its own path"
    );
    Ok(format!("{repo}@{branch}:{path}\n{content}"))
}

fn checked_path(path: &str) -> Result<&str> {
    ensure!(
        super::report::relative_path(path) && !path.starts_with('-'),
        "Expected a relative repository path"
    );
    Ok(path)
}

fn named_repository(name: &str, repos: &[crate::orca::spawn::Repo]) -> Result<PathBuf> {
    let mut matches = repos
        .iter()
        .filter(|r| r.name() == name || Path::new(&r.path).file_name().is_some_and(|n| n == name));
    let repo = matches.next().with_context(|| {
        format!(
            "No Orca repository named {name:?}; use its registered name or absolute worktree root"
        )
    })?;
    ensure!(
        matches.next().is_none(),
        "Orca repository name {name:?} is ambiguous; use an absolute worktree root"
    );
    Ok(PathBuf::from(&repo.path))
}

fn repository(input: &str, roots: &[PathBuf]) -> Result<PathBuf> {
    let candidate = if Path::new(input).is_absolute() {
        PathBuf::from(input)
    } else {
        ensure!(
            super::report::relative_path(input) && Path::new(input).components().count() == 1,
            "Expected an absolute worktree root or bare Orca repository name, got {input:?}"
        );
        let repos = crate::orca::OrcaClient::new()
            .without_sender_identity()
            .timeout(Duration::from_secs(10))
            .repo_list()
            .with_context(|| format!("Cannot resolve repository {input:?} through Orca"))?;
        named_repository(input, &repos)?
    };
    (|| {
        let path = candidate
            .canonicalize()
            .context("Repository path does not exist")?;
        ensure!(
            roots
                .iter()
                .filter_map(|r| r.canonicalize().ok())
                .any(|r| path.starts_with(r)),
            "Repository must be under ~/repo or ~/orca/workspaces"
        );
        let (status, top) = run(
            git(&path).args(["rev-parse", "--show-toplevel"]),
            Duration::from_secs(10),
        )?;
        ensure!(
            status.success(),
            "Not a usable Git worktree: {}",
            top.trim()
        );
        let top = Path::new(top.trim())
            .canonicalize()
            .context("Cannot resolve Git worktree root")?;
        ensure!(
            top == path,
            "Use the repository worktree root {}",
            top.display()
        );
        Ok(path)
    })()
    .with_context(|| format!("Rejected repository {input:?} at {}", candidate.display()))
}

fn gh() -> Command {
    Command::new(crate::orca::client::resolve_binary(
        Path::new("gh"),
        std::env::var_os("PATH").as_deref(),
        &["/opt/homebrew/bin", "/usr/local/bin"],
    ))
}

fn git(repo: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.args([
        "--no-pager",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "maintenance.auto=false",
        "-c",
        "gc.auto=0",
        "-C",
    ])
    .arg(repo);
    cmd
}

fn default_ref(repo: &Path) -> Result<String> {
    let (status, name) = run(
        git(repo).args(["symbolic-ref", "refs/remotes/origin/HEAD"]),
        Duration::from_secs(10),
    )?;
    let name = name.trim();
    ensure!(
        status.success()
            && name.starts_with("refs/remotes/origin/")
            && !name.contains(['\n', '\r', ':']),
        "origin/HEAD is unavailable; configure the repository default remote branch first"
    );
    Ok(name.to_owned())
}

/// The checkouts git reads may come from.
pub fn roots(home: &Path) -> [PathBuf; 2] {
    [home.join("repo"), home.join("orca/workspaces")]
}

pub fn execute(request: Lookup) -> Result<String> {
    execute_in(request, &roots(&super::home()?))
}

fn execute_in(request: Lookup, roots: &[PathBuf]) -> Result<String> {
    let mut cmd = match request {
        Lookup::PrView { repo, number } => {
            ensure!(
                github_repo(&repo) && number > 0,
                "Expected owner/name and a positive PR number"
            );
            let mut c = gh();
            c.args([
                "pr",
                "view",
                &number.to_string(),
                &format!("--repo={repo}"),
                "--json",
                "number,title,body,state,mergedAt,mergeCommit,headRefOid,baseRefName,url",
            ]);
            c
        }
        Lookup::PrList { repo, search } => {
            ensure!(
                github_repo(&repo) && search.len() <= 2000 && !search.contains('\0'),
                "Invalid repo or search"
            );
            let mut c = gh();
            c.args([
                "pr",
                "list",
                &format!("--repo={repo}"),
                &format!("--search={search}"),
                "--state=all",
                "--limit=30",
                "--json=number,title,state,mergedAt,url",
            ]);
            c
        }
        Lookup::GitFetch { repo } => {
            let repo = repository(&repo, roots)?;
            let mut c = git(&repo);
            c.args(["fetch", "--no-recurse-submodules", "origin"]);
            c
        }
        Lookup::GhFile { repo, path } => return github_file(&repo, &path),
        Lookup::GitLog { repo, limit, path } => {
            let repo = repository(&repo, roots)?;
            let limit = limit.unwrap_or(20);
            ensure!((1..=50).contains(&limit), "Log limit must be 1..50");
            let mut c = git(&repo);
            // Every date in UTC, ending in `Z`, whatever offset the author had.
            c.env("TZ", "UTC");
            c.args([
                "log",
                "--no-ext-diff",
                "--no-textconv",
                "--format=%h %ad %s",
                "--date=format-local:%Y-%m-%dT%H:%M:%SZ",
                &format!("-n{limit}"),
                &default_ref(&repo)?,
            ]);
            c.arg("--");
            if let Some(path) = path {
                c.arg(checked_path(&path)?);
            }
            c
        }
        Lookup::GitShow { repo, path } => {
            checked_path(&path)?;
            let repo = repository(&repo, roots)?;
            let mut c = git(&repo);
            c.args([
                "show",
                "--no-ext-diff",
                "--no-textconv",
                &format!("{}:{path}", default_ref(&repo)?),
            ]);
            c
        }
        Lookup::GitGrep {
            repo,
            pattern,
            path,
        } => {
            ensure!(
                !pattern.is_empty() && pattern.len() <= 2000 && !pattern.contains('\0'),
                "Pattern must contain 1..2000 bytes"
            );
            let repo = repository(&repo, roots)?;
            let mut c = git(&repo);
            c.args([
                "grep",
                "-n",
                "-F",
                "-e",
                &pattern,
                &default_ref(&repo)?,
                "--",
            ]);
            if let Some(path) = path {
                c.arg(checked_path(&path)?);
            }
            let (status, output) = run(&mut c, Duration::from_secs(45))?;
            if status.code() == Some(1) && output.is_empty() {
                return Ok("No literal matches on origin's default branch. Check the path and letter case. The pattern is fixed text: |, .* and other regex syntax are literal; search alternatives separately.".into());
            }
            ensure!(
                status.success(),
                "git grep failed (status {status}): {output}"
            );
            return Ok(output);
        }
    };
    let (status, output) = run(&mut cmd, Duration::from_secs(45))?;
    ensure!(
        status.success(),
        "Lookup failed (status {status}): {output}"
    );
    Ok(output)
}

pub(crate) fn run(cmd: &mut Command, timeout: Duration) -> Result<(ExitStatus, String)> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_PAGER", "cat")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GIT_PAGER", "cat")
        .env("NO_COLOR", "1");
    let mut child = cmd.spawn().context("Could not start lookup")?;
    let (tx, rx) = std::sync::mpsc::channel();
    for mut pipe in [
        Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>,
        Box::new(child.stderr.take().unwrap()),
    ] {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let result = pipe
                .by_ref()
                .take((LIMIT + 1) as u64)
                .read_to_end(&mut bytes)
                .map(|_| bytes);
            let _ = tx.send(result);
        });
    }
    drop(tx);
    let started = Instant::now();
    let mut output = Vec::new();
    let mut pipes = 0;
    let result = (|| {
        loop {
            while let Ok(bytes) = rx.try_recv() {
                output.extend(bytes?);
                pipes += 1;
                ensure!(
                    output.len() <= LIMIT,
                    "Lookup output exceeds 256 KiB; narrow the request"
                );
            }
            if let Some(status) = child.try_wait()?
                && pipes == 2
            {
                return Ok((status, String::from_utf8_lossy(&output).into_owned()));
            }
            ensure!(started.elapsed() < timeout, "Lookup timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
    })();
    if result.is_err() {
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repo whose one commit of `evidence.txt` is also `origin`'s default branch.
    fn origin_repo(root: &Path, name: &str, evidence: &str, date: Option<&str>) -> PathBuf {
        let repo = root.join(name);
        std::fs::create_dir(&repo).unwrap();
        let git_ok = |args: &[&str]| {
            let mut c = git(&repo);
            if let Some(date) = date {
                c.env("GIT_AUTHOR_DATE", date);
            }
            assert!(c.args(args).output().unwrap().status.success(), "{args:?}");
        };
        git_ok(&["init", "--quiet", "-b", "main"]);
        std::fs::write(repo.join("evidence.txt"), evidence).unwrap();
        git_ok(&["add", "evidence.txt"]);
        git_ok(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "-m",
            "fixture",
        ]);
        git_ok(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git_ok(&[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ]);
        repo
    }

    #[test]
    fn log_dates_are_utc_whatever_the_authors_offset() {
        let dir = tempfile::tempdir().unwrap();
        let repo = origin_repo(dir.path(), "web", "x\n", Some("2026-01-15T09:30:04+01:00"));
        let output = execute_in(
            Lookup::GitLog {
                repo: repo.to_string_lossy().into(),
                limit: Some(1),
                path: None,
            },
            &[dir.path().to_owned()],
        )
        .unwrap();
        assert!(output.contains(" 2026-01-15T08:30:04Z fixture"), "{output}");
    }

    #[test]
    fn named_repositories_and_literal_grep_preserve_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let repo = origin_repo(
            dir.path(),
            "recommendations",
            "purchase\nbuildChunkEmbeddings\nliteral|alternative\n",
            None,
        );
        let catalog = vec![crate::orca::spawn::Repo {
            path: repo.to_string_lossy().into(),
            ..Default::default()
        }];
        let resolved = named_repository("recommendations", &catalog).unwrap();
        assert_eq!(resolved, repo);
        assert!(named_repository("missing", &catalog).is_err());
        assert!(named_repository("../recommendations", &catalog).is_err());
        let roots = [dir.path().to_owned()];
        assert_eq!(
            repository(resolved.to_str().unwrap(), &roots).unwrap(),
            repo.canonicalize().unwrap()
        );
        assert!(repository(resolved.to_str().unwrap(), &[]).is_err());
        std::fs::create_dir(repo.join("nested")).unwrap();
        let error = format!(
            "{:#}",
            repository(repo.join("nested").to_str().unwrap(), &roots).unwrap_err()
        );
        assert!(error.contains("nested") && error.contains("worktree root"));
        std::fs::write(repo.join("evidence.txt"), "changed locally").unwrap();
        for pattern in ["purchase", "buildChunkEmbeddings", "literal|alternative"] {
            let output = execute_in(
                Lookup::GitGrep {
                    repo: repo.to_string_lossy().into(),
                    pattern: pattern.into(),
                    path: None,
                },
                &roots,
            )
            .unwrap();
            assert!(output.contains(pattern) && output.contains("refs/remotes/origin/main"));
        }
        let output = execute_in(
            Lookup::GitGrep {
                repo: repo.to_string_lossy().into(),
                pattern: "purchase|PurchaseEvent".into(),
                path: None,
            },
            &roots,
        )
        .unwrap();
        assert!(
            output.contains("No literal matches")
                && output.contains("search alternatives separately")
        );
        let stale = dir.path().join("stale-checkout");
        std::fs::create_dir(&stale).unwrap();
        std::fs::write(
            stale.join(".git"),
            format!("gitdir: {}", dir.path().join("missing").display()),
        )
        .unwrap();
        let error = format!(
            "{:#}",
            repository(stale.to_str().unwrap(), &roots).unwrap_err()
        );
        assert!(error.contains("stale-checkout") && error.contains("Not a usable Git worktree"));
    }
    #[test]
    fn no_flags_traversal_or_arbitrary_operations() {
        assert!(github_repo("gylleus/stronghold"));
        for bad in ["https://github.com/o/r", "a/b/c", "a/b --web", "a/", "/b"] {
            assert!(!github_repo(bad));
        }
        for bad in ["../a", "/a", "-o", "a/../../b", ""] {
            assert!(checked_path(bad).is_err());
        }
        assert!(checked_path("src/a b.rs").is_ok());
        assert!(
            serde_json::from_value::<Lookup>(serde_json::json!({"op":"git_commit","repo":"/tmp"}))
                .is_err()
        );
        assert!(
            serde_json::from_value::<Lookup>(
                serde_json::json!({"op":"git_fetch","repo":"/tmp","args":["--upload-pack=evil"]})
            )
            .is_err()
        );
        assert!(repository("/tmp", &[]).is_err());
    }
    #[test]
    fn subprocess_deadline_and_byte_cap() {
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("5");
        let start = Instant::now();
        assert!(run(&mut cmd, Duration::from_millis(50)).is_err());
        assert!(start.elapsed() < Duration::from_secs(2));
        let mut cmd = Command::new("/usr/bin/yes");
        assert!(
            run(&mut cmd, Duration::from_secs(2))
                .unwrap_err()
                .to_string()
                .contains("256 KiB")
        );
    }

    #[test]
    fn github_file_paths_and_branches_need_no_escaping() {
        for good in ["README.md", "clusters/prod-1/stacks/rule.yaml", "a_b/c.d-e"] {
            assert!(api_path(good).is_ok(), "{good}");
        }
        for bad in [
            "", "/abs", "a//b", "a/./b", "a/../b", "a b", "a?ref=x", "a#x", "a%2F",
        ] {
            assert!(api_path(bad).is_err(), "{bad}");
        }
        assert!(branch_name("main") && branch_name("release/2026-11"));
        assert_eq!(
            default_branch("acme/web", "ACME/Web main\n").unwrap(),
            "main"
        );
        let moved = default_branch("acme/web", "other/web main").unwrap_err();
        assert_eq!(
            moved.to_string(),
            "acme/web now resolves to other/web; read other/web by its own name"
        );
        assert!(default_branch("acme/web", "acme/web").is_err());
        for bad in ["", "a b", "a@b", "a:b", "a?b"] {
            assert!(!branch_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_github_file_is_headed_by_what_it_read_and_a_symlink_is_refused() {
        assert_eq!(
            headed("acme/web", "main", "docs/a.md", "docs/a.md\nline 1\nline 2").unwrap(),
            "acme/web@main:docs/a.md\nline 1\nline 2"
        );
        let error = headed("acme/web", "main", "docs/link.md", "docs/target.md\nx").unwrap_err();
        assert!(
            error.to_string().contains("resolves to docs/target.md"),
            "{error}"
        );
    }

    #[test]
    fn a_github_file_read_of_another_shape_is_refused_before_any_call() {
        for (repo, path) in [("acme", "README.md"), ("acme/web", "a/../b")] {
            assert!(github_file(repo, path).is_err(), "{repo} {path}");
        }
    }
}
