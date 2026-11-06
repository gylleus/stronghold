//! Canonical GitHub checkouts under `~/repo`, found from disk alone.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub path: PathBuf,
    /// `owner/repo` of the `origin` remote.
    pub github: String,
}

/// `owner/repo` of a GitHub remote: `git@github.com:o/r`, or an `https://` or `ssh://` URL
/// whose host is `github.com`, with or without `.git`.
pub fn github_of(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let rest = match url.strip_prefix("git@github.com:") {
        Some(rest) => rest,
        None => {
            let (scheme, rest) = url.split_once("://")?;
            let (authority, path) = rest.split_once('/')?;
            let host = authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host);
            (matches!(scheme, "https" | "ssh") && host == "github.com").then_some(path)?
        }
    };
    crate::lorekeeper::lookup::github_repo(rest).then(|| rest.to_owned())
}

/// Checkouts of `owner`'s repositories one or two levels under `<home>/repo`, by path.
/// Worktrees, symlinks and repositories inside a checkout are left out.
pub fn local(home: &Path, owner: &str) -> Vec<Checkout> {
    let mut out = Vec::new();
    if owner.is_empty() {
        return out;
    }
    let mut dirs = vec![(home.join("repo"), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let path = entry.path();
            let git = path.join(".git");
            match std::fs::symlink_metadata(&git) {
                Ok(meta) if meta.is_dir() => {
                    if let Some(checkout) = checkout(path, &git, owner) {
                        out.push(checkout);
                    }
                }
                // A worktree's `.git` is a file.
                Ok(_) => {}
                Err(_) if depth == 0 => dirs.push((path, 1)),
                Err(_) => {}
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn checkout(path: PathBuf, git: &Path, owner: &str) -> Option<Checkout> {
    if path.to_string_lossy().chars().any(char::is_control) {
        return None;
    }
    let config = std::fs::read_to_string(git.join("config")).ok()?;
    let github = github_of(&origin_url(&config)?)?;
    let (repo_owner, _) = github.split_once('/')?;
    if !repo_owner.eq_ignore_ascii_case(owner) {
        return None;
    }
    Some(Checkout { path, github })
}

/// The `url` of `[remote "origin"]` in a git config file.
fn origin_url(config: &str) -> Option<String> {
    let mut in_origin = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            in_origin = line == "[remote \"origin\"]";
        } else if in_origin
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "url"
        {
            return Some(value.trim().to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(home: &Path, rel: &str, url: Option<&str>, worktree: bool) {
        let dir = home.join("repo").join(rel);
        std::fs::create_dir_all(&dir).unwrap();
        if worktree {
            std::fs::write(dir.join(".git"), "gitdir: /elsewhere\n").unwrap();
            return;
        }
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        let mut config = "[core]\n\tbare = false\n".to_owned();
        if let Some(url) = url {
            config.push_str(&format!("[remote \"origin\"]\n\turl = {url}\n"));
        }
        std::fs::write(dir.join(".git/config"), config).unwrap();
    }

    #[test]
    fn origin_urls_parse_in_scp_https_and_ssh_forms() {
        for url in [
            "git@github.com:acme/web.git",
            "https://github.com/acme/web",
            "https://github.com/acme/web.git/",
            "ssh://git@github.com/acme/web",
            "https://ci@github.com/acme/web.git",
        ] {
            assert_eq!(github_of(url).as_deref(), Some("acme/web"), "{url}");
        }
        for url in [
            "git@gitlab.com:acme/web.git",
            "https://github.com/acme",
            "/srv/web.git",
            "git@notgithub.com:acme/web.git",
            "https://notgithub.com/acme/web",
            "git@github.com-work:acme/web.git",
            "https://github.com/acme/web/extra",
            "https://example.com/://github.com/acme/web",
            "file://github.com/acme/web",
            "https://github.com/acme/..",
        ] {
            assert_eq!(github_of(url), None, "{url}");
        }
    }

    #[test]
    fn checkouts_skip_worktrees_symlinks_nested_repos_and_other_owners() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        repo(home, "acme/web", Some("git@github.com:acme/web.git"), false);
        repo(
            home,
            "acme/web/vendor/lib",
            Some("git@github.com:acme/lib.git"),
            false,
        );
        repo(home, "acme/wt-web-fix", None, true);
        repo(
            home,
            "acme/other",
            Some("git@github.com:someone/other.git"),
            false,
        );
        repo(
            home,
            "acme/mirror",
            Some("https://gitlab.com/acme/mirror.git"),
            false,
        );
        repo(home, "infra", Some("https://github.com/ACME/infra"), false);
        repo(
            home,
            "infra/vendor",
            Some("git@github.com:acme/vendor.git"),
            false,
        );
        repo(home, "acme/x/y", Some("git@github.com:acme/y.git"), false);
        repo(
            home,
            "acme/bad\nname",
            Some("git@github.com:acme/bad.git"),
            false,
        );
        repo(
            home,
            "acme/deep/three/levels",
            Some("git@github.com:acme/deep.git"),
            false,
        );
        std::os::unix::fs::symlink(home.join("repo/acme/web"), home.join("repo/acme/link"))
            .unwrap();
        let found = local(home, "acme");
        let names: Vec<_> = found.iter().map(|c| c.github.as_str()).collect();
        assert_eq!(names, ["acme/web", "ACME/infra"]);
        assert!(local(home, "").is_empty(), "no owner, no list");
    }
}
