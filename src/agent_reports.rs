//! Durable reports to Karl, shared by the app and offline MCP processes.

use crate::{control::protocol::Params, review::mark::Origin};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub const FILE: &str = "agent-reports.json";
/// Report age under which an acknowledged report still blocks an unchanged repeat.
const REPEAT_WINDOW_MS: i64 = 2 * 60 * 60 * 1000;
pub const ENVOY_FILE: &str = "envoy-items.json";
pub mod envoy;
pub use envoy::{
    AskMeta, EnvoyAnswer, EnvoyAsks, EnvoyItem, EnvoyItemKind, ExpiredAsk, ExpiryReason,
};
pub const RULES: &str = "Report to {user} when the work is done, they must decide or act, or you are blocked. Line 1 (at most 100 characters, about 15 words) says what {user} must do or what is now true; add at most 3 short lines and one url, with no hashes, internal ids or test counts. One report per event: it notifies them even while Stronghold is offline and stays on your node until acknowledged or replaced; an unchanged repeat is refused. For a credential or setup step use todo with the exact command, link or step in action (action_type: command for a shell command), then wait without polling for Done. A question you wait on goes through ask_user.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub id: String,
    pub at_ms: i64,
    pub kind: String,
    pub summary: String,
    pub url: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub action_type: Option<String>,
    #[serde(default)]
    pub snoozed_until_ms: Option<i64>,
    pub origin: Origin,
    pub node_id: String,
    pub label: String,
    pub acknowledged: bool,
    #[serde(default)]
    pub from_ask: bool,
    /// Fingerprints of agent-injected decisions. A CLI may echo these as human
    /// prompts even after an app restart. Never store the sender's message.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agent_inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envoy: Option<EnvoyItem>,
}

impl Report {
    pub fn new(args: &Value, origin: Origin, now: i64) -> Result<Self, String> {
        let p = Params::new(args);
        let summary = p.required_str("summary").map_err(|e| e.message)?.trim();
        if summary.is_empty() {
            return Err("summary is empty".into());
        }
        // App-built reports' cap; agent summaries are held to plain_words::REPORT first.
        if summary.chars().count() > 500 {
            return Err("summary must contain at most 500 characters".into());
        }
        let kind = p.required_str("kind").map_err(|e| e.message)?;
        if !matches!(kind, "done" | "question" | "blocked" | "todo") {
            return Err("kind must be done, question, blocked or todo".into());
        }
        let action = p.str("action").map_err(|e| e.message)?;
        let action_type = p.str("action_type").map_err(|e| e.message)?;
        if kind == "todo" {
            if action.is_none_or(|a| {
                a.trim().is_empty()
                    || a.chars().count() > 4000
                    || a.chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
            }) {
                return Err("todo action must contain 1–4000 characters without terminal control characters".into());
            }
            if action_type.is_some_and(|t| !matches!(t, "command" | "link" | "step")) {
                return Err("action_type must be command, link or step".into());
            }
        } else if action.is_some() || action_type.is_some() {
            return Err("action and action_type are only for todo reports".into());
        }
        let url = p.str("url").map_err(|e| e.message)?.map(str::trim);
        if url.is_some_and(|u| !valid_url(u)) {
            return Err(
                "url must be an http(s) link or local file path of at most 2000 characters".into(),
            );
        }
        let node_id = if let Some(h) = &origin.terminal_handle {
            format!("term:{h}")
        } else if let Some(p) = &origin.pane_key {
            format!("report:pane:{p}")
        } else if let Some(t) = &origin.tab_id {
            format!("report:tab:{t}")
        } else {
            return Err(
                "report_to_karl needs the caller's Orca terminal, pane or tab identity".into(),
            );
        };
        Ok(Self {
            id: crate::chat::session::new_uuid(),
            at_ms: now,
            kind: kind.into(),
            summary: summary.into(),
            url: url.map(str::to_owned),
            action: action.map(str::to_owned),
            action_type: action_type.map(str::to_owned),
            snoozed_until_ms: None,
            origin,
            node_id,
            label: "Dwarf".into(),
            acknowledged: false,
            from_ask: false,
            agent_inputs: Vec::new(),
            envoy: None,
        })
    }

