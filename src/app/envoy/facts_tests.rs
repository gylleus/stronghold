use super::*;
use crate::envoy::auto_reply::{Context, Request as AutoReply, Source, SourceKind};
use crate::envoy::facts::{Fact, Kind};
use std::os::unix::fs::PermissionsExt;

const USER: &str = "U000USER001";

struct Rig {
    dir: tempfile::TempDir,
    core: AppEnvoy,
    event: InboundEvent,
    _worker: (
        crossbeam_channel::Receiver<Work>,
        crossbeam_channel::Sender<Update>,
    ),
}

fn event(conversation: &str, text: &str, age_s: i64) -> InboundEvent {
    InboundEvent {
        channel_kind: "slack".into(),
        conversation: conversation.into(),
        ts: format!("{}.000100", now_ms() / 1000 - age_s),
        thread_ts: None,
        user: "U000COWORK1".into(),
        user_name: "Avery".into(),
        text: text.into(),
        kind: EventKind::Mention,
        permalink: Some("https://example.slack.com/archives/C0ALERTS1/p1".into()),
    }
}

/// An enabled Envoy whose helpers are a script that sleeps until killed.
fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().join("data"));
    core.handle = Some("envoy".into());
    core.settings.user_id = USER.into();
    core.settings.github_owner = "acme".into();
    let script = dir.path().join("claude");
    std::fs::write(&script, "#!/bin/sh\ncat >/dev/null\nsleep 30\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(dir.path().join("home")).unwrap();
    core.facts.paths.claude = Some(script);
    core.facts.paths.home = dir.path().join("home");
    let (worker, commands, updates) = Worker::test_pair();
    core.worker = Some(worker);
    let event = event(
        "C0ALERTS1",
        &format!("<@{USER}> what does this alert mean?"),
        60,
    );
    core.inbox.insert(event.clone());
    Rig {
        dir,
        core,
        event,
        _worker: (commands, updates),
    }
}

impl Rig {
    fn log(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.path().join("data").join(triage::FILE))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
    fn triage(&mut self, verdict: &str) -> Result<Value, String> {
        let id = self.event.id();
        self.core.triage(
            &json!({"verdicts": [{"event": id, "verdict": verdict, "reason": "asks what an alert means"}]}),
            &[],
        )
    }
    fn find_facts(&mut self) -> Result<Value, String> {
        let id = self.event.id();
        self.core.find_facts(
            &json!({"event": id, "question": "What does the alert mean?", "why_not_local": "needs logs"}),
            &[],
            Quota::default(),
        )
    }
    fn job(&self) -> Job {
        self.core.facts.store.jobs().last().cloned().expect("a job")
    }
    fn deliver(&mut self) -> Option<String> {
        let (action, job) = self.core.next_fact_result(now_ms())?;
        let Action::Send { input, .. } = &action else {
            panic!("fact results are typed");
        };
        let line = format!("{input:?}");
        self.core.facts.forwarding = Some((7, job));
        self.core.fact_done(
            &ActionResult {
                id: 7,
                action,
                outcome: Ok(()),
                note: None,
                prompt_outcome: None,
            },
            now_ms(),
        );
        Some(line)
    }
}

#[test]
fn verdicts_are_logged_with_the_apps_own_addressee_and_relevance() {
    let mut rig = rig();
    let owned = event("C0WNED001", "what does this alert mean?", 30);
    let elsewhere = event("C0THER001", "what does this alert mean?", 20);
    rig.core.settings.owned_channels = vec!["C0WNED001".into()];
    rig.core.inbox.insert(owned.clone());
    rig.core.inbox.insert(elsewhere.clone());
    let verdicts: Vec<Value> = [&rig.event, &owned, &elsewhere]
        .iter()
        .map(|e| json!({"event": e.id(), "verdict": "note", "reason": "context"}))
        .collect();
    assert_eq!(
        rig.core
            .triage(&json!({"verdicts": verdicts}), &[])
            .unwrap()["logged"],
        3
    );
    let log = rig.log();
    assert_eq!(log[0]["relevance"], "addressed");
    assert_eq!(log[0]["app_addressee"]["value"], "karl");
    assert_eq!(log[0]["kind"], "mention");
    assert_eq!(log[1]["relevance"], "owned_area");
    assert_eq!(log[2]["relevance"], "none");
    assert_eq!(log[2]["verdict"], "note");
    let unknown = rig.core.triage(
        &json!({"verdicts": [{"event": rig.event.id(), "verdict": "ignore", "reason": "x"}, {"event": "C1:9.9", "verdict": "ignore", "reason": "x"}]}),
        &[],
    );
    assert!(unknown.unwrap_err().contains("C1:9.9"));
    assert_eq!(rig.log().len(), 3, "an unknown id logs nothing");
}

