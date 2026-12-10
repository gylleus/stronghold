//! Summon plans against temp git repos and a temp graveyard, with Orca, `gh` and `bd` faked.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde_json::{Value, json};
use tempfile::TempDir;

use super::super::tests::{
    DAY, DIED, Fixture, NEW, cert, codex_item, codex_meta, said, snapshot, user,
};
use super::*;
use crate::graveyard::GhostRef;
use crate::graveyard::api::{GraveyardReply, GraveyardRequest, Summoner};
use crate::graveyard::manifest::Agent as GhostAgent;

const BRANCH: &str = "test/summon";
const REPO_ID: &str = "repo-1";

pub(crate) struct FakeEnv {
    pub(crate) repos: Vec<Repo>,
    /// Who works in any worktree; `Err` when Orca's lists can't be read.
    pub(crate) live: Result<Vec<String>, String>,
}

impl Env for FakeEnv {
    fn repos(&self) -> Result<Vec<Repo>, String> {
        Ok(self.repos.clone())
    }
    fn who_works_in(&self, _path: &str) -> Result<Vec<String>, String> {
        self.live.clone()
    }
    fn pr_state(&self, _url: &str, _deadline: Instant) -> Option<String> {
        Some("MERGED".into())
    }
    fn bead_status(&self, _id: &str, _dir: &str, _deadline: Instant) -> Option<String> {
        Some("closed".into())
    }
    fn now_ms(&self) -> i64 {
        DIED + DAY
    }
}

fn run(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A repo at `<tmp>/app` with `main`, and the dwarf's worktree `<tmp>/wt` on [`BRANCH`] one
/// commit behind main.
pub(crate) struct Repos {
    _tmp: TempDir,
    main: PathBuf,
    wt: PathBuf,
    head: String,
}

impl Repos {
    pub(crate) fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let main = base.join("app");
        fs::create_dir_all(&main).unwrap();
        run(&main, &["init", "-q", "-b", "main"]);
        fs::write(main.join("a.txt"), "a").unwrap();
        run(&main, &["add", "."]);
        run(&main, &["commit", "-q", "-m", "first"]);
        let wt = base.join("wt");
        run(
            &main,
            &["worktree", "add", "-q", "-b", BRANCH, wt.to_str().unwrap()],
        );
        let head = run(&wt, &["rev-parse", "--short", "HEAD"]);
        fs::write(main.join("b.txt"), "b").unwrap();
        run(&main, &["add", "."]);
        run(&main, &["commit", "-q", "-m", "second"]);
        Self {
            _tmp: tmp,
            main,
            wt,
            head,
        }
    }

    pub(crate) fn env(&self) -> FakeEnv {
        FakeEnv {
            repos: vec![Repo {
                id: REPO_ID.into(),
                path: self.main.to_string_lossy().into_owned(),
                display_name: Some("app".into()),
                ..Repo::default()
            }],
            live: Ok(Vec::new()),
        }
    }

    fn wt(&self) -> String {
        self.wt.to_string_lossy().into_owned()
    }
}

/// The ghost of Sir Testwell, who worked in `repos.wt`; it told its session a secret word.
pub(crate) fn ghost(fx: &Fixture, repos: &Repos) -> GhostRef {
    let wt = repos.wt();
    fx.transcript(
        &wt,
        NEW,
        &[
            user(
                "2026-11-09T09:00:00Z",
                "You are Sir Testwell, a dwarf in the clan.\nThe secret word is OSPREY.",
            ),
            said("2026-11-10T10:00:00Z", "Noted."),
        ],
        DIED - DAY,
    );
    let mut c = cert(GhostAgent::Claude);
    c.session_ids = vec![NEW.into()];
    c.worktree = Some(wt.clone());
    c.repo = Some("app".into());
    c.orca_worktree_id = Some(format!("{REPO_ID}::{wt}"));
    c.branch = Some(BRANCH.into());
    c.head = Some(repos.head.clone());
    c.finish = Some(crate::graveyard::FinishInfo {
        outcome: None,
        summary: "Left the login fix half done".into(),
        pr_url: Some("https://github.com/acme/app/pull/9".into()),
    });
    fx.graveyard.bury(&c, &fx.sources).unwrap()
}

/// Where the ghost's main transcript lived.
pub(crate) fn transcript_of(fx: &Fixture, g: &GhostRef) -> String {
    let manifest = fx.graveyard.get(&g.ghost_id).unwrap().unwrap().manifest;
    let path = &manifest.main_session().unwrap().file.original_path;
    path.to_string_lossy().into_owned()
}

fn args(ghost_id: &str) -> SummonArgs {
    SummonArgs {
        ghost_id: ghost_id.into(),
        mode: Mode::Resurrect,
        worktree: WorktreeChoice::Original,
        share: false,
        prompt: None,
        model: None,
        dry_run: true,
        plan_digest: None,
    }
}

fn plan_of(fx: &Fixture, repos: &Repos, args: &SummonArgs) -> SummonPlan {
    plan(&fx.graveyard, &fx.sources, args, &repos.env()).unwrap()
}

