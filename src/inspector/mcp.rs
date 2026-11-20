//! Inspector authority is checked here, independently of the model's tool permissions.

use super::{
    report::{Effect, append},
    session::{Saved, authenticate, lock},
    settings::Mode,
};
use crate::{
    mcp::{Control, tools::ToolOutput},
    review::mark::Origin,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

pub const PREFIX: &str = "Stronghold inspector:";
pub const NUDGE_INTERVAL_MS: i64 = 2 * 60 * 60_000;

use crate::inspector::Action;

pub fn definitions() -> Vec<Value> {
    let action = json!({"type":"object","oneOf":[
        {"type":"object","additionalProperties":false,"properties":{"kind":{"enum":["mark_pr_ready","release_review_hold","restore_review_hold"]},"pr_url":{"type":"string"}},"required":["kind","pr_url"]},
        {"type":"object","additionalProperties":false,"properties":{"kind":{"const":"ack_report"},"report_id":{"type":"string"}},"required":["kind","report_id"]},
        {"type":"object","additionalProperties":false,"properties":{"kind":{"const":"raise_question"},"question":{"type":"string","maxLength":500}},"required":["kind","question"]},
        {"type":"object","additionalProperties":false,"properties":{"kind":{"const":"clear_stale_ask"}},"required":["kind"]}
    ]});
    let mut definitions = vec![
        json!({"name":"inspector_fix","description":"Record an evidenced Stronghold-local correction for a candidate in this pass. The server enforces the pass mode. No GitHub writes.","inputSchema":{"type":"object","additionalProperties":false,"properties":{"agent":{"type":"string"},"action":action,"evidence":{"type":"string","minLength":1,"maxLength":600}},"required":["agent","action","evidence"]}}),
        json!({"name":"inspector_nudge","description":"Point out a reporting/readiness mismatch. Missing queue PRs with unclear ownership or unknown state allow asking the dossier dwarf to check state/ownership, register its or its workers' PRs with mark_pr_ready, or find the owning dwarf/run and request registration or report whose PR it is (including non-dwarf PRs). This is visibility follow-up, never a work assignment. Bundle all PR URLs and reporting mismatches into one nudge per dwarf per pass. Server adds Stronghold inspector: and enforces dry-run, prompt exclusion and the shared two-hour per-dwarf limit. Report each refused PR nudge as skipped with the reason.","inputSchema":{"type":"object","additionalProperties":false,"properties":{"agent":{"type":"string"},"text":{"type":"string","minLength":1,"maxLength":1200}},"required":["agent","text"]}}),
        json!({"name":"inspector_report","description":"Finish this pass with summary only, then finish_session approval trivial. To report progress before reading a dossier, include its agent id; send agent:null after that dwarf to clear progress without finishing the pass.","inputSchema":{"type":"object","additionalProperties":false,"properties":{"summary":{"type":"string","minLength":1,"maxLength":2000},"agent":{"anyOf":[{"type":"string"},{"type":"null"}]}},"required":["summary"]}}),
    ];
    for definition in &mut definitions {
        definition["annotations"] =
            json!({"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false});
    }
    definitions
}

fn target<'a>(saved: &'a Saved, agent: &str) -> Result<&'a super::candidates::Candidate> {
    saved
        .candidates
        .iter()
        .find(|c| c.id == agent || c.handle == agent)
        .context("Agent is not a candidate in this pass")
}
fn current(root: &Path, saved: &Saved, agent: &str) -> Result<()> {
    let candidate = target(saved, agent)?;
    crate::lorekeeper::write_json(
        &root.join("current.json"),
        &json!({"pass_id":saved.run_id,"agent":candidate.id,"at_ms":crate::control::server::now_ms()}),
    )
}

/// Ignore stale progress after a crash, terminal exit, new pass or final report.
pub fn current_target(root: &Path, saved: &Saved, live: bool) -> Option<crate::model::NodeId> {
    if !live || super::report::exists(root, &saved.run_id) {
        return None;
    }
    let value: Value =
        serde_json::from_slice(&std::fs::read(root.join("current.json")).ok()?).ok()?;
    if value["pass_id"] != saved.run_id {
        return None;
    }
    let agent = value["agent"].as_str()?;
    saved
        .candidates
        .iter()
        .find(|c| c.id == agent)
        .map(|c| crate::model::NodeId(c.id.clone()))
}

fn check_target(
    control: &mut dyn Control,
    saved: &Saved,
    agent: &str,
    nudge: bool,
) -> Result<Value> {
    let c = target(saved, agent)?;
    let result = control
        .call("agent", json!({"id":c.id,"lines":40}))
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    let a = &result["agent"];
    ensure!(
        a["id"] == c.id
            && a["terminal_handle"] == c.handle
            && a["live"] == true
            && a["parked"] != true
            && a["released"] != true
            && matches!(
                a["kind"].as_str(),
                Some("terminal" | "coordinator" | "attendant")
            )
            && a["task_id"].is_null(),
        "Target is no longer an eligible dwarf"
    );
    if nudge {
        ensure!(
            a["state"] != "needs_input" && a["needs_input"].is_null(),
            "Never nudge a dwarf waiting at a prompt"
        );
        let screen = &result["screen"];
        ensure!(screen["error"].is_null(), "Cannot verify target screen");
        let lines = screen["lines"]
            .as_array()
            .context("A fresh screen is required before nudging")?
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        ensure!(
            !lines
                .iter()
                .rev()
                .find(|l| !l.trim().is_empty())
                .is_some_and(|l| l.trim() != "❯" && crate::detect::looks_like_shell_prompt(l)),
            "Never nudge a dwarf at a bare shell"
        );
        ensure!(
            crate::detect::composer_state(&lines, None) != crate::detect::ComposerState::Text,
            "Never overwrite unsubmitted composer text"
        );
        ensure!(
            crate::detect::detect_prompt(&lines, None).is_none(),
            "Never nudge a dwarf at a prompt"
        );
    }
    Ok(result)
}

pub fn execute(
    control: &mut dyn Control,
    root: &Path,
    saved: &Saved,
    origin: &Origin,
    name: &str,
    args: &Value,
    now: i64,
) -> Result<Value> {
    let guard = lock(root, "tools.lock")?;
    guard.lock()?;
    let verified = authenticate(root, Some(&saved.run_id), origin.terminal_handle.as_deref())?;
    let saved = &verified;
    if name == "inspector_report" {
        let summary = args["summary"].as_str().context("Missing summary")?;
        ensure!(
            !summary.trim().is_empty() && summary.chars().count() <= 2000,
            "Summary must contain 1..2000 characters"
        );
        ensure!(
            args["agent"].is_null() || args["agent"].is_string(),
            "Progress agent must be a string"
        );
        if args.get("agent").is_some_and(Value::is_null) {
            crate::lorekeeper::write_json(
                &root.join("current.json"),
                &json!({"pass_id":saved.run_id,"agent":null}),
            )?;
            return Ok(json!({"inspecting":null}));
        }
        if let Some(agent) = args["agent"].as_str() {
            current(root, saved, agent)?;
            return Ok(json!({"inspecting":agent}));
        }
        return Ok(serde_json::to_value(super::report::persist(
            root, saved, summary,
        )?)?);
    }
    let agent = args["agent"].as_str().context("Missing agent")?;
    let c = target(saved, agent)?;
    current(root, saved, agent)?;
    if name == "inspector_fix" {
        let action: Action = serde_json::from_value(args["action"].clone())?;
        ensure!(
            serde_json::to_value(&action)? == args["action"],
            "Action contains unknown fields"
        );
        let evidence = args["evidence"].as_str().context("Missing evidence")?;
        ensure!(
            !evidence.trim().is_empty() && evidence.chars().count() <= 600,
            "Evidence must contain 1..600 characters"
        );
        check_target(control, saved, agent, false)?;
        let result=control.call("inspector_fix",json!({"agent":c.id,"action":action,"evidence":evidence,"pass_id":saved.run_id,"mode":saved.mode})).map_err(|e|anyhow::anyhow!(e.to_string()))?;
        let applied = saved.mode == Mode::Live
            && (result["applied"] == true || result["correction"]["applied"] == true);
        append(
            &root.join("effects.jsonl"),
            &Effect {
                at_ms: now,
                pass_id: saved.run_id.clone(),
                agent: c.id.clone(),
                kind: "fix".into(),
                applied,
                detail: evidence.into(),
            },
        )?;
        return Ok(result);
    }
    ensure!(name == "inspector_nudge", "Unknown Inspector tool");
    let text = args["text"].as_str().context("Missing nudge text")?.trim();
    ensure!(
        !text.is_empty() && text.chars().count() <= 1200,
        "Nudge must contain 1..1200 characters"
    );
    let text = if text.starts_with(PREFIX) {
        text.to_owned()
    } else {
        format!("{PREFIX} {text}")
    };
    check_target(control, saved, agent, true)?;
    let path = root.join("nudges.json");
    // All reporting nudges, including bundled orphan PRs, share this cooldown.
    // Ownership/state follow-up is permitted text, not an inspector_fix action.
    let mut nudges: BTreeMap<String, i64> = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        nudges
            .get(&c.handle)
            .is_none_or(|last| now.saturating_sub(*last) >= NUDGE_INTERVAL_MS),
        "This dwarf was nudged within the last two hours"
    );
    let applied = saved.mode == Mode::Live;
    if applied {
        // Reserve before sending: an uncertain transport result must never cause duplicate nudges.
        nudges.insert(c.handle.clone(), now);
        crate::lorekeeper::write_json(&path, &nudges)?;
        control
            .send_nudge(&c.handle, &text)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    }
    append(
        &root.join("effects.jsonl"),
        &Effect {
            at_ms: now,
            pass_id: saved.run_id.clone(),
            agent: c.id.clone(),
            kind: "nudge".into(),
            applied,
            detail: text.clone(),
        },
    )?;
    Ok(json!({"applied":applied,"text":text,"dry_run":!applied}))
}