#[test]
fn typed_events_without_a_verdict_are_logged_untriaged() {
    let mut rig = rig();
    let quiet = event("C0ALERTS1", "lol", 10);
    rig.core.inbox.insert(quiet.clone());
    let typed_at = now_ms() - 31_000;
    rig.core.facts.typing = vec![(rig.event.id(), typed_at), (quiet.id(), typed_at)];
    rig.core.typed();
    rig.triage("ignore").unwrap();
    rig.core.flush_untriaged(now_ms(), false, &[]);
    let log = rig.log();
    let untriaged: Vec<_> = log.iter().filter(|r| r["verdict"] == "untriaged").collect();
    assert_eq!(untriaged.len(), 1);
    assert_eq!(untriaged[0]["event"], quiet.id());
    let fresh = event("C0ALERTS1", "hmm", 5);
    rig.core.inbox.insert(fresh.clone());
    rig.core.facts.typing = vec![(fresh.id(), now_ms())];
    rig.core.typed();
    rig.core.flush_untriaged(now_ms(), false, &[]);
    assert_eq!(rig.log().len(), log.len(), "still inside the grace period");
    rig.core.flush_untriaged(now_ms(), true, &[]);
    assert_eq!(
        rig.log().len(),
        log.len() + 1,
        "the next typed line ends the turn"
    );
}

#[test]
fn every_refusal_is_logged_and_starts_nothing() {
    let mut rig = rig();
    let error = rig.find_facts().unwrap_err();
    assert!(error.contains("no find_facts verdict"));
    let log = rig.log();
    assert_eq!(log.last().unwrap()["verdict"], "find_facts_refused");
    assert_eq!(log.last().unwrap()["reason"], error);
    rig.triage("find_facts").unwrap();
    rig.core.settings.fact_finders = false;
    assert_eq!(rig.find_facts().unwrap_err(), "fact-finders are off");
    assert!(rig.core.facts.store.jobs().is_empty());
    assert_eq!(rig.log().last().unwrap()["verdict"], "find_facts_refused");
}

#[test]
fn turning_fact_finders_off_kills_running_helpers_and_tells_the_envoy() {
    let mut rig = rig();
    rig.triage("find_facts").unwrap();
    let reply = rig.find_facts().unwrap();
    assert_eq!(reply["status"], "running");
    assert_eq!(rig.core.facts.running(), 1);
    let mut off = rig.core.settings.clone();
    off.fact_finders = false;
    rig.core.configure(off).unwrap();
    assert_eq!(rig.core.facts.running(), 0);
    let job = rig.job();
    assert_eq!(job.status, Status::Failed);
    assert_eq!(
        job.error,
        Some(format!("stopped by {}", crate::user::name()))
    );
    let line = rig.deliver().expect("typed to the running Envoy");
    assert!(line.contains("Envoy fact-finder result:") && line.contains("stopped by"));
    assert!(rig.deliver().is_none(), "typed once");
    std::thread::sleep(std::time::Duration::from_millis(100));
    rig.core.poll_facts();
    assert_eq!(
        rig.job().error,
        Some(format!("stopped by {}", crate::user::name())),
        "the killed run's late result loses"
    );
}

#[test]
fn turn_off_auto_send_also_turns_fact_finders_off() {
    let dir = tempfile::tempdir().unwrap();
    let mut pane = crate::ui::settings::SettingsPane::load(Some(dir.path().join("settings.json")));
    let settings = pane.turn_off_auto_reply();
    assert!(!settings.fact_finders && !settings.auto_reply_facts);
}

#[test]
fn stopping_the_envoy_kills_helpers_without_typing_their_results() {
    let mut rig = rig();
    rig.triage("find_facts").unwrap();
    rig.find_facts().unwrap();
    rig.core.stop();
    assert_eq!(rig.core.facts.running(), 0);
    assert!(rig.job().delivered);
    rig.core.handle = Some("envoy".into());
    assert!(rig.deliver().is_none());
}