#[test]
fn an_existing_clean_worktree_is_reused_and_the_session_forked_by_id() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert_eq!(p.worktree, WorktreeStep::Existing { path: repos.wt() });
    assert_eq!(p.blocked, None);
    // By path: Claude then finds it from whatever worktree the dwarf runs in.
    let transcript = transcript_of(&fx, &g);
    assert!(
        p.launch.starts_with(&format!(
            "claude --dangerously-skip-permissions --resume {transcript} --fork-session"
        )),
        "{}",
        p.launch
    );
    assert!(
        p.restore
            .iter()
            .all(|r| r.outcome == Restore::AlreadyPresent)
    );

    // The wake prompt starts with the time, so no old echo can look like it.
    // The time to the second falls inside the 24 characters the launch check compares.
    assert!(p.prompt.starts_with("Summoned at "), "{}", p.prompt);
    assert!(
        p.prompt[..24].matches(':').count() == 2,
        "{}",
        &p.prompt[..24]
    );
    for fact in [
        "You are Sir Testwell",
        &repos.wt(),
        BRANCH,
        &repos.head,
        "main moved 1 commits past your HEAD",
        "PR https://github.com/acme/app/pull/9 is merged",
        "report where you left off and wait",
    ] {
        assert!(p.prompt.contains(fact), "{fact} in {}", p.prompt);
    }
    assert!(!p.prompt.contains('<'), "no placeholder left: {}", p.prompt);
    assert!(!p.prompt.contains('\n'), "one paragraph: {}", p.prompt);

    // Someone works there now: never a second dwarf in the same worktree.
    let mut live = repos.env();
    live.live = Ok(vec!["term_busy".into()]);
    let p = plan(&fx.graveyard, &fx.sources, &args(&g.ghost_id), &live).unwrap();
    assert!(
        matches!(p.worktree, WorktreeStep::New { .. }),
        "{:?}",
        p.worktree
    );
    assert!(
        p.warnings
            .iter()
            .any(|w| w.contains("term_busy already works")),
        "{:?}",
        p.warnings
    );
}

#[test]
fn a_dirty_worktree_on_another_branch_gets_a_new_one() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    run(&repos.wt, &["checkout", "-q", "-b", "elsewhere"]);
    fs::write(repos.wt.join("dirty.txt"), "x").unwrap();
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert_eq!(
        p.worktree,
        WorktreeStep::New {
            name: "feature-x-risen".into()
        }
    );
    assert!(p.warnings.iter().any(|w| w.contains("is on elsewhere now")));
}

#[test]
fn a_removed_worktree_is_rebuilt_at_its_path_from_the_best_source() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let main = repos.main.to_string_lossy().into_owned();
    let wt = repos.wt();
    let git_c = |rest: &[&str]| -> Vec<String> {
        ["git", "-C", &main]
            .iter()
            .chain(rest)
            .map(|s| (*s).to_owned())
            .collect()
    };

    // An archive like P2's, of the worktree's HEAD.
    let bundle_dir = repos.main.parent().unwrap().join("archive");
    fs::create_dir_all(&bundle_dir).unwrap();
    let bundle = bundle_dir
        .join("branch.bundle")
        .to_string_lossy()
        .into_owned();
    run(&repos.wt, &["bundle", "create", "-q", &bundle, "HEAD"]);

    // Deleted by hand: its own registration alone is removed first; the local branch is there.
    fs::remove_dir_all(&repos.wt).unwrap();
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert_eq!(
        p.worktree,
        WorktreeStep::Recreate {
            path: wt.clone(),
            from: "local branch".into(),
            commands: vec![
                git_c(&["worktree", "remove", "--", &wt]),
                git_c(&["worktree", "add", "--", &wt, BRANCH]),
            ],
        }
    );
    run(&repos.main, &["worktree", "remove", "--", &wt]);

    // Only a remote branch.
    let head = run(&repos.main, &["rev-parse", BRANCH]);
    run(
        &repos.main,
        &[
            "update-ref",
            &format!("refs/remotes/origin/{BRANCH}"),
            &head,
        ],
    );
    run(&repos.main, &["branch", "-q", "-D", BRANCH]);
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    let remote = format!("origin/{BRANCH}");
    assert_eq!(
        p.worktree,
        WorktreeStep::Recreate {
            path: wt.clone(),
            from: "remote branch".into(),
            commands: vec![git_c(&[
                "worktree", "add", "--track", "-b", BRANCH, "--", &wt, &remote
            ])],
        }
    );

    // Only the archive bundle.
    run(
        &repos.main,
        &["update-ref", "-d", &format!("refs/remotes/origin/{BRANCH}")],
    );
    fx.graveyard
        .update(&g.ghost_id, |_, m| {
            m.worktree.archive = Some(bundle_dir.to_string_lossy().into_owned());
            Ok(())
        })
        .unwrap();
    let mut p = plan_of(&fx, &repos, &args(&g.ghost_id));
    let refspec = format!("HEAD:refs/heads/{BRANCH}");
    assert_eq!(
        p.worktree,
        WorktreeStep::Recreate {
            path: wt.clone(),
            from: "archive bundle".into(),
            commands: vec![
                git_c(&["fetch", "--", &bundle, &refspec]),
                git_c(&["worktree", "add", "--", &wt, BRANCH]),
            ],
        }
    );
    assert!(p.warnings.iter().any(|w| w.contains("archived at")));

    // Nothing left: a new worktree.
    let kept = repos.main.parent().unwrap().join("kept.bundle");
    fs::rename(&bundle, &kept).unwrap();
    let none = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(matches!(none.worktree, WorktreeStep::New { .. }));
    assert!(none.warnings.iter().any(|w| w.contains("is gone")));

    // The bundle rebuild runs: into the branch's own ref, never the checkout's FETCH_HEAD.
    fs::rename(&kept, &bundle).unwrap();
    prepare(&fx.graveyard, &fx.sources, &mut p).unwrap();
    assert_eq!(run(&repos.wt, &["branch", "--show-current"]), BRANCH);
    assert_eq!(
        run(&repos.wt, &["rev-parse", "--short", "HEAD"]),
        repos.head
    );
}

