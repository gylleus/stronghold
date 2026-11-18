//! Drives the real Envoy core through a recorded Slack thread, nothing posted: the logic tick's
//! steps without the terminal.

use super::*;
use crate::envoy::channel::{OutboundMessage, SendReceipt};
use crate::envoy::facts::Job;
use crate::envoy::slack::{SlackIo, SlackSender};

/// The handle the replayed Envoy session runs under.
const HANDLE: &str = "envoy-replay";

/// Slack as one recorded thread: identity lookups say an internal human in an unshared
/// channel, and posting always fails.
#[derive(Clone)]
pub struct FixtureSlack {
    pub replies: Value,
    pub team: String,
    pub user_id: String,
    pub asker_name: String,
}

impl SlackSender for FixtureSlack {
    fn send(&mut self, _: &OutboundMessage) -> Result<SendReceipt, String> {
        Err("the replay never posts".into())
    }
}

impl SlackIo for FixtureSlack {
    fn api(&mut self, method: &str, params: &[(&str, String)]) -> Result<Value, String> {
        let param = |name: &str| {
            params
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        Ok(match method {
            "conversations.replies" => self.replies.clone(),
            "auth.test" => json!({"ok": true, "team_id": self.team, "user_id": self.user_id}),
            "conversations.info" => json!({"ok": true, "channel": {
                "is_ext_shared": false, "is_pending_ext_shared": false, "is_org_shared": false,
                "is_shared": false, "is_mpim": false, "is_im": false,
                "context_team_id": self.team, "shared_team_ids": [self.team],
            }}),
            "users.info" => json!({"ok": true, "user": {
                "team_id": self.team, "is_restricted": false, "is_ultra_restricted": false,
                "deleted": false, "is_bot": false, "real_name": self.asker_name,
            }}),
            "chat.getPermalink" => json!({"ok": true, "permalink": permalink(
                &param("channel"),
                &param("message_ts"),
            )}),
            "search.messages" => {
                json!({"ok": true, "messages": {"matches": [], "paging": {"pages": 1}}})
            }
            _ => json!({"ok": true, "messages": [], "has_more": false}),
        })
    }

    fn subscribe(&mut self, _: &std::path::Path, _: &str) -> Result<(), String> {
        Ok(())
    }
}

pub fn permalink(conversation: &str, ts: &str) -> String {
    format!(
        "https://example.slack.com/archives/{conversation}/p{}",
        ts.replace('.', "")
    )
}

/// Shifts each message's `ts`, `thread_ts` and `latest_reply` in a `conversations.replies`
/// response by one offset, so the question at `question_ts` is `age_s` old now; returns the
/// offset in seconds and the question's new ts.
pub fn rebase(replies: &mut Value, question_ts: &str, age_s: i64) -> Result<(i64, String), String> {
    let question = timestamp_us(question_ts).ok_or("question ts is not a Slack ts")? / 1_000_000;
    let shift = now_ms() / 1000 - age_s - question;
    for message in replies["messages"]
        .as_array_mut()
        .ok_or("replies have no messages")?
    {
        for field in ["ts", "thread_ts", "latest_reply"] {
            if let Some(ts) = message[field].as_str() {
                let (secs, micros) = ts.split_once('.').ok_or("malformed ts")?;
                let secs: i64 = secs.parse().map_err(|_| "malformed ts")?;
                message[field] = json!(format!("{}.{micros}", secs + shift));
            }
        }
    }
    let (secs, micros) = question_ts.split_once('.').ok_or("malformed ts")?;
    let secs: i64 = secs.parse().map_err(|_| "malformed ts")?;
    Ok((shift, format!("{}.{micros}", secs + shift)))
}

/// A recorded thread as the inbox holds it: the question as the mention search delivers it
/// (kind and permalink), the rest retained.
pub fn thread_events(
    replies: &Value,
    conversation: &str,
    question_ts: &str,
) -> Result<(Vec<InboundEvent>, InboundEvent), String> {
    let mut events = crate::envoy::facts::thread_from_replies(replies, conversation)?;
    let at = events
        .iter()
        .position(|e| e.ts == question_ts)
        .ok_or("the question is not in the thread")?;
    let mut question = events.remove(at);
    question.kind = EventKind::Mention;
    question.permalink = Some(permalink(conversation, &question.ts));
    Ok((events, question))
}

/// A `claude` stand-in that prints a recorded stream, so the real runner and verifier process it.
pub fn recorded_claude(dir: &std::path::Path, stream: &std::path::Path) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("claude");
    let body = format!(
        "#!/bin/sh\ncat >/dev/null\ncat '{}'\n",
        stream.display().to_string().replace('\'', r"'\''")
    );
    std::fs::write(&script, body)
        .and_then(|()| std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)))
        .map_err(|e| format!("Cannot write {}: {e}", script.display()))?;
    Ok(script)
}

pub struct FactPaths {
    pub claude: PathBuf,
    pub stronghold: PathBuf,
    pub home: PathBuf,
}

/// What one tick typed into the Envoy and raised for the user.
#[derive(Default)]
pub struct Tick {
    pub typed: Option<String>,
    pub notices: Vec<Incoming>,
}

