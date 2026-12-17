//! Final validation runs on the same serialized worker as CheckedSend.
//! Never infer identity from the screen, a display name or a node state.
use super::*;
use crate::{
    claude::{HookMappings, hook},
    orca::{
        AgentIdentity, OrcaClient, ReadSource, Terminal, TerminalRead, TerminalStatus,
        processes::AgentProcess,
    },
};

impl Envelope {
    pub(crate) fn line(&self) -> &str {
        &self.text
    }
    pub(super) fn same_session(&self, terminal: &Terminal, session: Option<&str>) -> bool {
        terminal.connected
            && terminal.writable
            && terminal.handle == self.target.handle
            && terminal.incarnation_id.as_deref() == Some(&self.target.incarnation_id)
            && matches!(&terminal.agent_process, AgentProcess::Running{agent,foreground:true} if *agent==self.target.agent)
            && self
                .cursor
                .as_ref()
                .is_some_and(|c| session == Some(c.session.as_str()))
    }

    fn verify(&self, client: &OrcaClient, dir: &Path) -> Result<(), Stage> {
        let mut list = client.terminal_list().map_err(|_| Stage::Unverified)?;
        if list.truncated {
            return Err(Stage::Unverified);
        }
        let mut processes = client
            .agent_processes(&list.terminals)
            .map_err(|_| Stage::Unverified)?;
        for t in &mut list.terminals {
            t.agent_process = processes.remove(&t.handle).unwrap_or_default();
        }
        let t = list
            .terminals
            .iter()
            .find(|t| t.handle == self.target.handle)
            .ok_or(Stage::Unverified)?;
        if let Some(binding) = self.delivery.approved() {
            return (binding.target == self.target && binding.matches(t))
                .then_some(())
                .ok_or(Stage::Unverified);
        }
        let session = match self.target.agent {
            AgentIdentity::Claude => {
                let hooks = hook::load_hook_mappings(&dir.join(hook::SESSION_MAP_FILE));
                let pane = HookMappings::pane_key(t).ok_or(Stage::Unverified)?;
                hooks.by_pane_key.get(&pane).cloned()
            }
            AgentIdentity::Codex => {
                crate::codex::RolloutLocator::new(crate::codex::default_sessions_root())
                    .map_terminals(&list.terminals, crate::control::server::now_ms())
                    .remove(&t.handle)
                    .filter(|m| {
                        !m.ambiguous
                            && self
                                .cursor
                                .as_ref()
                                .is_some_and(|c| m.rollout.path == c.path)
                    })
                    .map(|m| m.rollout.session_id)
            }
            _ => None,
        };
        if !self.same_session(t, session.as_deref()) {
            return Err(Stage::Unverified);
        }
        Ok(())
    }

    pub(super) fn screen(&self, screen: &TerminalRead) -> Result<(), Stage> {
        let agent = Some(&self.target.agent);
        if screen.source != Some(ReadSource::Screen)
            || screen.limited
            || screen.handle != self.target.handle
            || screen.status != Some(TerminalStatus::Running)
        {
            return Err(Stage::Unverified);
        }
        if screen.draft.as_ref().is_some_and(|s| !s.is_empty()) {
            return Err(Stage::Draft);
        }
        if crate::prompt::resolve(&screen.tail, agent, &[]).is_some() {
            return Err(Stage::Prompt);
        }
        // Reject a previous input glyph above an editor/menu or an empty
        // first line followed by a multiline draft. Claude draws a rule
        // under the composer; Codex draws a model/status footer.
        let glyph = match self.target.agent {
            AgentIdentity::Claude => '❯',
            AgentIdentity::Codex => '›',
            _ => return Err(Stage::Unverified),
        };
        let row = screen
            .tail
            .iter()
            .rposition(|r| r.trim_start().starts_with(glyph))
            .ok_or(Stage::Prompt)?;
        if let Some(below) = screen.tail[row + 1..]
            .iter()
            .map(|l| l.trim())
            .find(|l| !l.is_empty())
        {
            let footer = match self.target.agent {
                AgentIdentity::Claude => below.starts_with("──") || below == "? for shortcuts",
                AgentIdentity::Codex => {
                    below.starts_with("gpt-") || below.contains(" · ") || below == "? for shortcuts"
                }
                _ => false,
            };
            if !footer {
                return Err(Stage::Draft);
            }
        }
        // Codex can display a queued message before writing a user record.
        // On retry, defer while that queue is visible. Only the transcript
        // can promote the delivery to Read.
        if self.target.agent == AgentIdentity::Codex
            && (self.delivery.attempts > 1 || self.delivery.approved().is_some())
            && screen.tail[..row].windows(2).any(|lines| {
                lines[0].contains("Messages to be submitted after next tool call")
                    && lines[1].trim_start().starts_with('↳')
            })
        {
            return Err(Stage::Retry);
        }
        // A working CLI can still queue a line. Its spinner alone does not
        // disqualify an otherwise empty composer.
        let rows: Vec<_> = screen
            .tail
            .iter()
            .filter(|l| !crate::detect::is_spinner_row(l))
            .cloned()
            .collect();
        match crate::detect::composer_state(&rows, agent) {
            crate::detect::ComposerState::Empty => Ok(()),
            crate::detect::ComposerState::Text => Err(Stage::Draft),
            crate::detect::ComposerState::Absent => Err(Stage::Prompt),
        }
    }

