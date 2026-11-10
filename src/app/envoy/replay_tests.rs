use super::*;
use crate::envoy::facts::Status as JobStatus;
use std::path::Path;
use std::time::Duration;

const USER: &str = "U0KARL0001";
const CHANNEL: &str = "C0ALERTS001";
const QUESTION_TS: &str = "1790000000.000200";
const STREAM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/envoy-facts/bot-alert-run.jsonl"
);

struct Rig {
    dir: tempfile::TempDir,
    driver: Driver,
    question: InboundEvent,
}

enum Helper {
    Recorded,
    /// Prints the recorded stream after a pause, so a test can act while it runs.
    Delayed,
    /// Never finishes on its own.
    Sleeps,
}

fn rig(helper: Helper) -> Rig {
    rig_with(helper, |_| vec![])
}

/// `extra` builds more new events from the question.
fn rig_with(helper: Helper, extra: impl FnOnce(&InboundEvent) -> Vec<InboundEvent>) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let mut replies: Value = serde_json::from_slice(include_bytes!(
        "../../../tests/fixtures/envoy/bot-alert-thread.json"
    ))
    .unwrap();
    let (_, ts) = rebase(&mut replies, QUESTION_TS, 120).unwrap();
    let (retained, question) = thread_events(&replies, CHANNEL, &ts).unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(dir.path().join("home")).unwrap();
    let claude = match helper {
        Helper::Recorded => recorded_claude(&bin, Path::new(STREAM)).unwrap(),
        Helper::Delayed | Helper::Sleeps => {
            use std::os::unix::fs::PermissionsExt;
            let script = bin.join("claude");
            let body = match helper {
                Helper::Delayed => {
                    format!("#!/bin/sh\ncat >/dev/null\nsleep 0.5\ncat '{STREAM}'\n")
                }
                _ => "#!/bin/sh\ncat >/dev/null\nsleep 30\n".into(),
            };
            std::fs::write(&script, body).unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            script
        }
    };
    let settings = EnvoySettings {
        dry_run: true,
        auto_reply_facts: true,
        // The factual-answer path end to end; the ruling's own tests cover it on.
        ruling: false,
        fact_finders: true,
        user_id: USER.into(),
        github_owner: "acme".into(),
        ..Default::default()
    };
    let slack = FixtureSlack {
        replies,
        team: "T0HOME0001".into(),
        user_id: USER.into(),
        asker_name: "Avery".into(),
    };
    let paths = FactPaths {
        claude,
        stronghold: PathBuf::from("/usr/bin/false"),
        home: dir.path().join("home"),
    };
    let new = [vec![question.clone()], extra(&question)].concat();
    let driver = Driver::new(
        dir.path().join("data"),
        slack,
        settings,
        paths,
        &retained,
        &new,
    )
    .unwrap();
    Rig {
        dir,
        driver,
        question,
    }
}

impl Rig {
    fn id(&self) -> String {
        self.question.id()
    }

    fn start_helper(&mut self) {
        let id = self.id();
        self.driver
            .triage(&json!({"verdicts": [{"event": id, "verdict": "find_facts", "reason": "asks what an alert means"}]}))
            .unwrap();
        let reply = self
            .driver
            .find_facts(&json!({"event": id, "question": "What does the alert mean?", "why_not_local": "needs the alert rule"}))
            .unwrap();
        assert_eq!(reply["status"], "running");
    }