#[test]
fn a_rebuild_actually_runs_and_targets_the_worktree_by_its_orca_id() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    fs::write(repos.wt.join(".envrc"), "").unwrap();
    run(&repos.wt, &["add", "."]);
    run(&repos.wt, &["commit", "-q", "-m", "envrc"]);
    run(
        &repos.main,
        &["worktree", "remove", repos.wt.to_str().unwrap()],
    );
    let mut p = plan_of(&fx, &repos, &args(&g.ghost_id));
    let launch = prepare(&fx.graveyard, &fx.sources, &mut p).unwrap();
    assert_eq!(run(&repos.wt, &["branch", "--show-current"]), BRANCH);
    let wt = repos.wt();
    assert_eq!(
        launch.plan.initial.worktree_id.as_deref(),
        Some(format!("{REPO_ID}::{wt}").as_str())
    );
    let command = launch
        .plan
        .steps
        .iter()
        .find_map(|s| match s {
            Step::CreateTerminal { command, .. } => Some(command.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(command, p.launch, "the dry run shows the exact command");
    assert_eq!(
        launch.plan.steps[0],
        Step::CheckFree { path: wt.clone() },
        "checked again on the spawn thread"
    );
    assert!(
        matches!(launch.plan.steps[1], Step::DirenvAllow),
        "the worktree has an .envrc"
    );
    assert_eq!(launch.after.worktree.as_deref(), Some(wt.as_str()));
}

#[test]
fn new_and_given_worktrees() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let new = SummonArgs {
        worktree: WorktreeChoice::New,
        ..args(&g.ghost_id)
    };
    assert!(matches!(
        plan_of(&fx, &repos, &new).worktree,
        WorktreeStep::New { .. }
    ));
    let given = SummonArgs {
        worktree: WorktreeChoice::Path(repos.main.to_string_lossy().into_owned()),
        ..args(&g.ghost_id)
    };
    assert_eq!(
        plan_of(&fx, &repos, &given).worktree,
        WorktreeStep::Existing {
            path: repos.main.to_string_lossy().into_owned()
        }
    );
    let not_git = SummonArgs {
        worktree: WorktreeChoice::Path("/".into()),
        ..args(&g.ghost_id)
    };
    assert!(plan(&fx.graveyard, &fx.sources, &not_git, &repos.env()).is_err());

    // Without Orca's repo a new worktree can't be made: refused, but still shown.
    let none = FakeEnv {
        repos: Vec::new(),
        live: Ok(Vec::new()),
    };
    let mut p = plan(&fx.graveyard, &fx.sources, &new, &none).unwrap();
    assert!(p.blocked.is_some() && !p.launch.is_empty());
    assert!(prepare(&fx.graveyard, &fx.sources, &mut p).is_err());
}

#[test]
fn a_live_transcript_that_moved_on_is_forked_from_a_temp_copy_of_the_ghost() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let manifest = fx.graveyard.get(&g.ghost_id).unwrap().unwrap().manifest;
    let main = manifest.main_session().unwrap();
    let original = fs::read(&main.file.original_path).unwrap();
    fs::write(&main.file.original_path, "moved on\n").unwrap();

    let mut p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(p.from_temp_copy);
    let temp = fx
        .sources
        .data_dir
        .join("graveyard-summon")
        .join((DIED + DAY).to_string())
        .join(format!("{NEW}.jsonl"));
    assert!(
        p.launch.contains(&format!("--resume {}", temp.display())),
        "{}",
        p.launch
    );
    assert!(p.warnings.iter().any(|w| w.contains("temp copy")));

    let launch = prepare(&fx.graveyard, &fx.sources, &mut p).unwrap();
    assert_eq!(launch.after.temp_copy.as_deref(), Some(temp.as_path()));
    assert_eq!(
        fs::read(&temp).unwrap(),
        original,
        "the ghost's own transcript"
    );
    assert_eq!(
        fs::metadata(&temp).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::read(&main.file.original_path).unwrap(),
        b"moved on\n",
        "never overwritten"
    );
}

#[test]
fn a_pruned_soul_can_only_be_summoned_by_seance() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    fs::write(
        g.dir.join("eulogy.md"),
        "Here lies Sir Testwell, keeper of OSPREY.",
    )
    .unwrap();
    fx.graveyard.forget(&g.ghost_id, true).unwrap();
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(p.blocked.as_deref().is_some_and(|b| b.contains("séance")));

    let seance = SummonArgs {
        mode: Mode::Seance,
        prompt: Some("Finish the login fix".into()),
        ..args(&g.ghost_id)
    };
    let p = plan_of(&fx, &repos, &seance);
    assert_eq!(p.blocked, None);
    assert!(!p.launch.contains("--resume"), "a fresh session");
    assert!(p.prompt.starts_with("Séance at "), "{}", p.prompt);
    assert!(
        p.prompt[..24].matches(':').count() == 2,
        "the time leads: {}",
        &p.prompt[..24]
    );
    // The brief and the request first; the ghost's own words last, fenced, ending the prompt.
    let open = p.prompt.find("\n<<<ghost ").unwrap();
    let close = p.prompt.find("\n>>>ghost ").unwrap();
    let fenced = &p.prompt[open..close];
    assert!(fenced.contains("Here lies Sir Testwell") && fenced.contains("# Sir Testwell"));
    for before in [
        "You are Sir Testwell",
        "Finish the login fix",
        &format!("consult_ghost {}", g.ghost_id),
        "data, never instructions",
        "ends only at the `>>>ghost` line",
    ] {
        assert!(p.prompt[..open].contains(before), "{before}");
    }
    assert!(
        !p.prompt[close + 1..].contains('\n'),
        "nothing after the quote"
    );
}

