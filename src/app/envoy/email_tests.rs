//! Email is read-only: it reaches a dwarf only as a task proposal the user approves.

use super::*;
use crate::envoy::channel::EmailMeta;
use crate::envoy::ledger::EMAIL_REFUSED;
use crate::envoy::relay::email_refusal;

const THREAD: &str = "18c0ffee";
const SLACK_LINK: &str = "https://example.slack.com/archives/C123/p1790000000000001";

fn core(dir: &tempfile::TempDir) -> AppEnvoy {
    let mut core = AppEnvoy::load(dir.path().into());
    core.handle = Some("envoy".into());
    core
}

fn call(core: &mut AppEnvoy, who: &str, method: &str, args: Value) -> Result<Value, String> {
    core.request(&EnvoyCommand {
        origin: crate::review::mark::Origin {
            terminal_handle: Some(who.into()),
            ..Default::default()
        },
        method: method.into(),
        args,
    })
}

fn email() -> InboundEvent {
    InboundEvent {
        channel_kind: "gmail".into(),
        conversation: crate::envoy::gmail::conversation(THREAD),
        ts: "1790000000.000001".into(),
        thread_ts: None,
        user: "avery@example.org".into(),
        user_name: "Avery Lane".into(),
        text: "The Q4 export fails on row 12. Could someone look?".into(),
        kind: EventKind::Email,
        permalink: Some(crate::envoy::gmail::link(THREAD, "owner@example.com")),
        email: Some(Box::new(EmailMeta {
            message_id: "18c0ffee01".into(),
            from: "avery@example.org".into(),
            to: vec!["owner@example.com".into()],
            subject: "Q4 export fails".into(),
            labels: vec!["INBOX".into()],
            ..Default::default()
        })),
    }
}

fn slack(permalink: Option<&str>) -> InboundEvent {
    InboundEvent {
        channel_kind: "slack".into(),
        conversation: "C123".into(),
        ts: "1790000000.000002".into(),
        thread_ts: None,
        user: "U123".into(),
        user_name: "Robin".into(),
        text: "Can someone rerun the e2e suite?".into(),
        kind: EventKind::Mention,
        permalink: permalink.map(Into::into),
        email: None,
    }
}

fn task(args: Value) -> Value {
    let mut task = json!({"summary":"Fix the Q4 export: row 12 has a null price","why":"Asked in a card answer"});
    task.as_object_mut()
        .unwrap()
        .extend(args.as_object().unwrap().clone());
    task
}

fn proposal(result: Result<Value, String>) -> Draft {
    serde_json::from_value(result.unwrap()["draft"].clone()).unwrap()
}

fn propose(core: &mut AppEnvoy, args: Value) -> Result<Value, String> {
    call(core, "envoy", "envoy_propose_task", task(args))
}

/// A dwarf's request id.
fn reach_out(core: &mut AppEnvoy, ask: &str) -> String {
    let args = json!({"to":"Avery agent","ask":ask,"why":"Fixture"});
    call(core, "dwarf", "reach_out", args).unwrap()["request_id"]
        .as_str()
        .unwrap()
        .into()
}

fn relay(summary: &str, slack_link: &str, why: &str) -> RelayRequest {
    RelayRequest {
        content_kind: crate::envoy::content::ContentKind::Factual,
        to: "dwarf".into(),
        summary: summary.into(),
        slack_link: slack_link.into(),
        why: why.into(),
    }
}

fn ledger(slack_link: &str) -> Value {
    json!({"action":"write","title":"Q4 export owner","directory":"stronghold","note_type":"finding",
        "body":"Avery owns the Q4 export.","rationale":"Confirmed in the thread.","slack_link":slack_link})
}

/// The three ways a reference can name email.
fn email_refs() -> [String; 3] {
    let event = email();
    [
        event.permalink.clone().unwrap(),
        event.conversation.clone(),
        event.id(),
    ]
}

#[test]
fn task_from_email_event_links_the_mail_itself_and_labels_it_email() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = core(&dir);
    let event = email();
    core.inbox.insert(event.clone());
    // A blank slack_link counts as absent.
    let draft = proposal(propose(
        &mut core,
        json!({"event":event.id(),"slack_link":" "}),
    ));
    assert_eq!(draft.kind, DraftKind::TaskProposal);
    assert_eq!(draft.slack_link, event.permalink);
    assert_eq!(draft.event, Some(event.id()));
    let request = draft.king_request();
    assert!(
        request.ends_with(&format!("\nEmail: {}", event.permalink.unwrap())),
        "{request}"
    );
    assert!(!request.contains("Slack:"), "{request}");
}

#[test]
fn task_refuses_a_gmail_slack_link_both_sources_and_neither() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = core(&dir);
    let event = email();
    core.inbox.insert(event.clone());
    for link in email_refs() {
        assert_eq!(
            propose(&mut core, json!({ "slack_link": link })),
            Err("slack_link must be a Slack link; use event for email".into()),
            "{link}"
        );
    }
    for args in [
        json!({"slack_link":SLACK_LINK,"event":event.id()}),
        json!({}),
        json!({"slack_link":"","event":""}),
    ] {
        assert_eq!(
            propose(&mut core, args.clone()),
            Err("Pass exactly one of slack_link or event".into()),
            "{args}"
        );
    }
    assert!(core.drafts().is_empty());
}