    pub fn for_node(
        kind: &str,
        summary: &str,
        url: Option<&str>,
        origin: Origin,
        node: Option<&crate::model::Node>,
        now: i64,
    ) -> Option<Self> {
        let mut report = Self::new(
            &serde_json::json!({
                "kind": kind,
                "summary": summary.chars().take(500).collect::<String>(),
                "url": url.map(str::trim).filter(|u| valid_url(u)),
            }),
            origin,
            now,
        )
        .ok()?;
        if let Some(node) = node {
            report.node_id = node.id.to_string();
            report.label = crate::model::label::display_label(&node.label)
                .unwrap_or("Dwarf")
                .into();
        }
        Some(report)
    }

    pub fn badge(&self) -> &'static str {
        match self.kind.as_str() {
            "todo" => "☐",
            "question" => "?",
            "blocked" => "!",
            _ => "✓",
        }
    }
    pub fn is_todo(&self) -> bool {
        self.kind == "todo"
    }
    pub fn snoozed(&self, now: i64) -> bool {
        self.snoozed_until_ms.is_some_and(|until| until > now)
    }
    pub fn command(&self) -> Option<&str> {
        (self.is_todo() && self.action_type.as_deref() == Some("command"))
            .then_some(self.action.as_deref())
            .flatten()
    }
    pub fn completion_message(&self) -> String {
        format!(
            "Karl did it: {} — {}",
            self.summary,
            self.action.as_deref().unwrap_or_default()
        )
    }
    pub fn needs_input(&self) -> bool {
        self.kind != "done"
    }
    /// Same sender or node; Envoy items are never replaced.
    fn replaces(&self, other: &Report) -> bool {
        other.envoy.is_none() && (other.sender() == self.sender() || other.node_id == self.node_id)
    }
    fn sender(&self) -> Option<&str> {
        self.origin
            .terminal_handle
            .as_deref()
            .or(self.origin.pane_key.as_deref())
            .or(self.origin.tab_id.as_deref())
    }
    pub fn notice(&self) -> crate::notify::agent::AgentNotice {
        let mut notice = crate::notify::agent::AgentNotice::new(
            self.badge(),
            Some(&self.summary),
            Some(if self.needs_input() { "warn" } else { "info" }),
            self.url.as_deref(),
            None,
            self.origin.clone(),
        )
        .expect("validated report");
        notice.report_badge = Some(self.badge().into());
        notice.agent_label = Some(self.label.clone());
        notice
    }
}

/// Lowercase, single-spaced, without trailing punctuation.
fn normalized(text: &str) -> String {
    crate::prompt::prose(text)
        .to_lowercase()
        .trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace())
        .to_owned()
}

fn valid_url(url: &str) -> bool {
    url.chars().count() <= 2000
        && !url.chars().any(char::is_control)
        && crate::links::resolve(url, None).is_some()
}

pub fn default_path() -> Option<PathBuf> {
    (!cfg!(test)).then(|| crate::claude::hook::data_dir().join(FILE))
}

