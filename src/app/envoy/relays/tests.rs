use super::*;
use crate::clan::ClanData;
use crate::model::{ClanSnapshot, NodeState};
use crate::orca::{AgentIdentity, Terminal};

fn request(to: &str, summary: &str) -> RelayRequest {
    RelayRequest {
        content_kind: crate::envoy::content::ContentKind::Factual,
        to: to.into(),
        summary: summary.into(),
        slack_link: "https://example.slack.com/archives/C1/p1".into(),
        why: "Relevant task context".into(),
    }
}

fn fixture(now: i64) -> (ClanData, ClanSnapshot) {
    let data = ClanData {
        terminals_polled_at_ms: Some(now),
        terminals: vec![Terminal {
            handle: "dwarf".into(),
            connected: true,
            writable: true,
            agent_identity: Some(AgentIdentity::Claude),
            preview: Some("Claude Code\n❯\n? for shortcuts".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut snapshot = ClanSnapshot::build(&data, now);
    snapshot
        .nodes
        .iter_mut()
        .filter(|n| n.terminal_handle.as_deref() == Some("dwarf"))
        .for_each(|n| n.state = NodeState::Idle);
    (data, snapshot)
}

fn result(id: ActionId, action: Action, ok: bool) -> ActionResult {
    ActionResult {
        id,
        action,
        outcome: if ok {
            Ok(())
        } else {
            Err("transport failed".into())
        },
        note: None,
        prompt_outcome: None,
    }
}

fn reserve(core: &mut AppEnvoy, to: &str, summary: &str, now: i64) -> String {
    let record = core
        .relays
        .reserve(request(to, summary), false, now)
        .unwrap();
    core.save_relays();
    record.id
}

#[test]
fn busy_queue_reloads_and_delivers_once_without_an_envoy_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    core.settings.dry_run = false;
    let now = now_ms();
    let record = core
        .reserve_relay(request("dwarf", "The API version is 2"))
        .unwrap();
    let (data, mut snapshot) = fixture(now + 10);
    snapshot
        .nodes
        .iter_mut()
        .for_each(|n| n.state = NodeState::Working);
    core.drain_relays(
        now + 10,
        |h, after| relay_target(Some(&data), Some(&snapshot), h, after, false),
        |_| panic!("busy"),
    );
    assert_eq!(core.relays()[0].status, RelayStatus::Queued);
    let mut core = AppEnvoy::load(dir.path().into());
    core.settings.dry_run = false;
    assert_eq!(core.relays()[0].id, record.id);
    assert_eq!(core.relays()[0].at_ms, record.at_ms);
    let (data, snapshot) = fixture(now + 20);
    let mut actions = Vec::new();
    core.drain_relays(
        now + 20,
        |h, after| relay_target(Some(&data), Some(&snapshot), h, after, false),
        |a| {
            actions.push(a);
            1
        },
    );
    assert_eq!(actions.len(), 1);
    assert_eq!(core.relays()[0].status, RelayStatus::Delivering);
    core.drain_relays(now + 21, |_, _| Target::Ready, |_| panic!("in flight"));
    assert!(
        core.relay_done(&result(1, actions.remove(0), true), now + 30)
            .is_some()
    );
    assert_eq!(core.relays()[0].status, RelayStatus::Delivered);
    assert_eq!(core.relays()[0].completed_at_ms, Some(now + 30));
    assert_eq!(core.relays().len(), 1, "no second budget charge");
    core.drain_relays(now + 40, |_, _| Target::Ready, |_| panic!("already sent"));
}

#[test]
fn fifo_per_target_survives_the_hour_window_and_other_targets_can_progress() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    core.settings.dry_run = false;
    let first = reserve(&mut core, "dwarf", "Version one", 0);
    let second = reserve(&mut core, "dwarf", "Version two", 600_000);
    reserve(&mut core, "other", "Version three", 3_600_000);
    assert_eq!(
        core.relays().len(),
        3,
        "hour budget pruning cannot discard queued work"
    );
    let mut sent = Vec::new();
    core.drain_relays(
        3_600_001,
        |h, _| {
            if h == "other" {
                Target::Ready
            } else {
                Target::Waiting
            }
        },
        |a| {
            sent.push(a);
            1
        },
    );
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].handle(), "other");
    let mut dwarf = Vec::new();
    core.drain_relays(
        3_600_002,
        |_, _| Target::Ready,
        |a| {
            dwarf.push(a);
            2
        },
    );
    assert_eq!(dwarf.len(), 1);
    assert_eq!(core.relay_actions[&2].0, first);
    core.relay_done(&result(2, dwarf.remove(0), true), 3_600_003);
    let (data, snapshot) = fixture(3_600_004);
    core.drain_relays(
        3_600_004,
        |h, at| relay_target(Some(&data), Some(&snapshot), h, at, false),
        |_| panic!("old poll"),
    );
    let (data, snapshot) = fixture(3_603_000);
    core.drain_relays(
        3_603_000,
        |h, at| relay_target(Some(&data), Some(&snapshot), h, at, false),
        |a| {
            dwarf.push(a);
            3
        },
    );
    assert_eq!(dwarf.len(), 1);
    assert_eq!(core.relay_actions[&3].0, second);
}

