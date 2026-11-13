//! The app side of agents asking the user a question (`ask`) and ending their own sessions
//! (`finish`): see [`crate::ask`] and [`crate::finish`].

use serde_json::{Value, json};

use super::control::plan_json;
use super::{StrongholdApp, now_ms};
use crate::ask::{AskRequest, PendingAsk};
use crate::close::{CloseOptions, ClosePlan, plan_close};
use crate::control::view::kind_name;
use crate::control::{ControlError, ErrorCode};
use crate::envoy::EnvoyIdentity;
use crate::finish::{CLOSE_DELAY_MS, FinishRequest, FinishedSession, clan_problems, clip};
use crate::model::{Node, NodeKind};
use crate::notify::agent::outcome_reply;
use crate::notify::{Incoming, Severity, Source, target_key};
use crate::review::mark::Origin;

/// Longest notification title built from a question or summary.
const TITLE_CHARS: usize = 100;

/// A self-finished terminal to close once its agent has had the reply.
pub(super) struct PendingClose {
    due_ms: i64,
    plan: ClosePlan,
    labels: Vec<String>,
}

impl StrongholdApp {
    /// The caller's node, from its Orca identity.
    pub(super) fn caller(&self, origin: &Origin) -> Option<&Node> {
        let agent = self.review_agent(origin)?;
        self.snapshot.as_ref()?.node(&agent.id)
    }

    /// The control API's `ask`: notifies the user of the question and shows the caller waiting on
    /// them until they answer, except the Envoy which keeps taking batches.
    pub(super) fn control_ask(&mut self, ask: AskRequest) -> Result<Value, ControlError> {
        let now = now_ms();
        let node = self.caller(&ask.origin).cloned();
        let envoy = envoy_caller(node.as_ref(), &ask.origin, self.envoy_core.envoy_handle());
        check_envoy_params(&ask, envoy, now)?;
        let path = crate::agent_reports::default_path();
        let recorded = if envoy {
            let report = question_report(node.as_ref(), &ask, now, Some(self.envoy_core.inbox()))
                .ok_or_else(|| {
                ControlError::invalid_params("Envoy question needs a caller identity")
            })?;
            let report = path
                .as_deref()
                .ok_or_else(|| std::io::Error::other("No report store"))
                .and_then(|path| {
                    self.notifications.record_envoy_question(
                        path,
                        report,
                        ask.replaces.as_deref(),
                        ask.deadline_ms,
                    )
                })
                .map_err(|e| {
                    if e.kind() == std::io::ErrorKind::InvalidInput {
                        ControlError::invalid_params(e.to_string())
                    } else {
                        ControlError::new(
                            ErrorCode::Unavailable,
                            format!("Could not save Envoy question: {e}"),
                        )
                    }
                })?;
            Some(report)
        } else {
            record_question_report(path.as_deref(), node.as_ref(), &ask, now);
            None
        };
        let (incoming, transient_wait) = prepare_ask(&mut self.asks, node.as_ref(), &ask, now);
        let waiting = transient_wait || recorded.is_some();
        let outcome = self.raise(incoming);
        if let (Some(path), Some(recorded)) = (path.as_deref(), &recorded) {
            let saved = crate::agent_reports::Store::open(path).and_then(|mut store| {
                if let Some(item) = store
                    .reports
                    .iter_mut()
                    .find(|r| r.id == recorded.id)
                    .and_then(|r| r.envoy.as_mut())
                    .filter(|e| Some(&e.revision) == recorded.envoy.as_ref().map(|e| &e.revision))
                {
                    item.notification_id = outcome.id();
                    store.save()?;
                }
                Ok(())
            });
            if let Err(error) = saved {
                log::warn!("saving Envoy question notification: {error}");
            }
        }
        if let Err(error) = self.attention.reload_reports() {
            log::warn!("refreshing question reports: {error}");
        }
        if waiting {
            self.overlays_changed = true;
            if let Some(node) = &node {
                self.notifications
                    .hold_cooldown(&target_key(&node.id, node.terminal_handle.as_deref()), now);
            }
        }
        self.publish_control_status();
        let quiet = self.whip_window.notifications().quiets(ask.severity);
        let shown = node.as_ref().map(|n| (n.id.as_str(), n.label.as_str()));
        let mut reply = outcome_reply(&outcome, ask.severity, shown, quiet);
        reply["waiting"] = json!(waiting);
        reply["nonblocking"] = json!(envoy);
        if let Some(report) = recorded {
            reply["item"] = json!(report.id);
        }
        Ok(reply)
    }

