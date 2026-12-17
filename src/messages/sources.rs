use super::*;
use crate::{
    history::{Event, Kind},
    notify::agent::AgentNotice,
    status_summary::Summary,
};

impl Store {
    /// Stable source keys make a replay safe after any complete line, even
    /// between a report and its acknowledgement. Replacement isn't settlement.
    pub fn import(&self, events: &[Event]) -> io::Result<()> {
        self.write(|w| {
            for e in events {
                if let Some(r) = &e.report {
                    if r.envoy.is_some() || r.node_id.starts_with("run-failures:") {
                        continue;
                    }
                    let from = r
                        .origin
                        .terminal_handle
                        .as_ref()
                        .map(|h| format!("term:{h}"))
                        .unwrap_or_else(|| r.node_id.clone());
                    let id = w.add(Message {
                        at_ms: r.at_ms,
                        from,
                        to: KARL.into(),
                        kind: r.kind.clone(),
                        text: r.summary.clone(),
                        url: r.url.clone(),
                        action: r.action.clone(),
                        action_type: r.action_type.clone(),
                        source: Some(format!("report:{}", r.id)),
                        report_id: Some(r.id.clone()),
                        ..Default::default()
                    })?;
                    if r.acknowledged || matches!(e.kind, Kind::Acknowledged | Kind::WrappedUp) {
                        let in_chat = r.from_ask
                            && !w
                                .view
                                .messages
                                .iter()
                                .any(|m| m.reply_to.as_ref() == Some(&id));
                        w.settle(&id, e.at_ms, in_chat)?;
                    }
                } else if let Some(f) = &e.finish
                    && e.visible()
                {
                    w.add(Message {
                        at_ms: f.at_ms,
                        from: f
                            .handle
                            .as_ref()
                            .map(|h| format!("term:{h}"))
                            .unwrap_or_else(|| f.node_id.clone()),
                        to: KARL.into(),
                        kind: "finish".into(),
                        text: f.summary.clone(),
                        url: f.pr_url.clone(),
                        source: Some(e.id.clone()),
                        ..Default::default()
                    })?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn notice(&self, n: &AgentNotice, at_ms: i64) -> io::Result<()> {
        if n.report_badge.is_some()
            || crate::notify::agent::legacy_report_badge(&n.title, n.sender().as_deref()).is_some()
        {
            return Ok(());
        }
        let Some(from) = n
            .origin
            .terminal_handle
            .as_ref()
            .map(|h| format!("term:{h}"))
            .or_else(|| {
                n.origin
                    .pane_key
                    .as_ref()
                    .map(|k| format!("report:pane:{k}"))
            })
            .or_else(|| n.origin.tab_id.as_ref().map(|t| format!("report:tab:{t}")))
        else {
            return Ok(());
        };
        let text = format!("{}\n{}", n.title, n.message).trim_end().to_owned();
        self.write(|w| {
            w.add(Message {
                at_ms,
                from,
                to: KARL.into(),
                kind: "notify".into(),
                text,
                url: n.url.clone(),
                ..Default::default()
            })
            .map(|_| ())
        })
    }

    pub(crate) fn status(&self, handle: &str, s: &Summary) -> io::Result<()> {
        if s.text.is_empty() || !matches!(s.source.as_str(), "auto" | "agent") {
            return Ok(());
        }
        let dwarf = format!("term:{handle}");
        let automatic = s.source == "auto";
        self.write(|w| {
            let mut previous = w
                .view
                .statuses_for(&dwarf)
                .filter(|p| p.automatic == automatic);
            if let Some(last) = previous.next_back()
                && (last.text == s.text
                    || (automatic && s.updated_at_ms.saturating_sub(last.at_ms) < 3_600_000))
            {
                return Ok(());
            }
            drop(previous);
            w.push(Record::Status(Status {
                dwarf,
                at_ms: s.updated_at_ms,
                text: s.text.clone(),
                automatic,
            }))
        })
    }

    /// Never acknowledge by terminal: another question may have arrived in
    /// the meantime. Acquire the legacy lock only after releasing messages.
    pub(super) fn acknowledge(&self, parent: &str) {
        let result = (|| -> io::Result<()> {
            let snapshot = self.read()?;
            if let Some(id) = snapshot
                .message(parent)
                .and_then(|p| p.report_id.as_deref())
            {
                crate::agent_reports::Store::open(&self.dir.join(crate::agent_reports::FILE))?
                    .acknowledge(id)?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            log::warn!("updating legacy report: {e}")
        }
    }
}

impl Store {
    /// Legacy ask detection considers any later prompt an answer. Don't
    /// apply that heuristic to a reply explicitly addressed to a sibling.
    pub(crate) fn addressed_elsewhere(
        &self,
        report: &crate::agent_reports::Report,
        last_prompt: Option<i64>,
    ) -> io::Result<bool> {
        let view = self.read()?;
        let Some(id) = view.sources.get(&format!("report:{}", report.id)) else {
            return Ok(false);
        };
        let Some(question) = view.message(id) else {
            return Ok(false);
        };
        Ok(view.messages.iter().any(|m| {
            if m.kind != "reply"
                || m.reply_to.as_ref() == Some(id)
                || view.latest(m.dwarf()) != view.latest(question.dwarf())
            {
                return false;
            }
            let Some(d) = view.deliveries.get(&m.id) else {
                return false;
            };
            if d.attempts == 0 {
                return false;
            }
            match (last_prompt, d.read_at_ms) {
                (Some(at), Some(read)) => at == read,
                (Some(at), None) => at >= m.at_ms && !d.cursors.is_empty(),
                (None, _) => d.at_ms >= report.at_ms,
            }
        }))
    }
}