#[test]
fn readiness_blocks_pending_input_parked_agents_and_nonempty_composers() {
    let (mut data, mut snapshot) = fixture(100);
    assert_eq!(
        relay_target(Some(&data), Some(&snapshot), "dwarf", 0, false),
        Target::Ready
    );
    assert_eq!(
        relay_target(Some(&data), Some(&snapshot), "dwarf", 0, true),
        Target::Waiting
    );
    data.composers
        .insert("dwarf".into(), crate::detect::ComposerState::Text);
    assert_eq!(
        relay_target(Some(&data), Some(&snapshot), "dwarf", 0, false),
        Target::Waiting
    );
    data.composers.clear();
    for n in &mut snapshot.nodes {
        n.parked_at_ms = Some(0);
    }
    assert_eq!(
        relay_target(Some(&data), Some(&snapshot), "dwarf", 0, false),
        Target::Waiting
    );
    for n in &mut snapshot.nodes {
        n.parked_at_ms = None;
    }
    assert_eq!(
        relay_target(Some(&data), Some(&snapshot), "dwarf", 0, false),
        Target::Ready
    );
}

#[test]
fn ttl_and_gone_expire_with_durable_notices_and_failed_polls_do_not_expire() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    core.settings.dry_run = false;
    reserve(&mut core, "dwarf", "Version one", 0);
    reserve(&mut core, "gone", "Version two", RELAY_TTL_MS - 1);
    core.drain_relays(
        RELAY_TTL_MS - 1,
        |_, _| Target::Waiting,
        |_| panic!("not ready"),
    );
    let (mut data, snapshot) = fixture(RELAY_TTL_MS + 1);
    data.failed_polls = 1;
    assert_eq!(
        relay_target(Some(&data), Some(&snapshot), "gone", 0, false),
        Target::Waiting
    );
    assert_eq!(relay_target(None, None, "gone", 0, false), Target::Waiting);
    data.failed_polls = 0;
    core.drain_relays(
        RELAY_TTL_MS,
        |h, at| relay_target(Some(&data), Some(&snapshot), h, at, false),
        |_| panic!("expired"),
    );
    assert!(
        core.relays()
            .iter()
            .all(|r| r.status == RelayStatus::Expired)
    );
    assert!(core.relays()[0].reason.as_ref().unwrap().contains("TTL"));
    assert!(core.relays()[1].reason.as_ref().unwrap().contains("gone"));
    let mut core = AppEnvoy::load(dir.path().into());
    core.handle = Some("envoy".into());
    let (action, batch) = core.next_forward(RELAY_TTL_MS + 1, &[]).unwrap();
    assert!(batch.is_empty(), "notices do not need a Slack event");
    let Action::Send { input, .. } = &action else {
        panic!()
    };
    let text = input.text.as_ref().unwrap();
    assert!(text.contains("TTL") && text.contains("gone"));
    core.forwarding = Some((10, batch));
    core.forward_done(&result(10, action.clone(), false), RELAY_TTL_MS + 2, |_| {});
    assert!(core.relay_notices_due(), "failed notification must retry");
    let (action, batch) = core.next_forward(RELAY_TTL_MS + 40_000, &[]).unwrap();
    core.forwarding = Some((11, batch));
    core.forward_done(&result(11, action, true), RELAY_TTL_MS + 40_001, |_| {});
    assert!(!AppEnvoy::load(dir.path().into()).relay_notices_due());
}