pub fn call(
    control: &mut dyn Control,
    origin: &Origin,
    name: &str,
    args: &Value,
) -> Option<ToolOutput> {
    if !matches!(
        name,
        "inspector_fix" | "inspector_nudge" | "inspector_report"
    ) {
        return None;
    }
    let result = (|| -> Result<Value> {
        ensure!(
            !cfg!(test),
            "Use explicit directories to test Inspector persistence"
        );
        let root = crate::claude::hook::data_dir().join("inspector");
        let run = std::env::var(super::session::RUN_ENV).ok();
        let saved = authenticate(&root, run.as_deref(), origin.terminal_handle.as_deref())?;
        if name == "inspector_fix" && args["action"]["kind"] == "mark_pr_ready" {
            use crate::review::github::GhSource;
            let c = target(&saved, args["agent"].as_str().context("Missing agent")?)?;
            let url = args["action"]["pr_url"]
                .as_str()
                .context("Missing PR URL")?;
            let status = crate::review::github::GhCli::default()
                .view(url, crate::control::server::now_ms())
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
            super::prs::validate_fix(c, url, &status)?;
        }
        execute(
            control,
            &root,
            &saved,
            origin,
            name,
            args,
            crate::control::server::now_ms(),
        )
    })();
    Some(match result {
        Ok(value) => ToolOutput {
            text: value.to_string(),
            structured: Some(value),
            is_error: false,
        },
        Err(e) => ToolOutput {
            text: format!("{e:#}"),
            structured: None,
            is_error: true,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::CallError;
    struct Fake {
        agent: Value,
        calls: Vec<(String, Value)>,
        refuse_nudge: bool,
    }
    impl Control for Fake {
        fn send_nudge(&mut self, handle: &str, text: &str) -> std::result::Result<(), CallError> {
            if self.refuse_nudge {
                return Err(CallError::Transport("No live, empty composer".into()));
            }
            self.calls
                .push(("send".into(), json!({"handle":handle, "text":text})));
            Ok(())
        }
        fn call(&mut self, method: &str, params: Value) -> std::result::Result<Value, CallError> {
            self.calls.push((method.into(), params.clone()));
            Ok(match method {
                "agent" => self.agent.clone(),
                "inspector_fix" => json!({"applied":params["mode"]=="live"}),
                _ => json!({"ok":true}),
            })
        }
    }
    fn fixture(root: &Path, mode: Mode) -> (Saved, Origin, Fake) {
        let candidate=serde_json::from_value(json!({"id":"term:a","handle":"a","label":"Builder","state":"Idle","room":"Storage","branch":"topic","worktree":"/repo","reviews":[],"reports":[],"ask":null,"screen":[],"transcript":null})).unwrap();
        let saved = Saved {
            run_id: "pass1".into(),
            handle: Some("inspector".into()),
            mode,
            pass_dir: root.join("passes/pass1"),
            started_ms: 1,
            candidates: vec![candidate],
        };
        crate::lorekeeper::write_json(&root.join("session.json"), &saved).unwrap();
        let origin = Origin {
            terminal_handle: Some("inspector".into()),
            ..Default::default()
        };
        let fake = Fake {
            agent: json!({"agent":{"id":"term:a","terminal_handle":"a","kind":"terminal","state":"idle","live":true,"parked":false,"needs_input":null,"task_id":null},"screen":{"lines":["Done.","❯ "]}}),
            calls: vec![],
            refuse_nudge: false,
        };
        (saved, origin, fake)
    }
    #[test]
    fn stale_progress_cannot_survive_terminal_exit_a_new_pass_or_a_final_report() {
        let dir = tempfile::tempdir().unwrap();
        let (saved, _, _) = fixture(dir.path(), Mode::DryRun);
        current(dir.path(), &saved, "a").unwrap();
        assert_eq!(
            current_target(dir.path(), &saved, true),
            Some(crate::model::NodeId("term:a".into()))
        );
        assert_eq!(current_target(dir.path(), &saved, false), None);
        let mut next = saved.clone();
        next.run_id = "pass2".into();
        assert_eq!(current_target(dir.path(), &next, true), None);
        super::super::report::persist(dir.path(), &saved, "Finished").unwrap();
        // Even an interrupted old writer cannot resurrect a completed pass's visit.
        current(dir.path(), &saved, "a").unwrap();
        assert_eq!(current_target(dir.path(), &saved, true), None);
    }

    #[test]
    fn progress_names_the_real_candidate_clears_between_dwarves_and_on_finish() {
        let dir = tempfile::tempdir().unwrap();
        let (mut saved, origin, mut fake) = fixture(dir.path(), Mode::DryRun);
        let mut second = saved.candidates[0].clone();
        second.id = "term:b".into();
        second.handle = "b".into();
        saved.candidates.push(second);
        crate::lorekeeper::write_json(&dir.path().join("session.json"), &saved).unwrap();
        let read = || -> Value {
            serde_json::from_slice(&std::fs::read(dir.path().join("current.json")).unwrap())
                .unwrap()
        };
        for agent in [Some("a"), None, Some("b")] {
            execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_report",
                &json!({"summary":"Progress", "agent":agent}),
                1,
            )
            .unwrap();
            assert_eq!(read()["agent"], json!(agent.map(|a| format!("term:{a}"))));
            assert!(!super::super::report::exists(dir.path(), &saved.run_id));
        }
        assert!(
            execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_report",
                &json!({"summary":"Bad", "agent":"outside"}),
                2
            )
            .is_err()
        );
        assert_eq!(read()["agent"], "term:b");
        execute(
            &mut fake,
            dir.path(),
            &saved,
            &origin,
            "inspector_report",
            &json!({"summary":"Finished"}),
            3,
        )
        .unwrap();
        assert!(!dir.path().join("current.json").exists());
        assert!(super::super::report::exists(dir.path(), &saved.run_id));
    }

    #[test]
    fn auth_rejects_wrong_run_terminal_missing_registration_and_finished_pass() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (mut saved, _, _) = fixture(root, Mode::DryRun);
        assert!(authenticate(root, Some("pass1"), Some("inspector")).is_ok());
        assert!(
            super::super::session::authorize_finish(root, Some("pass1"), Some("inspector"))
                .is_err()
        );
        for (run, terminal) in [
            (None, Some("inspector")),
            (Some("wrong"), Some("inspector")),
            (Some("pass1"), None),
            (Some("pass1"), Some("outsider")),
        ] {
            assert!(authenticate(root, run, terminal).is_err());
        }
        saved.handle = None;
        crate::lorekeeper::write_json(&root.join("session.json"), &saved).unwrap();
        assert!(authenticate(root, Some("pass1"), Some("inspector")).is_err());
        saved.handle = Some("inspector".into());
        crate::lorekeeper::write_json(&root.join("session.json"), &saved).unwrap();
        crate::lorekeeper::write_json(&root.join("reports/pass1.json"), &json!({})).unwrap();
        assert!(authenticate(root, Some("pass1"), Some("inspector")).is_err());
    }
    #[test]
    fn action_enum_evidence_membership_and_current_worker_exclusion_are_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let (saved, origin, mut fake) = fixture(dir.path(), Mode::DryRun);
        let mut args = json!({"agent":"term:a","action":{"kind":"merge_pr","pr_url":"https://github.com/o/r/pull/1"},"evidence":"Quoted evidence"});
        assert!(
            execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_fix",
                &args,
                1
            )
            .is_err()
        );
        assert!(fake.calls.is_empty());
        args["action"] = json!({"kind":"clear_stale_ask","extra":true});
        assert!(
            execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_fix",
                &args,
                1
            )
            .is_err()
        );
        args["action"] = json!({"kind":"clear_stale_ask"});
        args["evidence"] = json!("x".repeat(601));
        assert!(
            execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_fix",
                &args,
                1
            )
            .is_err()
        );
        args["evidence"] = json!("User answered and agent resumed");
        args["agent"] = json!("outsider");
        assert!(
            execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_fix",
                &args,
                1
            )
            .is_err()
        );
        args["agent"] = json!("term:a");
        fake.agent["agent"]["kind"] = json!("worker");
        assert!(
            execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_fix",
                &args,
                1
            )
            .is_err()
        );
        assert!(!fake.calls.iter().any(|(m, _)| m == "inspector_fix"));
    }
    #[test]
    fn dry_run_forces_control_mode_records_proposals_and_never_sends() {
        let dir = tempfile::tempdir().unwrap();
        let (saved, origin, mut fake) = fixture(dir.path(), Mode::DryRun);
        let args = json!({"agent":"a","action":{"kind":"clear_stale_ask"},"evidence":"Turn resumed","mode":"live"});
        execute(
            &mut fake,
            dir.path(),
            &saved,
            &origin,
            "inspector_fix",
            &args,
            1,
        )
        .unwrap();
        let result = execute(
            &mut fake,
            dir.path(),
            &saved,
            &origin,
            "inspector_nudge",
            &json!({"agent":"a","text":"Finished but no report_to_karl recorded."}),
            2,
        )
        .unwrap();
        assert_eq!(result["applied"], false);
        assert!(
            fake.calls
                .iter()
                .any(|(m, p)| m == "inspector_fix" && p["mode"] == "dry_run")
        );
        assert!(!fake.calls.iter().any(|(m, _)| m == "send"));
        assert!(!dir.path().join("nudges.json").exists());
        let report =
            super::super::report::persist(dir.path(), &saved, "Would clear an ask and nudge.")
                .unwrap();
        assert_eq!(report.applied, 0);
        assert!(
            super::super::session::authorize_finish(dir.path(), Some("pass1"), Some("inspector"))
                .is_ok()
        );
        assert!(
            super::super::session::authorize_finish(dir.path(), Some("pass1"), Some("outsider"))
                .is_err()
        );
        assert!(
            super::super::report::Watch::new(dir.path().into())
                .poll()
                .unwrap()
                .is_empty()
        );
        assert!(
            super::super::candidates::select(
                saved.candidates.clone(),
                &super::super::candidates::load(&dir.path().join("fingerprints.json")).unwrap(),
                8
            )
            .is_empty()
        );
    }
    #[test]
    fn final_report_keeps_deterministic_findings_even_if_the_model_omits_them() {
        let dir = tempfile::tempdir().unwrap();
        let (saved, _, _) = fixture(dir.path(), Mode::DryRun);
        let finding = super::super::coordinators::Finding {
            run_id: "r".into(),
            objective: "Build".into(),
            coordinator: "gone".into(),
            terminal_state: "gone".into(),
            open_tasks: vec![("t".into(), "ready".into())],
            failed_tasks: vec![],
            waiting_messages: vec![],
        };
        crate::lorekeeper::write_json(&saved.pass_dir.join("coordinators.json"), &[finding])
            .unwrap();
        let report =
            super::super::report::persist(dir.path(), &saved, "No corrections needed.").unwrap();
        assert!(report.summary.contains("Dead coordinator: run r"));
        assert!(
            report.warnings.is_empty(),
            "the preflight already notified this finding"
        );
        assert!(
            super::super::report::Watch::new(dir.path().into())
                .poll()
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn guard_refusal_records_no_applied_effect_and_never_falls_back_to_send() {
        let dir = tempfile::tempdir().unwrap();
        let (saved, origin, mut fake) = fixture(dir.path(), Mode::Live);
        fake.refuse_nudge = true;
        assert!(
            execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_nudge",
                &json!({"agent":"a","text":"Missing report_to_karl"}),
                100
            )
            .is_err()
        );
        assert!(!fake.calls.iter().any(|(name, _)| name == "send"));
        assert!(!dir.path().join("effects.jsonl").exists());
    }
    #[test]
    fn orphan_pr_playbook_requires_nudges_bundling_and_per_pr_outcomes() {
        let playbook = include_str!("../../playbook/INSPECTOR-PLAYBOOK.md");
        for required in [
            "nudge the dwarf whose dossier mentions the PR",
            "check whether these are open and yours",
            "its own or its workers'",
            "find the owning dwarf or run",
            "not a dwarf PR",
            "Bundle all PR URLs",
            "fixed, nudged, or skipped with the reason",
        ] {
            assert!(playbook.contains(required), "Missing policy: {required}");
        }
        assert!(!playbook.contains("unknown, or ownership is unclear, do not"));
        let definition = definitions()
            .into_iter()
            .find(|d| d["name"] == "inspector_nudge")
            .unwrap();
        let description = definition["description"].as_str().unwrap();
        assert!(description.contains("ownership"));
        assert!(description.contains("Bundle"));
    }

    #[test]
    fn bundled_orphan_pr_nudge_accepts_reporting_requests_and_shares_cooldown() {
        let urls = [
            "https://github.com/example/foundation/pull/379",
            "https://github.com/example/realtime/pull/2142",
            "https://github.com/example/realtime/pull/2144",
        ];
        let text = format!(
            "Your dossier mentions {}, missing from the review queue. Ownership or state is unclear: check whether these are open and yours. If yours or your workers', register with mark_pr_ready; otherwise find the owning dwarf or run and ask it to register, or report whose PR it is (or that it is not a dwarf PR).",
            urls.join(", ")
        );
        for mode in [Mode::Live, Mode::DryRun] {
            let dir = tempfile::tempdir().unwrap();
            let (saved, origin, mut fake) = fixture(dir.path(), mode);
            let args = json!({"agent":"a", "text":text});
            fake.agent["agent"]["state"] = json!("needs_input");
            assert!(
                execute(
                    &mut fake,
                    dir.path(),
                    &saved,
                    &origin,
                    "inspector_nudge",
                    &args,
                    99
                )
                .is_err()
            );
            assert!(!fake.calls.iter().any(|(m, _)| m == "send"));
            assert!(!dir.path().join("effects.jsonl").exists());
            fake.agent["agent"]["state"] = json!("idle");
            let result = execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_nudge",
                &args,
                100,
            )
            .unwrap();
            assert_eq!(result["applied"], mode == Mode::Live);
            assert_eq!(result["text"], format!("{PREFIX} {text}"));
            assert_eq!(
                fake.calls.iter().filter(|(m, _)| m == "send").count(),
                usize::from(mode == Mode::Live)
            );
            assert!(!fake.calls.iter().any(|(m, _)| m == "inspector_fix"));
            let effects = std::fs::read_to_string(dir.path().join("effects.jsonl")).unwrap();
            assert_eq!(effects.lines().count(), 1);
            for url in urls {
                assert!(effects.contains(url));
            }
            if mode == Mode::Live {
                let error = execute(
                    &mut fake,
                    dir.path(),
                    &saved,
                    &origin,
                    "inspector_nudge",
                    &json!({"agent":"a", "text":"Missing report_to_karl"}),
                    101,
                )
                .unwrap_err();
                assert!(error.to_string().contains("two hours"));
            } else {
                assert!(!dir.path().join("nudges.json").exists());
            }
        }
    }

    #[test]
    fn nudge_prefix_rate_limit_prompt_guards_and_live_notification() {
        let dir = tempfile::tempdir().unwrap();
        let (saved, origin, mut fake) = fixture(dir.path(), Mode::Live);
        let args = json!({"agent":"a","text":"Finished but no report_to_karl recorded."});
        fake.agent["agent"]["state"] = json!("needs_input");
        assert!(
            execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_nudge",
                &args,
                100
            )
            .is_err()
        );
        fake.agent["agent"]["state"] = json!("idle");
        fake.agent["screen"]["lines"] = json!([
            "Do you want to proceed?",
            "1. Yes",
            "2. No",
            "Enter to select"
        ]);
        assert!(
            execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_nudge",
                &args,
                100
            )
            .is_err()
        );
        fake.agent["screen"]["lines"] = json!(["Session ended", "user@host repo %"]);
        assert!(
            execute(
                &mut fake,
                dir.path(),
                &saved,
                &origin,
                "inspector_nudge",
                &args,
                100
            )
            .is_err()
        );
        assert!(!fake.calls.iter().any(|(method, _)| method == "send"));
        fake.agent["screen"]["lines"] = json!(["Done.", "❯ "]);
        execute(
            &mut fake,
            dir.path(),
            &saved,
            &origin,
            "inspector_nudge",
            &args,
            100,
        )
        .unwrap();
        assert_eq!(
            fake.calls.iter().find(|(m, _)| m == "send").unwrap().1["text"],
            format!("{PREFIX} Finished but no report_to_karl recorded.")
        );
        for at in [99, 100, 100 + NUDGE_INTERVAL_MS - 1] {
            assert!(
                execute(
                    &mut fake,
                    dir.path(),
                    &saved,
                    &origin,
                    "inspector_nudge",
                    &args,
                    at
                )
                .is_err()
            );
        }
        execute(
            &mut fake,
            dir.path(),
            &saved,
            &origin,
            "inspector_nudge",
            &args,
            100 + NUDGE_INTERVAL_MS,
        )
        .unwrap();
        assert_eq!(fake.calls.iter().filter(|(m, _)| m == "send").count(), 2);
        let report =
            super::super::report::persist(dir.path(), &saved, "Sent two reporting reminders.")
                .unwrap();
        assert_eq!(report.applied, 2);
        assert_eq!(
            super::super::report::Watch::new(dir.path().into())
                .poll()
                .unwrap()
                .len(),
            1
        );
        assert!(
            super::super::report::Watch::new(dir.path().into())
                .poll()
                .unwrap()
                .is_empty()
        );
    }
}
