//! When the app refuses to start a fact-finder; the Envoy's own judgement is not enough.

use super::Job;
use crate::envoy::auto_reply::{DAY, inbound, thread_root};
use crate::envoy::channel::{EventKind, InboundEvent};
use crate::envoy::settings::EnvoySettings;
use crate::envoy::triage::Relevance;
use serde_json::Value;

const VERDICT_MS: i64 = 3_600_000;
const RUNNING: usize = 2;
const PER_DAY: usize = 12;
const PER_THREAD: usize = 2;
const QUOTA_REFUSE: f64 = 95.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub event: String,
    pub question: String,
    pub why_not_local: String,
    pub hints: Vec<String>,
}

impl Ask {
    pub fn parse(args: &Value) -> Result<Self, String> {
        let text = |key: &str, max: usize| -> Result<String, String> {
            let value = args[key]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("{key} is required"))?;
            if value.chars().count() > max {
                return Err(format!("{key} must be at most {max} characters"));
            }
            Ok(value.to_owned())
        };
        let hints = match &args["hints"] {
            Value::Null => Vec::new(),
            Value::Array(items) if items.len() <= 5 => items
                .iter()
                .map(|h| {
                    h.as_str()
                        .filter(|h| h.chars().count() <= 200)
                        .map(str::to_owned)
                        .ok_or("hints must be at most 5 strings of 200 characters")
                })
                .collect::<Result<_, _>>()?,
            _ => return Err("hints must be at most 5 strings of 200 characters".into()),
        };
        Ok(Self {
            event: text("event", 200)?,
            question: text("question", 500)?,
            why_not_local: text("why_not_local", 300)?,
            hints,
        })
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Quota {
    pub weekly_percent: Option<f64>,
    /// At or above the spawn settings' weekly threshold.
    pub over_threshold: bool,
}

pub struct Inputs<'a> {
    pub settings: &'a EnvoySettings,
    pub envoy_running: bool,
    pub event: Option<&'a InboundEvent>,
    pub find_facts_at: Option<i64>,
    pub relevance: Relevance,
    pub user_id: &'a str,
    pub user_name: &'a str,
    pub jobs: &'a [Job],
    pub quota: Quota,
    pub now: i64,
}

/// The parsed ask and the model to run, or why no helper starts.
pub fn admit(args: &Value, i: &Inputs) -> Result<(Ask, String), String> {
    if !i.settings.fact_finders {
        return Err("fact-finders are off".into());
    }
    if !i.envoy_running {
        return Err("Envoy is stopped or paused".into());
    }
    let ask = Ask::parse(args)?;
    let event = i.event.ok_or("fact-finders answer Slack events only")?;
    if i.find_facts_at
        .is_none_or(|at| i.now.saturating_sub(at) > VERDICT_MS)
    {
        return Err("no find_facts verdict for this event in the last hour".into());
    }
    if i.relevance == Relevance::None {
        return Err("event is neither addressed to the user nor in an owned channel".into());
    }
    if event.kind == EventKind::Pin
        || i.user_id.is_empty()
        || event.user.is_empty()
        || event.user.eq_ignore_ascii_case(i.user_id)
    {
        return Err("event is a pin, self-authored, or has unknown identity".into());
    }
    let ts = crate::envoy::inbox::timestamp_us(&event.ts).ok_or("invalid event timestamp")? / 1000;
    if ts > i.now || i.now.saturating_sub(ts) > DAY {
        return Err("event is outside the 24-hour freshness window".into());
    }
    // The same text the auto-reply gate checks: own words for addressing; `inbound` screens
    // the whole message and reads the question from the author's own words.
    if crate::envoy::addressee::addresses_others(
        crate::envoy::slack::flatten::own_text(&event.text),
        i.user_id,
    ) {
        return Err("event addresses someone else".into());
    }
    inbound(&event.text, i.user_name, i.user_id)?;
    let recent: Vec<&Job> = i
        .jobs
        .iter()
        .filter(|j| i.now.saturating_sub(j.created_ms) <= DAY)
        .collect();
    if i.jobs.iter().filter(|j| j.status.active()).count() >= RUNNING {
        return Err(format!("fact-finder limit reached: {RUNNING} running"));
    }
    if recent.len() >= PER_DAY {
        return Err(format!("fact-finder limit reached: {PER_DAY} per 24 hours"));
    }
    let root = thread_root(event);
    if recent
        .iter()
        .filter(|j| j.conversation == event.conversation && j.thread_root == root)
        .count()
        >= PER_THREAD
    {
        return Err(format!(
            "fact-finder limit reached: {PER_THREAD} per thread per 24 hours"
        ));
    }
    if let Some(used) = i.quota.weekly_percent.filter(|u| *u >= QUOTA_REFUSE) {
        return Err(format!("Claude weekly quota at {used:.0}%"));
    }
    for text in [&ask.question, &ask.why_not_local]
        .into_iter()
        .chain(&ask.hints)
    {
        crate::envoy::secrets::scan(text)?;
    }
    let model = if i.quota.over_threshold {
        "haiku".into()
    } else {
        i.settings.fact_model.clone()
    };
    Ok((ask, model))
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