    /// Check once more after any queue delay. If the transcript caught up,
    /// the next poll records the receipt and no keys are written.
    pub(crate) fn deliver(
        &self,
        client: &OrcaClient,
        dir: &Path,
        send: impl FnOnce() -> Result<(), String>,
    ) -> Result<Option<String>, String> {
        let store = Store::new(dir);
        let view = store.read().map_err(|e| e.to_string())?;
        let id = &self.delivery.id;
        let m = view.message(id).ok_or("Unknown message")?;
        if view.deliveries.get(id) != Some(&self.delivery) || view.settled.contains_key(id) {
            return Ok(None);
        }
        let now = crate::control::server::now_ms();
        let check = || {
            if view.latest(m.dwarf()) != format!("term:{}", self.target.handle)
                || (self.delivery.approved().is_none()
                    && !self
                        .cursor
                        .as_ref()
                        .is_some_and(|c| view.session(&view.latest(m.dwarf())) == Some(&c.session)))
                || now >= self.delivery.retry_at_ms
            {
                return Err(Stage::Unverified);
            }
            for path in &m.attachments {
                store
                    .verify_attachment(path)
                    .map_err(|_| Stage::Unverified)?;
            }
            if self
                .delivery
                .receipt(
                    &self.text,
                    m.at_ms,
                    now,
                    self.cursor.as_ref().map(|c| c.path.as_path()),
                )
                .map_err(|_| Stage::Unverified)?
                .is_some()
            {
                return Ok(None);
            }
            // Read any structured prompt evidence before the final
            // screen sample, never after it.
            use crate::prompt::PromptIo;
            let candidates = match self.delivery.approved() {
                Some(binding) => binding
                    .candidates(crate::codex::default_sessions_root(), now)
                    .map_err(|_| Stage::Unverified)?,
                None => vec![],
            };
            let io = crate::prompt::guard::OrcaPromptIo { client };
            let sources: Vec<_> = self
                .cursor
                .iter()
                .chain(&candidates)
                .flat_map(|cursor| {
                    io.read_sources(
                        &self.target.agent,
                        &crate::prompt::TranscriptRef {
                            path: cursor.path.clone(),
                        },
                    )
                })
                .collect();
            self.verify(client, dir)?;
            let screen = client
                .terminal_read_screen(&self.target.handle)
                .map_err(|_| Stage::Unverified)?;
            if !sources.is_empty()
                && crate::prompt::resolve(&screen.tail, Some(&self.target.agent), &sources)
                    .is_some()
            {
                return Err(Stage::Prompt);
            }
            self.screen(&screen)?;
            Ok(Some(candidates))
        };
        let mut expected = self.delivery.clone();
        let mut d = expected.clone();
        let result = match check() {
            Ok(None) => return Ok(None),
            Ok(Some(candidates)) => {
                if expected.approved().is_some() {
                    let Some(consumed) = store
                        .consume(&expected, candidates, crate::control::server::now_ms())
                        .map_err(|e| e.to_string())?
                    else {
                        return Ok(None);
                    };
                    expected = consumed;
                    d = expected.clone();
                }
                let result = send();
                d.stage = if result.is_ok() {
                    Stage::Sent
                } else if d.approved().is_some() {
                    Stage::NoReceipt
                } else {
                    Stage::Retry
                };
                result
            }
            Err(stage) => {
                d.stage = stage;
                d.retry_at_ms = now + (1000_i64 << (d.attempts - 1).min(4));
                Ok(())
            }
        };
        d.at_ms = d.at_ms.max(now);
        store
            .write(|w| {
                if w.view.deliveries.get(id) == Some(&expected) && !w.view.settled.contains_key(id)
                {
                    w.push(Record::Delivery(d))?;
                }
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        result.map(|_| None)
    }
}
