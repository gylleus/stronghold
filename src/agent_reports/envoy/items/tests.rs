use super::*;
use crate::envoy::drafts::DraftStatus;
use crate::envoy::drafts::ReplyTo;

fn draft() -> Draft {
    let mut draft = Draft::reply(
        ReplyTo {
            conversation: "C123".into(),
            ts: "1.000001".into(),
        },
        None,
        "First line\nFull second line".into(),
        "Requested".into(),
        10,
    );
    draft.id = "envoy-draft-1".into();
    draft
}

fn reconcile(store: &mut Store, drafts: &[Draft]) -> bool {
    store
        .reconcile_envoy_items(&DerivedItems::new(Some(drafts), None, 20))
        .unwrap()
}

#[test]
fn draft_preview_skips_blank_lines_and_members_omit_redundant_kind() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join(crate::agent_reports::FILE)).unwrap();
    let mut draft = draft();
    draft.text = "\n   \r\nFirst useful line\nSecond line".into();
    reconcile(&mut store, &[draft]);
    let member = &store.reports[0].envoy.as_ref().unwrap().drafts[0];
    assert_eq!(member.first_line, "First useful line");
    let mut wire = serde_json::to_value(member).unwrap();
    assert!(wire.get("kind").is_none());
    wire["kind"] = serde_json::json!("draft");
    assert_eq!(
        serde_json::from_value::<EnvoyDraftItem>(wire).unwrap(),
        *member
    );
}

#[test]
fn thread_card_retains_all_drafts_across_new_asks_and_answer_completion() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(crate::agent_reports::FILE);
    let mut store = Store::open(&path).unwrap();
    let first = draft();
    let mut second = first.clone();
    second.id = "envoy-draft-2".into();
    let drafts = [first, second];
    assert!(reconcile(&mut store, &drafts));
    let id = store.reports[0].id.clone();
    for question in ["First question?", "New question?"] {
        let ask = crate::ask::AskRequest::from_params(&serde_json::json!({
            "question":question, "thread":"C123:1.000001",
            "origin":{"terminal_handle":"envoy"}
        }))
        .unwrap();
        let mut report = Report::new(
            &serde_json::json!({"kind":"question","summary":question}),
            ask.origin.clone(),
            30,
        )
        .unwrap();
        report.envoy = Some(EnvoyItem::ask(&ask, report.id.clone()));
        store.upsert_envoy(report).unwrap();
        assert_eq!(store.reports.len(), 1);
        assert_eq!(store.reports[0].id, id);
        let item = store.reports[0].envoy.as_ref().unwrap().clone();
        assert_eq!(item.drafts.len(), 2);
        store
            .queue_envoy_answer(
                &id,
                &item.revision,
                EnvoyAnswer {
                    answer: "yes".into(),
                    text: "Please".into(),
                },
                0,
            )
            .unwrap();
        let queued = store.reports[0].clone();
        assert!(!reconcile(&mut store, &drafts));
        assert_eq!(store.reports[0].envoy, queued.envoy);
    }
    let revision = store.reports[0].envoy.as_ref().unwrap().revision.clone();
    store.close_envoy_item(&id, &revision).unwrap();
    let item = store.reports[0].envoy.as_ref().unwrap();
    assert_eq!(item.kind, EnvoyItemKind::Draft);
    assert_eq!(item.drafts.len(), 2);
    assert!(item.answer.is_none());
    assert_ne!(item.revision, revision);
    assert!(!store.reports[0].acknowledged);
    assert!(store.close_envoy_item(&id, &item.revision.clone()).is_err());
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.reports[0].envoy.as_ref().unwrap().drafts.len(), 2);
    assert!(reconcile(&mut store, &[]));
    assert!(store.reports.is_empty());
}

#[test]
fn every_nonpending_status_removes_the_member_but_missing_source_preserves_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join(crate::agent_reports::FILE)).unwrap();
    for status in [
        DraftStatus::Approved,
        DraftStatus::Sent,
        DraftStatus::Failed,
        DraftStatus::Rejected,
        DraftStatus::DryRunSent,
    ] {
        let mut draft = draft();
        assert!(reconcile(&mut store, std::slice::from_ref(&draft)));
        assert!(
            !store
                .reconcile_envoy_items(&DerivedItems::new(None, None, 20))
                .unwrap()
        );
        assert_eq!(store.reports.len(), 1);
        draft.status = status;
        assert!(reconcile(&mut store, &[draft]));
        assert!(store.reports.is_empty());
    }
}

