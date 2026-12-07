use super::*;
use crate::review::mark::Origin;

fn proposer() -> Requester {
    let mut who = Requester::from_origin(Origin {
        terminal_handle: Some("term_petition".into()),
        ..Default::default()
    })
    .unwrap();
    who.label = "Sir Petition".into();
    who.incarnation_id = Some("session-one".into());
    who
}

fn propose(core: &mut AppEnvoy) -> Draft {
    let value = core.gateway_request(&EnvoyCommand {
        method: "propose_task".into(),
        args: json!({"summary":"Repair the test fixture", "repo":"myrstack", "why":"Outside my lane", "url":"https://example.org/issue/1", "proposer":"spoofed"}),
        origin: proposer().origin,
    }, proposer()).unwrap();
    serde_json::from_value(value["draft"].clone()).unwrap()
}

#[test]
fn public_proposal_is_manual_and_keeps_caller_separate_from_external_sources() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    let draft = propose(&mut core);
    assert_eq!(draft.status, DraftStatus::Pending);
    assert!(draft.manual_approval);
    assert!(!draft.allows_auto());
    assert_eq!(draft.proposer.as_ref().unwrap().requester, proposer());
    assert!(draft.slack_link.is_none() && draft.event.is_none());
    assert!(core.queue().unwrap().task_outcomes().is_empty());
    let reopened = AppEnvoy::load(dir.path().into());
    assert_eq!(reopened.drafts()[0], draft);
    assert!(crate::envoy::control::PUBLIC_METHODS.contains(&"propose_task"));
    assert!(!crate::envoy::control::PUBLIC_METHODS.contains(&"envoy_propose_task"));
    assert!(
        core.request(&EnvoyCommand {
            method: "envoy_propose_task".into(),
            args: json!({"summary":"Task", "why":"Why", "slack_link":"https://example.slack.com"}),
            origin: proposer().origin,
        })
        .is_err()
    );
}

#[test]
fn approved_task_names_proposer_and_never_queues_an_envoy_thread_notice() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    let settings = EnvoySettings {
        dry_run: false,
        ..Default::default()
    };
    core.follow_session(None, None, &settings, false, &[], now_ms());
    assert!(core.handle.is_none());
    assert!(!core.settings.dry_run);
    let draft = propose(&mut core);
    let mut sent = Vec::new();
    assert!(
        core.panel_action(
            crate::ui::envoy::DraftAction::Approve {
                id: draft.id.clone(),
                revision: draft.revision,
                text: draft.text.clone(),
            },
            true,
            |text| {
                sent.push(text.to_owned());
                true
            }
        )
        .1
        .unwrap()
    );
    assert_eq!(sent.len(), 1);
    for text in [
        "proposed by Sir Petition",
        "term:term_petition",
        "myrstack",
        "Outside my lane",
        "https://example.org/issue/1",
    ] {
        assert!(sent[0].contains(text), "{text}: {}", sent[0]);
    }
    assert!(!sent[0].contains("proposed by the Envoy"));
    let saved = core.queue().unwrap().get(&draft.id).unwrap();
    assert_eq!(saved.status, DraftStatus::Sent);
    assert!(!saved.task_notice_pending);
    assert!(!core.task_approval_due(now_ms()));
    assert!(
        core.queue().unwrap().task_outcomes()[0]
            .text
            .contains("sent it to the King")
    );
    assert!(
        core.envoy_approve(&draft.id, None, true, |_| panic!("duplicate King request"))
            .is_err()
    );
}

#[test]
fn stopped_envoy_tracks_dry_run_without_bypassing_dispatch_pause() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    let mut settings = EnvoySettings {
        dry_run: false,
        ..Default::default()
    };
    core.follow_session(None, None, &settings, false, &[], now_ms());
    assert!(!core.settings.dry_run);
    settings.dry_run = true;
    core.follow_session(None, None, &settings, false, &[], now_ms());
    assert!(core.settings.dry_run);
    core.block_dispatch(true);
    settings.dry_run = false;
    core.follow_session(None, None, &settings, false, &[], now_ms());
    assert!(core.settings.dry_run && core.dispatch_blocked);
}

