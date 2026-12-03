//! Token-free connection recovery within the whip. Clock and reachability are inputs so
//! retries, batching and safety rules can be tested without network access or sleeps.

use super::actions::WhipAction;
use crate::{clan::ClanData, detect::ComposerState, orca::AgentIdentity};
use std::collections::{BTreeMap, BTreeSet};

pub const SERVICE_MS: i64 = 5_000;
const STAGGER_MS: i64 = 5_000;
const RETRY_MS: i64 = 30_000;
const MAX_ATTEMPTS: u32 = 3;
const MAX_PROBE_MS: i64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Anthropic,
    OpenAi,
}

impl Provider {
    fn of(agent: Option<&AgentIdentity>) -> Option<Self> {
        match agent? {
            AgentIdentity::Claude => Some(Self::Anthropic),
            AgentIdentity::Codex => Some(Self::OpenAi),
            _ => None,
        }
    }
    fn index(self) -> usize {
        match self {
            Self::Anthropic => 0,
            Self::OpenAi => 1,
        }
    }
}

/// One bounded, credential-free HTTPS HEAD per provider; HTTP auth/not-found responses
/// prove reachability. Transport failures, timeouts, rate limits and 5xx keep retries held.
/// Called only on the probe thread, never the UI or whip thread.
pub fn probe() -> [bool; 2] {
    [
        "https://api.anthropic.com/v1/messages",
        "https://api.openai.com/v1/responses",
    ]
    .map(|url| {
        std::process::Command::new("/usr/bin/curl")
            .args([
                "-q",
                "--silent",
                "--head",
                "--output",
                "/dev/null",
                "--write-out",
                "%{http_code}",
                "--connect-timeout",
                "2",
                "--max-time",
                "3",
                url,
            ])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .is_some_and(|o| {
                o.status.success()
                    && String::from_utf8_lossy(&o.stdout)
                        .parse::<u16>()
                        .is_ok_and(|code| (200..500).contains(&code) && !matches!(code, 408 | 429))
            })
    })
}

#[derive(Debug, Default)]
pub struct Reachability {
    pub reachable: [bool; 2],
    pub checked_at: Option<i64>,
    next_probe: i64,
    failures: u32,
}
impl Reachability {
    pub fn due(&self, now: i64) -> bool {
        now >= self.next_probe
    }
    pub fn record(&mut self, reachable: [bool; 2], now: i64) {
        self.reachable = reachable;
        self.checked_at = Some(now);
        self.failures = if reachable.iter().all(|up| *up) {
            0
        } else {
            self.failures.saturating_add(1)
        };
        let delay = if self.failures == 0 {
            30_000
        } else {
            SERVICE_MS
                .saturating_mul(1_i64 << self.failures.saturating_sub(1).min(4))
                .min(MAX_PROBE_MS)
        };
        self.next_probe = now.saturating_add(delay);
    }
    fn ready(&self, provider: Provider, now: i64) -> bool {
        self.reachable[provider.index()]
            && self
                .checked_at
                .is_some_and(|t| now.saturating_sub(t) <= MAX_PROBE_MS)
    }
}

#[derive(Debug)]
struct Episode {
    identity: (Option<String>, Option<String>),
    attempts: u32,
    last_output: Option<i64>,
    retry_at: i64,
    exhausted: bool,
    notified: bool,
}

#[derive(Debug, Default)]
pub struct Recovery {
    episodes: BTreeMap<String, Episode>,
    next_send: i64,
    pub offline_waiting: usize,
}
impl Recovery {
    /// Suppress the ordinary stall ladder and bus forwarding for the whole episode,
    /// including capped retries: they must not circumvent this recovery budget.
    pub fn owns(&self, handle: &str) -> bool {
        self.episodes.contains_key(handle)
    }

