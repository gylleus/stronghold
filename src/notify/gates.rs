//! One warning per new gate, linked to its coordinator or the King when it is gone.
use super::{Incoming, Severity, Source};
use crate::clan::ClanData;
use std::collections::BTreeSet;

/// Seen IDs survive resolution and restart so stale snapshots do not notify again.
pub fn new_gates(data: &ClanData, seen: &mut BTreeSet<String>) -> Vec<Incoming> {
    data.gates
        .values()
        .flatten()
        .filter(|g| g.pending())
        .filter_map(|gate| {
            let coordinator = data
                .effective_coordinator(&gate.run_id)
                .unwrap_or_else(|| crate::model::NodeId::king().0);
            if !seen.insert(gate.id.clone()) {
                return None;
            }
            let task = data
                .tasks
                .get(&gate.run_id)
                .into_iter()
                .flatten()
                .find(|t| t.id == gate.task_id)
                .map_or(gate.task_id.as_str(), |t| t.label());
            Some(
                Incoming::new(
                    Source::DecisionGate,
                    Severity::Warn,
                    "Decision needed",
                    &format!("{task}: {}\nRun {}", gate.question, gate.run_id),
                )
                .with_target(coordinator),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn once_per_gate_even_after_disappearing_and_restarting() {
        let mut data = ClanData::default();
        let gates = crate::orca::gates::parse_gate_list(include_bytes!(
            "../../tests/fixtures/orca/gate_list.json"
        ))
        .unwrap();
        let run = gates[0].run_id.clone();
        data.terminals.push(crate::orca::Terminal {
            handle: "coordinator".into(),
            ..Default::default()
        });
        data.runs.push(crate::orca::Run {
            id: run.clone(),
            coordinator_handle: Some("coordinator".into()),
            ..Default::default()
        });
        data.gates.insert(run.clone(), gates.clone());
        let mut seen = BTreeSet::new();
        let first = new_gates(&data, &mut seen);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].target.as_deref(), Some("coordinator"));
        assert_eq!(first[0].severity, Severity::Warn);
        assert!(new_gates(&data, &mut seen).is_empty());
        data.gates.clear();
        assert!(new_gates(&data, &mut seen).is_empty());
        let saved = serde_json::to_string(&seen).unwrap();
        let mut seen = serde_json::from_str(&saved).unwrap();
        data.gates.insert(run.clone(), gates);
        assert!(new_gates(&data, &mut seen).is_empty());
        let mut second = data.gates[&run][0].clone();
        second.id = "new_gate".into();
        data.gates.get_mut(&run).unwrap().push(second);
        let second = new_gates(&data, &mut seen);
        assert_eq!(second.len(), 1);
        let mut center = super::super::NotificationCenter::default();
        for notice in [first[0].clone(), second[0].clone()] {
            assert!(matches!(
                center.dispatch(notice, &super::super::NotifySettings::default(), 0),
                super::super::Outcome::Delivered { .. }
            ));
        }
        data.terminals.clear();
        assert_eq!(
            new_gates(&data, &mut BTreeSet::new())[0].target.as_deref(),
            Some("king")
        );
    }
}