#[test]
fn task_from_an_unknown_or_linkless_event_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = core(&dir);
    assert_eq!(
        propose(&mut core, json!({"event":email().id()})),
        Err("Unknown retained event".into())
    );
    let linkless = slack(None);
    core.inbox.insert(linkless.clone());
    assert_eq!(
        propose(&mut core, json!({"event":linkless.id()})),
        Err("Event has no link; pass slack_link".into())
    );
    assert!(core.drafts().is_empty());
}

#[test]
fn ledger_refuses_email_sources_on_propose_edit_and_revise() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = core(&dir);
    for link in email_refs() {
        let mut edit = ledger(&link);
        edit["action"] = "edit".into();
        for args in [ledger(&link), edit] {
            assert_eq!(
                call(&mut core, "envoy", "envoy_propose_ledger", args),
                Err(EMAIL_REFUSED.into()),
                "{link}"
            );
        }
    }
    let pending = proposal(call(
        &mut core,
        "envoy",
        "envoy_propose_ledger",
        ledger(SLACK_LINK),
    ));
    let mut revision = ledger(&email().permalink.unwrap());
    revision["id"] = pending.id.clone().into();
    revision["revision"] = pending.revision.into();
    assert_eq!(
        call(&mut core, "envoy", "envoy_revise_ledger", revision),
        Err(EMAIL_REFUSED.into())
    );
    assert_eq!(core.drafts().len(), 1);
    assert_eq!(core.drafts()[0].slack_link.as_deref(), Some(SLACK_LINK));
}

#[test]
fn relay_refuses_email_sources_before_spending_budget() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = core(&dir);
    let refs = email_refs();
    let in_text = [
        relay(&format!("Avery wrote in {}", refs[0]), SLACK_LINK, "Export"),
        relay(
            "The Q4 export fails",
            SLACK_LINK,
            &format!("From {}", refs[2]),
        ),
    ];
    let as_link = refs
        .iter()
        .map(|r| relay("The Q4 export fails", r, "Export"));
    for request in as_link.chain(in_text) {
        assert_eq!(
            core.reserve_relay(request.clone()).map(|r| r.id),
            Err(email_refusal()),
            "{request:?}"
        );
    }
    assert!(core.relays().is_empty());
    // The refusals spent neither the target's ten-minute slot nor the hourly budget.
    assert!(
        core.reserve_relay(relay("The e2e suite failed", SLACK_LINK, "Their PR"))
            .is_ok()
    );
}

#[test]
fn email_events_cannot_be_linked_as_request_replies() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = core(&dir);
    let request = reach_out(&mut core, "Is the Q4 export fixed?");
    let event = email();
    core.inbox.insert(event.clone());
    assert_eq!(
        call(
            &mut core,
            "envoy",
            "envoy_link_reply",
            json!({"request_id":request,"event_id":event.id()}),
        ),
        Err(email_refusal())
    );
    assert!(core.requests()[0].thread.is_none());
    assert!(core.requests()[0].deliveries.is_empty());
}

#[test]
fn slack_sources_pass_task_ledger_relay_and_link_reply() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = core(&dir);
    let by_link = proposal(propose(&mut core, json!({ "slack_link": SLACK_LINK })));
    assert!(
        by_link
            .king_request()
            .ends_with(&format!("\nSlack: {SLACK_LINK}"))
    );
    assert_eq!(by_link.event, None);
    let event = slack(Some(SLACK_LINK));
    core.inbox.insert(event.clone());
    let by_event = proposal(propose(
        &mut core,
        json!({"summary":"Rerun the e2e suite","event":event.id()}),
    ));
    assert_eq!(by_event.slack_link.as_deref(), Some(SLACK_LINK));
    assert!(by_event.king_request().contains("\nSlack: "));
    proposal(call(
        &mut core,
        "envoy",
        "envoy_propose_ledger",
        ledger(SLACK_LINK),
    ));
    assert!(
        core.reserve_relay(relay("The e2e suite failed", SLACK_LINK, "Their PR"))
            .is_ok()
    );
    let mut other = relay(
        "The e2e suite passed",
        "request envoy-request-7",
        "Their PR",
    );
    other.to = "other".into();
    assert!(core.reserve_relay(other).is_ok());
    let request = reach_out(&mut core, "Did the e2e suite pass?");
    call(
        &mut core,
        "envoy",
        "envoy_link_reply",
        json!({"request_id":request,"event_id":event.id()}),
    )
    .unwrap();
    assert_eq!(
        core.requests()[0]
            .thread
            .as_ref()
            .map(|t| t.conversation.as_str()),
        Some("C123")
    );
}

#[test]
fn decline_reasons_cannot_carry_email_to_the_dwarf() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = core(&dir);
    let request = reach_out(&mut core, "Is the Q4 export fixed?");
    for reference in email_refs() {
        let reason = format!("Avery answered this by email: {reference}");
        assert_eq!(
            call(
                &mut core,
                "envoy",
                "envoy_decline",
                json!({"id":request,"reason":reason})
            ),
            Err(email_refusal())
        );
    }
    assert!(core.requests()[0].deliveries.is_empty());
    call(
        &mut core,
        "envoy",
        "envoy_decline",
        json!({"id":request,"reason":"Avery's team owns the export"}),
    )
    .unwrap();
    assert_eq!(core.requests()[0].deliveries.len(), 1);
}
