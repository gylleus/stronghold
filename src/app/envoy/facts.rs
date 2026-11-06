//! Triage records and fact-finder jobs; results reach the Envoy as typed lines, once each.

use super::*;
use crate::envoy::addressee::Addressee;
use crate::envoy::facts::gate::{Ask, Inputs, Quota, admit};
use crate::envoy::facts::run::{Control, Outcome, Request};
use crate::envoy::facts::store::Store;
use crate::envoy::facts::{Job, Status};
use crate::envoy::triage::{self, AppAddressee, Record, Relevance, Verdict};

/// Typed events get this long, once the Envoy is idle again, to receive a verdict.
const UNTRIAGED_AFTER_MS: i64 = 30_000;

/// Where a run finds its programs.
pub(crate) struct Paths {
    pub claude: Option<PathBuf>,
    pub stronghold: PathBuf,
    pub home: PathBuf,
}

pub(crate) struct FactState {
    pub(super) store: Store,
    log: triage::Log,
    data_dir: PathBuf,
    pub(crate) paths: Paths,
    find_facts_at: HashMap<String, i64>,
    triaged_at: HashMap<String, i64>,
    /// Events typed to the Envoy, with when, until their verdict or `untriaged` record.
    awaiting: Vec<(String, i64)>,
    /// The events of the batch being typed, with when it was queued.
    pub(super) typing: Vec<(String, i64)>,
    runs: HashMap<String, Control>,
    done_tx: crossbeam_channel::Sender<(String, Outcome)>,
    done_rx: crossbeam_channel::Receiver<(String, Outcome)>,
    pub(super) forwarding: Option<(ActionId, String)>,
    retry: HashMap<String, i64>,
}

impl FactState {
    pub(super) fn load(dir: &std::path::Path, now: i64) -> Self {
        let (done_tx, done_rx) = crossbeam_channel::unbounded();
        Self {
            store: Store::load(dir.join(crate::envoy::facts::DIR), now),
            log: triage::Log::new(dir.join(triage::FILE)),
            data_dir: dir.to_owned(),
            paths: Paths {
                claude: crate::chat::config::find_claude(),
                stronghold: std::env::current_exe().unwrap_or_default(),
                home: directories::BaseDirs::new()
                    .map(|d| d.home_dir().to_owned())
                    .unwrap_or_default(),
            },
            find_facts_at: HashMap::new(),
            triaged_at: HashMap::new(),
            awaiting: Vec::new(),
            typing: Vec::new(),
            runs: HashMap::new(),
            done_tx,
            done_rx,
            forwarding: None,
            retry: HashMap::new(),
        }
    }

    pub fn running(&self) -> usize {
        self.runs.len()
    }

    /// Kills every helper process group without recording an end state.
    pub fn kill_all(&self) {
        for control in self.runs.values() {
            control.kill();
        }
    }
}

impl AppEnvoy {
    pub(super) fn triage(&mut self, args: &Value, dwarves: &[Dwarf]) -> Result<Value, String> {
        let entries = triage::parse(args)?;
        let unknown: Vec<&str> = entries
            .iter()
            .filter(|e| {
                self.inbox.get(&e.event).is_none()
                    && !self.requests().iter().any(|r| r.id == e.event)
            })
            .map(|e| e.event.as_str())
            .collect();
        if !unknown.is_empty() {
            return Err(format!("unknown events: {}", unknown.join(", ")));
        }
        let now = now_ms();
        let records: Vec<Record> = entries
            .iter()
            .map(|e| {
                self.record(
                    &e.event,
                    dwarves,
                    triage::verdict_name(e.verdict),
                    &e.reason,
                    now,
                )
            })
            .collect();
        self.facts.log.append(&records)?;
        let hour_ago = now - 3_600_000;
        self.facts.triaged_at.retain(|_, at| *at > hour_ago);
        self.facts.find_facts_at.retain(|_, at| *at > hour_ago);
        for e in &entries {
            self.facts.triaged_at.insert(e.event.clone(), now);
            if e.verdict == Verdict::FindFacts {
                self.facts.find_facts_at.insert(e.event.clone(), now);
            }
        }
        Ok(json!({"logged": records.len()}))
    }