    pub fn tick(
        &mut self,
        data: &ClanData,
        blocked: &BTreeSet<String>,
        reach: &Reachability,
        now: i64,
    ) -> Vec<WhipAction> {
        self.offline_waiting = 0;
        if data.failed_polls > 0
            || data
                .terminals_polled_at_ms
                .is_none_or(|t| now.saturating_sub(t) > 15_000)
        {
            return vec![];
        }
        self.episodes.retain(|handle, episode| {
            let Some(t) = data.terminal(handle) else {
                return data.terminals_truncated;
            };
            if blocked.contains(handle)
                || episode.identity != (t.pty_id.clone(), t.incarnation_id.clone())
            {
                return false;
            }
            // Only a positively sampled, clean idle composer confirms successful recovery.
            !(now >= episode.retry_at
                && data.screen_composer(handle) == Some(ComposerState::Empty)
                && !data.network_errors.contains_key(handle))
        });
        for handle in data.network_errors.keys() {
            let Some(t) = data.terminal(handle) else {
                continue;
            };
            if blocked.contains(handle) || !eligible(data, handle) {
                continue;
            }
            self.episodes
                .entry(handle.clone())
                .or_insert_with(|| Episode {
                    identity: (t.pty_id.clone(), t.incarnation_id.clone()),
                    attempts: 0,
                    last_output: None,
                    retry_at: now,
                    exhausted: false,
                    notified: false,
                });
        }
        let mut actions = Vec::new();
        for (handle, episode) in &mut self.episodes {
            if blocked.contains(handle)
                || !eligible(data, handle)
                || !data.network_errors.contains_key(handle)
            {
                continue;
            }
            let t = data.terminal(handle).unwrap();
            let provider = Provider::of(t.effective_identity()).unwrap();
            if !reach.ready(provider, now) {
                if !episode.exhausted {
                    self.offline_waiting += 1;
                }
                continue;
            }
            if now < episode.retry_at || episode.exhausted {
                continue;
            }
            let output = t.last_output_at.as_ref().and_then(|t| t.epoch_ms());
            // Never type twice into the same stopped turn. If nothing happened after the
            // accepted send, leave it to Karl instead of adding duplicate context.
            if episode.attempts >= MAX_ATTEMPTS
                || (episode.attempts > 0 && output == episode.last_output)
            {
                episode.exhausted = true;
                continue;
            }
            if now < self.next_send {
                continue;
            }
            episode.attempts += 1;
            episode.last_output = output;
            episode.retry_at = now.saturating_add(RETRY_MS * (1_i64 << (episode.attempts - 1)));
            self.next_send = now.saturating_add(STAGGER_MS);
            actions.push(WhipAction::ResumeNetwork {
                handle: handle.clone(),
                attempt: episode.attempts,
            });
        }
        // Wait until the batch settles, then make one notification naming every failure.
        if !self.episodes.is_empty()
            && self.episodes.iter().all(|(h, e)| {
                e.exhausted || (!data.network_errors.contains_key(h) && now >= e.retry_at)
            })
        {
            let handles: Vec<_> = self
                .episodes
                .iter_mut()
                .filter_map(|(h, e)| {
                    if e.notified || !e.exhausted {
                        None
                    } else {
                        e.notified = true;
                        Some(h.clone())
                    }
                })
                .collect();
            if !handles.is_empty() {
                actions.push(WhipAction::NetworkRecoveryFailed { handles });
            }
        }
        actions
    }

    pub fn failed_send(&mut self, handle: &str) {
        if let Some(e) = self.episodes.get_mut(handle) {
            e.exhausted = true;
        }
    }
}

