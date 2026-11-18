//! Role-owned attention items and answers waiting for the Envoy's next empty prompt.

use super::{Report, Store};
use crate::{ask::AskRequest, notify::Severity};
use serde::{Deserialize, Serialize};
use std::io;

pub mod asks;
pub mod items;
pub use asks::{AskMeta, EnvoyAsks, ExpiredAsk, ExpiryReason};
pub use items::{EnvoyDraftItem, EnvoyStuckItem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvoyItemKind {
    Ask,
    Draft,
    Stuck,
}

impl EnvoyItemKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Draft => "draft",
            Self::Stuck => "stuck",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvoyItem {
    pub kind: EnvoyItemKind,
    pub key: String,
    pub thread: Option<String>,
    pub severity: Severity,
    pub revision: String,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub payload_ref: Option<String>,
    #[serde(default)]
    pub notification_id: Option<u64>,
    #[serde(default)]
    pub answer: Option<EnvoyAnswer>,
    /// Written by the app when the user answers; absent legacy answers convey no grant.
    #[serde(default)]
    pub answer_at_ms: Option<i64>,
    #[serde(default)]
    pub superseded_answer: bool,
    #[serde(default)]
    pub drafts: Vec<EnvoyDraftItem>,
    #[serde(default)]
    pub stuck: Option<EnvoyStuckItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvoyAnswer {
    pub answer: String,
    pub text: String,
}

impl EnvoyItem {
    /// Key precedence: the thread (canonical spelling), the caller's `key`, then this ask
    /// alone. A reply ts maps to its root through [`EnvoyItem::rekey`].
    pub fn ask(ask: &AskRequest, revision: String) -> Self {
        let thread = ask
            .thread
            .clone()
            .or_else(|| {
                crate::envoy::requests::Thread::from_link(ask.url.as_deref()?)
                    .ok()
                    .map(|thread| thread.key())
            })
            .and_then(|thread| asks::canonical_thread(&thread, &asks::no_roots));
        Self {
            kind: EnvoyItemKind::Ask,
            key: thread
                .clone()
                .or_else(|| ask.key.as_ref().map(|key| format!("key:{key}")))
                .unwrap_or_else(|| format!("ask:{revision}")),
            thread,
            severity: ask.severity,
            revision,
            context: ask.context.clone(),
            payload_ref: None,
            notification_id: None,
            answer: None,
            answer_at_ms: None,
            superseded_answer: false,
            drafts: Vec::new(),
            stuck: None,
        }
    }
}

/// An Envoy ask report as `ask_user` records it; `extra` adds ask params.
#[cfg(test)]
pub(crate) fn ask_report(question: &str, extra: serde_json::Value, at: i64) -> Report {
    let mut params =
        serde_json::json!({"question": question, "origin": {"terminal_handle": "envoy"}});
    params
        .as_object_mut()
        .expect("params object")
        .extend(extra.as_object().expect("extra object").clone());
    let ask = AskRequest::from_params(&params).expect("valid ask");
    let mut report = Report::new(
        &serde_json::json!({"kind": "question", "summary": question}),
        ask.origin.clone(),
        at,
    )
    .expect("valid report");
    report.envoy = Some(EnvoyItem::ask(&ask, report.id.clone()));
    report
}

impl Report {
    pub fn answer_line(&self, user: &str, note: Option<&str>) -> Option<String> {
        let item = self.envoy.as_ref()?;
        let answer = item.answer.as_ref()?;
        Some(format!(
            "Envoy answer from {user}: {}",
            serde_json::json!({
                "item": self.id, "thread": item.thread,
                "question": self.summary.chars().take(crate::ask::MAX_QUESTION_CHARS).collect::<String>(),
                "context": item.context.chars().take(crate::ask::MAX_CONTEXT_CHARS).collect::<String>(),
                "note": note,
                "answer": answer.answer, "text": answer.text,
            })
        ))
    }
}

impl Store {
    /// A thread keeps its card identity; its revision protects a newer ask from late delivery.
    pub fn upsert_envoy(&mut self, report: Report) -> io::Result<(Report, Vec<u64>)> {
        self.upsert_ask(report, None, None)
    }

    /// The `replaces` card, then open cards with the same key oldest first, fold into this ask.
    /// Returns the saved ask and the alerts of the cards it replaced.
    pub fn upsert_ask(
        &mut self,
        report: Report,
        replaces: Option<&str>,
        deadline_ms: Option<i64>,
    ) -> io::Result<(Report, Vec<u64>)> {
        let key = report.envoy.as_ref().expect("Envoy item").key.clone();
        let replaced = replaces
            .map(|id| {
                self.reports
                    .iter()
                    .position(|r| r.id == id && asks::is_open_ask(r))
                    .ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "replaces must name an open Envoy ask",
                        )
                    })
            })
            .transpose()?;
        let mut targets: Vec<usize> = (0..self.reports.len())
            .filter(|&i| {
                Some(i) != replaced
                    && !self.reports[i].acknowledged
                    && self.reports[i].envoy.as_ref().is_some_and(|e| e.key == key)
            })
            .collect();
        targets.sort_by_key(|&i| self.reports[i].at_ms);
        targets.splice(0..0, replaced);
        let previous: Vec<Report> = targets.iter().map(|&i| self.reports[i].clone()).collect();
        for &i in &targets {
            self.reports[i].acknowledged = true;
        }
        self.archive()?;
        self.reports
            .retain(|r| !previous.iter().any(|p| p.id == r.id));
        self.asks.meta.insert(
            report.id.clone(),
            AskMeta {
                deadline_ms,
                ..AskMeta::at(report.at_ms)
            },
        );
        let mut cards = previous;
        cards.push(report);
        let (report, alerts) = self.fold(cards);
        self.reports.push(report.clone());
        self.save()?;
        Ok((report, alerts))
    }

    pub fn queue_envoy_answer(
        &mut self,
        id: &str,
        revision: &str,
        answer: EnvoyAnswer,
        now: i64,
    ) -> io::Result<()> {
        if !matches!(
            answer.answer.as_str(),
            "yes" | "no" | "draft_reply" | "ignore" | "text"
        ) || answer.text.chars().count() > 4000
            || (answer.answer == "text" && answer.text.trim().is_empty())
        {
            return Err(io::Error::other(
                "Answer must be yes, no, draft_reply, ignore or text (up to 4000 characters)",
            ));
        }
        let item = self
            .reports
            .iter_mut()
            .find(|r| r.id == id && !r.acknowledged)
            .and_then(|r| r.envoy.as_mut())
            .filter(|e| e.revision == revision && e.kind == EnvoyItemKind::Ask)
            .ok_or_else(|| io::Error::other("This question changed; read its latest version"))?;
        if item.answer.is_none() {
            item.answer = Some(answer);
            item.answer_at_ms = Some(now);
            item.superseded_answer = false;
            self.note_answer(id, now);
            self.save()?;
        }
        Ok(())
    }

    pub fn close_envoy_item(&mut self, id: &str, revision: &str) -> io::Result<()> {
        if let Some(report) = self
            .reports
            .iter_mut()
            .find(|r| r.id == id && r.envoy.as_ref().is_some_and(|e| e.revision == revision))
        {
            if report
                .envoy
                .as_ref()
                .is_none_or(|item| item.kind != EnvoyItemKind::Ask)
            {
                return Err(io::Error::other(
                    "Resolve this item through its draft or delivery controls",
                ));
            }
            report.acknowledged = true;
            self.archive()?;
            if let Some(report) = self.reports.iter_mut().find(|r| r.id == id)
                && !report.envoy.as_ref().expect("Envoy item").drafts.is_empty()
            {
                items::show_drafts(report);
            } else {
                self.reports.retain(|r| r.id != id);
            }
            // A draft card left under this id is no longer the ask.
            self.asks.meta.remove(id);
            self.save()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        attention::AttentionQueue,
        model::{ClanSnapshot, NodeId, NodeKind, NodeState},
        review::Origin,
    };
    use serde_json::json;

    fn report(question: &str, thread: Option<&str>, url: Option<&str>, now: i64) -> Report {
        let ask = AskRequest::from_params(&json!({"question":question, "thread":thread, "url":url,
            "origin":{"terminal_handle":"old"}}))
        .unwrap();
        let mut report = Report::new(
            &json!({"kind":"question", "summary":question}),
            ask.origin.clone(),
            now,
        )
        .unwrap();
        report.envoy = Some(EnvoyItem::ask(&ask, report.id.clone()));
        report
    }

    #[test]
    fn thread_keys_use_explicit_root_permalink_query_or_independent_ask() {
        let link =
            "https://team.slack.com/archives/C123/p1791300000000001?thread_ts=1791200000.000002";
        for (explicit, url, expected) in [
            (
                Some("C999:1791100000.000001"),
                Some(link),
                Some("C999:1791100000.000001"),
            ),
            (None, Some(link), Some("C123:1791200000.000002")),
            (
                None,
                Some("https://team.slack.com/archives/C123/p1791300000000001"),
                Some("C123:1791300000.000001"),
            ),
            (None, Some("https://example.com/doc"), None),
            (None, None, None),
        ] {
            let r = report("Which?", explicit, url, 1);
            assert_eq!(r.envoy.as_ref().unwrap().thread.as_deref(), expected);
        }
        assert_ne!(
            report("Which?", None, None, 1).envoy.unwrap().key,
            report("Which?", None, None, 1).envoy.unwrap().key
        );
        for thread in ["", "C123", "C123:nope", "bad:1791300000.000001", "C123:1x"] {
            assert!(
                AskRequest::from_params(&json!({"question":"Which?", "thread":thread})).is_err()
            );
        }
    }

    #[test]
    fn thread_upsert_keeps_siblings_and_retires_old_answer_and_alert() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(super::super::FILE);
        let mut first = report("Old?", Some("C123:1791300000.000001"), None, 1);
        first.envoy.as_mut().unwrap().notification_id = Some(41);
        let original_id = first.id.clone();
        let revision = first.envoy.as_ref().unwrap().revision.clone();
        let mut store = Store::open(&path).unwrap();
        store.accept(first).unwrap();
        store
            .accept(report("Other?", Some("C123:1791300000.000002"), None, 2))
            .unwrap();
        store
            .queue_envoy_answer(
                &original_id,
                &revision,
                EnvoyAnswer {
                    answer: "yes".into(),
                    text: String::new(),
                },
                0,
            )
            .unwrap();
        let (new, old_alert) = store
            .upsert_envoy(report("Newest?", Some("C123:1791300000.000001"), None, 3))
            .unwrap();
        assert_eq!(new.id, original_id);
        assert_eq!(old_alert, [41]);
        assert_eq!(store.reports.len(), 2);
        assert_eq!(new.summary, "Newest?");
        assert_ne!(new.envoy.as_ref().unwrap().revision, revision);
        assert!(new.envoy.as_ref().unwrap().answer.is_none());
        assert!(new.envoy.as_ref().unwrap().superseded_answer);
        assert!(
            store
                .queue_envoy_answer(
                    &original_id,
                    &revision,
                    EnvoyAnswer {
                        answer: "no".into(),
                        text: String::new()
                    },
                    0,
                )
                .is_err()
        );
        store.close_envoy_item(&original_id, &revision).unwrap();
        assert!(store.reports.iter().all(|r| !r.acknowledged));
        store
            .queue_envoy_answer(
                &original_id,
                &new.envoy.as_ref().unwrap().revision,
                EnvoyAnswer {
                    answer: "no".into(),
                    text: String::new(),
                },
                0,
            )
            .unwrap();
        assert!(
            !store
                .reports
                .iter()
                .find(|r| r.id == original_id)
                .unwrap()
                .envoy
                .as_ref()
                .unwrap()
                .superseded_answer
        );
        store
            .close_envoy_item(&original_id, &new.envoy.as_ref().unwrap().revision)
            .unwrap();
        assert_eq!(store.reports.iter().filter(|r| !r.acknowledged).count(), 1);
    }

    #[test]
    fn old_report_writer_cannot_strip_envoy_items_or_answers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(super::super::FILE);
        let item = report("Deploy?", Some("C123:1791300000.000001"), None, 1);
        let id = item.id.clone();
        let revision = item.envoy.as_ref().unwrap().revision.clone();
        let expected;
        {
            let mut store = Store::open(&path).unwrap();
            store.accept(item).unwrap();
            store
                .queue_envoy_answer(
                    &id,
                    &revision,
                    EnvoyAnswer {
                        answer: "yes".into(),
                        text: "Friday".into(),
                    },
                    0,
                )
                .unwrap();
            expected = store.reports[0].clone();
            store
                .accept(
                    Report::new(
                        &json!({"kind":"done", "summary":"Worker finished"}),
                        Origin {
                            terminal_handle: Some("worker".into()),
                            ..Default::default()
                        },
                        2,
                    )
                    .unwrap(),
                )
                .unwrap();
        }
        let mut old: Vec<serde_json::Value> = crate::envoy::inbox::load(&path).unwrap();
        for report in &mut old {
            report.as_object_mut().unwrap().remove("envoy");
        }
        assert_eq!(old.len(), 1);
        old[0]["summary"] = json!("Updated by an older MCP process");
        crate::envoy::inbox::save(&path, &old).unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(store.reports.len(), 2);
        assert!(store.reports.contains(&expected));
        assert!(
            store
                .reports
                .iter()
                .any(|r| r.summary == "Updated by an older MCP process")
        );
    }

    #[test]
    fn legacy_answer_without_timestamp_loads_without_decision_authority() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reports.json");
        let mut value =
            serde_json::to_value(report("Deploy?", Some("C123:1791300000.000001"), None, 1))
                .unwrap();
        value["envoy"]["answer"] = json!({"answer":"yes","text":"Friday"});
        value["envoy"]
            .as_object_mut()
            .unwrap()
            .remove("answer_at_ms");
        crate::envoy::inbox::save(&path, &vec![value]).unwrap();
        let loaded = Store::open(&path).unwrap();
        let item = loaded.reports[0].envoy.as_ref().unwrap();
        assert_eq!(item.answer.as_ref().unwrap().answer, "yes");
        assert_eq!(item.answer_at_ms, None);
    }

    #[test]
    fn migrates_legacy_items_and_prefers_separate_copy_after_interrupted_migration() {
        for duplicated in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("reports.json");
            let item = report("Deploy?", Some("C123:1791300000.000001"), None, 1);
            crate::envoy::inbox::save(&path, &vec![item.clone()]).unwrap();
            let mut expected = item;
            if duplicated {
                expected.envoy.as_mut().unwrap().answer = Some(EnvoyAnswer {
                    answer: "yes".into(),
                    text: "Friday".into(),
                });
                crate::envoy::inbox::save(
                    &path.with_file_name("envoy-items.json"),
                    &vec![expected.clone()],
                )
                .unwrap();
            }
            let mut store = Store::open(&path).unwrap();
            assert_eq!(store.reports, vec![expected.clone()]);
            let plain: Vec<Report> = crate::envoy::inbox::load(&path).unwrap();
            assert!(plain.is_empty());
            store
                .close_envoy_item(&expected.id, &expected.envoy.as_ref().unwrap().revision)
                .unwrap();
            drop(store);
            assert!(Store::open(&path).unwrap().reports.is_empty());
        }
    }

    #[test]
    fn role_items_survive_every_agent_lifecycle_path() {
        for operation in ["report", "acknowledge", "finish", "close"] {
            let dir = tempfile::tempdir().unwrap();
            let mut store = Store::open(&dir.path().join(super::super::FILE)).unwrap();
            let item = report("Wait?", Some("C123:1791300000.000001"), None, 1);
            let id = item.id.clone();
            store.accept(item).unwrap();
            let origin = Origin {
                terminal_handle: Some("old".into()),
                ..Default::default()
            };
            match operation {
                "report" => store
                    .accept(
                        Report::new(&json!({"kind":"done","summary":"Done"}), origin, 2).unwrap(),
                    )
                    .unwrap(),
                "acknowledge" => store.acknowledge_agent("term:old", &origin).unwrap(),
                "finish" => store.finish_agent("term:old", &origin).unwrap(),
                _ => store
                    .acknowledge_closed(&["old".into()], None, None)
                    .unwrap(),
            }
            assert!(
                store.reports.iter().any(|r| r.id == id && !r.acknowledged),
                "{operation}"
            );
        }
    }

    #[test]
    fn items_and_answers_survive_reads_prompts_restart_and_rebind_to_current_envoy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(super::super::FILE);
        let first = report("Choose?", Some("C123:1791300000.000001"), None, 1);
        let id = first.id.clone();
        let revision = first.envoy.as_ref().unwrap().revision.clone();
        Store::open(&path).unwrap().accept(first).unwrap();
        let queue_path = dir.path().join(crate::attention::FILE);
        let mut queue = AttentionQueue::load(queue_path.clone());
        assert!(!queue.acknowledge(&NodeId::terminal("old")));
        queue
            .answer_envoy(
                &id,
                &revision,
                EnvoyAnswer {
                    answer: "text".into(),
                    text: "Use option B".into(),
                },
                0,
            )
            .unwrap();
        let mut data = crate::clan::ClanData::default();
        for handle in [None, Some("new"), Some("newer")] {
            data.terminals = handle
                .into_iter()
                .map(|h| crate::orca::Terminal {
                    handle: h.into(),
                    connected: true,
                    last_output_at: Some(crate::orca::Timestamp::Millis(1_000_000)),
                    ..Default::default()
                })
                .collect();
            let mut snapshot = ClanSnapshot::build(&data, 1_000_000);
            for node in &mut snapshot.nodes {
                if node.terminal_handle.is_some() {
                    node.kind = NodeKind::Envoy;
                }
            }
            queue = AttentionQueue::load(queue_path.clone());
            queue.refresh_reports(&data, &snapshot, None).unwrap();
            let entries = queue.ordered_entries();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].handle, handle.unwrap_or_default());
            assert!(!entries[0].report.as_ref().unwrap().from_ask);
            assert_eq!(
                entries[0]
                    .report
                    .as_ref()
                    .unwrap()
                    .envoy
                    .as_ref()
                    .unwrap()
                    .answer
                    .as_ref()
                    .unwrap()
                    .text,
                "Use option B"
            );
            snapshot.apply_reports(entries);
            if let Some(handle) = handle {
                assert_eq!(
                    snapshot.node(&NodeId::terminal(handle)).unwrap().state,
                    NodeState::NeedsInput
                );
            } else {
                assert_eq!(entries[0].node_id, "role:envoy");
            }
        }
    }

    #[test]
    fn urgent_items_sort_first_and_attention_output_exposes_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(super::super::FILE);
        let mut urgent = report("Urgent?", None, None, 1);
        urgent.envoy.as_mut().unwrap().severity = Severity::Urgent;
        Store::open(&path).unwrap().accept(urgent.clone()).unwrap();
        Store::open(&path)
            .unwrap()
            .accept(report("Newer?", None, None, 2))
            .unwrap();
        let queue = AttentionQueue::load(dir.path().join(crate::attention::FILE));
        assert_eq!(
            queue.ordered_entries()[0].report.as_ref().unwrap().id,
            urgent.id
        );
        let mut view = crate::control::view::StatusView::default();
        view.set_attention_queue(&queue);
        let output = serde_json::to_value(&view.attention_queue).unwrap();
        assert_eq!(output["reports"][0]["item_id"], urgent.id);
        assert_eq!(output["reports"][0]["envoy"]["kind"], "ask");
        assert_eq!(output["reports"][0]["envoy"]["severity"], "urgent");
    }
}