#[test]
fn stopped_envoy_applies_saved_write_policy_before_live_task_approval() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    let mut settings = EnvoySettings {
        dry_run: false,
        ..Default::default()
    };
    settings.sources.slack.write = false;
    let (error, _) = core.follow_session(None, None, &settings, false, &[], now_ms());
    assert!(error.is_none());
    assert_eq!(core.settings, settings);
    let reply = core
        .queue()
        .unwrap()
        .create(Draft::reply(
            crate::envoy::drafts::ReplyTo {
                conversation: "C123".into(),
                ts: "1.000001".into(),
            },
            None,
            "Sample reply".into(),
            "Requested".into(),
            now_ms(),
        ))
        .unwrap();
    let error = core
        .envoy_approve(&reply.id, None, true, |_| {
            panic!("Slack reply reached King")
        })
        .unwrap_err();
    assert_eq!(
        error,
        crate::envoy::settings::Source::Slack.approval_refused()
    );
    assert_eq!(
        core.queue().unwrap().get(&reply.id).unwrap().status,
        DraftStatus::Pending
    );
    let task = propose(&mut core);
    assert!(core.envoy_approve(&task.id, None, true, |_| true).unwrap());
}

#[test]
fn decline_never_calls_king_and_outcome_survives_restart_and_card_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    core.settings.dry_run = false;
    let draft = propose(&mut core);
    assert!(
        !core
            .panel_action(
                crate::ui::envoy::DraftAction::Reject {
                    id: draft.id.clone(),
                    revision: draft.revision,
                },
                true,
                |_| panic!("decline reached King")
            )
            .1
            .unwrap()
    );
    core.queue().unwrap().delete(&draft.id).unwrap();
    let mut reopened = AppEnvoy::load(dir.path().into());
    let outcome = &reopened.queue().unwrap().task_outcomes()[0];
    assert_eq!(outcome.requester, proposer());
    assert!(
        outcome
            .text
            .contains("declined your task proposal; nothing was sent to the King")
    );
    reopened
        .queue()
        .unwrap()
        .task_outcome_delivered(&draft.id)
        .unwrap();
    assert!(
        AppEnvoy::load(dir.path().into())
            .queue()
            .unwrap()
            .task_outcomes()
            .is_empty()
    );
}

#[test]
fn dry_run_pause_and_busy_king_preserve_manual_gate() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    core.settings.dry_run = false;
    let draft = propose(&mut core);
    core.dispatch_blocked = true;
    assert!(
        core.envoy_approve(&draft.id, None, true, |_| panic!("paused"))
            .unwrap_err()
            .contains("paused")
    );
    core.dispatch_blocked = false;
    assert!(
        core.envoy_approve(&draft.id, None, false, |_| panic!("busy"))
            .unwrap_err()
            .contains("busy")
    );
    assert_eq!(
        core.queue().unwrap().get(&draft.id).unwrap().status,
        DraftStatus::Pending
    );
    core.settings.dry_run = true;
    core.envoy_approve(&draft.id, None, false, |_| panic!("dry run"))
        .unwrap();
    assert_eq!(
        core.queue().unwrap().get(&draft.id).unwrap().status,
        DraftStatus::DryRunSent
    );
    let declined = propose(&mut core);
    core.panel_action(
        crate::ui::envoy::DraftAction::Reject {
            id: declined.id,
            revision: declined.revision,
        },
        false,
        |_| panic!("dry decline"),
    )
    .1
    .unwrap();
    assert!(core.queue().unwrap().task_outcomes().is_empty());
}

#[test]
fn malformed_proposals_cannot_enter_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    for args in [
        json!({"summary":"Task", "why":"Why"}),
        json!({"summary":"Task", "repo":"repo", "why":" "}),
        json!({"summary":"Task", "repo":"repo", "why":"Why", "url":"file:///etc/passwd"}),
    ] {
        assert!(core.propose_task(&args, proposer()).is_err());
    }
    assert!(core.drafts().is_empty());
}

#[test]
fn outcome_delivery_acknowledges_only_a_successful_terminal_send() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    let draft = propose(&mut core);
    core.queue().unwrap().reject(&draft.id, 1).unwrap();
    for (id, success) in [(1, false), (2, true)] {
        core.gateway_actions.insert(
            id,
            GatewayAction::TaskOutcome {
                draft: draft.id.clone(),
                target: "term_petition".into(),
            },
        );
        core.gateway_done(
            &ActionResult {
                id,
                action: Action::Send {
                    handle: "term_petition".into(),
                    input: TerminalInput::line("Outcome"),
                },
                outcome: if success {
                    Ok(())
                } else {
                    Err("temporarily unavailable".into())
                },
                note: None,
                prompt_outcome: None,
            },
            |_| {},
        );
        assert_eq!(core.queue().unwrap().task_outcomes().is_empty(), success);
        assert_eq!(
            AppEnvoy::load(dir.path().into())
                .queue()
                .unwrap()
                .task_outcomes()
                .is_empty(),
            success
        );
    }
}
