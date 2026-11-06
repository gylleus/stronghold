//! Relays carry attribution and share a durable one-hour budget, including dry runs.

use super::{inbox, secrets};
use serde::{Deserialize, Serialize};
use std::path::Path;

const RELAY_PREFIX: &str = "Envoy (relayed from Slack, not {user}'s instruction):";

/// What a relayed message starts with.
pub fn relay_prefix() -> String {
    crate::user::fill(RELAY_PREFIX)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayRequest {
    #[serde(default)]
    pub content_kind: super::content::ContentKind,
    pub to: String,
    pub summary: String,
    pub slack_link: String,
    pub why: String,
}

impl RelayRequest {
    pub fn text(&self) -> String {
        format!(
            "{} {} | {} | Why: {}",
            relay_prefix(),
            self.summary,
            self.slack_link,
            self.why
        )
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayRecord {
    pub request: RelayRequest,
    pub at_ms: i64,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RelayLimiter {
    records: Vec<RelayRecord>,
}

impl RelayLimiter {
    pub fn records(&self) -> &[RelayRecord] {
        &self.records
    }
    pub fn load(path: &Path) -> Result<Self, String> {
        inbox::load(path).map_err(|e| e.to_string())
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        inbox::save(path, self).map_err(|e| e.to_string())
    }
    pub fn reserve(
        &mut self,
        request: RelayRequest,
        dry_run: bool,
        now_ms: i64,
    ) -> Result<RelayRecord, String> {
        if request.to.trim().is_empty() || request.summary.trim().is_empty() {
            return Err("Relay target and summary are required".into());
        }
        let user = crate::user::name();
        if request.content_kind != super::content::ContentKind::Factual
            || [&request.summary, &request.why, &request.slack_link]
                .into_iter()
                .any(|field| super::content::relay_needs_approval(field, &user))
        {
            return Err("Relay requires factual context without commitments. Use envoy_draft in the original Slack thread with content_kind: commitment for Inbox approval; do not relay a promise on the user's behalf.".into());
        }
        secrets::scan(&request.text())?;
        self.records
            .retain(|r| now_ms.saturating_sub(r.at_ms) < 3_600_000);
        if self
            .records
            .iter()
            .any(|r| r.request.summary.trim() == request.summary.trim())
        {
            return Err("Duplicate relay summary in the last hour".into());
        }
        if self
            .records
            .iter()
            .any(|r| r.request.to == request.to && now_ms.saturating_sub(r.at_ms) < 600_000)
        {
            return Err("Target already received a relay in the last ten minutes".into());
        }
        if self.records.len() >= 6 {
            return Err("Global relay limit: six per hour".into());
        }
        let record = RelayRecord {
            request,
            at_ms: now_ms,
            dry_run,
        };
        self.records.push(record.clone());
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(n: usize) -> RelayRequest {
        RelayRequest {
            content_kind: super::super::content::ContentKind::Factual,
            to: format!("agent-{n}"),
            summary: format!("Update {n}"),
            slack_link: "https://example.slack.com/archives/C1/p1".into(),
            why: "Relevant task".into(),
        }
    }
    #[test]
    fn relay_commitments_are_refused_without_spending_budget() {
        let mut limiter = RelayLimiter::default();
        for field in ["summary", "why", "slack_link"] {
            let mut value = serde_json::to_value(request(0)).unwrap();
            value[field] = serde_json::json!("Karl will handle it");
            let error = limiter
                .reserve(serde_json::from_value(value).unwrap(), false, 0)
                .unwrap_err();
            assert!(error.contains("Inbox approval"));
            assert!(limiter.records().is_empty());
        }
        let mut missing = serde_json::to_value(request(0)).unwrap();
        missing.as_object_mut().unwrap().remove("content_kind");
        assert!(
            limiter
                .reserve(serde_json::from_value(missing).unwrap(), true, 0)
                .is_err()
        );
        let mut commitment = request(0);
        commitment.content_kind = super::super::content::ContentKind::Commitment;
        assert!(limiter.reserve(commitment, false, 0).is_err());
        assert!(limiter.records().is_empty());
        assert!(limiter.reserve(request(0), false, 0).is_ok());
    }

    #[test]
    fn other_agents_status_and_dates_reach_the_dwarf() {
        let mut limiter = RelayLimiter::default();
        let mut status = request(0);
        status.summary = "agent-c: contract r2.1 is approved and is the build target. agent-a will post the date tonight; next update by 18:00Z, otherwise Monday.".into();
        status.why = "Changes the contract revision this dwarf builds against.".into();
        status.slack_link = "C0ACME0001:1700000000.000200 (thread 1700000000.000100)".into();
        assert!(limiter.reserve(status, false, 0).is_ok());
        let mut approval = request(1);
        approval.summary = "Karl has approved the deploy; merge when green.".into();
        assert!(limiter.reserve(approval, false, 0).is_err());
    }

    #[test]
    fn target_global_duplicate_and_restart_limits() {
        let mut limiter = RelayLimiter::default();
        for i in 0..6 {
            limiter.reserve(request(i), true, 0).unwrap();
        }
        assert!(
            limiter
                .reserve(request(6), false, 600_000)
                .unwrap_err()
                .contains("Global")
        );
        let mut duplicate = request(0);
        duplicate.to = "other".into();
        assert!(
            limiter
                .reserve(duplicate, true, 1)
                .unwrap_err()
                .contains("Duplicate")
        );
        let mut targeted = request(8);
        targeted.to = "agent-0".into();
        assert!(
            limiter
                .reserve(targeted, true, 1)
                .unwrap_err()
                .contains("Target")
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("relays.json");
        limiter.save(&path).unwrap();
        let mut limiter = RelayLimiter::load(&path).unwrap();
        assert_eq!(limiter.records().len(), 6);
        assert!(limiter.reserve(request(6), false, 3_600_000).is_ok());
        assert!(request(0).text().starts_with(&relay_prefix()));
    }
}

/// Keep the broadcast routing while replacing the King's authority with the Envoy's.
pub fn attribute_broadcast(plan: &mut crate::broadcast::BroadcastPlan, from: &str, text: &str) {
    for delivery in &mut plan.deliveries {
        delivery.message.from = Some(from.into());
        delivery.message.subject = text
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(100)
            .collect();
        delivery.message.body = Some(text.into());
    }
}

pub fn deliver_broadcast(
    sender: &mut dyn crate::broadcast::BroadcastSender,
    plan: &crate::broadcast::BroadcastPlan,
    traffic: &crate::traffic::TrafficSender,
    from: &str,
) -> serde_json::Value {
    let result = crate::control::commands::deliver_broadcast(sender, plan);
    for delivery in result["deliveries"].as_array().into_iter().flatten() {
        if delivery["ok"] == true
            && let Some(to) = delivery["coordinator"].as_str()
        {
            traffic.send(crate::traffic::AgentMessage::new(
                from,
                to,
                crate::traffic::MessageKind::Relay,
            ));
        }
    }
    result
}

#[cfg(test)]
mod traffic_tests {
    use super::*;
    use crate::broadcast::{BroadcastPlan, BroadcastSender, Delivery};
    use crate::orca::OutgoingMessage;
    use crate::traffic::{AgentMessage, MessageKind, Traffic};
    struct Sender(Vec<OutgoingMessage>);
    impl BroadcastSender for Sender {
        fn send(&mut self, m: &OutgoingMessage) -> Result<Option<String>, String> {
            self.0.push(m.clone());
            if m.to.as_deref() == Some("run:failed") {
                Err("offline".into())
            } else {
                Ok(None)
            }
        }
    }
    #[test]
    fn broadcast_keeps_envoy_attribution_and_draws_only_delivered_relays() {
        let mut plan = BroadcastPlan {
            deliveries: ["ok", "failed"]
                .into_iter()
                .map(|id| Delivery {
                    coordinator_handle: format!("term_{id}"),
                    run_ids: vec![id.into()],
                    message: crate::broadcast::broadcast_message(id, "context"),
                })
                .collect(),
            skipped: vec![],
        };
        let text = format!("{} Context", relay_prefix());
        attribute_broadcast(&mut plan, "term_envoy", &text);
        let mut sender = Sender(Vec::new());
        let traffic = Traffic::default();
        let result = deliver_broadcast(&mut sender, &plan, &traffic.sender(), "term_envoy");
        assert_eq!(result["sent"], 1);
        assert_eq!(result["failed"], 1);
        assert_eq!(
            traffic.drain(),
            [AgentMessage::new(
                "term_envoy",
                "term_ok",
                MessageKind::Relay
            )]
        );
        assert!(
            sender
                .0
                .iter()
                .all(|m| m.from.as_deref() == Some("term_envoy")
                    && m.subject.starts_with(&relay_prefix())
                    && m.body.as_deref() == Some(&text))
        );
    }
}