pub struct Store {
    path: PathBuf,
    _lock: File,
    pub reports: Vec<Report>,
    pub asks: envoy::asks::EnvoyAsks,
    /// As on disk, so a save that didn't change asks leaves the file to the build that wrote it.
    asks_saved: std::cell::RefCell<envoy::asks::EnvoyAsks>,
}
impl Store {
    pub fn open(path: &Path) -> io::Result<Self> {
        fs::create_dir_all(
            path.parent()
                .ok_or_else(|| io::Error::other("report store has no parent"))?,
        )?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(path.with_extension("lock"))?;
        lock.lock()?;
        let mut reports: Vec<Report> = crate::envoy::inbox::load(path)?;
        let items: Vec<Report> = crate::envoy::inbox::load(&path.with_file_name(ENVOY_FILE))?;
        let asks_saved: envoy::asks::EnvoyAsks =
            crate::envoy::inbox::load(&path.with_file_name(envoy::asks::ASKS_FILE))?;
        let migrate = reports
            .iter()
            .any(|r| r.envoy.is_some() || items.iter().any(|item| item.id == r.id));
        // An interrupted migration can leave both copies; the separate file wins.
        reports.retain(|r| !items.iter().any(|item| item.id == r.id));
        reports.extend(items);
        for report in &mut reports {
            if crate::model::label::display_label(&report.label).is_none()
                || report.sender() == Some(report.label.as_str())
            {
                report.label = "Dwarf".into();
            }
        }
        let mut asks = asks_saved.clone();
        asks.drop_reopened(&reports);
        let store = Self {
            reports,
            asks,
            asks_saved: asks_saved.into(),
            path: path.into(),
            _lock: lock,
        };
        if migrate {
            store.save()?;
        }
        Ok(store)
    }
    pub fn archive(&self) -> io::Result<()> {
        let history = crate::history::History::new(self.path.parent().expect("report parent"));
        let now = crate::control::server::now_ms();
        let mut events = Vec::new();
        for report in &self.reports {
            events.push(crate::history::Event::report(
                report,
                crate::history::Kind::Report,
                report.at_ms,
            ));
            if report.acknowledged {
                events.push(crate::history::Event::report(
                    report,
                    crate::history::Kind::Acknowledged,
                    now,
                ));
            }
        }
        history.append(&events)
    }
    pub fn save(&self) -> io::Result<()> {
        self.archive()?;
        let (items, reports): (Vec<_>, Vec<_>) =
            self.reports.iter().partition(|r| r.envoy.is_some());
        // Asks first: a crash between writes leaves an expired item open too, never lost.
        if self.asks != *self.asks_saved.borrow() {
            crate::envoy::inbox::save(
                &self.path.with_file_name(envoy::asks::ASKS_FILE),
                &envoy::asks::SavedAsks::new(&self.asks, &self.reports),
            )?;
            self.asks_saved.replace(self.asks.clone());
        }
        // Old MCP processes rewrite the plain reports file and discard unknown fields.
        crate::envoy::inbox::save(&self.path.with_file_name(ENVOY_FILE), &items)?;
        crate::envoy::inbox::save(&self.path, &reports)?;
        File::open(self.path.parent().expect("report parent"))?.sync_all()
    }
    pub fn accept(&mut self, report: Report) -> io::Result<()> {
        if report.envoy.is_some() {
            return self.upsert_envoy(report).map(|_| ());
        }
        self.archive()?; // Preserve the previous report before replacement.
        self.reports.retain(|r| !report.replaces(r));
        self.reports.push(report);
        self.save()
    }
    /// The sender's latest report if `report` repeats it unchanged, unless that one is
    /// acknowledged and older than [`REPEAT_WINDOW_MS`] or a todo marked Done (a step that
    /// needs redoing, such as an expired login).
    pub fn repeated(&self, report: &Report) -> Option<&Report> {
        self.reports
            .iter()
            .filter(|r| report.replaces(r))
            .max_by_key(|r| r.at_ms)
            .filter(|last| {
                last.kind == report.kind
                    && last.url == report.url
                    && last.action == report.action
                    && last.action_type == report.action_type
                    && normalized(&last.summary) == normalized(&report.summary)
                    && (!last.acknowledged
                        || (!last.is_todo() && report.at_ms - last.at_ms < REPEAT_WINDOW_MS))
            })
    }
    pub fn acknowledge_agent(&mut self, node_id: &str, origin: &Origin) -> io::Result<()> {
        let sender = origin
            .terminal_handle
            .as_deref()
            .or(origin.pane_key.as_deref())
            .or(origin.tab_id.as_deref());
        let mut changed = false;
        for report in &mut self.reports {
            if !report.acknowledged
                && report.envoy.is_none()
                && (report.node_id == node_id || (sender.is_some() && sender == report.sender()))
            {
                report.acknowledged = true;
                changed = true;
            }
        }
        if changed {
            self.save()?;
        }
        Ok(())
    }

