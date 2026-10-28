//! What the queue shows: one [`ReviewRow`] per listed PR with its agent resolved to a farm
//! node, for the Reviews pane, the control API (`review_queue`) and the MCP tool.

use serde::Serialize;
use serde_json::{Value, json};

use crate::model::{ClanSnapshot, NodeId, NodeKind};
use crate::orca::Terminal;
use crate::review::github::{Ci, PrState};
use crate::review::mark::Origin;
use crate::review::queue::{Entry, ReviewQueue};

/// The farm node of the agent that marked a PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentRef {
    pub id: NodeId,
    pub label: String,
    pub live: bool,
}

/// The node of the agent with Orca identity `origin`: its terminal handle, else the terminal
/// whose `<tabId>:<leafId>` is its pane key, else the only agent terminal in its tab.
pub fn resolve_agent(
    origin: &Origin,
    snapshot: &ClanSnapshot,
    terminals: &[Terminal],
) -> Option<AgentRef> {
    let handle = origin
        .terminal_handle
        .clone()
        .or_else(|| {
            let key = origin.pane_key.as_deref()?;
            terminals
                .iter()
                .find(|t| {
                    matches!((&t.tab_id, &t.leaf_id), (Some(tab), Some(leaf))
                        if key == format!("{tab}:{leaf}"))
                })
                .map(|t| t.handle.clone())
        })
        .or_else(|| {
            let tab = origin
                .tab_id
                .as_deref()
                .or_else(|| origin.pane_key.as_deref()?.split(':').next())?;
            let mut in_tab = terminals
                .iter()
                .filter(|t| t.tab_id.as_deref() == Some(tab) && t.agent_identity.is_some());
            let only = in_tab.next()?;
            in_tab.next().is_none().then(|| only.handle.clone())
        })?;
    let node = snapshot
        .agent_nodes()
        .filter(|n| n.kind != NodeKind::Subagent)
        .filter(|n| n.terminal_handle.as_deref() == Some(handle.as_str()))
        .max_by_key(|n| (n.live, n.kind == NodeKind::Coordinator))?;
    Some(AgentRef {
        id: node.id.clone(),
        label: node.label.clone(),
        live: node.live,
    })
}

/// Workers report to their coordinator; only the responsible agent may add a ready mark.
pub fn check_ready_origin(
    origin: &Origin,
    snapshot: Option<&ClanSnapshot>,
    terminals: &[Terminal],
) -> Result<(), crate::control::ControlError> {
    let worker = snapshot
        .and_then(|s| resolve_agent(origin, s, terminals).and_then(|a| s.node(&a.id)))
        .is_some_and(|n| n.kind == NodeKind::Worker);
    if origin.is_dispatched_worker() || worker {
        return Err(crate::control::ControlError::invalid_params(
            crate::review::mark::WORKER_READY_ERROR,
        ));
    }
    Ok(())
}

/// Shared classification for the pane, badge, notifications and MCP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewSection {
    Ready,
    NeedsLook,
    NotReady,
}

/// Explicit not-ready intent wins over warnings. Unknown or pending checks cannot be Ready.
pub fn section(entry: &Entry) -> (ReviewSection, Option<&'static str>) {
    use crate::review::github::MarkerKind;
    use ReviewSection::*;
    let Some(status) = &entry.status else {
        return (NeedsLook, Some("Waiting for GitHub status"));
    };
    if status.state == PrState::Draft {
        return (NotReady, Some("Draft"));
    }
    if status.state.is_gone() {
        return (NotReady, Some(status.state.name()));
    }
    if status
        .marker
        .as_ref()
        .is_some_and(|m| m.kind == MarkerKind::NotReady)
    {
        return (NotReady, Some("Marked not ready"));
    }
    if entry.error.is_some() {
        return (NeedsLook, Some("GitHub status unavailable"));
    }
    if entry.source == crate::review::MarkSource::Discovered {
        return if status.marker_on_head() == Some(true) {
            (Ready, None)
        } else {
            (NeedsLook, Some("No ready marker on the current head"))
        };
    }
    if matches!(status.ci, Ci::Failing { .. }) {
        return (NeedsLook, Some("CI failing"));
    }
    if status.ankra_on_head() == Some(false) {
        return (NeedsLook, Some("Ankra reviewed an old head"));
    }
    if status
        .ankra
        .as_ref()
        .and_then(|a| a.verdict.as_deref())
        .is_some_and(changes_requested)
    {
        return (NeedsLook, Some("Ankra: changes requested"));
    }
    if status.marker_on_head() == Some(false) {
        return (NeedsLook, Some("Stale ready marker"));
    }
    if entry.updated_since_review() {
        return (NeedsLook, Some("Pushed since review"));
    }
    match status.ci {
        Ci::Passing { .. } => (Ready, None),
        Ci::Pending { .. } => (NeedsLook, Some("CI running")),
        _ => (NeedsLook, Some("No CI checks")),
    }
}