    /// The control API's `finish`: checks the clan's guards, then records the outcome,
    /// notifies the user and closes the caller's terminal shortly after replying. With `dry_run`
    /// only reports the caller's node and the problems.
    pub(super) fn control_finish(&mut self, req: FinishRequest) -> Result<Value, ControlError> {
        let now = now_ms();
        let node = self.caller(&req.origin).cloned().ok_or_else(|| {
            ControlError::not_found(
                "Stronghold can't tell which terminal you are (no Orca terminal identity that \
                 matches a node), so it can't close you",
            )
        })?;
        let open_prs: Vec<String> = self
            .review_rows(now)
            .into_iter()
            .filter(|r| r.agent.as_ref().is_some_and(|a| a.id == node.id))
            .filter(|r| !r.state.is_some_and(|s| s.is_gone()))
            .map(|r| r.url)
            .collect();
        let snapshot = self.snapshot.as_ref().ok_or_else(|| {
            ControlError::new(ErrorCode::Unavailable, "the app has no clan data yet")
        })?;
        let (refusal, problems) = clan_problems(&node, snapshot, &open_prs);
        let agent = json!({
            "id": node.id,
            "label": node.label,
            "kind": kind_name(node.kind),
            "terminal_handle": node.terminal_handle,
            "worktree": node.worktree_path,
            "branch": node.branch,
            "run_id": node.run_id,
        });
        if req.dry_run {
            return Ok(json!({
                "dry_run": true,
                "agent": agent,
                "refused": refusal,
                "problems": problems,
            }));
        }
        if let Some(reason) = refusal {
            return Err(ControlError::new(ErrorCode::Refused, reason));
        }
        if !problems.is_empty() && !req.force {
            return Err(ControlError::new(
                ErrorCode::Refused,
                format!("not finishing: {}", problems.join("; ")),
            ));
        }
        let terminals = self.data.as_ref().map_or(&[][..], |d| &d.terminals[..]);
        let plan = plan_close(&node, snapshot, terminals, CloseOptions::default());
        if let Some(reason) = &plan.refused {
            return Err(ControlError::new(ErrorCode::Refused, reason.clone()));
        }
        let labels = crate::ui::close::step_labels(&plan, Some(snapshot));
        let described = plan_json(&plan, &labels);

        let mut forced = req.forced.clone();
        forced.extend(problems);
        let record = FinishedSession {
            kind: Some(node.kind),
            node_id: node.id.to_string(),
            handle: node.terminal_handle.clone(),
            label: node.label.clone(),
            outcome: req.outcome,
            approval: req.approval.unwrap_or_default(),
            summary: req.summary.clone(),
            pr_url: req.pr_url.clone(),
            forced: forced.clone(),
            worktree_path: node.worktree_path.clone(),
            branch: node.branch.clone(),
            at_ms: now,
        };
        log::info!(
            "{} finished itself ({}): {}",
            node.label,
            req.outcome.name(),
            req.summary
        );
        self.finished.record(record.clone()).map_err(|e| {
            ControlError::new(
                ErrorCode::Refused,
                format!("Could not save finish history; session kept open: {e}"),
            )
        })?;
        let finish = crate::graveyard::FinishInfo {
            outcome: Some(req.outcome),
            summary: req.summary.clone(),
            pr_url: req.pr_url.clone(),
        };
        let cert = self.death_certificate(&node, crate::graveyard::Cause::Finished, Some(finish));
        self.embalmer.enqueue(cert.into_iter().collect(), now);
        clear_finished_reports(
            crate::agent_reports::default_path().as_deref(),
            &node,
            &req.origin,
        );
        self.remove_attention(&node.id);
        if let Some(handle) = &node.terminal_handle {
            self.asks.remove(handle);
        }
        self.finish_closes.push(PendingClose {
            due_ms: now + CLOSE_DELAY_MS,
            plan,
            labels,
        });
        self.overlays_changed = true;

        let severity = if forced.is_empty() {
            Severity::Info
        } else {
            Severity::Warn
        };
        let mut message = req.summary.clone();
        if let Some(wt) = &node.worktree_path {
            message.push_str(&format!("\nWorktree kept: {wt}"));
        }
        if !forced.is_empty() {
            message.push_str(&format!("\nLeft despite: {}", forced.join("; ")));
        }
        // The report notification covers a clean Lorekeeper finish.
        let reported = lorekeeper_reported(
            self.lorekeeper.session.saved.as_ref(),
            node.terminal_handle.as_deref(),
            &crate::claude::hook::data_dir(),
        );
        let inspector = node.kind == crate::model::NodeKind::Inspector;
        let outcome = if (reported || inspector) && forced.is_empty() {
            crate::notify::Outcome::Cooldown
        } else {
            self.raise(Incoming {
                report_badge: None,
                source: Source::Agent,
                severity,
                title: format!(
                    "{}: {}",
                    req.outcome.verb(),
                    clip(&req.summary, TITLE_CHARS)
                ),
                message,
                url: req.pr_url.clone(),
                target: Some(node.id.to_string()),
                sender: node.terminal_handle.clone(),
                agent_label: Some(node.label.clone()),
            })
        };
        self.publish_control_status();
        Ok(json!({
            "dry_run": false,
            "agent": agent,
            "finished": record,
            "closing_in_ms": CLOSE_DELAY_MS,
            "plan": described,
            "notification": outcome.name(),
        }))
    }