fn eligible(data: &ClanData, handle: &str) -> bool {
    let Some(t) = data.terminal(handle) else {
        return false;
    };
    if Provider::of(t.effective_identity()).is_none()
        || !t.connected
        || !t.writable
        || data.screen_needs_input(handle) != Some(false)
        || data.screen_composer(handle) != Some(ComposerState::Empty)
    {
        return false;
    }
    data.workers
        .iter()
        .filter(|w| w.agent_terminal_handle.as_deref() == Some(handle))
        .all(|w| {
            !matches!(
                crate::model::derive_state(&crate::model::StateInputs::new(
                    Some(t),
                    Some(w),
                    data.polled_at_ms
                )),
                crate::model::NodeState::Done
                    | crate::model::NodeState::Failed
                    | crate::model::NodeState::NeedsInput
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca::{Terminal, Timestamp};
    fn data(now: i64) -> ClanData {
        let mut d = ClanData {
            terminals_polled_at_ms: Some(now),
            ..Default::default()
        };
        for (h, agent) in [("a", AgentIdentity::Claude), ("b", AgentIdentity::Codex)] {
            d.terminals.push(Terminal {
                handle: h.into(),
                connected: true,
                writable: true,
                agent_identity: Some(agent),
                last_output_at: Some(Timestamp::Millis(now - 100)),
                ..Default::default()
            });
            d.network_errors.insert(h.into(), "connection error".into());
            d.needs_input.insert(h.into(), None);
            d.composers.insert(h.into(), ComposerState::Empty);
        }
        d
    }
    fn tick(
        r: &mut Recovery,
        d: &mut ClanData,
        reach: &mut Reachability,
        now: i64,
    ) -> Vec<WhipAction> {
        d.terminals_polled_at_ms = Some(now);
        reach.record([true, true], now);
        r.tick(d, &BTreeSet::new(), reach, now)
    }
    #[test]
    fn outage_recovery_staggers_and_never_resends_the_same_stopped_turn() {
        let mut r = Recovery::default();
        let mut d = data(1000);
        let mut reach = Reachability::default();
        assert!(r.tick(&d, &BTreeSet::new(), &reach, 1000).is_empty());
        assert_eq!(r.offline_waiting, 2);
        assert!(
            matches!(&tick(&mut r, &mut d, &mut reach, 2000)[..], [WhipAction::ResumeNetwork { handle, attempt: 1 }] if handle == "a")
        );
        assert!(tick(&mut r, &mut d, &mut reach, 6000).is_empty());
        assert!(
            matches!(&tick(&mut r, &mut d, &mut reach, 7000)[..], [WhipAction::ResumeNetwork { handle, .. }] if handle == "b")
        );
        assert!(tick(&mut r, &mut d, &mut reach, 32000).is_empty());
        assert!(
            matches!(&tick(&mut r, &mut d, &mut reach, 37000)[..], [WhipAction::NetworkRecoveryFailed { handles }] if handles.len() == 2)
        );
        assert!(tick(&mut r, &mut d, &mut reach, 1000000).is_empty());
    }
    #[test]
    fn new_failed_turns_back_off_and_cap_at_three_with_one_summary() {
        let mut r = Recovery::default();
        let mut d = data(1000);
        d.terminals.truncate(1);
        let mut reach = Reachability::default();
        for (now, attempt) in [(1000, 1), (31000, 2), (91000, 3)] {
            d.terminals[0].last_output_at = Some(Timestamp::Millis(now));
            let actions = tick(&mut r, &mut d, &mut reach, now);
            assert!(
                matches!(&actions[..], [WhipAction::ResumeNetwork { attempt: a, .. }] if *a == attempt)
            );
            assert!(tick(&mut r, &mut d, &mut reach, now + 1000).is_empty());
        }
        d.terminals[0].last_output_at = Some(Timestamp::Millis(200000));
        assert!(matches!(
            &tick(&mut r, &mut d, &mut reach, 211000)[..],
            [WhipAction::NetworkRecoveryFailed { .. }]
        ));
        assert!(r.owns("a"));
        assert!(tick(&mut r, &mut d, &mut reach, 1000000).is_empty());
    }
    #[test]
    fn blocks_questions_parking_done_drafts_stale_and_unverified_screens() {
        let mut reach = Reachability::default();
        reach.record([true, true], 1000);
        for mode in 0..7 {
            let mut r = Recovery::default();
            let mut d = data(1000);
            let mut blocked = BTreeSet::new();
            d.terminals.truncate(1);
            match mode {
                0 => {
                    blocked.insert("a".into());
                } // app's parked/done/waiting/draft union
                1 => {
                    d.needs_input
                        .insert("a".into(), Some(crate::detect::PromptKind::Confirm));
                }
                2 => {
                    d.composers.insert("a".into(), ComposerState::Text);
                }
                3 => {
                    d.composers.clear();
                }
                4 => {
                    d.failed_polls = 1;
                }
                5 => {
                    d.terminals_polled_at_ms = None;
                }
                _ => {
                    d.workers.push(serde_json::from_value(serde_json::json!({"agentTerminalHandle":"a", "workerState":"succeeded"})).unwrap());
                }
            }
            assert!(r.tick(&d, &blocked, &reach, 1000).is_empty(), "{mode}");
        }
    }
    #[test]
    fn progress_sampling_gaps_keep_the_budget_and_clean_idle_resets_it() {
        let mut r = Recovery::default();
        let mut d = data(1000);
        d.terminals.truncate(1);
        let mut reach = Reachability::default();
        assert_eq!(tick(&mut r, &mut d, &mut reach, 1000).len(), 1);
        // Output resumes: the sampler drops both the error and the idle composer.
        d.network_errors.clear();
        d.composers.clear();
        assert!(tick(&mut r, &mut d, &mut reach, 32000).is_empty());
        assert!(r.owns("a"));
        d.network_errors
            .insert("a".into(), "connection error".into());
        d.composers.insert("a".into(), ComposerState::Empty);
        d.terminals[0].last_output_at = Some(Timestamp::Millis(32000));
        assert!(matches!(
            &tick(&mut r, &mut d, &mut reach, 33000)[..],
            [WhipAction::ResumeNetwork { attempt: 2, .. }]
        ));
        // An actual clean stopped turn ends the episode after its in-flight retry window.
        d.network_errors.clear();
        assert!(tick(&mut r, &mut d, &mut reach, 94000).is_empty());
        assert!(!r.owns("a"));
    }

    #[test]
    fn a_refused_send_stops_without_retrying_or_alerting_each_terminal() {
        let mut r = Recovery::default();
        let mut d = data(1000);
        let mut reach = Reachability::default();
        tick(&mut r, &mut d, &mut reach, 1000);
        r.failed_send("a");
        assert!(
            matches!(&tick(&mut r, &mut d, &mut reach, 6000)[..], [WhipAction::ResumeNetwork { handle, .. }] if handle == "b")
        );
        r.failed_send("b");
        assert!(
            matches!(&tick(&mut r, &mut d, &mut reach, 11000)[..], [WhipAction::NetworkRecoveryFailed { handles }] if handles.len() == 2)
        );
        assert!(tick(&mut r, &mut d, &mut reach, 16000).is_empty());
    }

    #[test]
    fn provider_specific_health_and_bounded_probe_backoff() {
        let mut reach = Reachability::default();
        for (now, delay) in [
            (0, 5000),
            (5000, 10000),
            (15000, 20000),
            (35000, 40000),
            (75000, 60000),
            (135000, 60000),
        ] {
            reach.record([false, false], now);
            assert!(!reach.due(now + delay - 1));
            assert!(reach.due(now + delay));
        }
        reach.record([false, true], 200000);
        let mut r = Recovery::default();
        assert!(
            matches!(&r.tick(&data(200000), &BTreeSet::new(), &reach, 200000)[..], [WhipAction::ResumeNetwork { handle, .. }] if handle == "b")
        );
        assert_eq!(r.offline_waiting, 1);
        assert!(!reach.ready(Provider::OpenAi, 300000));
    }
}