    /// Completion of a confirmed wrap-up; the report survives in history after its node goes.
    pub fn wrapped(&self, id: &str) -> io::Result<()> {
        if let Some(report) = self.reports.iter().find(|r| r.id == id) {
            crate::history::History::new(self.path.parent().expect("report parent")).append(&[
                crate::history::Event::report(
                    report,
                    crate::history::Kind::WrappedUp,
                    crate::control::server::now_ms(),
                ),
            ])?;
        }
        Ok(())
    }
    pub fn finish_agent(&mut self, node_id: &str, origin: &Origin) -> io::Result<()> {
        let ids: Vec<_> = self
            .reports
            .iter()
            .filter(|r| r.envoy.is_none())
            .filter(|r| {
                r.node_id == node_id
                    || origin
                        .terminal_handle
                        .as_ref()
                        .is_some_and(|h| r.origin.terminal_handle.as_ref() == Some(h))
            })
            .map(|r| r.id.clone())
            .collect();
        for id in ids {
            self.wrapped(&id)?;
        }
        self.acknowledge_agent(node_id, origin)
    }

    pub fn snooze(&mut self, id: &str, now: i64) -> io::Result<()> {
        if let Some(r) = self
            .reports
            .iter_mut()
            .find(|r| r.id == id && r.is_todo() && !r.acknowledged)
        {
            r.snoozed_until_ms = Some(now.saturating_add(60 * 60 * 1000));
            self.save()?;
        }
        Ok(())
    }

    pub fn acknowledge(&mut self, id: &str) -> io::Result<()> {
        if let Some(r) = self.reports.iter_mut().find(|r| r.id == id) {
            r.acknowledged = true;
            self.save()?;
        }
        Ok(())
    }