    /// Per frame: closes the self-finished terminals whose reply has had time to arrive.
    pub(super) fn run_finish_closes(&mut self) {
        if self.finish_closes.is_empty() {
            return;
        }
        let now = now_ms();
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.finish_closes)
            .into_iter()
            .partition(|c| c.due_ms <= now);
        self.finish_closes = later;
        for close in due {
            log::info!("closing self-finished session: {:?}", close.plan.steps);
            let ids: Vec<_> = close
                .plan
                .actions()
                .into_iter()
                .map(|a| self.actions.submit(a))
                .collect();
            self.close.started(close.plan, close.labels, &ids, now);
        }
    }
}

fn lorekeeper_reported(
    saved: Option<&crate::lorekeeper::session::Saved>,
    terminal: Option<&str>,
    data: &std::path::Path,
) -> bool {
    saved.is_some_and(|s| {
        s.handle
            .as_deref()
            .is_some_and(|h| !h.is_empty() && terminal == Some(h))
            && crate::lorekeeper::report::read(
                &data
                    .join("lorekeeper/reports")
                    .join(format!("{}.json", s.run_id)),
            )
            .is_ok_and(|r| r.run_id == s.run_id && Some(r.terminal.as_str()) == terminal)
    })
}

fn record_question_report(
    path: Option<&std::path::Path>,
    node: Option<&Node>,
    ask: &AskRequest,
    now: i64,
) {
    if let Some(path) = path
        && let Some(report) = question_report(node, ask, now, None)
        && let Err(error) =
            crate::agent_reports::Store::open(path).and_then(|mut store| store.accept(report))
    {
        log::warn!("saving question report: {error}");
    }
}

fn clear_finished_reports(path: Option<&std::path::Path>, node: &Node, origin: &Origin) {
    if let Some(path) = path
        && let Err(error) = crate::agent_reports::Store::open(path)
            .and_then(|mut store| store.finish_agent(node.id.as_str(), origin))
    {
        log::warn!("clearing finished agent reports: {error}");
    }
}

fn check_envoy_params(ask: &AskRequest, envoy: bool, now: i64) -> Result<(), ControlError> {
    if ask.envoy_only() && !envoy {
        return Err(ControlError::invalid_params(
            "thread, key, replaces and deadline are only supported for Envoy asks",
        ));
    }
    if ask.deadline_ms.is_some_and(|deadline| deadline <= now) {
        return Err(ControlError::invalid_params(
            "the deadline has passed; don't ask",
        ));
    }
    Ok(())
}