pub fn changes_requested(verdict: &str) -> bool {
    matches!(
        verdict.to_ascii_lowercase().replace('_', " ").as_str(),
        "changes requested" | "request changes" | "blocking"
    )
}

/// One listed PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewRow {
    pub section: ReviewSection,
    pub reason: Option<&'static str>,
    pub fetched_at_ms: Option<i64>,
    pub ankra_sha: Option<String>,
    pub marker_sha: Option<String>,
    pub url: String,
    /// `owner/repo`.
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub summary: Option<String>,
    pub agent: Option<AgentRef>,
    /// The marking terminal's handle, when it isn't a node of the farm.
    pub agent_handle: Option<String>,
    /// `tool`, `cli` or `bus`.
    pub source: &'static str,
    pub marked_ms: i64,
    pub review_hold_released: bool,
    /// `None` until GitHub was read.
    pub state: Option<PrState>,
    pub ci: Option<Ci>,
    pub head_sha: Option<String>,
    pub ankra_verdict: Option<String>,
    /// `Some(false)`: Ankra reviewed an older commit.
    pub ankra_on_head: Option<bool>,
    /// `ready`, `not_ready`.
    pub marker: Option<&'static str>,
    pub marker_on_head: Option<bool>,
    pub review_decision: Option<String>,
    /// Why GitHub could not be read for this PR.
    pub error: Option<String>,
    /// Reviewed by the user, then pushed to.
    pub updated_since_review: bool,
}

impl ReviewRow {
    pub fn from_entry(entry: &Entry, agent: Option<AgentRef>) -> Self {
        let status = entry.status.as_ref();
        let agent_handle = match &agent {
            Some(_) => None,
            None => entry.origin.terminal_handle.clone(),
        };
        let (section, reason) = section(entry);
        Self {
            section,
            reason,
            fetched_at_ms: status.map(|s| s.fetched_at_ms),
            ankra_sha: status.and_then(|s| s.ankra.as_ref()?.reviewed_sha.clone()),
            marker_sha: status.and_then(|s| s.marker.as_ref()?.sha.clone()),
            url: entry.url(),
            repo: format!("{}/{}", entry.pr.owner, entry.pr.repo),
            number: entry.pr.number,
            title: entry.title().to_owned(),
            summary: entry.summary.clone(),
            agent,
            agent_handle,
            source: entry.source.name(),
            marked_ms: entry.marked_ms,
            review_hold_released: entry.review_hold_released,
            state: status.map(|s| s.state),
            ci: status.map(|s| s.ci),
            head_sha: status.map(|s| s.head_sha.clone()).filter(|h| !h.is_empty()),
            ankra_verdict: status
                .and_then(|s| s.ankra.as_ref())
                .map(|a| a.verdict.clone().unwrap_or_else(|| "no verdict".into())),
            ankra_on_head: status.and_then(|s| s.ankra_on_head()),
            marker: status
                .and_then(|s| s.marker.as_ref())
                .map(|m| match m.kind {
                    crate::review::github::MarkerKind::Ready => "ready",
                    crate::review::github::MarkerKind::NotReady => "not_ready",
                }),
            marker_on_head: status.and_then(|s| s.marker_on_head()),
            review_decision: status.and_then(|s| s.review_decision.clone()),
            error: entry.error.clone(),
            updated_since_review: entry.updated_since_review(),
        }
    }

    /// `Ankra comments`, `Ankra looks good (stale)`, `no Ankra review`; `None` before GitHub
    /// was read.
    pub fn ankra_text(&self) -> Option<String> {
        self.state?;
        Some(match &self.ankra_verdict {
            None => "no Ankra review".into(),
            Some(v) => {
                let stale = if self.ankra_on_head == Some(false) {
                    " (stale)"
                } else {
                    ""
                };
                format!("Ankra {v}{stale}")
            }
        })
    }

