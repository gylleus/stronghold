//! Scratch-only regression for the branch-preserving path used by wrap-up cleanup.
use super::{Outcome, remove_unlisted};
use crate::orca::spawn::Repo;
use std::{fs, path::Path, process::Command};
fn git(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn wrap_up_removal_keeps_loose_and_packed_branches_and_refuses_dirty_work() {
    for packed in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("repo");
        let wt = root.path().join("work");
        fs::create_dir(&dir).unwrap();
        for args in [
            vec!["init", "-b", "main"],
            vec![
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "initial",
            ],
            vec!["worktree", "add", "-b", "topic", wt.to_str().unwrap()],
        ] {
            assert!(git(&dir, &args).status.success());
        }
        if packed {
            assert!(git(&dir, &["pack-refs", "--all"]).status.success());
        }
        let repo = Repo {
            path: dir.to_string_lossy().into_owned(),
            ..Default::default()
        };
        fs::write(wt.join("unfinished"), "keep").unwrap();
        assert!(matches!(
            remove_unlisted(&repo, wt.to_str().unwrap()),
            Outcome::Failed { .. }
        ));
        assert!(wt.join("unfinished").exists());
        fs::remove_file(wt.join("unfinished")).unwrap();
        let before = git(&dir, &["reflog", "show", "topic"]).stdout;
        let result = remove_unlisted(&repo, wt.to_str().unwrap());
        assert!(!wt.exists());
        assert!(
            git(&dir, &["show-ref", "--verify", "refs/heads/topic"])
                .status
                .success()
        );
        assert_eq!(result, Outcome::Removed);
        assert_eq!(git(&dir, &["reflog", "show", "topic"]).stdout, before);
    }
}