#[test]
fn a_restart_fails_running_jobs_and_types_that_once() {
    let mut rig = rig();
    rig.triage("find_facts").unwrap();
    rig.find_facts().unwrap();
    let id = rig.job().id;
    rig.core.facts.kill_all();
    let mut core = AppEnvoy::load(rig.dir.path().join("data"));
    core.handle = Some("envoy".into());
    rig.core = core;
    let job = rig.job();
    assert_eq!(
        (job.id.as_str(), job.status, job.error.as_deref()),
        (id.as_str(), Status::Failed, Some("app restarted"))
    );
    let line = rig.deliver().unwrap();
    assert!(line.contains(&id) && line.contains("app restarted"));
    assert!(rig.deliver().is_none());
    let fact_finders = rig.core.fact_finders_for(&rig.event);
    assert_eq!(fact_finders[0]["job"], id.as_str());
    assert_eq!(fact_finders[0]["status"], "failed");
}

fn done_job(rig: &mut Rig, n: usize, finished: i64, facts: Vec<Fact>) -> String {
    let id = format!("ff-1-{n}");
    let mut job = crate::envoy::facts::test_job(&id);
    job.event = rig.event.id();
    job.conversation = rig.event.conversation.clone();
    job.thread_root = crate::envoy::auto_reply::thread_root(&rig.event);
    job.facts = facts;
    rig.core.facts.store.insert(job).unwrap();
    rig.core
        .facts
        .store
        .finish(&id, finished, |j| j.status = Status::Done)
        .unwrap();
    id
}

fn fact(id: &str, kind: Kind, verified: bool) -> Fact {
    Fact {
        id: id.into(),
        claim: "c".into(),
        kind,
        reference: "acme/web#42".into(),
        quote: "q".into(),
        verified,
    }
}

fn gate(rig: &Rig, sources: Vec<Source>) -> Result<(), String> {
    let mut draft = Draft::reply(
        ReplyTo {
            conversation: rig.event.conversation.clone(),
            ts: rig.event.ts.clone(),
        },
        Some(rig.event.ts.clone()),
        "The alert fires when fallbacks pass a threshold.".into(),
        "verified".into(),
        now_ms(),
    );
    draft.content_kind = crate::envoy::content::ContentKind::Factual;
    draft.auto_reply = Some(AutoReply {
        sources: sources.clone(),
        ..Default::default()
    });
    let mut settings = rig.core.settings.clone();
    settings.auto_reply_facts = true;
    // Today's source rules; the ruling makes sources optional.
    settings.ruling = false;
    let findings = rig.core.findings_for(&rig.event, now_ms());
    crate::envoy::auto_reply::check(
        &rig.event,
        &draft,
        &sources,
        &Context {
            settings: &settings,
            user_id: USER,
            user_name: "Sam",
            addressed: true,
            first: true,
            now_ms: now_ms(),
            findings: &findings,
            thread: &[],
        },
    )
}

/// `text` as an automatic reply to the rig's event, through `check_auto_reply`.
fn auto_gate(rig: &mut Rig, attempt: u64, text: &str, sources: Vec<Source>) -> Result<(), String> {
    rig.core.settings.auto_reply_facts = true;
    rig.core.settings.ruling = false;
    let mut draft = Draft::reply(
        ReplyTo {
            conversation: rig.event.conversation.clone(),
            ts: rig.event.ts.clone(),
        },
        rig.event.thread_ts.clone(),
        text.into(),
        "verified".into(),
        now_ms(),
    );
    draft.content_kind = crate::envoy::content::ContentKind::Factual;
    draft.auto_reply = Some(AutoReply {
        sources,
        attempt,
        ..Default::default()
    });
    rig.core.check_auto_reply(&rig.event, &draft)
}

fn quoted(id: &str, kind: Kind, reference: &str, quote: &str) -> Fact {
    Fact {
        reference: reference.into(),
        quote: quote.into(),
        ..fact(id, kind, true)
    }
}

fn source(kind: SourceKind, reference: &str) -> Source {
    Source {
        kind,
        reference: reference.into(),
    }
}