    fn record(
        &self,
        id: &str,
        dwarves: &[Dwarf],
        verdict: String,
        reason: &str,
        now: i64,
    ) -> Record {
        let reason = reason.chars().take(200).collect();
        if let Some(event) = self.inbox.get(id) {
            let (relevance, app_addressee) = self.relevance(event, dwarves);
            return Record {
                at_ms: now,
                event: id.into(),
                conversation: event.conversation.clone(),
                thread_ts: event.thread_ts.clone(),
                kind: event.kind.name().into(),
                user: event.user.clone(),
                permalink: event.permalink.clone(),
                app_addressee,
                relevance,
                verdict,
                reason,
            };
        }
        let request = self.requests().iter().find(|r| r.id == id);
        let thread = request.and_then(|r| r.thread.clone());
        let (kind, why) = if request.is_some() {
            ("request", "a dwarf request")
        } else {
            ("unknown", "not a retained event or request")
        };
        Record {
            at_ms: now,
            event: id.into(),
            conversation: thread
                .as_ref()
                .map(|t| t.conversation.clone())
                .unwrap_or_default(),
            thread_ts: thread.map(|t| t.ts),
            kind: kind.into(),
            user: String::new(),
            permalink: None,
            app_addressee: AppAddressee {
                value: "unclear".into(),
                why: why.into(),
            },
            relevance: Relevance::None,
            verdict,
            reason,
        }
    }

    /// The same addressee verdict the event's batch line showed, plus owned channels.
    fn relevance(&self, event: &InboundEvent, dwarves: &[Dwarf]) -> (Relevance, AppAddressee) {
        let thread = self.inbox.thread(event);
        let thread: Vec<&InboundEvent> = thread.iter().filter(|t| t.ts != event.ts).collect();
        let thread = &thread[thread.len().saturating_sub(20)..];
        let verdict = self.addressee(event, thread, dwarves);
        let value = match verdict.addressee {
            Addressee::User => "karl",
            Addressee::Other => "not_karl",
            Addressee::Unclear => "unclear",
        };
        let relevance = if verdict.addressee == Addressee::User {
            Relevance::Addressed
        } else if self.settings.owned_channels.contains(&event.conversation) {
            Relevance::OwnedArea
        } else {
            Relevance::None
        };
        (
            relevance,
            AppAddressee {
                value: value.into(),
                why: verdict.why,
            },
        )
    }

    pub(super) fn find_facts(
        &mut self,
        args: &Value,
        dwarves: &[Dwarf],
        quota: Quota,
    ) -> Result<Value, String> {
        let now = now_ms();
        let id = args["event"].as_str().unwrap_or_default();
        let result = (|| {
            let event = self.inbox.get(id).cloned();
            let relevance = event
                .as_ref()
                .map_or(Relevance::None, |e| self.relevance(e, dwarves).0);
            let user_name = crate::user::name();
            let (ask, model) = admit(
                args,
                &Inputs {
                    settings: &self.settings,
                    envoy_running: self.handle.is_some() && !self.dispatch_blocked,
                    event: event.as_ref(),
                    find_facts_at: self.facts.find_facts_at.get(id).copied(),
                    relevance,
                    user_id: self.user_id(),
                    user_name: &user_name,
                    jobs: self.facts.store.jobs(),
                    quota,
                    now,
                },
            )?;
            let event = event.expect("admitted events exist");
            let claude = self
                .facts
                .paths
                .claude
                .clone()
                .ok_or("claude is not installed")?;
            self.start_job(ask, &event, model, claude, now)
        })();
        if let Err(reason) = &result
            && let Some(event) = args["event"].as_str().filter(|e| !e.trim().is_empty())
        {
            let record = self.record(event, dwarves, "find_facts_refused".into(), reason, now);
            if let Err(e) = self.facts.log.append(&[record]) {
                log::warn!("envoy triage log: {e}");
            }
        }
        result
    }

