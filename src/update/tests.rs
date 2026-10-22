use super::*;

fn build(commit: &str, repo: &Path, built_at: u64) -> Build {
    Build {
        commit: commit.into(),
        repo: repo.into(),
        built_at,
    }
}
fn write_bundle(bundle: &Path, build: &Build) {
    std::fs::create_dir_all(bundle.join("Contents/Resources")).unwrap();
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
    std::fs::write(bundle.join("Contents/MacOS/stronghold"), "fake binary").unwrap();
    std::fs::write(
        bundle.join("Contents/Resources/build.json"),
        serde_json::to_vec(build).unwrap(),
    )
    .unwrap();
}
fn commit(repo: &Path, message: &str) -> String {
    git(
        repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "commit",
            "--allow-empty",
            "-m",
            message,
        ],
    )
    .unwrap();
    git(repo, &["rev-parse", "HEAD"]).unwrap()
}
#[test]
fn build_order_ignores_same_commit_and_older_installs() {
    let running = build("aaaa", Path::new("/fake"), 20);
    assert!(!newer(&running, &build("aaaa", &running.repo, 30)));
    assert!(!newer(&running, &build("bbbb", &running.repo, 10)));
    assert!(!newer(&running, &build("", &running.repo, 30)));
    assert!(newer(&running, &build("bbbb", &running.repo, 30)));
}
#[test]
fn probe_discovers_main_from_build_worktree_and_only_lists_uninstalled_merges() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo with spaces");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]).unwrap();
    let first = commit(&repo, "initial");
    let worktree = dir.path().join("build worktree");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "feature",
            worktree.to_str().unwrap(),
        ],
    )
    .unwrap();
    commit(&worktree, "new feature");
    git(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "merge",
            "--no-ff",
            "feature",
            "-m",
            "Merge useful feature",
        ],
    )
    .unwrap();
    let merged = git(&repo, &["rev-parse", "HEAD"]).unwrap();
    let running = build(&first, &worktree, 10);
    let bundle = dir.path().join("Fake.app");
    write_bundle(&bundle, &running);
    let snapshot = probe(&running, &bundle);
    assert_eq!(
        snapshot.main_checkout.as_deref(),
        Some(repo.canonicalize().unwrap().as_path())
    );
    assert_eq!(snapshot.merges, ["Merge useful feature"]);
    assert_eq!(snapshot.label().as_deref(), Some("1 merge not installed"));
    assert!(!snapshot.restart_ready);
    assert!(snapshot.installed_mtime.is_some());
    write_bundle(&bundle, &build(&merged, &repo, 20));
    let snapshot = probe(&running, &bundle);
    assert!(snapshot.restart_ready);
    assert!(snapshot.merges.is_empty());
    assert_eq!(snapshot.commits_behind, 0);
    assert_eq!(snapshot.label().as_deref(), Some("Update ready · Restart"));
    write_bundle(&bundle, &build(&first, &repo, 100));
    assert!(
        !probe(&build(&merged, &repo, 20), &bundle).restart_ready,
        "a later rebuild of older code is not an update"
    );
    write_bundle(&bundle, &build(&merged, &repo, 20));
    commit(&repo, "Direct main fix");
    let snapshot = probe(&build(&merged, &repo, 20), &bundle);
    assert_eq!(snapshot.label().as_deref(), Some("1 commit not installed"));
    let report = crate::health::HealthReport {
        window_commit: first.clone(),
        ..Default::default()
    }
    .with_update(&probe(&running, &bundle));
    assert_eq!(report.level, crate::health::Level::Warn);
    assert!(report.checks[0].detail.contains(&first));
    assert!(report.checks[0].detail.contains(&merged));
}
#[test]
fn missing_repo_does_not_hide_a_ready_installed_build() {
    let dir = tempfile::tempdir().unwrap();
    let running = build("aaa", &dir.path().join("removed worktree"), 10);
    let bundle = dir.path().join("Fake.app");
    write_bundle(&bundle, &build("bbb", &running.repo, 20));
    let snapshot = probe(&running, &bundle);
    assert!(snapshot.restart_ready);
    assert!(snapshot.error.is_some());
    std::fs::remove_file(bundle.join("Contents/MacOS/stronghold")).unwrap();
    assert!(!probe(&running, &bundle).restart_ready);
}
#[test]
fn stub_installer_streams_logs_and_surfaces_failure_without_restarting() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("stub install.sh");
    std::fs::write(
        &script,
        "printf 'building stub\\n'; sleep 0.3; printf 'built stub\\n' >&2\n",
    )
    .unwrap();
    let mut logs = Vec::new();
    run_install(dir.path(), &script, |log| logs.push(log)).unwrap();
    assert!(logs.last().unwrap().contains("building stub\nbuilt stub"));
    std::fs::write(&script, "printf 'compile failed\\n' >&2; exit 7\n").unwrap();
    let error = run_install(dir.path(), &script, |log| logs.push(log)).unwrap_err();
    assert!(logs.last().unwrap().contains("compile failed"));
    assert!(error.contains('7'));
    assert!(RESTART.get().is_none());
}
#[test]
fn restart_uses_exact_bundle_as_an_argument_and_does_not_launch_in_test() {
    let command = restart_command(Path::new("/fake path/Stronghold.app"));
    assert_eq!(command.get_program(), "/usr/bin/open");
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        ["-n", "/fake path/Stronghold.app"]
    );
}
#[test]
fn log_tail_is_bounded_and_does_not_move_the_writers_offset() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("log");
    let mut writer = std::fs::File::create(&path).unwrap();
    writer.write_all(&vec![b'a'; 20_000]).unwrap();
    let mut reader = std::fs::File::open(&path).unwrap();
    assert_eq!(tail(&mut reader).len(), 8192);
    writer.write_all(b"last").unwrap();
    assert_eq!(writer.metadata().unwrap().len(), 20_004);
    assert!(tail(&mut reader).ends_with("last"));
}

#[test]
fn install_validates_main_and_the_stub_build_before_reporting_success() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    git(repo, &["init", "-b", "main"]).unwrap();
    std::fs::create_dir(repo.join("scripts")).unwrap();
    std::fs::write(repo.join("scripts/install.sh"), r#"mkdir -p "$PWD/Fake.app/Contents/Resources"
printf '{"commit":"%s","repo":"stub","built_at":42}' "$(git rev-parse HEAD)" > "$PWD/Fake.app/Contents/Resources/build.json"
echo 'stub installed'
"#).unwrap();
    git(repo, &["add", "scripts/install.sh"]).unwrap();
    commit(repo, "stub installer");
    let bundle = repo.join("Fake.app");
    let mut output = String::new();
    install(repo, &bundle, |s| output = s).unwrap();
    assert!(output.contains("stub installed"));
    std::fs::write(repo.join("scripts/install.sh"), "echo invalid\n").unwrap();
    assert!(
        install(repo, &bundle, |_| {})
            .unwrap_err()
            .contains("uncommitted")
    );
    git(repo, &["add", "scripts/install.sh"]).unwrap();
    commit(repo, "installer that does not update metadata");
    assert!(
        install(repo, &bundle, |_| {})
            .unwrap_err()
            .contains("does not match")
    );
    git(repo, &["checkout", "-b", "feature"]).unwrap();
    assert!(
        install(repo, &bundle, |_| {})
            .unwrap_err()
            .contains("main checkout")
    );
}
