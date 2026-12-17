//! Counts-only migration check. Requires an explicit copy, never the live data directory.
use std::{collections::HashSet, path::PathBuf};
use stronghold::{
    agent_reports,
    attention::{
        Entry,
        dismissals::Dismissals,
        needs::{self, NeedsInputs},
    },
    messages::Store,
    model::{ClanSnapshot, Node, NodeId, NodeKind, NodeState},
    ui::messages::model::{Model, merge_needs},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or("pass an isolated data copy")?,
    );
    if !dir.join(".messages-audit-copy").is_file() {
        return Err("missing explicit copy marker".into());
    }
    let roster: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("roster.json"))?)?;
    let mut snapshot = ClanSnapshot::default();
    for handle in roster.as_object().ok_or("roster object")?.keys() {
        snapshot.nodes.push(Node {
            id: NodeId::terminal(handle),
            kind: NodeKind::Terminal,
            label: "Dwarf".into(),
            terminal_handle: Some(handle.clone()),
            live: true,
            state: NodeState::Idle,
            status_summary: None,
            mission: None,
            run_id: None,
            task_id: None,
            dispatch_id: None,
            agent: None,
            worktree_path: None,
            branch: None,
            last_output_ms: None,
            preview: None,
            worker_state: None,
            dispatch_status: None,
            worker_terminal_state: None,
            released_at_ms: None,
            parked_at_ms: None,
        });
    }
    snapshot.add_king();
    let events = stronghold::history::History::new(&dir).read()?.events;
    let store = Store::new(&dir);
    store.import(&events)?;
    let reports = agent_reports::Store::open(&dir.join(agent_reports::FILE))?
        .reports
        .clone();
    let model = Model::from_snapshot(store.read()?).with_reports(
        events
            .into_iter()
            .filter_map(|e| e.report)
            .chain(reports.clone()),
    );
    let dismissals = Dismissals::load(&dir.join("needs-dismissals.json"))?;
    let entries: Vec<_> = reports
        .iter()
        .filter(|r| !r.acknowledged)
        .map(|r| Entry {
            node_id: r.node_id.clone(),
            handle: String::new(),
            label: "Dwarf".into(),
            slot: 0,
            queued_at_ms: r.at_ms,
            report: Some(r.clone()),
        })
        .collect();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64;
    let empty = Default::default();
    let before = needs::collect(
        &NeedsInputs {
            dismissals: &dismissals,
            drafts: &[],
            hidden_drafts: &empty,
            requests: &[],
            dismissed_requests: &empty,
            reports: &entries,
            asks: &Default::default(),
            snapshot: &snapshot,
            gates: vec![],
        },
        now,
    )
    .visible();
    let mut after = before.clone();
    merge_needs(&mut after, &model, Some(&snapshot), &dismissals, now);
    let after = after.visible();
    let keys = |s: &needs::NeedsSummary| {
        s.items
            .iter()
            .map(|i| i.key.clone())
            .collect::<HashSet<_>>()
    };
    let old = keys(&before);
    let new = keys(&after);
    let added = new.difference(&old).count();
    let removed = old.difference(&new).count();
    let legitimate = after
        .items
        .iter()
        .filter(|i| !old.contains(&i.key))
        .all(|i| {
            matches!(
                i.kind,
                needs::NeedsKind::Question | needs::NeedsKind::Blocked | needs::NeedsKind::Todo
            ) && i.dwarf.as_ref().is_some_and(|(id, _)| {
                snapshot
                    .nodes
                    .iter()
                    .any(|n| n.id.as_str() == id && n.live && !n.is_parked())
            })
        });
    println!(
        "before={} after={} unchanged={} additional_live_questions={} removed={} unexpected_additions={}",
        old.len(),
        new.len(),
        old.intersection(&new).count(),
        added,
        removed,
        usize::from(!legitimate)
    );
    for item in before.items.iter().filter(|i| !new.contains(&i.key)) {
        let source = item.report_id().and_then(|id| model.report_rules.get(id));
        println!(
            "removed_kind={:?} bot={} run_failure={} represented_in_store={} open_message={}",
            item.kind,
            source.is_some_and(|(r, _)| needs::is_bot_report(r)),
            source.is_some_and(|(r, _)| needs::is_run_failure(r)),
            item.report_id()
                .is_some_and(|id| model.reports.contains(id)),
            model
                .open
                .iter()
                .any(|m| m.report_id.as_deref() == item.report_id())
        );
    }
    assert_eq!(removed, 0, "existing visible items must survive");
    assert!(
        legitimate,
        "only previously hidden live questions may be added"
    );
    Ok(())
}