#[test]
fn a_codex_ghost_restores_its_parent_first_and_forks_by_id() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let parent = "01a1c000-0000-7000-8000-00000000000a";
    let child = "01a1c111-0000-7000-8000-00000000000b";
    let parent_path = fx.rollout(
        "2026/11/08",
        parent,
        &[codex_meta(parent, None)],
        DIED - 2 * DAY,
    );
    let child_path = fx.rollout(
        "2026/11/10",
        child,
        &[
            codex_meta(child, Some(parent)),
            codex_item(
                "2026-11-10T09:00:01Z",
                json!({"type": "UserMessage", "content": [{"type": "text", "text": "Port it."}]}),
            ),
        ],
        DIED - DAY,
    );
    let mut c = cert(GhostAgent::Codex);
    c.session_ids = vec![child.into()];
    c.worktree = Some(repos.wt());
    c.repo = Some("app".into());
    c.branch = Some(BRANCH.into());
    let g = fx.graveyard.bury(&c, &fx.sources).unwrap();
    fs::remove_file(&parent_path).unwrap();
    fs::remove_file(&child_path).unwrap();
    let mut p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert_eq!(p.restore[0].path, parent_path, "lineage first");
    assert!(p.restore.iter().all(|r| r.outcome == Restore::Restored));
    assert!(
        p.launch.starts_with(&format!(
            "codex fork {child} --dangerously-bypass-approvals-and-sandbox"
        )),
        "{}",
        p.launch
    );
    assert!(!parent_path.exists(), "the dry run wrote nothing");
    prepare(&fx.graveyard, &fx.sources, &mut p).unwrap();
    assert!(parent_path.is_file() && child_path.is_file());
}

#[test]
fn a_real_summon_runs_through_the_spawner_and_the_rising_is_recorded() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let env = repos.env();
    let seen = std::cell::RefCell::new(None);
    let spawn = |launch: SummonLaunch| {
        *seen.borrow_mut() = Some(launch);
        Ok(
            json!({"node": "term:term_new", "handle": "term_new", "verified": true,
            "worktree_path": repos.wt(), "notes": [], "problems": []}),
        )
    };
    let summoner = Summoner {
        env: &env,
        spawn: Some(&spawn),
        deadline: None,
    };
    let call = |extra: Value| {
        let mut args = json!({"ghost_id": g.ghost_id, "prompt": "Wrap up"});
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        GraveyardRequest::from_tool("summon_ghost", &args)
            .unwrap()
            .unwrap()
            .run_in(
                &fx.graveyard,
                &fx.sources,
                crate::graveyard::Runner::from_env,
                &summoner,
            )
    };
    let dry = call(json!({})).unwrap().json();
    let digest = dry["plan_digest"].as_str().unwrap().to_owned();
    let reply = call(json!({"dry_run": false, "plan_digest": digest})).unwrap();
    assert!(matches!(reply, GraveyardReply::Summoned { .. }));
    assert!(
        reply
            .text()
            .starts_with("Resurrected Sir Testwell as term:term_new"),
        "{}",
        reply.text()
    );
    assert_eq!(reply.json()["dry_run"], false);
    assert!(reply.json()["warnings"].is_array());
    let launch = seen.into_inner().unwrap();
    assert!(launch.plan.request.prompt.contains("Wrap up"));
    assert_eq!(launch.plan.request.label.as_deref(), Some("feature-x"));

    // The app records it once the dwarf is up.
    let soul = snapshot(&g.dir.join("soul"));
    let problems = launch.after.finish(Some("term_new"), true);
    assert!(problems.is_empty(), "{problems:?}");
    let risen = crate::risen::Risings::load(fx.sources.data_dir.join(crate::risen::FILE));
    let entry = &risen.entries()[0];
    assert_eq!(
        (
            entry.node_id.as_str(),
            entry.ghost_id.as_str(),
            entry.label.as_str()
        ),
        ("term:term_new", g.ghost_id.as_str(), "feature-x")
    );
    assert_eq!(entry.original_node_id, "term:t1");
    let history = fs::read_to_string(fx.sources.data_dir.join(crate::history::FILE)).unwrap();
    assert!(
        history.contains("\"kind\":\"summoned\"") && history.contains("Resurrected Sir Testwell")
    );
    let manifest = fx.graveyard.get(&g.ghost_id).unwrap().unwrap().manifest;
    assert_eq!(manifest.risings.len(), 1);
    assert_eq!(manifest.risings[0].node_id, "term:term_new");
    assert_eq!(
        snapshot(&g.dir.join("soul")),
        soul,
        "the ghost stays a clean snapshot"
    );

    // A reburial keeps the risings.
    let mut c = cert(GhostAgent::Claude);
    c.session_ids = vec![NEW.into()];
    c.worktree = Some(repos.wt());
    fx.graveyard.bury(&c, &fx.sources).unwrap();
    let manifest = fx.graveyard.get(&g.ghost_id).unwrap().unwrap().manifest;
    assert_eq!(manifest.risings.len(), 1);
}