    fn start_job(
        &mut self,
        ask: Ask,
        event: &InboundEvent,
        model: String,
        claude: PathBuf,
        now: i64,
    ) -> Result<Value, String> {
        self.facts.store.prune(now);
        let mut allowed = vec![event.conversation.clone()];
        allowed.extend(self.settings.owned_channels.iter().cloned());
        let job = Job {
            id: self.facts.store.new_id(now),
            event: ask.event,
            conversation: event.conversation.clone(),
            thread_root: crate::envoy::auto_reply::thread_root(event),
            question: ask.question,
            why_not_local: ask.why_not_local,
            hints: ask.hints,
            model,
            status: Status::Running,
            error: None,
            created_ms: now,
            finished_ms: None,
            answer: String::new(),
            facts: Vec::new(),
            unknowns: Vec::new(),
            cost_usd: None,
            delivered: false,
            allowed_conversations: allowed,
            github_owner: self.settings.github_owner.clone(),
        };
        self.facts.store.insert(job.clone())?;
        let control = Control::default();
        self.facts.runs.insert(job.id.clone(), control.clone());
        let tx = self.facts.done_tx.clone();
        let wake = self.ledger_wake.clone();
        let reply = json!({"job": job.id, "status": "running", "model": job.model});
        crate::envoy::facts::run::spawn(
            Request {
                thread: self.inbox.thread(event),
                settings: self.settings.clone(),
                claude,
                stronghold: self.facts.paths.stronghold.clone(),
                data_dir: self.facts.data_dir.clone(),
                home: self.facts.paths.home.clone(),
                job,
            },
            control,
            move |id, outcome| {
                let _ = tx.send((id, outcome));
                if let Some(ctx) = wake {
                    ctx.request_repaint();
                }
            },
        );
        Ok(reply)
    }

    /// Records finished runs; a job stopped first keeps its stopped state.
    pub(super) fn poll_facts(&mut self) {
        let now = now_ms();
        while let Ok((id, outcome)) = self.facts.done_rx.try_recv() {
            self.facts.runs.remove(&id);
            let result = self.facts.store.finish(&id, now, |job| {
                job.status = outcome.status;
                job.error = outcome.error;
                job.answer = outcome.answer;
                job.facts = outcome.facts;
                job.unknowns = outcome.unknowns;
                job.cost_usd = outcome.cost_usd;
            });
            if let Err(e) = result {
                self.error = Some(e);
            }
        }
    }

    /// Kills running helpers; `typed` results tell a still-running Envoy what happened.
    pub(super) fn stop_fact_finders(&mut self, typed: bool) {
        let now = now_ms();
        if !typed {
            self.facts.awaiting.clear();
            self.facts.typing.clear();
        }
        let reason = format!("stopped by {}", crate::user::name());
        for (id, control) in std::mem::take(&mut self.facts.runs) {
            control.kill();
            let result = self.facts.store.finish(&id, now, |job| {
                job.status = Status::Failed;
                job.error = Some(reason.clone());
                job.delivered = !typed;
            });
            if let Err(e) = result {
                self.error = Some(e);
            }
        }
    }

    fn due_fact(&self, now: i64) -> Option<&Job> {
        self.facts
            .store
            .jobs()
            .iter()
            .filter(|j| !j.status.active() && !j.delivered)
            .filter(|j| self.facts.retry.get(&j.id).is_none_or(|at| now >= *at))
            .min_by_key(|j| j.finished_ms.unwrap_or(j.created_ms))
    }

    pub(super) fn fact_due(&self, now: i64) -> bool {
        self.due_fact(now).is_some()
    }

    pub(super) fn next_fact_result(&self, now: i64) -> Option<(Action, String)> {
        if self.in_flight().is_some() || self.resetting.is_some() || now < self.forward_after_ms {
            return None;
        }
        let job = self.due_fact(now)?;
        let line = format!(
            "Envoy fact-finder result: {}",
            job.result(&self.facts.store.transcript(&job.id))
        );
        Some((
            Action::Send {
                handle: self.handle.clone()?,
                input: TerminalInput::line(self.handoff(gateway::safe_line(&line))),
            },
            job.id.clone(),
        ))
    }