#[test]
fn unthreaded_kinds_are_separate_and_thread_links_join_the_question() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join(crate::agent_reports::FILE)).unwrap();
    let mut outgoing = draft();
    outgoing.kind = DraftKind::Outgoing;
    outgoing.in_reply_to = None;
    outgoing.conversation = Some("C456".into());
    let mut task = outgoing.clone();
    task.kind = DraftKind::TaskProposal;
    task.id = "task".into();
    let mut ledger = outgoing.clone();
    ledger.kind = DraftKind::LedgerProposal;
    ledger.id = "ledger".into();
    reconcile(&mut store, &[outgoing, task, ledger]);
    assert_eq!(store.reports.len(), 3);
    let destinations: Vec<_> = store
        .reports
        .iter()
        .map(|r| r.envoy.as_ref().unwrap().drafts[0].destination.as_str())
        .collect();
    assert!(destinations.contains(&"Ledger"));
    assert!(destinations.contains(&"King"));
    assert!(destinations.contains(&"C456"));
    let linked = Draft::proposal(
        "Task".into(),
        None,
        "Why".into(),
        "https://example.slack.com/archives/C123/p1791300000000001".into(),
        10,
    );
    assert_eq!(
        draft_thread(&linked).as_deref(),
        Some("C123:1791300000.000001")
    );
}

#[test]
fn stuck_is_one_urgent_item_with_dynamic_age_and_no_private_detail_or_minute_writes() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join(crate::agent_reports::FILE)).unwrap();
    let mut stuck = EnvoyStuck {
        count: 2,
        waited_ms: 120_000,
        reason: crate::envoy::EnvoyBlockReason::Waiting,
        detail: "private gate metadata".into(),
        fixes: vec![EnvoyFix::DeliverNow, EnvoyFix::OpenEnvoy],
    };
    assert!(
        store
            .reconcile_envoy_items(&DerivedItems::new(Some(&[]), Some(&stuck), 180_000))
            .unwrap()
    );
    let id = store.reports[0].id.clone();
    assert!(store.reports[0].summary_at(240_000).contains("3 min"));
    assert_eq!(
        store.reports[0].envoy.as_ref().unwrap().severity,
        Severity::Urgent
    );
    assert!(
        !serde_json::to_string(&store.reports)
            .unwrap()
            .contains("private gate metadata")
    );
    stuck.waited_ms += 60_000;
    assert!(
        !store
            .reconcile_envoy_items(&DerivedItems::new(Some(&[]), Some(&stuck), 240_000))
            .unwrap()
    );
    stuck.reason = crate::envoy::EnvoyBlockReason::PromptUnavailable;
    stuck.count = 1;
    stuck.fixes = vec![EnvoyFix::OpenEnvoy];
    assert!(
        store
            .reconcile_envoy_items(&DerivedItems::new(Some(&[]), Some(&stuck), 240_000))
            .unwrap()
    );
    assert_eq!(store.reports.len(), 1);
    assert_eq!(store.reports[0].id, id);
    assert!(
        store.reports[0]
            .summary
            .starts_with("1 Slack event waiting because")
    );
    assert_eq!(
        store.reports[0]
            .envoy
            .as_ref()
            .unwrap()
            .stuck
            .as_ref()
            .unwrap()
            .fixes,
        [EnvoyFix::OpenEnvoy]
    );
    assert!(reconcile(&mut store, &[]));
    assert!(store.reports.is_empty());
}

#[test]
fn externally_acknowledged_cards_cannot_hide_source_work_or_rewrite_every_frame() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join(crate::agent_reports::FILE)).unwrap();
    let draft = draft();
    reconcile(&mut store, std::slice::from_ref(&draft));
    let item = store.reports[0].envoy.as_mut().unwrap();
    item.kind = EnvoyItemKind::Ask;
    store.reports[0].summary = "Closed question".into();
    store.reports[0].acknowledged = true;
    store.save().unwrap();
    assert!(reconcile(&mut store, std::slice::from_ref(&draft)));
    assert_eq!(store.reports.len(), 1);
    assert!(!store.reports[0].acknowledged);
    assert_eq!(
        store.reports[0].envoy.as_ref().unwrap().kind,
        EnvoyItemKind::Draft
    );
    assert!(!reconcile(&mut store, &[draft]));
    let stuck = EnvoyStuck {
        count: 1,
        waited_ms: 120_000,
        reason: crate::envoy::EnvoyBlockReason::Waiting,
        detail: String::new(),
        fixes: vec![EnvoyFix::DeliverNow, EnvoyFix::OpenEnvoy],
    };
    let desired = DerivedItems::new(Some(&[]), Some(&stuck), 180_000);
    store.reconcile_envoy_items(&desired).unwrap();
    store.reports[0].acknowledged = true;
    store.save().unwrap();
    assert!(store.reconcile_envoy_items(&desired).unwrap());
    assert_eq!(store.reports.len(), 1);
    assert!(!store.reports[0].acknowledged);
    assert_eq!(
        store.reports[0].envoy.as_ref().unwrap().kind,
        EnvoyItemKind::Stuck
    );
    assert!(!store.reconcile_envoy_items(&desired).unwrap());
}