    /// A successful explicit close clears every pending report belonging to its sessions.
    /// Tab closes include sibling handles captured before Orca removes the tab.
    pub fn acknowledge_closed(
        &mut self,
        handles: &[String],
        dispatch: Option<&str>,
        tab: Option<&str>,
    ) -> io::Result<()> {
        let mut changed = false;
        for report in &mut self.reports {
            let matches = handles.iter().any(|h| {
                report.origin.terminal_handle.as_ref() == Some(h)
                    || report.node_id == format!("term:{h}")
            }) || dispatch.is_some_and(|d| {
                report.origin.dispatch_id.as_deref() == Some(d)
                    || report
                        .node_id
                        .strip_prefix("dispatch:")
                        .and_then(|id| id.rsplit_once(':'))
                        .is_some_and(|(_, id)| id == d)
            }) || tab.is_some_and(|t| {
                report.origin.tab_id.as_deref() == Some(t)
                    || report
                        .origin
                        .pane_key
                        .as_deref()
                        .and_then(|p| p.split_once(':'))
                        .is_some_and(|(id, _)| id == t)
            });
            if matches && !report.acknowledged && report.envoy.is_none() {
                if report.kind == "question"
                    && let Some(dir) = self.path.parent()
                    && let Err(e) = crate::messages::Store::new(dir)
                        .unanswered(&report.id, crate::control::server::now_ms())
                {
                    log::warn!("recording unanswered question: {e}");
                }
                report.acknowledged = true;
                changed = true;
            }
        }
        if changed {
            self.save()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn report(text: &str) -> Report {
        Report::new(
            &json!({"kind":"done", "summary":text, "url":"/tmp/report file.md"}),
            Origin {
                terminal_handle: Some("a".into()),
                ..Default::default()
            },
            10,
        )
        .unwrap()
    }
    #[test]
    fn local_report_links_survive_notification_delivery() {
        for url in [
            "/tmp/my report.html",
            "~/report.html",
            "file:///tmp/my%20report.html",
            "reports/index.html:12",
        ] {
            let report = Report::new(
                &json!({"kind":"done", "summary":"Read the report", "url":url}),
                report("origin").origin,
                10,
            )
            .unwrap();
            assert_eq!(report.notice().url.as_deref(), Some(url));
            let notice = report.notice();
            assert_eq!(
                crate::notify::agent::AgentNotice::from_params(&notice.to_params())
                    .unwrap()
                    .url
                    .as_deref(),
                Some(url)
            );
        }
    }
    #[test]
    fn todos_validate_actions_and_keep_snoozes_across_restarts() {
        let origin = report("origin").origin;
        for args in [
            json!({"kind":"todo","summary":"Login"}),
            json!({"kind":"todo","summary":"Login","action":"  "}),
            json!({"kind":"todo","summary":"Login","action":"x".repeat(4001)}),
            json!({"kind":"todo","summary":"Login","action":"pwd\u{1b}"}),
            json!({"kind":"todo","summary":"Login","action":"pwd","action_type":"shell"}),
            json!({"kind":"blocked","summary":"Login","action":"pwd"}),
        ] {
            assert!(Report::new(&args, origin.clone(), 0).is_err(), "{args}");
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let todo = Report::new(&json!({"kind":"todo","summary":"Login","action":"gcloud auth login","action_type":"command"}), origin, 10).unwrap();
        assert_eq!(todo.command(), Some("gcloud auth login"));
        Store::open(&path).unwrap().accept(todo.clone()).unwrap();
        Store::open(&path).unwrap().snooze(&todo.id, 100).unwrap();
        let restored = Store::open(&path).unwrap().reports.remove(0);
        assert!(restored.snoozed(100 + 3_600_000 - 1));
        assert!(!restored.snoozed(100 + 3_600_000));
        assert!(!restored.acknowledged);
        let mut old = serde_json::to_value(report("old report")).unwrap();
        for field in ["action", "action_type", "snoozed_until_ms", "envoy"] {
            old.as_object_mut().unwrap().remove(field);
        }
        let old: Report = serde_json::from_value(old).unwrap();
        assert!(!old.is_todo());
        assert_eq!(old.snoozed_until_ms, None);
    }

    #[test]
    fn replacement_and_acknowledgement_survive_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let first = report("one");
        Store::open(&path).unwrap().accept(first.clone()).unwrap();
        assert_eq!(Store::open(&path).unwrap().reports, [first]);
        let second = report("two");
        Store::open(&path).unwrap().accept(second.clone()).unwrap();
        assert_eq!(
            Store::open(&path).unwrap().reports,
            std::slice::from_ref(&second)
        );
        Store::open(&path).unwrap().acknowledge(&second.id).unwrap();
        assert!(Store::open(&path).unwrap().reports[0].acknowledged);
    }
    #[test]
    fn unchanged_repeats_are_refused_until_acknowledged_and_two_hours_old() {
        const SUMMARY: &str = "PR ready: new click columns";
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join(FILE)).unwrap();
        let at = |summary: &str, at_ms: i64| Report {
            at_ms,
            ..report(summary)
        };
        let hour = 3_600_000;
        store.accept(at(&format!("{SUMMARY}."), 0)).unwrap();
        let spaced = at("pr ready:  new click columns", 5 * hour);
        assert!(store.repeated(&spaced).is_some());
        let changes: [fn(&mut Report); 6] = [
            |r| r.summary.push_str(", merged"),
            |r| r.kind = "question".into(),
            |r| r.url = None,
            |r| r.action = Some("gcloud auth login".into()),
            |r| r.action_type = Some("command".into()),
            |r| {
                r.origin.terminal_handle = Some("b".into());
                r.node_id = "term:b".into();
            },
        ];
        for change in changes {
            let mut changed = at(SUMMARY, hour);
            change(&mut changed);
            assert!(store.repeated(&changed).is_none(), "{changed:?}");
        }
        let id = store.reports[0].id.clone();
        store.acknowledge(&id).unwrap();
        assert!(store.repeated(&at(SUMMARY, 2 * hour - 1)).is_some());
        assert!(store.repeated(&at(SUMMARY, 2 * hour)).is_none());
    }
    #[test]
    fn a_todo_marked_done_may_be_sent_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join(FILE)).unwrap();
        let mut todo = report("Authenticate gcloud");
        todo.kind = "todo".into();
        todo.action = Some("gcloud auth login".into());
        store.accept(todo.clone()).unwrap();
        assert!(store.repeated(&todo).is_some());
        store.acknowledge(&todo.id).unwrap();
        assert!(store.repeated(&todo).is_none());
    }
    #[test]
    fn normalized_ignores_case_spacing_and_trailing_punctuation() {
        assert_eq!(
            normalized("  PR   ready:\n new columns.  "),
            "pr ready: new columns"
        );
        assert_eq!(normalized("Done!!"), normalized("done"));
        assert_ne!(normalized("Done, merged"), normalized("Done"));
    }
    #[test]
    fn internal_reports_keep_500_character_summaries() {
        let summary = "x".repeat(500);
        let origin = report("origin").origin;
        let internal = Report::for_node("done", &summary, None, origin, None, 1).unwrap();
        assert_eq!(internal.summary, summary);
    }
    #[test]
    fn validation_and_corruption_preserve_data() {
        for args in [
            json!({"kind":"oops","summary":"hi"}),
            json!({"kind":"done","summary":"x".repeat(501)}),
            json!({"kind":"done","summary":"hi","url":"file://remote/tmp/x"}),
            json!({"kind":"done","summary":"hi","url":"javascript:alert(1)"}),
        ] {
            assert!(Report::new(&args, report("ok").origin, 0).is_err());
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        fs::write(&path, "bad").unwrap();
        assert!(Store::open(&path).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "bad");
    }
}