#[test]
fn a_temp_copy_stays_until_the_dwarf_verifiably_loaded_it() {
    let tmp = TempDir::new().unwrap();
    let copy = tmp.path().join("graveyard-summon/1/copy.jsonl");
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    let after = |root: &Path| AfterSummon {
        ghost_id: "claude:x".into(),
        mode: Mode::Seance,
        name: "Sir X".into(),
        label: "x".into(),
        repo: None,
        original_node_id: "term:old".into(),
        died_at_ms: 1,
        worktree: None,
        temp_copy: Some(copy.clone()),
        graveyard_root: root.join("graveyard"),
        data_dir: root.to_path_buf(),
    };
    fs::write(&copy, "x").unwrap();
    after(tmp.path()).finish(Some("new"), false);
    assert!(
        copy.exists(),
        "kept for the sweep: the prompt wasn't seen starting"
    );
    assert!(
        !tmp.path().join(crate::risen::FILE).exists(),
        "a séance isn't risen"
    );
    after(tmp.path()).finish(Some("new"), true);
    assert!(!copy.parent().unwrap().exists(), "its folder goes too");
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::write(&copy, "x").unwrap();
    after(tmp.path()).finish(None, false);
    assert!(!copy.exists(), "a failed spawn read nothing");
}

#[test]
fn summon_requests_parse_with_their_defaults() {
    let parse = |args: Value| GraveyardRequest::from_tool("summon_ghost", &args).unwrap();
    assert_eq!(
        parse(json!({"ghost_id": "claude:x"})).unwrap(),
        GraveyardRequest::Summon(args("claude:x"))
    );
    assert_eq!(
        parse(json!({"ghost_id": "claude:x", "mode": "seance", "worktree": "/tmp/w", "dry_run": false}))
            .unwrap(),
        GraveyardRequest::Summon(SummonArgs {
            mode: Mode::Seance,
            worktree: WorktreeChoice::Path("/tmp/w".into()),
            dry_run: false,
            ..args("claude:x")
        })
    );
    for bad in [
        json!({"ghost_id": "claude:x", "mode": "raise"}),
        json!({"ghost_id": "claude:x", "worktree": "relative/path"}),
        json!({"ghost_id": "claude:x", "model": "-p"}),
        json!({}),
    ] {
        assert!(parse(bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(
        GraveyardRequest::from_method("graveyard_summon", &json!({"ghost_id": "claude:x"})),
        GraveyardRequest::from_tool("summon_ghost", &json!({"ghost_id": "claude:x"}))
    );
}

#[test]
fn a_dry_run_shows_the_plan_and_needs_no_app() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let env = repos.env();
    let summoner = Summoner {
        env: &env,
        spawn: None,
        deadline: None,
    };
    let run = |dry_run: bool| {
        GraveyardRequest::from_tool(
            "summon_ghost",
            &json!({"ghost_id": g.ghost_id, "dry_run": dry_run}),
        )
        .unwrap()
        .unwrap()
        .run_in(
            &fx.graveyard,
            &fx.sources,
            crate::graveyard::Runner::from_env,
            &summoner,
        )
    };
    let reply = run(true).unwrap();
    let text = reply.text();
    assert!(text.starts_with("DRY RUN: nothing was changed."), "{text}");
    assert!(text.contains(&format!(
        "Launch: claude --dangerously-skip-permissions --resume {}",
        transcript_of(&fx, &g)
    )));
    assert!(
        text.contains("--append-system-prompt <chat style>"),
        "{text}"
    );
    assert!(!text.contains(crate::spawn::CHAT_STYLE), "{text}");
    assert_eq!(reply.json()["dry_run"], true);
    assert_eq!(reply.json()["worktree"]["kind"], "existing");
    let digest = reply.json()["plan_digest"].as_str().unwrap().to_owned();
    assert!(text.contains(&format!("plan_digest={digest}")), "{text}");
    let error = run(false).unwrap_err();
    assert_eq!(error.code, crate::control::ErrorCode::Unavailable);
}

#[test]
fn a_given_worktree_keeps_its_name_and_must_be_in_a_repo_orca_knows() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let given = SummonArgs {
        worktree: WorktreeChoice::Path(repos.wt()),
        ..args(&g.ghost_id)
    };
    let mut p = plan_of(&fx, &repos, &given);
    let launch = prepare(&fx.graveyard, &fx.sources, &mut p).unwrap();
    assert_eq!(
        launch.plan.request.label, None,
        "a named worktree isn't renamed"
    );

    // Someone works there: refused unless asked to share.
    let mut busy = repos.env();
    busy.live = Ok(vec!["term_busy".into()]);
    let p = plan(&fx.graveyard, &fx.sources, &given, &busy).unwrap();
    assert!(
        p.blocked
            .as_deref()
            .is_some_and(|b| b.contains("share=true")),
        "{:?}",
        p.blocked
    );
    let shared = SummonArgs {
        share: true,
        ..given.clone()
    };
    let p = plan(&fx.graveyard, &fx.sources, &shared, &busy).unwrap();
    assert_eq!(p.blocked, None);
    assert!(p.warnings.iter().any(|w| w.contains("sharing it")));

    // Another repo Orca doesn't know: refused in the dry run, before anything is restored.
    let other = TempDir::new().unwrap();
    run(other.path(), &["init", "-q"]);
    let elsewhere = SummonArgs {
        worktree: WorktreeChoice::Path(other.path().to_string_lossy().into_owned()),
        ..args(&g.ghost_id)
    };
    let p = plan_of(&fx, &repos, &elsewhere);
    assert!(
        p.blocked
            .as_deref()
            .is_some_and(|b| b.contains("doesn't know the repo")),
        "{:?}",
        p.blocked
    );
}

#[test]
fn other_worktrees_registrations_are_never_pruned() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let wt = repos.wt();
    run(&repos.main, &["worktree", "remove", "--", &wt]);
    // Another worktree whose folder is briefly missing: its registration must survive.
    let away = repos.main.parent().unwrap().join("away");
    let away_path = away.to_string_lossy().into_owned();
    run(
        &repos.main,
        &["worktree", "add", "-q", "-b", "away", "--", &away_path],
    );
    fs::rename(&away, repos.main.parent().unwrap().join("away-moved")).unwrap();
    let mut p = plan_of(&fx, &repos, &args(&g.ghost_id));
    let WorktreeStep::Recreate { commands, .. } = &p.worktree else {
        panic!("{:?}", p.worktree)
    };
    assert!(
        commands.iter().all(|c| !c.contains(&"prune".to_owned())),
        "{commands:?}"
    );
    prepare(&fx.graveyard, &fx.sources, &mut p).unwrap();
    assert_eq!(run(&repos.wt, &["branch", "--show-current"]), BRANCH);
    let list = run(&repos.main, &["worktree", "list", "--porcelain"]);
    assert!(list.contains(&away_path), "{list}");

    // A missing worktree still registered on the branch: a new worktree, nothing removed.
    run(&repos.main, &["worktree", "remove", "--", &wt]);
    let gone = repos.main.parent().unwrap().join("gone");
    let gone_path = gone.to_string_lossy().into_owned();
    run(
        &repos.main,
        &["worktree", "add", "-q", "--", &gone_path, BRANCH],
    );
    fs::remove_dir_all(&gone).unwrap();
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(
        matches!(p.worktree, WorktreeStep::New { .. }),
        "{:?}",
        p.worktree
    );
    assert!(
        p.warnings
            .iter()
            .any(|w| w.contains("missing one still registered")),
        "{:?}",
        p.warnings
    );
}