    fn draft(&mut self, sources: Value) -> String {
        let args = json!({"in_reply_to": {"conversation": CHANNEL, "ts": self.question.ts},
            "text": "The alert fires when more than half of checkout requests fail for 15 minutes.",
            "rationale": "From the alert rule.", "content_kind": "factual", "auto_reply": true,
            "sources": sources});
        self.driver.draft(args).unwrap()["draft"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn reply(&mut self, id: &str) -> Draft {
        self.driver
            .core()
            .drafts()
            .iter()
            .find(|d| d.id == id)
            .cloned()
            .unwrap()
    }

    /// Ticks until the reply is scheduled or held; returns it and the notices raised.
    fn settle(&mut self, id: &str) -> (Draft, Vec<Incoming>) {
        let mut notices = Vec::new();
        for _ in 0..500 {
            notices.extend(self.driver.tick().notices);
            let d = self.reply(id);
            if d.auto_at_ms.is_some() || d.auto_reply.as_ref().is_some_and(|r| r.hold.is_some()) {
                return (d, notices);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("reply never settled: {:?}", self.reply(id).auto_reply);
    }

    /// The veto ran out: the deadline moves to now, as waiting 15 s would.
    fn veto_elapses(&mut self, id: &str) -> Vec<Incoming> {
        self.driver
            .core()
            .queue()
            .unwrap()
            .schedule(id, Some(now_ms()))
            .unwrap();
        (0..3).flat_map(|_| self.driver.tick().notices).collect()
    }

    fn scheduled(&mut self) -> String {
        let id =
            self.draft(json!([{"kind": "code", "ref": "infra/monitoring/rules/checkout.yaml"}]));
        let (d, _) = self.settle(&id);
        assert!(d.auto_at_ms.is_some(), "{:?}", d.auto_reply);
        id
    }

    fn time_runs_out(&mut self, id: &str) {
        if self.reply(id).allows_auto() {
            self.veto_elapses(id);
        } else {
            self.driver.core().auto_approve(i64::MAX).unwrap();
        }
    }

    fn typed(&mut self) -> Vec<String> {
        (0..3).filter_map(|_| self.driver.tick().typed).collect()
    }
}

#[test]
fn the_factual_path_runs_on_the_logic_tick_alone() {
    let mut r = rig(Helper::Recorded);
    let batch = r.driver.tick().typed.expect("the question is typed");
    assert!(batch.contains("Envoy event: mention from "));
    assert!(batch.contains(&format!("— id {}", r.id())));
    assert!(batch.contains(&format!("— addressee: {}", crate::user::name())));
    r.start_helper();
    let typed = r.driver.wait_helpers(Duration::from_secs(10));
    let job = r.driver.jobs()[0].clone();
    assert_eq!(job.status, JobStatus::Done, "{:?}", job.error);
    let verified: Vec<_> = job.facts.iter().filter(|f| f.verified).collect();
    assert_eq!(verified.len(), 3, "{:?}", job.facts);
    assert!(
        !job.facts[3].verified,
        "a log claim with no log read stays unverified"
    );
    let result = typed
        .into_iter()
        .chain(r.typed())
        .find(|t| t.contains("Envoy fact-finder result:"))
        .expect("the result is typed");
    assert!(result.contains(&job.id));
    let sources: Vec<Value> = verified
        .iter()
        .map(|f| json!({"kind": "finding", "ref": format!("{}#{}", job.id, f.id)}))
        .collect();
    let id = r.draft(json!(sources));
    let (scheduled, _) = r.settle(&id);
    assert!(scheduled.auto_at_ms.unwrap() >= scheduled.updated_ms + 15_000);
    assert!(!scheduled.awaits_user());
    let notices = r.veto_elapses(&id);
    assert_eq!(r.reply(&id).status, DraftStatus::DryRunSent);
    let record = &r.driver.core().auto_replies()[0];
    assert_eq!(record.status, crate::envoy::auto_reply::Status::DryRun);
    let notice = notices
        .iter()
        .find(|n| n.title.starts_with("Envoy replied"))
        .expect("the after-the-fact notice");
    assert!(notice.message.contains("Would have sent (dry run)"));
    assert!(notice.message.contains(&format!("Evidence: {}#f1", job.id)));
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Switch {
    AutoSendOff,
    FactFindersOff,
    TurnOffButton,
    StopEnvoy,
}

#[test]
fn each_kill_switch_stops_the_reply_or_helper_it_governs() {
    for switch in [
        Switch::AutoSendOff,
        Switch::FactFindersOff,
        Switch::TurnOffButton,
        Switch::StopEnvoy,
    ] {
        let mut r = rig(Helper::Sleeps);
        r.driver.tick();
        r.start_helper();
        let id = r.scheduled();
        let mut session = crate::envoy::session::Session::load(
            r.dir.path().join("envoy-session.json"),
            r.driver.core().settings(),
        );
        let mut settings = r.driver.core().settings().clone();
        match switch {
            Switch::AutoSendOff => settings.auto_reply_facts = false,
            Switch::FactFindersOff => settings.fact_finders = false,
            Switch::TurnOffButton => {
                let mut pane = crate::ui::settings::SettingsPane::load(Some(
                    r.dir.path().join("settings.json"),
                ));
                settings = pane.turn_off_auto_reply();
            }
            Switch::StopEnvoy => {}
        }
        if switch == Switch::StopEnvoy {
            r.driver.core().stop_session(HANDLE, HANDLE);
        } else {
            session.apply_policies(&settings).unwrap();
            r.driver
                .core()
                .configure(session.settings().clone())
                .unwrap();
        }
        let reply_stops = switch != Switch::FactFindersOff;
        let helper_stops = switch != Switch::AutoSendOff;
        let typed = r.typed();
        r.time_runs_out(&id);
        let d = r.reply(&id);
        assert_eq!(
            d.status == DraftStatus::DryRunSent,
            !reply_stops,
            "{switch:?}"
        );
        assert_eq!(d.awaits_user(), reply_stops, "{switch:?}");
        assert_eq!(
            r.driver.core().facts.running() == 0,
            helper_stops,
            "{switch:?}"
        );
        let told = typed
            .iter()
            .any(|t| t.contains("Envoy fact-finder result:"));
        assert_eq!(
            told,
            helper_stops && switch != Switch::StopEnvoy,
            "{switch:?}: a stopped Envoy is never typed to"
        );
        r.driver.core().facts.kill_all();
    }
}

#[test]
fn a_helper_outlives_a_lost_session_and_reports_to_the_next() {
    let mut r = rig_with(Helper::Delayed, |q| {
        let mut chatter = q.clone();
        chatter.ts = format!("{}.000301", q.ts.split('.').next().unwrap());
        chatter.thread_ts = None;
        chatter.kind = EventKind::AgentComms;
        chatter.text = "Deploy is out, dashboards look normal.".into();
        vec![chatter]
    });
    r.driver.tick().typed.expect("the batch is typed");
    r.start_helper();
    let settings = r.driver.core().settings().clone();
    r.driver
        .core()
        .follow_session(None, None, &settings, false, &[], now_ms());
    assert_eq!(
        r.driver.core().facts.running(),
        1,
        "the helper keeps running"
    );
    let untriaged: Vec<_> = r
        .driver
        .core()
        .triage_records()
        .iter()
        .filter(|t| t.verdict == "untriaged")
        .map(|t| t.event.clone())
        .collect();
    assert_eq!(untriaged.len(), 1, "the event without a verdict is logged");
    assert_ne!(untriaged[0], r.id());
    assert!(r.driver.wait_helpers(Duration::from_secs(10)).is_empty());
    assert_eq!(r.driver.jobs()[0].status, JobStatus::Done);
    r.driver.core().follow_session(
        Some("envoy-2"),
        Some("envoy-2"),
        &settings,
        false,
        &[],
        now_ms(),
    );
    let results = r
        .typed()
        .into_iter()
        .filter(|t| t.contains("Envoy fact-finder result:"))
        .count();
    assert_eq!(results, 1, "typed once, into the next session");
}