    /// `✅ ready`, `⏸ not ready (stale)`, `no marker`; `None` before GitHub was read.
    pub fn marker_text(&self) -> Option<String> {
        self.state?;
        let base = match self.marker {
            None => return Some("no marker".into()),
            Some("ready") => "✅ ready",
            Some(_) => "⏸ not ready",
        };
        let stale = if self.marker_on_head == Some(false) {
            " (stale)"
        } else {
            ""
        };
        Some(format!("{base}{stale}"))
    }

    /// `Draft`, `Merged`, `Closed`; `None` for open (the normal case) and unknown.
    pub fn state_note(&self) -> Option<&'static str> {
        match self.state? {
            PrState::Open => None,
            PrState::Draft => Some("Draft"),
            PrState::Merged => Some("Merged"),
            PrState::Closed => Some("Closed"),
        }
    }

    /// The agent's label, its bare handle, or `unknown agent`.
    pub fn agent_text(&self) -> String {
        match (&self.agent, &self.agent_handle) {
            (Some(a), _) => a.label.clone(),
            (None, Some(h)) => h.clone(),
            (None, None) => "unknown agent".into(),
        }
    }
}

/// The listed rows, oldest mark first, each with its agent resolved by `resolve`.
pub fn rows(
    queue: &ReviewQueue,
    now_ms: i64,
    mut resolve: impl FnMut(&Origin) -> Option<AgentRef>,
) -> Vec<ReviewRow> {
    queue
        .visible(now_ms)
        .into_iter()
        .map(|e| ReviewRow::from_entry(e, resolve(&e.origin)))
        .collect()
}