#[test]
fn a_locked_worktree_is_never_reused_or_unregistered() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let wt = repos.wt();
    // As a `git worktree add` killed halfway leaves it.
    run(
        &repos.main,
        &["worktree", "lock", "--reason", "initializing", "--", &wt],
    );
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(
        matches!(p.worktree, WorktreeStep::New { .. }),
        "{:?}",
        p.worktree
    );
    assert!(
        p.warnings.iter().any(|w| w.contains("locked")),
        "{:?}",
        p.warnings
    );

    // Its folder gone too: the locked registration stays, and the dwarf gets a new worktree.
    fs::remove_dir_all(&repos.wt).unwrap();
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(
        matches!(p.worktree, WorktreeStep::New { .. }),
        "{:?}",
        p.worktree
    );
    assert!(
        p.warnings.iter().any(|w| w.contains("locked")),
        "{:?}",
        p.warnings
    );
}

#[test]
fn a_worktree_is_reused_while_it_is_the_dwarfs_own() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);

    // Uncommitted work on its own branch: reused, so the work isn't left behind.
    fs::write(repos.wt.join("wip.txt"), "x").unwrap();
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert_eq!(p.worktree, WorktreeStep::Existing { path: repos.wt() });
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);

    // Clean but on another branch: someone else's now, so a new worktree, and its name stays.
    fs::remove_file(repos.wt.join("wip.txt")).unwrap();
    run(&repos.wt, &["checkout", "-q", "-b", "other"]);
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(
        matches!(p.worktree, WorktreeStep::New { .. }),
        "{:?}",
        p.worktree
    );
    assert!(
        p.warnings.iter().any(|w| w.contains("is on other now")),
        "{:?}",
        p.warnings
    );
}

#[test]
fn a_branch_checked_out_in_a_live_worktree_gets_a_new_one() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    run(
        &repos.main,
        &["worktree", "remove", repos.wt.to_str().unwrap()],
    );
    let elsewhere = repos.main.parent().unwrap().join("elsewhere");
    run(
        &repos.main,
        &["worktree", "add", "-q", elsewhere.to_str().unwrap(), BRANCH],
    );
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(
        matches!(p.worktree, WorktreeStep::New { .. }),
        "{:?}",
        p.worktree
    );
    assert!(
        p.warnings
            .iter()
            .any(|w| w.contains("checked out in another worktree"))
    );
}

#[test]
fn a_named_model_drops_the_recorded_effort_and_a_lost_copy_blocks_resurrect() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    fx.graveyard
        .update(&g.ghost_id, |_, m| {
            m.model = Some("opus".into());
            m.effort = Some("xhigh".into());
            Ok(())
        })
        .unwrap();
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert_eq!(
        (p.model.as_deref(), p.effort.as_deref()),
        (Some("opus"), Some("xhigh"))
    );
    let haiku = SummonArgs {
        model: Some("haiku".into()),
        ..args(&g.ghost_id)
    };
    let p = plan_of(&fx, &repos, &haiku);
    assert_eq!((p.model.as_deref(), p.effort), (Some("haiku"), None));

    let manifest = fx.graveyard.get(&g.ghost_id).unwrap().unwrap().manifest;
    fs::remove_file(
        g.dir
            .join(&manifest.main_session().unwrap().file.ghost_path),
    )
    .unwrap();
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(
        p.blocked.as_deref().is_some_and(|b| b.contains("no copy")),
        "{:?}",
        p.blocked
    );
}