    pub(super) fn fact_done(&mut self, result: &ActionResult, now: i64) {
        if self
            .facts
            .forwarding
            .as_ref()
            .is_none_or(|(id, _)| *id != result.id)
        {
            return;
        }
        let (_, job) = self.facts.forwarding.take().expect("matching fact result");
        if result.outcome.is_ok() {
            self.context.forwarded(1, now);
            if let Err(e) = self.facts.store.delivered(&job) {
                self.error = Some(e);
            }
        } else {
            self.facts.retry.insert(job, now + 60_000);
        }
    }

    /// `envoy_event`'s `fact_finders`: every job asked from the event's thread.
    pub(super) fn fact_finders_for(&self, event: &InboundEvent) -> Value {
        let root = crate::envoy::auto_reply::thread_root(event);
        json!(
            self.facts
                .store
                .jobs()
                .iter()
                .filter(|j| j.conversation == event.conversation && j.thread_root == root)
                .map(|j| j.result(&self.facts.store.transcript(&j.id)))
                .collect::<Vec<_>>()
        )
    }

    /// Verified facts a draft replying to `event` may cite as `finding` sources.
    pub(super) fn findings_for(
        &self,
        event: &InboundEvent,
        now: i64,
    ) -> Vec<crate::envoy::auto_reply::Finding> {
        let root = crate::envoy::auto_reply::thread_root(event);
        self.facts
            .store
            .jobs()
            .iter()
            .filter(|j| {
                j.status == Status::Done
                    && j.conversation == event.conversation
                    && j.thread_root == root
                    && j.finished_ms
                        .is_some_and(|at| now.saturating_sub(at) <= crate::envoy::auto_reply::DAY)
            })
            .flat_map(|j| {
                j.facts
                    .iter()
                    .filter(|f| f.verified)
                    .map(|f| crate::envoy::auto_reply::Finding {
                        reference: format!("{}#{}", j.id, f.id),
                        kind: f.kind,
                    })
            })
            .collect()
    }

    pub(super) fn evidence(
        &self,
        sources: &[crate::envoy::auto_reply::Source],
    ) -> Vec<crate::envoy::auto_reply::Evidence> {
        sources
            .iter()
            .filter(|s| s.kind == crate::envoy::auto_reply::SourceKind::Finding)
            .filter_map(|s| {
                let (job, fact) = s.reference.trim().split_once('#')?;
                crate::envoy::facts::valid_id(job).then(|| crate::envoy::auto_reply::Evidence {
                    job: job.into(),
                    fact: fact.into(),
                    transcript: self
                        .facts
                        .store
                        .transcript(job)
                        .to_string_lossy()
                        .into_owned(),
                })
            })
            .collect()
    }

    pub(super) fn awaiting_triage(&self) -> bool {
        !self.facts.awaiting.is_empty()
    }

    pub(super) fn typed(&mut self) {
        let typed = std::mem::take(&mut self.facts.typing);
        self.facts.awaiting.extend(typed);
    }

    /// Logs `untriaged` for typed events still without a verdict once the Envoy's turn ended:
    /// it is idle again after the grace period, or the next line is about to be typed.
    pub(super) fn flush_untriaged(&mut self, now: i64, next_line: bool, dwarves: &[Dwarf]) {
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.facts.awaiting)
            .into_iter()
            .partition(|(_, at)| next_line || now.saturating_sub(*at) >= UNTRIAGED_AFTER_MS);
        self.facts.awaiting = waiting;
        let records: Vec<Record> = due
            .into_iter()
            .filter(|(id, at)| self.facts.triaged_at.get(id).is_none_or(|t| t < at))
            .filter(|(id, _)| self.inbox.get(id).is_some())
            .map(|(id, _)| {
                self.record(
                    &id,
                    dwarves,
                    "untriaged".into(),
                    "no verdict before the Envoy's turn ended",
                    now,
                )
            })
            .collect();
        if !records.is_empty()
            && let Err(e) = self.facts.log.append(&records)
        {
            log::warn!("envoy triage log: {e}");
        }
    }
}

#[cfg(test)]
#[path = "facts_tests.rs"]
mod tests;