#[test]
fn the_auto_reply_gate_counts_only_verified_findings_from_this_thread() {
    let mut rig = rig();
    let job = done_job(
        &mut rig,
        1,
        now_ms(),
        vec![
            fact("f1", Kind::Pr, true),
            fact("f2", Kind::Slack, true),
            fact("f3", Kind::Pr, false),
        ],
    );
    let finding = |f: &str| source(SourceKind::Finding, &format!("{job}#{f}"));
    assert_eq!(gate(&rig, vec![finding("f1")]), Ok(()));
    assert_eq!(
        gate(&rig, vec![source(SourceKind::Pr, "acme/web#42")]),
        Err("pr sources count only through a verified finding".into())
    );
    assert_eq!(
        gate(&rig, vec![finding("f2")]),
        Err("sources need independent evidence beyond Ledger and Slack".into())
    );
    for unverified in [finding("f3"), source(SourceKind::Finding, "ff-9-9#f1")] {
        assert!(
            gate(&rig, vec![unverified])
                .unwrap_err()
                .contains("is not a verified fact from this thread")
        );
    }
    let evidence = rig.core.evidence(&[finding("f1")]);
    assert_eq!(evidence[0].job, job);
    assert!(evidence[0].transcript.ends_with("transcript.jsonl"));
}

#[test]
fn an_auto_reply_citing_findings_states_only_numbers_they_the_question_or_the_root_hold() {
    let mut rig = rig();
    let reply = |text: &str, age_s: i64, root: &InboundEvent| InboundEvent {
        thread_ts: Some(root.ts.clone()),
        kind: EventKind::ThreadReply,
        ..event("C0ALERTS1", text, age_s)
    };
    let root = InboundEvent {
        user: "U000ALERTS1".into(),
        ..event(
            "C0ALERTS1",
            "CheckoutErrorRateHigh firing for acme: 87.4% of checkouts failing",
            120,
        )
    };
    let ask = reply(&format!("<@{USER}> what does this alert mean?"), 60, &root);
    let aside = reply("the threshold is 0.3 I think", 90, &root);
    for e in [&root, &aside, &ask] {
        rig.core.inbox.insert(e.clone());
    }
    rig.event = ask;
    let job = done_job(
        &mut rig,
        1,
        now_ms(),
        vec![
            quoted(
                "f1",
                Kind::Pr,
                "acme/web#41",
                r#""mergedAt":"2026-01-15T09:14:07Z""#,
            ),
            quoted(
                "f2",
                Kind::Pr,
                "acme/web#43",
                r#""mergedAt":"2026-01-15T10:31:42Z""#,
            ),
            quoted(
                "f3",
                Kind::Code,
                "acme/infra@main:rules/checkout.yaml",
                "expr: rate(errors[5m]) / rate(requests[5m]) > 0.3\n  for: 20m",
            ),
        ],
    );
    let (attempt, _) = rig
        .core
        .auto_replies
        .as_mut()
        .unwrap()
        .attempt(&rig.event.id(), now_ms())
        .unwrap();
    let cite = |ids: &[&str]| -> Vec<Source> {
        ids.iter()
            .map(|f| source(SourceKind::Finding, &format!("{job}#{f}")))
            .collect()
    };
    let merges = "web#41 merged at 09:14 UTC on 2026-01-15 and its revert web#43 at 10:31:42.";
    let rule = format!(
        "`CheckoutErrorRateHigh` fires when more than 0.3 of checkouts fail over 5m for 20m. {merges}"
    );
    assert_eq!(
        auto_gate(&mut rig, attempt, &rule, cite(&["f1", "f2"])),
        Err(
            "number or id 0.3 is in no cited verified finding, the question or its thread's root"
                .into()
        ),
        "f3 is not cited, and another reply in the thread does not count"
    );
    assert_eq!(
        auto_gate(&mut rig, attempt, &rule, cite(&["f1", "f2", "f3"])),
        Ok(())
    );
    assert_eq!(
        auto_gate(
            &mut rig,
            attempt,
            &format!("<@U000COWORK1> The alert reports 87.4% of checkouts failing. {merges}"),
            cite(&["f1", "f2"])
        ),
        Ok(()),
        "the root's numbers and the asker's id"
    );
    assert_eq!(
        auto_gate(
            &mut rig,
            attempt,
            "Checkout errors stayed above 0.35 for 20m.",
            cite(&["f1", "f3"])
        ),
        Err(
            "number or id 0.35 is in no cited verified finding, the question or its thread's root"
                .into()
        )
    );
    assert_eq!(
        auto_gate(
            &mut rig,
            attempt,
            &rule,
            vec![source(SourceKind::Code, "rules/checkout.yaml")]
        ),
        Ok(()),
        "a draft citing no finding skips the number check"
    );
}