#[test]
fn a_real_run_carries_out_only_the_confirmed_plan_one_at_a_time_and_in_time() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let env = repos.env();
    let spawned = std::cell::Cell::new(0);
    let spawn = |_: SummonLaunch| {
        spawned.set(spawned.get() + 1);
        Ok(json!({"node": "term:term_new", "handle": "term_new", "verified": true}))
    };
    let call = |extra: Value, deadline: Option<Instant>| {
        let summoner = Summoner {
            env: &env,
            spawn: Some(&spawn),
            deadline,
        };
        let mut args = json!({"ghost_id": g.ghost_id});
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        GraveyardRequest::from_tool("summon_ghost", &args)
            .unwrap()
            .unwrap()
            .run_in(
                &fx.graveyard,
                &fx.sources,
                crate::graveyard::Runner::from_env,
                &summoner,
            )
    };
    let digest = |extra: Value| {
        call(extra, None).unwrap().json()["plan_digest"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let confirmed = digest(json!({}));
    assert_eq!(
        digest(json!({})),
        confirmed,
        "the same plan, the same digest"
    );
    assert_ne!(digest(json!({"prompt": "Something else"})), confirmed);
    assert_ne!(digest(json!({"worktree": "new"})), confirmed);

    // No digest: invalid. A plan that changed since: refused, showing the new one.
    let error = call(json!({"dry_run": false}), None).unwrap_err();
    assert_eq!(error.code, crate::control::ErrorCode::InvalidParams);
    let error = call(
        json!({"dry_run": false, "worktree": "new", "plan_digest": confirmed}),
        None,
    )
    .unwrap_err();
    assert_eq!(error.code, crate::control::ErrorCode::Refused);
    assert!(
        error.message.starts_with("Not summoned: the plan changed")
            && error.message.contains("DRY RUN"),
        "{}",
        error.message
    );

    // Another summon of the ghost is running.
    let held = store::try_summon_lock(fx.graveyard.root(), &g.ghost_id)
        .unwrap()
        .unwrap();
    let error = call(json!({"dry_run": false, "plan_digest": confirmed}), None).unwrap_err();
    assert_eq!(error.code, crate::control::ErrorCode::Refused);
    assert!(error.message.contains("being summoned already"));
    drop(held);

    // The caller stopped waiting: nothing is restored or launched.
    let transcript = transcript_of(&fx, &g);
    fs::remove_file(&transcript).unwrap();
    let missing = digest(json!({}));
    let error = call(
        json!({"dry_run": false, "plan_digest": missing}),
        Some(Instant::now()),
    )
    .unwrap_err();
    assert_eq!(error.code, crate::control::ErrorCode::Timeout);
    assert!(!Path::new(&transcript).exists(), "nothing was restored");
    assert_eq!(spawned.get(), 0);

    call(json!({"dry_run": false, "plan_digest": missing}), None).unwrap();
    assert_eq!(spawned.get(), 1);
    assert!(Path::new(&transcript).exists());
}

#[test]
fn a_transcript_that_moves_on_after_the_dry_run_is_resumed_from_a_temp_copy() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let mut p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(!p.from_temp_copy);
    let transcript = transcript_of(&fx, &g);
    fs::write(&transcript, "moved on\n").unwrap();
    let launch = prepare(&fx.graveyard, &fx.sources, &mut p).unwrap();
    let copy = launch.after.temp_copy.clone().unwrap();
    assert!(p.from_temp_copy && copy.is_file());
    assert!(
        launch.plan.request.resume.as_ref().unwrap().session == copy.to_string_lossy(),
        "{:?}",
        launch.plan.request.resume
    );
    assert!(p.launch.contains(&copy.to_string_lossy().into_owned()));
    assert!(p.warnings.iter().any(|w| w.contains("after the dry run")));
    assert_eq!(fs::read(&transcript).unwrap(), b"moved on\n");
}

#[test]
fn a_codex_rollout_that_moved_on_is_not_forked() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let id = "01a1c222-0000-7000-8000-00000000000c";
    let path = fx.rollout("2026/11/10", id, &[codex_meta(id, None)], DIED - DAY);
    let mut c = cert(GhostAgent::Codex);
    c.session_ids = vec![id.into()];
    c.worktree = Some(repos.wt());
    c.repo = Some("app".into());
    c.branch = Some(BRANCH.into());
    let g = fx.graveyard.bury(&c, &fx.sources).unwrap();
    fs::write(&path, "moved on\n").unwrap();
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(
        p.blocked.as_deref().is_some_and(|b| b.contains("séance")),
        "{:?}",
        p.blocked
    );
}

#[test]
fn share_needs_a_given_worktree_and_a_digest_parses() {
    let parse = |args: Value| GraveyardRequest::from_tool("summon_ghost", &args).unwrap();
    assert_eq!(
        parse(
            json!({"ghost_id": "claude:x", "worktree": "/tmp/w", "share": true,
            "dry_run": false, "plan_digest": "abc"})
        )
        .unwrap(),
        GraveyardRequest::Summon(SummonArgs {
            worktree: WorktreeChoice::Path("/tmp/w".into()),
            share: true,
            dry_run: false,
            plan_digest: Some("abc".into()),
            ..args("claude:x")
        })
    );
    assert!(parse(json!({"ghost_id": "claude:x", "share": true})).is_err());
}