#[test]
fn dry_run_and_final_refusals_never_enter_delivery_queue() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    core.settings.dry_run = true;
    let r = core.reserve_relay(request("dwarf", "Version one")).unwrap();
    assert!(r.dry_run);
    assert_eq!(r.status, RelayStatus::DryRun);
    core.settings.dry_run = false;
    assert!(
        core.reserve_relay(request("dwarf", "Version two"))
            .unwrap_err()
            .contains("Target")
    );
    assert!(
        core.reserve_relay(request("other", "Version one"))
            .unwrap_err()
            .contains("Duplicate")
    );
    let mut bad = request("other", "Karl will handle it");
    assert!(
        core.reserve_relay(bad.clone())
            .unwrap_err()
            .contains("Inbox approval")
    );
    bad.summary = "Context".into();
    bad.content_kind = crate::envoy::content::ContentKind::Commitment;
    assert!(core.reserve_relay(bad).is_err());
    for i in 0..5 {
        core.reserve_relay(request(&format!("dwarf-{i}"), &format!("Update {i}")))
            .unwrap();
    }
    assert!(
        core.reserve_relay(request("last", "Update six"))
            .unwrap_err()
            .contains("Global")
    );
    core.settings.dry_run = true;
    core.drain_relays(now_ms(), |_, _| Target::Ready, |_| panic!("dry run"));
    assert_eq!(core.relays().len(), 6);
    assert_eq!(
        core.relays()
            .iter()
            .filter(|r| r.status == RelayStatus::Queued)
            .count(),
        5
    );
}

#[test]
fn interrupted_or_failed_sends_are_not_replayed_and_old_records_are_not_queued() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    core.settings.dry_run = false;
    reserve(&mut core, "dwarf", "Version one", 0);
    reserve(&mut core, "other", "Version two", 0);
    let mut actions = Vec::new();
    core.drain_relays(
        1,
        |_, _| Target::Ready,
        |a| {
            actions.push(a);
            actions.len() as ActionId
        },
    );
    core.relay_done(&result(2, actions.pop().unwrap(), false), 2);
    let mut core = AppEnvoy::load(dir.path().into());
    assert!(
        core.relays()
            .iter()
            .all(|r| r.status == RelayStatus::Expired && r.notice_pending())
    );
    core.settings.dry_run = false;
    core.drain_relays(3, |_, _| Target::Ready, |_| panic!("uncertain delivery"));
    let old = json!({"records":[{"request":request("dwarf", "Old context"), "at_ms":0, "dry_run":false}]});
    std::fs::write(&core.relay_path, old.to_string()).unwrap();
    let old = AppEnvoy::load(dir.path().into());
    assert_eq!(old.relays()[0].status, RelayStatus::Recorded);
}

#[test]
fn storage_failure_refuses_acceptance_and_never_submits_a_send() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    core.settings.dry_run = false;
    core.relay_path = dir.path().into(); // cannot replace a directory with the queue file
    assert!(core.reserve_relay(request("dwarf", "Version one")).is_err());
    assert!(core.relays().is_empty());
    core.relays
        .reserve(request("dwarf", "Version one"), false, 0)
        .unwrap();
    core.drain_relays(1, |_, _| Target::Ready, |_| panic!("not durably reserved"));
    assert_eq!(core.relays()[0].status, RelayStatus::Queued);
}

#[test]
fn delivered_notice_and_inbox_report_the_same_receipt_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = AppEnvoy::load(dir.path().into());
    core.settings.dry_run = false;
    let id = reserve(&mut core, "dwarf", "Version one", 0);
    let mut sent = None;
    core.drain_relays(
        1,
        |_, _| Target::Ready,
        |a| {
            sent = Some(a);
            1
        },
    );
    core.relay_done(&result(1, sent.unwrap(), true), 2);
    let mut core = AppEnvoy::load(dir.path().into());
    core.handle = Some("envoy".into());
    let inbox = core
        .request(&EnvoyCommand {
            method: "envoy_inbox".into(),
            args: json!({}),
            origin: crate::review::mark::Origin {
                terminal_handle: Some("envoy".into()),
                ..Default::default()
            },
        })
        .unwrap();
    assert_eq!(inbox["relays"][0]["id"], id);
    assert_eq!(inbox["relays"][0]["status"], "delivered");
    assert_eq!(inbox["relays"][0]["completed_at_ms"], 2);
    let (action, _) = core.next_forward(3, &[]).unwrap();
    let Action::Send { input, .. } = action else {
        panic!()
    };
    assert!(
        input
            .text
            .unwrap()
            .contains(&format!("{id} to dwarf: delivered"))
    );
}