#[test]
fn findings_from_another_thread_an_unfinished_or_a_stale_job_do_not_count() {
    let mut rig = rig();
    let stale = done_job(
        &mut rig,
        1,
        now_ms() - crate::envoy::auto_reply::DAY - 1,
        vec![fact("f1", Kind::Pr, true)],
    );
    let mut running = crate::envoy::facts::test_job("ff-1-2");
    running.conversation = rig.event.conversation.clone();
    running.thread_root = crate::envoy::auto_reply::thread_root(&rig.event);
    running.facts = vec![fact("f1", Kind::Pr, true)];
    rig.core.facts.store.insert(running).unwrap();
    let mut other = crate::envoy::facts::test_job("ff-1-3");
    other.status = Status::Done;
    other.finished_ms = Some(now_ms());
    other.facts = vec![fact("f1", Kind::Pr, true)];
    rig.core.facts.store.insert(other).unwrap();
    for job in [stale.as_str(), "ff-1-2", "ff-1-3"] {
        let sources = vec![source(SourceKind::Finding, &format!("{job}#f1"))];
        assert!(gate(&rig, sources).is_err(), "{job}");
    }
}

#[test]
fn relabelled_remote_sources_do_not_pass_as_local_reads() {
    let rig = rig();
    for reference in [
        "https://github.com/acme/web/pull/42",
        "github.com/acme/web/pull/42",
        "acme/web#42",
        "ACME-123",
        "acme-123",
        "ACME-123 (Done)",
        "linear.app/acme/issue/ACME-12/x",
        "https://example.com/doc",
    ] {
        for kind in [SourceKind::Doc, SourceKind::Code] {
            assert!(
                gate(&rig, vec![source(kind.clone(), reference)]).is_err(),
                "{reference}"
            );
        }
    }
    assert_eq!(
        gate(&rig, vec![source(SourceKind::Code, "web/src/cache.rs:42")]),
        Ok(())
    );
}

/// The Envoy session and core the way the app's settings save chains them.
fn save(rig: &mut Rig, session: &mut crate::envoy::session::Session, settings: &EnvoySettings) {
    session.apply_policies(settings).unwrap();
    let _ = rig.core.configure(session.settings().clone());
}

#[test]
fn a_settings_save_and_the_panel_switch_reach_running_helpers() {
    let mut rig = rig();
    let path = rig.dir.path().join("envoy-session.json");
    let mut session = crate::envoy::session::Session::load(path, &rig.core.settings.clone());
    rig.triage("find_facts").unwrap();
    rig.find_facts().unwrap();
    let mut off = rig.core.settings.clone();
    off.fact_finders = false;
    save(&mut rig, &mut session, &off);
    assert_eq!(
        rig.core.facts.running(),
        0,
        "the saved setting reached the core"
    );
    assert!(!rig.job().delivered);
    let dir = tempfile::tempdir().unwrap();
    let mut pane = crate::ui::settings::SettingsPane::load(Some(dir.path().join("settings.json")));
    let mut on = rig.core.settings.clone();
    on.fact_finders = true;
    save(&mut rig, &mut session, &on);
    rig.core.facts.find_facts_at.clear();
    rig.triage("find_facts").unwrap();
    rig.find_facts().unwrap();
    assert_eq!(rig.core.facts.running(), 1);
    let mut panel = pane.turn_off_auto_reply();
    panel.user_id = USER.into();
    save(&mut rig, &mut session, &panel);
    assert_eq!(
        rig.core.facts.running(),
        0,
        "Turn off auto-send stops them too"
    );
}

#[test]
fn a_failed_settings_save_still_stops_helpers() {
    let mut rig = rig();
    rig.triage("find_facts").unwrap();
    rig.find_facts().unwrap();
    rig.core.block_dispatch(true);
    assert_eq!(rig.core.facts.running(), 0);
    assert!(rig.job().delivered, "a stopped Envoy is never typed to");
}

#[test]
fn unknown_ids_in_a_refusal_are_not_logged_as_dwarf_requests() {
    let mut rig = rig();
    let _ = rig.core.find_facts(
        &json!({"event": "C0ALERTS1:9.000009", "question": "q", "why_not_local": "w"}),
        &[],
        Quota::default(),
    );
    let record = rig.log().pop().unwrap();
    assert_eq!(
        (record["kind"].as_str(), record["verdict"].as_str()),
        (Some("unknown"), Some("find_facts_refused"))
    );
}