/// The control API's `review_queue` result.
pub fn queue_json(rows: &[ReviewRow], github_unavailable: Option<&str>) -> Value {
    json!({
        "count": rows.len(),
        "ready_count": rows.iter().filter(|r| r.section == ReviewSection::Ready).count(),
        "needs_look_count": rows.iter().filter(|r| r.section == ReviewSection::NeedsLook).count(),
        "github": {
            "available": github_unavailable.is_none(),
            "error": github_unavailable,
        },
        "entries": rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clan::ClanData;
    use crate::orca::{AgentIdentity, Terminal};

    fn entry() -> Entry {
        let mark = crate::review::ReadyMark::new(
            "https://github.com/o/r/pull/1",
            None,
            None,
            Origin::default(),
            crate::review::MarkSource::Tool,
            1,
        )
        .unwrap();
        let mut queue = ReviewQueue::default();
        queue.add(&mark);
        let mut entry = queue.get(&mark.pr.url()).unwrap().clone();
        entry.status = Some(crate::review::github::PrStatus {
            number: 1,
            title: "Fixture".into(),
            url: mark.pr.url(),
            state: PrState::Open,
            head_sha: "aaaaaaa111".into(),
            ci: Ci::Passing { total: 18 },
            ankra: None,
            marker: None,
            review_decision: None,
            merged_at: None,
            fetched_at_ms: 2,
        });
        entry
    }

    #[test]
    fn sections_cover_ready_warnings_and_not_ready_precedence() {
        use crate::review::github::{Ankra, Marker, MarkerKind};
        use ReviewSection::*;
        let base = entry();
        assert_eq!(section(&base), (Ready, None));
        let check = |mut e: Entry, expected| {
            assert_eq!(section(&e).0, expected);
            assert_eq!(ReviewRow::from_entry(&e, None).section, expected);
            if expected == NeedsLook {
                e.status.as_mut().unwrap().state = PrState::Draft;
                assert_eq!(section(&e).0, NotReady, "draft takes precedence");
                e.status.as_mut().unwrap().state = PrState::Open;
                e.status.as_mut().unwrap().marker = Some(Marker {
                    kind: MarkerKind::NotReady,
                    sha: Some("bbbbbbb".into()),
                    note: None,
                });
                assert_eq!(
                    section(&e).0,
                    NotReady,
                    "explicit not_ready takes precedence even if stale"
                );
            }
        };
        for ci in [
            Ci::Pending {
                pending: 1,
                total: 18,
            },
            Ci::Failing {
                failed: 2,
                total: 18,
            },
            Ci::None,
        ] {
            let mut e = base.clone();
            e.status.as_mut().unwrap().ci = ci;
            check(e, NeedsLook);
        }
        for (verdict, sha, expected) in [
            ("comments", "aaaaaaa", Ready),
            ("approved", "aaaaaaa", Ready),
            ("changes requested", "aaaaaaa", NeedsLook),
            ("blocking", "aaaaaaa", NeedsLook),
            ("approved", "bbbbbbb", NeedsLook),
        ] {
            let mut e = base.clone();
            e.status.as_mut().unwrap().ankra = Some(Ankra {
                verdict: Some(verdict.into()),
                reviewed_sha: Some(sha.into()),
            });
            check(e, expected);
        }
        for (kind, sha, expected) in [
            (MarkerKind::Ready, "aaaaaaa", Ready),
            (MarkerKind::Ready, "bbbbbbb", NeedsLook),
            (MarkerKind::NotReady, "aaaaaaa", NotReady),
        ] {
            let mut e = base.clone();
            e.status.as_mut().unwrap().marker = Some(Marker {
                kind,
                sha: Some(sha.into()),
                note: None,
            });
            check(e, expected);
        }
        let mut e = base.clone();
        e.error = Some("offline".into());
        check(e, NeedsLook);
        let mut e = base.clone();
        e.resolution = Some(crate::review::queue::Resolution::Reviewed {
            at_ms: 2,
            head_sha: Some("bbbbbbb".into()),
        });
        check(e, NeedsLook);
        let mut e = base;
        e.status = None;
        assert_eq!(section(&e).0, NeedsLook);
    }

    #[test]
    fn queue_rows_are_oldest_first_and_mcp_carries_sections_and_counts() {
        let mut queue = ReviewQueue::default();
        for (n, at) in [(2, 20), (1, 10), (3, 30)] {
            let mark = crate::review::ReadyMark::new(
                &format!("https://github.com/o/r/pull/{n}"),
                None,
                None,
                Origin::default(),
                crate::review::MarkSource::Tool,
                at,
            )
            .unwrap();
            queue.add(&mark);
            let mut status = entry().status.unwrap();
            if n == 2 {
                status.ci = Ci::Failing {
                    failed: 1,
                    total: 18,
                };
            }
            if n == 3 {
                status.state = PrState::Draft;
            }
            queue.apply_status(&mark.pr.url(), Ok(status), 30);
        }
        let rows = rows(&queue, 30, |_| None);
        assert_eq!(rows.iter().map(|r| r.number).collect::<Vec<_>>(), [1, 2, 3]);
        let json = queue_json(&rows, None);
        assert_eq!(json["ready_count"], 1);
        assert_eq!(json["needs_look_count"], 1);
        assert_eq!(json["entries"][0]["section"], "ready");
        assert_eq!(json["entries"][1]["section"], "needs_look");
        assert_eq!(json["entries"][2]["section"], "not_ready");
    }

    fn terminals() -> Vec<Terminal> {
        vec![
            Terminal {
                handle: "term_a".into(),
                tab_id: Some("tab1".into()),
                leaf_id: Some("leaf1".into()),
                agent_identity: Some(AgentIdentity::Claude),
                ..Terminal::default()
            },
            Terminal {
                handle: "term_b".into(),
                tab_id: Some("tab2".into()),
                leaf_id: Some("leaf2".into()),
                agent_identity: Some(AgentIdentity::Claude),
                ..Terminal::default()
            },
        ]
    }

    fn snapshot() -> ClanSnapshot {
        ClanSnapshot::build(
            &ClanData {
                terminals: terminals(),
                ..ClanData::default()
            },
            0,
        )
    }

    #[test]
    fn agents_resolve_by_handle_pane_key_or_tab() {
        let (snap, terms) = (snapshot(), terminals());
        let by = |origin: Origin| resolve_agent(&origin, &snap, &terms).map(|a| a.id);
        assert_eq!(
            by(Origin {
                terminal_handle: Some("term_a".into()),
                ..Origin::default()
            }),
            Some(NodeId::terminal("term_a"))
        );
        assert_eq!(
            by(Origin {
                pane_key: Some("tab2:leaf2".into()),
                ..Origin::default()
            }),
            Some(NodeId::terminal("term_b"))
        );
        assert_eq!(
            by(Origin {
                tab_id: Some("tab1".into()),
                ..Origin::default()
            }),
            Some(NodeId::terminal("term_a"))
        );
        assert_eq!(
            by(Origin {
                pane_key: Some("tab2:other-leaf".into()),
                ..Origin::default()
            }),
            Some(NodeId::terminal("term_b")),
            "an unknown leaf falls back to its tab"
        );
        assert_eq!(
            by(Origin {
                terminal_handle: Some("term_gone".into()),
                ..Origin::default()
            }),
            None
        );
        assert_eq!(by(Origin::default()), None);
    }
}