fn envoy_caller(node: Option<&Node>, origin: &Origin, handle: Option<&str>) -> bool {
    node.is_some_and(|n| n.kind == NodeKind::Envoy)
        || handle.is_some_and(|h| origin.terminal_handle.as_deref() == Some(h))
}

/// `envoy` carries the inbox that maps a reply ts to its thread root.
fn question_report(
    node: Option<&Node>,
    ask: &AskRequest,
    now: i64,
    envoy: Option<&crate::envoy::inbox::Inbox>,
) -> Option<crate::agent_reports::Report> {
    let mut report = crate::agent_reports::Report::for_node(
        "question",
        &ask.question,
        ask.url.as_deref(),
        ask.origin.clone(),
        node,
        now,
    )?;
    if let Some(inbox) = envoy {
        let mut item = crate::agent_reports::EnvoyItem::ask(ask, report.id.clone());
        item.rekey(&crate::agent_reports::envoy::asks::inbox_roots(inbox));
        report.envoy = Some(item);
        report.label = "Envoy".into();
    } else {
        report.from_ask = true;
    }
    Some(report)
}

/// Records the question separately from notification delivery so the inbox and node state
/// share the same caller identity.
pub(super) fn prepare_ask(
    asks: &mut crate::ask::Asks,
    node: Option<&Node>,
    ask: &AskRequest,
    now: i64,
) -> (Incoming, bool) {
    let mut message = ask.question.clone();
    if !ask.context.is_empty() {
        message = format!("{message}\n\n{}", ask.context);
    }
    let incoming = Incoming {
        report_badge: None,
        source: Source::Agent,
        severity: ask.severity,
        title: format!("Question: {}", clip(&ask.question, TITLE_CHARS)),
        message,
        url: ask.url.clone(),
        target: node
            .map(|n| n.id.to_string())
            .or_else(|| ask.origin.terminal_handle.clone()),
        sender: ask
            .origin
            .terminal_handle
            .clone()
            .or_else(|| ask.origin.pane_key.clone()),
        agent_label: node.map(|n| n.label.clone()),
    };
    let handle = node
        .filter(|n| n.kind != NodeKind::Envoy)
        .and_then(|n| n.terminal_handle.as_deref());
    if let Some(handle) = handle {
        asks.insert(
            handle,
            PendingAsk {
                question: ask.question.clone(),
                at_ms: now,
            },
        );
    }
    (incoming, handle.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::Asks;
    use crate::clan::ClanData;
    use crate::model::{ClanSnapshot, NodeId, NodeState};
    use crate::orca::Terminal;

    #[test]
    fn lorekeeper_finish_requires_a_matching_terminal_and_report() {
        let dir = tempfile::tempdir().unwrap();
        let mut saved = crate::lorekeeper::session::Saved {
            run_id: "00000000000000000001".into(),
            handle: None,
            mode: crate::lorekeeper::Mode::DryRun,
            snapshot: dir.path().join("snapshot"),
            started_ms: 0,
        };
        let reports = dir.path().join("lorekeeper/reports");
        std::fs::create_dir_all(&reports).unwrap();
        let report = crate::lorekeeper::report::Report {
            checked: 0,
            kept: 0,
            updated: 0,
            superseded: 0,
            merged: 0,
            deleted: 0,
            flagged: 0,
            dry_run: true,
            items: vec![],
        };
        let mut persisted =
            crate::lorekeeper::report::persist(&reports, &saved, "lorekeeper", report).unwrap();
        for (handle, terminal, expected) in [
            (None, None, false),
            (Some(""), Some(""), false),
            (None, Some("other"), false),
            (Some("lorekeeper"), None, false),
            (Some("lorekeeper"), Some("other"), false),
            (Some("lorekeeper"), Some("lorekeeper"), true),
        ] {
            saved.handle = handle.map(str::to_owned);
            assert_eq!(
                lorekeeper_reported(Some(&saved), terminal, dir.path()),
                expected,
                "{handle:?} / {terminal:?}"
            );
        }
        let path = reports.join(format!("{}.json", saved.run_id));
        std::fs::write(&path, "not json").unwrap();
        assert!(!lorekeeper_reported(
            Some(&saved),
            Some("lorekeeper"),
            dir.path()
        ));
        persisted.run_id = "different".into();
        crate::lorekeeper::write_json(&path, &persisted).unwrap();
        assert!(!lorekeeper_reported(
            Some(&saved),
            Some("lorekeeper"),
            dir.path()
        ));
        saved.run_id = "00000000000000000002".into();
        assert!(!lorekeeper_reported(
            Some(&saved),
            Some("lorekeeper"),
            dir.path()
        ));
    }

    #[test]
    fn only_envoy_questions_are_nonblocking() {
        let data = ClanData {
            terminals: vec![Terminal {
                handle: "t1".into(),
                connected: true,
                ..Terminal::default()
            }],
            ..ClanData::default()
        };
        let request = AskRequest {
            thread: None,
            key: None,
            replaces: None,
            deadline_ms: None,
            question: "May I proceed?".into(),
            context: String::new(),
            severity: Severity::Warn,
            url: None,
            origin: Origin {
                terminal_handle: Some("t1".into()),
                ..Origin::default()
            },
        };
        for kind in [
            NodeKind::Terminal,
            NodeKind::Worker,
            NodeKind::Coordinator,
            NodeKind::Attendant,
            NodeKind::Envoy,
        ] {
            let mut snapshot = ClanSnapshot::build(&data, 100);
            let node = snapshot
                .nodes
                .iter_mut()
                .find(|n| n.id == NodeId::terminal("t1"))
                .unwrap();
            node.kind = kind;
            let mut asks = Asks::new();
            let (_, waiting) = prepare_ask(&mut asks, Some(node), &request, 100);
            assert_eq!(waiting, kind != NodeKind::Envoy, "{kind:?}");
            assert!(
                question_report(
                    Some(node),
                    &request,
                    1,
                    (node.kind == NodeKind::Envoy).then_some(&Default::default())
                )
                .is_some()
            );
            snapshot.mark_waiting(&asks.waiting(&data, None));
            assert_eq!(
                snapshot.node(&NodeId::terminal("t1")).unwrap().state,
                if waiting {
                    NodeState::NeedsInput
                } else {
                    NodeState::Idle
                },
                "{kind:?}"
            );
        }
        let (_, waiting) = prepare_ask(&mut Asks::new(), None, &request, 100);
        assert!(!waiting);
    }
}

#[cfg(test)]
mod report_tests {
    use super::*;
    use crate::agent_reports::{Report, Store};

    fn request() -> AskRequest {
        AskRequest {
            thread: None,
            key: None,
            replaces: None,
            deadline_ms: None,
            question: "Which path?".into(),
            context: String::new(),
            severity: Severity::Warn,
            url: None,
            origin: Origin {
                terminal_handle: Some("agent".into()),
                ..Default::default()
            },
        }
    }
    fn node() -> Node {
        let data = crate::clan::ClanData {
            terminals: vec![crate::orca::Terminal {
                handle: "agent".into(),
                connected: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        crate::model::ClanSnapshot::build(&data, 0)
            .node(&crate::model::NodeId::terminal("agent"))
            .unwrap()
            .clone()
    }
    #[test]
    fn envoy_question_creates_a_durable_report() {
        let mut envoy = node();
        envoy.kind = NodeKind::Envoy;
        let report = question_report(Some(&envoy), &request(), 1, Some(&Default::default()));
        assert!(
            report.is_some(),
            "Envoy questions must persist independently of alerts"
        );
    }
    #[test]
    fn envoy_only_params_and_past_deadlines_are_refused() {
        let ask = |extra: serde_json::Value| {
            let mut params = json!({"question":"Deploy?", "origin":{"terminal_handle":"envoy"}});
            params
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            AskRequest::from_params(&params).unwrap()
        };
        let due = "2026-11-10T09:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        for extra in [
            json!({"thread":"C123:1791300000.000001"}),
            json!({"key":"REQ-1"}),
            json!({"replaces":"card"}),
            json!({"deadline":"2026-11-10T09:00:00Z"}),
        ] {
            assert!(
                check_envoy_params(&ask(extra.clone()), false, due - 1).is_err(),
                "{extra}"
            );
            assert!(check_envoy_params(&ask(extra), true, due - 1).is_ok());
        }
        let deadline = ask(json!({"deadline":"2026-11-10T10:00:00+01:00"}));
        assert_eq!(deadline.deadline_ms, Some(due));
        assert_eq!(
            AskRequest::from_params(&deadline.to_params()).unwrap(),
            deadline
        );
        for now in [due, due + 1] {
            let error = check_envoy_params(&deadline, true, now).unwrap_err();
            assert!(error.message.contains("deadline has passed"), "{now}");
        }
        assert!(check_envoy_params(&ask(json!({})), false, due).is_ok());
    }

    #[test]
    fn envoy_handle_identifies_question_before_snapshot_exists() {
        let ask = AskRequest::from_params(&json!({
            "question":"Deploy?", "thread":"C123:1791300000.000001",
            "origin":{"terminal_handle":"envoy"}
        }))
        .unwrap();
        let envoy = envoy_caller(None, &ask.origin, Some("envoy"));
        assert!(envoy);
        let report = question_report(None, &ask, 1, Some(&Default::default())).unwrap();
        assert!(report.envoy.is_some());
        assert!(!report.from_ask);
        assert_eq!(report.label, "Envoy");
        assert_eq!(report.node_id, "term:envoy");
        assert!(!envoy_caller(None, &ask.origin, Some("other")));
        assert!(!envoy_caller(None, &Origin::default(), None));
    }

    #[test]
    fn questions_still_notify_without_identity_or_with_invalid_report_urls() {
        let mut ask = request();
        ask.origin = Origin::default();
        assert!(question_report(None, &ask, 1, None).is_none());
        let mut asks = crate::ask::Asks::new();
        assert_eq!(
            prepare_ask(&mut asks, None, &ask, 1).0.message,
            ask.question
        );
        for url in [
            "https://",
            "https://a b",
            &format!("https://{}", "a".repeat(2000)),
        ] {
            let ask = AskRequest::from_params(
                &json!({"question":"Which?","url":url,"origin":request().origin}),
            )
            .unwrap();
            let report = question_report(Some(&node()), &ask, 1, None).unwrap();
            assert_eq!(report.url, None);
            assert!(report.from_ask);
            assert_eq!(
                prepare_ask(&mut asks, Some(&node()), &ask, 1)
                    .0
                    .url
                    .as_deref(),
                Some(url)
            );
        }
    }
    #[test]
    fn report_storage_failure_does_not_prevent_asking_or_finishing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reports.json");
        std::fs::write(&path, "corrupt").unwrap();
        let ask = request();
        record_question_report(Some(&path), Some(&node()), &ask, 1);
        let mut asks = crate::ask::Asks::new();
        assert!(prepare_ask(&mut asks, Some(&node()), &ask, 1).1);
        clear_finished_reports(Some(&path), &node(), &ask.origin);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "corrupt");
    }
    #[test]
    fn finishing_acknowledges_existing_reports_without_creating_a_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reports.json");
        let ask = request();
        record_question_report(Some(&path), Some(&node()), &ask, 1);
        let other = Report::new(
            &json!({"kind":"done","summary":"Other agent"}),
            Origin {
                terminal_handle: Some("other".into()),
                ..Default::default()
            },
            2,
        )
        .unwrap();
        Store::open(&path).unwrap().accept(other).unwrap();
        clear_finished_reports(Some(&path), &node(), &ask.origin);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.reports.len(), 2);
        assert!(store.reports[0].acknowledged);
        assert_eq!(store.reports[0].kind, "question");
        assert!(!store.reports[1].acknowledged);
    }
    #[test]
    fn question_report_truncates_once_and_uses_the_resolved_node() {
        let mut ask = request();
        ask.question = "x".repeat(600);
        let mut node = node();
        node.label = "Worker".into();
        let report = question_report(Some(&node), &ask, 1, None).unwrap();
        assert_eq!(report.summary.chars().count(), 500);
        assert_eq!(report.node_id, node.id.as_str());
        assert_eq!(report.label, "Worker");
        assert_eq!(report.notice().incoming(None).title, "? Worker");
    }
}