#[cfg(test)]
mod notification_tests {
    use super::*;
    use crate::notify::dispatch::{Incoming, Source};
    use crate::notify::{NotificationCenter, NotifySettings, Outcome, Severity};
    use serde_json::json;

    #[test]
    fn report_notices_resolve_names_at_delivery_and_survive_offline_queueing() {
        let mut report = Report::new(
            &json!({"kind":"done","summary":"Merged"}),
            Origin {
                terminal_handle: Some("term_raw".into()),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        assert_eq!(report.label, "Dwarf");
        report.label = "Saved name".into();
        let notice = report.notice();
        let queued = crate::notify::agent::AgentNotice::from_params(&notice.to_params()).unwrap();
        assert_eq!(queued, notice);
        let incoming = queued.incoming(Some(("term:term_raw", "Current name")));
        assert_eq!(incoming.title, "✓ Current name");
        let post = crate::notify::Post::new(
            &incoming,
            1,
            &crate::notify::settings::Delivery {
                native: true,
                ..Default::default()
            },
            &NotifySettings::default(),
        )
        .unwrap();
        assert_eq!(post.title, "✓ Current name");
        assert_eq!(queued.incoming(None).title, "✓ Saved name");
        let mut center = NotificationCenter::default();
        let settings = NotifySettings::default();
        center.dispatch(incoming.clone(), &settings, 1);
        assert!(matches!(
            center.dispatch(incoming, &settings, 2),
            Outcome::Collapsed { .. }
        ));
        assert_eq!(center.history.entries()[0].title, "✓");
        assert_eq!(
            center.history.entries()[0].display_title(),
            "✓ Current name"
        );
    }

    #[test]
    fn pr_done_reports_fold_into_review_alerts() {
        let url = "https://github.com/a/b/pull/1";
        let report = Report::new(
            &json!({"kind":"done","summary":"Tests passed", "url":url}),
            Origin {
                terminal_handle: Some("agent".into()),
                ..Default::default()
            },
            2,
        )
        .unwrap();
        let mut center = NotificationCenter::default();
        let settings = NotifySettings::default();
        center.dispatch(
            Incoming::new(Source::Review, Severity::Info, "Ready", "").with_target(url),
            &settings,
            1,
        );
        let outcome = center.dispatch(
            report.notice().incoming(Some(("term:agent", "Agent"))),
            &settings,
            2,
        );
        assert!(matches!(outcome, Outcome::Folded { .. }));
        assert_eq!(center.history.entries().len(), 1);
        assert_eq!(center.history.entries()[0].message, "Tests passed");
    }
}