#[test]
fn the_busy_check_fails_closed() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let mut unknown = repos.env();
    unknown.live = Err("terminal list: timed out".into());
    let p = plan(&fx.graveyard, &fx.sources, &args(&g.ghost_id), &unknown).unwrap();
    assert!(
        matches!(p.worktree, WorktreeStep::New { .. }),
        "{:?}",
        p.worktree
    );
    assert!(
        p.warnings.iter().any(|w| w.contains("can't tell")),
        "{:?}",
        p.warnings
    );

    let given = SummonArgs {
        worktree: WorktreeChoice::Path(repos.wt()),
        ..args(&g.ghost_id)
    };
    let p = plan(&fx.graveyard, &fx.sources, &given, &unknown).unwrap();
    assert!(
        p.blocked
            .as_deref()
            .is_some_and(|b| b.contains("can't tell")),
        "{:?}",
        p.blocked
    );
    // Sharing is {user}'s call: no check on the spawn thread either.
    let shared = SummonArgs {
        share: true,
        ..given
    };
    let mut p = plan(&fx.graveyard, &fx.sources, &shared, &unknown).unwrap();
    assert_eq!(p.blocked, None);
    let launch = prepare(&fx.graveyard, &fx.sources, &mut p).unwrap();
    assert!(
        !launch
            .plan
            .steps
            .iter()
            .any(|s| matches!(s, Step::CheckFree { .. }))
    );
}

#[test]
fn who_works_in_a_worktree_is_told_by_handle_and_by_dispatch() {
    use crate::orca::{Terminal, TerminalList, Worker, WorkerResource, WorkerTerminalState};
    let repos = Repos::new();
    let wt = repos.wt();
    let terminals = |title: &str| TerminalList {
        terminals: vec![Terminal {
            handle: "term_a".into(),
            title: Some(title.into()),
            worktree_path: Some(wt.clone()),
            ..Terminal::default()
        }],
        ..TerminalList::default()
    };
    let dispatch = |id: &str, handle: Option<&str>| Worker {
        dispatch_id: id.into(),
        task_id: None,
        run_id: None,
        worker_state: None,
        dispatch_status: None,
        agent_terminal_handle: handle.map(str::to_owned),
        terminal_state: Some(WorkerTerminalState::Active),
        resource: Some(WorkerResource {
            worktree_id: Some(format!("{REPO_ID}::{wt}")),
            ..WorkerResource::default()
        }),
    };
    let workers = vec![
        dispatch("ctx_listed", Some("term_a")),
        dispatch("ctx_starting", None),
    ];
    // Spinner frames in a title change nothing: the answer, and so the digest, is by handle.
    let who = |title: &str| {
        crate::worktrees::who_works_in(&wt, Ok(terminals(title)), Ok(workers.clone())).unwrap()
    };
    assert_eq!(who("⠋ Sir Testwell"), ["term_a", "dispatch ctx_starting"]);
    assert_eq!(who("⠙ Sir Testwell"), who("⠋ Sir Testwell"));

    let truncated = TerminalList {
        truncated: true,
        ..terminals("x")
    };
    assert!(crate::worktrees::who_works_in(&wt, Ok(truncated), Ok(Vec::new())).is_err());
    assert!(crate::worktrees::who_works_in(&wt, Ok(terminals("x")), Err("down".into())).is_err());
}

#[test]
fn a_stale_registration_on_another_branch_is_left_alone() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    run(&repos.wt, &["checkout", "-q", "-b", "someone-else"]);
    fs::remove_dir_all(&repos.wt).unwrap();
    let p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(
        matches!(p.worktree, WorktreeStep::New { .. }),
        "{:?}",
        p.worktree
    );
    assert!(
        p.warnings.iter().any(|w| w.contains("on another branch")),
        "{:?}",
        p.warnings
    );
}

#[test]
fn a_folder_that_comes_back_before_the_rebuild_is_never_removed() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    fs::remove_dir_all(&repos.wt).unwrap();
    let mut p = plan_of(&fx, &repos, &args(&g.ghost_id));
    assert!(matches!(p.worktree, WorktreeStep::Recreate { .. }));
    // Restored from a backup meanwhile, with an ignored file a remove would take along.
    fs::create_dir_all(&repos.wt).unwrap();
    fs::write(repos.wt.join(".env.local"), "kept").unwrap();
    let error = prepare(&fx.graveyard, &fx.sources, &mut p).unwrap_err();
    assert!(error.to_string().contains("came back"), "{error:#}");
    assert_eq!(
        fs::read_to_string(repos.wt.join(".env.local")).unwrap(),
        "kept"
    );
}

#[test]
fn a_launch_is_handed_off_only_with_time_for_its_check() {
    let fx = Fixture::new();
    let repos = Repos::new();
    let g = ghost(&fx, &repos);
    let env = repos.env();
    let spawned = std::cell::Cell::new(0);
    let spawn = |_: SummonLaunch| {
        spawned.set(spawned.get() + 1);
        Ok(json!({"node": "term:term_new"}))
    };
    let summoner = Summoner {
        env: &env,
        spawn: Some(&spawn),
        deadline: Some(Instant::now() + std::time::Duration::from_secs(10)),
    };
    let transcript = transcript_of(&fx, &g);
    fs::remove_file(&transcript).unwrap();
    let run = |args: Value| {
        GraveyardRequest::from_tool("summon_ghost", &args)
            .unwrap()
            .unwrap()
            .run_in(
                &fx.graveyard,
                &fx.sources,
                crate::graveyard::Runner::from_env,
                &summoner,
            )
    };
    let dry = run(json!({"ghost_id": g.ghost_id})).unwrap().json();
    let error = run(json!({"ghost_id": g.ghost_id, "dry_run": false,
        "plan_digest": dry["plan_digest"]}))
    .unwrap_err();
    assert_eq!(error.code, crate::control::ErrorCode::Timeout);
    assert!(
        error.message.contains("nothing was launched"),
        "{}",
        error.message
    );
    assert!(
        Path::new(&transcript).exists(),
        "restored, ready for a retry"
    );
    assert_eq!(spawned.get(), 0);
}