pub struct Driver {
    core: AppEnvoy,
    next_action: ActionId,
}

impl Driver {
    /// A running Envoy core on `dir` whose session is [`HANDLE`], its inbox holding `retained`
    /// and `new`, with `new` waiting to be typed. The worker starts from the same inbox, as
    /// after its own poll; its Slack poll loop stays off until settings are applied.
    pub fn new(
        dir: PathBuf,
        slack: FixtureSlack,
        settings: EnvoySettings,
        paths: FactPaths,
        retained: &[InboundEvent],
        new: &[InboundEvent],
    ) -> Result<Self, String> {
        let mut inbox = Inbox::default();
        for event in retained.iter().chain(new) {
            inbox.insert(event.clone());
        }
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        let path = dir.join(crate::envoy::inbox::INBOX_FILE);
        inbox
            .save(&path)
            .map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
        let mut core = AppEnvoy::at(
            dir.clone(),
            &egui::Context::default(),
            slack,
            dir.join("bridge"),
        );
        if let Some(error) = core.error.take() {
            return Err(error);
        }
        settings.validate_policies()?;
        core.handle = Some(HANDLE.into());
        core.traffic_handle = Some(HANDLE.into());
        core.settings = settings;
        core.facts.paths = facts::Paths {
            claude: Some(paths.claude),
            stronghold: paths.stronghold,
            home: paths.home,
        };
        let inbox = core.inbox.clone();
        core.merge_polled(inbox, new.to_vec());
        Ok(Self {
            core,
            next_action: 1,
        })
    }

    /// Restores recorded thread ownership without changing Slack message text.
    pub fn own_thread(&mut self, conversation: &str, root: &str) {
        self.core
            .inbox
            .user_threads
            .insert(format!("{conversation}:{root}"));
    }

    pub fn core(&mut self) -> &mut AppEnvoy {
        &mut self.core
    }

    /// One logic tick with the terminal ready: poll the core, then type the next line due and
    /// settle it as delivered.
    pub fn tick(&mut self) -> Tick {
        let (notices, _) = self.core.poll_updates();
        let now = now_ms();
        self.core.flush_untriaged(now, false, &[]);
        let mut submitted = None;
        let next = self.next_action + 1;
        self.core.type_next(&[], &[], now, |action| {
            submitted = Some(action);
            next
        });
        let Some(action) = submitted else {
            return Tick {
                typed: None,
                notices,
            };
        };
        self.next_action = next;
        let typed = match &action {
            Action::Send { input, .. } => input.text.clone(),
            _ => None,
        };
        let result = ActionResult {
            id: next,
            action,
            outcome: Ok(()),
            note: None,
            prompt_outcome: None,
        };
        self.core.typed_done(&result, now_ms(), |_| {});
        Tick { typed, notices }
    }

    /// `envoy_event` as the Envoy's tool call returns it, from the worker's thread fetch.
    pub fn envoy_event(&self, id: &str) -> Result<Value, String> {
        let (reply, result) = Reply::pair();
        self.core.envoy_event(&json!({"id": id}), reply);
        result
            .recv_timeout(std::time::Duration::from_secs(30))
            .map_err(|e| e.to_string())?
            .map_err(|e| e.message)
    }

    pub fn triage(&mut self, args: &Value) -> Result<Value, String> {
        self.core.triage(args, &[])
    }

    pub fn find_facts(&mut self, args: &Value) -> Result<Value, String> {
        self.core
            .find_facts(args, &[], crate::envoy::facts::gate::Quota::default())
    }

    /// `envoy_draft` from the Envoy's session.
    pub fn draft(&mut self, args: Value) -> Result<Value, String> {
        self.core.request(&EnvoyCommand {
            method: "envoy_draft".into(),
            args,
            origin: crate::review::mark::Origin {
                terminal_handle: Some(HANDLE.into()),
                ..Default::default()
            },
        })
    }

    /// Replays the app's task-proposal approval in the isolated dry-run store.
    pub fn approve_proposal(&mut self, args: Value) -> Result<Value, String> {
        if !self.core.settings.dry_run {
            return Err("replay approvals require dry-run".into());
        }
        let value = self.core.request(&EnvoyCommand {
            method: "envoy_propose_task".into(),
            args,
            origin: crate::review::mark::Origin {
                terminal_handle: Some(HANDLE.into()),
                ..Default::default()
            },
        })?;
        let id = value["draft"]["id"].as_str().ok_or("proposal has no id")?;
        self.core.envoy_approve(id, None, true, |_| false)?;
        Ok(json!({"approved_proposal": self.core.queue()?.get(id)}))
    }

    /// Ticks until no fact-finder runs or `timeout` passes; returns what was typed meanwhile.
    pub fn wait_helpers(&mut self, timeout: std::time::Duration) -> Vec<String> {
        let deadline = std::time::Instant::now() + timeout;
        let mut typed = Vec::new();
        while self.core.facts.running() > 0 && std::time::Instant::now() < deadline {
            typed.extend(self.tick().typed);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        typed
    }

    pub fn jobs(&self) -> &[Job] {
        self.core.facts.store.jobs()
    }

    pub fn transcript(&self, job: &str) -> PathBuf {
        self.core.facts.store.transcript(job)
    }
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
