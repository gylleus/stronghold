//! Watched replies survive display-history eviction until the request store acknowledges them.

use super::*;
use crate::envoy::requests::Thread;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MAX_PENDING: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDestination {
    pub conversation: String,
    pub person: bool,
    /// Whether the channel is internal and unshared and, outside #agent-comms, the checked
    /// `thread`'s root author is a home-team member.
    pub internal: Result<(), String>,
    pub thread: Option<Thread>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    pub request_id: String,
    pub thread: Thread,
    pub after_us: i64,
    #[serde(default)]
    pub borrowed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchState {
    pub watch: Watch,
    pub seen: BTreeSet<String>,
    pub api_cursor: String,
    pub caught_up: bool,
    pub subscribed: bool,
    pub next_poll_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchedReply {
    pub request_id: String,
    pub event: InboundEvent,
}
impl MatchedReply {
    pub fn key(&self) -> String {
        format!("{}:{}", self.request_id, self.event.id())
    }
}

impl<I: SlackIo> SlackChannel<I> {
    pub fn watches(&mut self, watches: Vec<Watch>) -> Result<(), String> {
        let old = self.inbox.clone();
        self.inbox.user_threads.extend(
            self.inbox
                .thread_watches
                .values()
                .map(|s| s.watch.thread.key()),
        );
        self.inbox
            .thread_watches
            .retain(|id, _| watches.iter().any(|w| &w.request_id == id));
        for watch in watches {
            self.inbox.user_threads.insert(watch.thread.key());
            let state = self
                .inbox
                .thread_watches
                .entry(watch.request_id.clone())
                .or_insert_with(|| WatchState {
                    watch: watch.clone(),
                    seen: BTreeSet::new(),
                    api_cursor: String::new(),
                    caught_up: false,
                    subscribed: watch.borrowed,
                    next_poll_ms: 0,
                });
            if state.watch != watch {
                state.seen.clear();
            }
            if watch.borrowed {
                state.subscribed = true;
            }
            state.watch = watch;
            state.api_cursor.clear();
            state.caught_up = false;
            state.next_poll_ms = 0;
        }
        if let Err(e) = self.inbox.save(&self.path) {
            self.inbox = old;
            return Err(e.to_string());
        }
        Ok(())
    }

    pub fn acknowledge_replies(&mut self, keys: &[String]) -> Result<(), String> {
        let old = self.inbox.clone();
        self.inbox
            .pending_replies
            .retain(|r| !keys.contains(&r.key()));
        if let Err(e) = self.inbox.save(&self.path) {
            self.inbox = old;
            return Err(e.to_string());
        }
        Ok(())
    }

    pub(super) fn capture_reply(&mut self, event: &InboundEvent) -> bool {
        let matching: Vec<_> = self
            .inbox
            .thread_watches
            .iter()
            .filter(|(_, s)| {
                s.watch.thread.matches(event)
                    && super::super::inbox::timestamp_us(&event.ts)
                        .is_some_and(|ts| ts > s.watch.after_us)
                    && !s.seen.contains(&event.id())
            })
            .map(|(id, _)| id.clone())
            .collect();
        if self.inbox.pending_replies.len() + matching.len() > MAX_PENDING {
            return false;
        }
        for id in matching {
            self.inbox
                .thread_watches
                .get_mut(&id)
                .unwrap()
                .seen
                .insert(event.id());
            self.inbox.pending_replies.push(MatchedReply {
                request_id: id,
                event: event.clone(),
            });
        }
        true
    }

    pub(super) fn poll_thread(
        &mut self,
        id: &str,
        now: i64,
        batch: &mut PollBatch,
    ) -> Result<(), String> {
        let state = self.inbox.thread_watches[id].clone();
        let thread = &state.watch.thread;
        if !self.settings.channels.contains(&thread.conversation)
            && !state.watch.borrowed
            && !state.subscribed
            && now >= state.next_poll_ms
            && !self.settings.dry_run
        {
            self.check_deadline()?;
            match self
                .io
                .thread_subscription(&self.bridge, thread, Some(&format!("envoy:{id}")))
            {
                Ok(()) => self.inbox.thread_watches.get_mut(id).unwrap().subscribed = true,
                Err(e) => batch.notices.push(e),
            }
        }
        let state = self.inbox.thread_watches[id].clone();
        if now < state.next_poll_ms {
            return Ok(());
        }
        if !state.caught_up
            || self.status != BridgeStatus::Ok
            || (!state.subscribed && !self.settings.channels.contains(&thread.conversation))
        {
            let mut params = vec![
                ("channel", thread.conversation.clone()),
                ("ts", thread.ts.clone()),
                ("limit", "100".into()),
            ];
            if !state.api_cursor.is_empty() {
                params.push(("cursor", state.api_cursor.clone()));
            }
            let value = self.api("conversations.replies", &params)?;
            let messages = value["messages"]
                .as_array()
                .ok_or("Thread response is missing messages")?;
            for value in messages {
                let mut e = event(value, &thread.conversation, EventKind::ThreadReply)?;
                if e.ts != thread.ts {
                    e.thread_ts = Some(thread.ts.clone());
                    if e.permalink.is_none()
                        && !self.is_own(&e.user)
                        && !state.seen.contains(&e.id())
                    {
                        let link = self.api(
                            "chat.getPermalink",
                            &[
                                ("channel", thread.conversation.clone()),
                                ("message_ts", e.ts.clone()),
                            ],
                        )?;
                        let link = link["permalink"]
                            .as_str()
                            .ok_or("Reply permalink is missing")?;
                        if Thread::from_link(link)?.conversation != thread.conversation {
                            return Err("Reply permalink has a different conversation".into());
                        }
                        e.permalink = Some(link.into());
                    }
                }
                if !self.ingest(e, batch) {
                    return Err("Reply handoff full; thread page retained for retry".into());
                }
            }
            let next = value["response_metadata"]["next_cursor"]
                .as_str()
                .unwrap_or_default();
            if next.is_empty() && value["has_more"] == true {
                return Err("Thread pagination missing cursor".into());
            }
            let state = self.inbox.thread_watches.get_mut(id).unwrap();
            state.api_cursor = next.into();
            state.caught_up = next.is_empty();
            state.next_poll_ms = if state.caught_up {
                now + self.settings.poll_secs as i64 * 1000
            } else {
                0
            };
        } else {
            self.inbox.thread_watches.get_mut(id).unwrap().next_poll_ms =
                now + self.settings.poll_secs as i64 * 1000;
        }
        Ok(())
    }

    pub(super) fn tail_thread(
        &mut self,
        thread: &Thread,
        batch: &mut PollBatch,
    ) -> Result<(), String> {
        validate_conversation(&thread.conversation)?;
        validate_ts(&thread.ts)?;
        let path = self
            .bridge
            .join("threads")
            .join(format!("{}-{}.jsonl", thread.conversation, thread.ts));
        let mut file = match File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        let meta = file.metadata().map_err(|e| e.to_string())?;
        let key = format!("thread:{}", thread.key());
        let mut cursor = self.inbox.cursors.get(&key).cloned().unwrap_or_default();
        if cursor.inode != meta.ino() || cursor.offset > meta.len() {
            cursor = Cursor {
                inode: meta.ino(),
                offset: 0,
            };
        }
        file.seek(SeekFrom::Start(cursor.offset))
            .map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(4 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        for line in bytes.split_inclusive(|b| *b == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            match parse_bridge_line(line) {
                Ok(BridgeLine::Event(e)) => {
                    let full = !self.ingest(e, batch);
                    if full {
                        break;
                    }
                }
                Ok(BridgeLine::Error(_)) => {
                    for state in self
                        .inbox
                        .thread_watches
                        .values_mut()
                        .filter(|s| s.watch.thread == *thread)
                    {
                        state.subscribed = state.watch.borrowed;
                        state.caught_up = false;
                        state.next_poll_ms = 0;
                    }
                    batch
                        .notices
                        .push(format!("Thread {} subscription error", thread.key()));
                }
                Ok(BridgeLine::Warning(reason)) => {
                    batch
                        .notices
                        .push(format!("Thread {}: {reason}", thread.key()));
                    if reason == "expiring" {
                        for s in self
                            .inbox
                            .thread_watches
                            .values_mut()
                            .filter(|s| s.watch.thread == *thread)
                        {
                            s.subscribed = s.watch.borrowed;
                        }
                    }
                }
                Err(e) => batch.notices.push(e),
                _ => {}
            }
            cursor.offset += line.len() as u64;
        }
        self.inbox.cursors.insert(key, cursor);
        Ok(())
    }

    pub fn binding_preview(
        &mut self,
        thread: &Thread,
    ) -> Result<crate::envoy::requests::BindingPreview, String> {
        validate_conversation(&thread.conversation)?;
        validate_ts(&thread.ts)?;
        let result = self.api(
            "conversations.replies",
            &[
                ("channel", thread.conversation.clone()),
                ("ts", thread.ts.clone()),
                ("limit", "1".into()),
            ],
        )?;
        let root = result["messages"]
            .as_array()
            .and_then(|messages| messages.iter().find(|m| m["ts"] == thread.ts))
            .ok_or("Thread root unavailable for review")?;
        let first_line: String = flatten::text(root)
            .lines()
            .find(|line| !flatten::is_label(line))
            .unwrap_or("(Empty thread root)")
            .chars()
            .take(500)
            .collect();
        let link = self.api(
            "chat.getPermalink",
            &[
                ("channel", thread.conversation.clone()),
                ("message_ts", thread.ts.clone()),
            ],
        )?;
        let slack_link = link["permalink"]
            .as_str()
            .ok_or("Thread permalink unavailable")?;
        if Thread::from_link(slack_link)? != *thread {
            return Err("Thread permalink conflicts with preview".into());
        }
        Ok(crate::envoy::requests::BindingPreview {
            thread: thread.clone(),
            first_line,
            slack_link: slack_link.into(),
        })
    }

    pub fn list_subscriptions(&mut self, now: i64) -> Result<Vec<(Thread, String)>, String> {
        parse_subscriptions(&self.io.subscriptions(&self.bridge)?, now)
    }
    pub fn remove_subscription(&mut self, thread: &Thread) -> Result<(), String> {
        if self.settings.dry_run {
            return Err("Dry run prevents subscription removal".into());
        }
        self.io.thread_subscription(&self.bridge, thread, None)
    }
    // Permission failures last until reconfiguration, just like user-group scope failures.
    fn dm_lookup(
        &mut self,
        method: &'static str,
        params: &[(&str, String)],
    ) -> Result<Value, String> {
        if let Some(error) = self.dm_lookup_errors.get(method) {
            return Err(error.clone());
        }
        let result = self.api(method, params);
        if let Err(error) = &result
            && scope_unavailable(error)
        {
            self.dm_lookup_errors.insert(method, error.clone());
        }
        result
    }

    fn retained_dm_recipient(&self, conversation: &str) -> Option<String> {
        // A sender identifies the peer, not whether that peer is human. users.info still
        // verifies that below; conflicting senders must never select an arbitrary person.
        let users: BTreeSet<_> = self
            .inbox
            .events()
            .iter()
            .chain(self.inbox.pending_replies.iter().map(|reply| &reply.event))
            .filter(|event| {
                event.channel_kind == "slack"
                    && event.conversation == conversation
                    && !self.inbox.is_deleted(&event.id())
                    && is_member_id(&event.user)
                    && !self.is_own(&event.user)
            })
            .map(|event| event.user.to_ascii_uppercase())
            .collect();
        if users.len() == 1 {
            users.into_iter().next()
        } else {
            None
        }
    }

    pub fn verify_auto_reply(
        &mut self,
        event: &InboundEvent,
    ) -> Result<crate::envoy::auto_reply::Identity, String> {
        let home = self.home_team()?;
        if event.conversation.starts_with('D') {
            let peer = match self.dm_lookup(
                "conversations.info",
                &[("channel", event.conversation.clone())],
            ) {
                Ok(value) => {
                    let value = ok(value)?;
                    if !flag(&value["channel"], "is_im")? {
                        return Err("destination is not a direct message".into());
                    }
                    string(&value["channel"], "user")?.to_owned()
                }
                Err(error) if scope_unavailable(&error) => self
                    .retained_dm_recipient(&event.conversation)
                    .ok_or("DM peer is not uniquely verified")?,
                Err(_) => return Err("DM identity lookup failed".into()),
            };
            if peer != event.user {
                return Err("DM peer differs from asker".into());
            }
        } else {
            self.internal_channel(&event.conversation, &home)?;
        }
        let value = self.home_member(&event.user, &home)?;
        let user = &value["user"];
        let asker_is_bot = flag(user, "is_bot")?;
        let name = user["real_name"]
            .as_str()
            .or_else(|| user["name"].as_str())
            .unwrap_or(&event.user);
        let name = if crate::envoy::secrets::scan(name).is_ok() {
            name
        } else {
            &event.user
        };
        let asker_name = format!(
            "{} ({})",
            name.chars()
                .filter(|c| !c.is_control())
                .take(100)
                .collect::<String>(),
            event.user
        );
        let thread_link = self.auto_reply_link(event)?;
        Ok(crate::envoy::auto_reply::Identity {
            asker_is_bot,
            asker_name,
            thread_link,
        })
    }

    fn home_team(&mut self) -> Result<String, String> {
        let auth = ok(self.api("auth.test", &[])?)?;
        Ok(string(&auth, "team_id")?.to_owned())
    }

    /// A home-team channel that no other team shares.
    fn internal_channel(&mut self, conversation: &str, home: &str) -> Result<(), String> {
        let value = ok(self.api("conversations.info", &[("channel", conversation.into())])?)?;
        let channel = &value["channel"];
        for field in [
            "is_ext_shared",
            "is_pending_ext_shared",
            "is_org_shared",
            "is_shared",
            "is_mpim",
            "is_im",
        ] {
            if flag(channel, field)? {
                return Err("channel is shared or not an internal channel".into());
            }
        }
        if string(channel, "context_team_id")? != home {
            return Err("channel belongs to another team".into());
        }
        let teams = channel["shared_team_ids"]
            .as_array()
            .ok_or("shared team identities missing")?;
        if teams.len() != 1 || teams[0].as_str() != Some(home) {
            return Err("channel team identities are not exclusively home".into());
        }
        Ok(())
    }

    /// `user`'s profile, when they are a home-team member who is neither a guest, external
    /// nor deleted.
    fn home_member(&mut self, user: &str, home: &str) -> Result<Value, String> {
        let value = ok(self.api("users.info", &[("user", user.into())])?)?;
        let profile = &value["user"];
        if string(profile, "team_id")? != home {
            return Err("asker belongs to another team".into());
        }
        if profile.get("is_stranger").is_some() && flag(profile, "is_stranger")? {
            return Err("asker is external".into());
        }
        for field in ["is_restricted", "is_ultra_restricted", "deleted"] {
            if flag(profile, field)? {
                return Err("asker is a guest or deleted".into());
            }
        }
        Ok(value)
    }

    /// An agent route the ruling may send to: an internal channel and, outside #agent-comms,
    /// a thread whose root author is a home-team member.
    fn internal_route(
        &mut self,
        conversation: &str,
        thread: Option<&Thread>,
    ) -> Result<(), String> {
        if conversation.starts_with('D') {
            return Err("DMs are not agent channels".into());
        }
        let home = self.home_team()?;
        self.internal_channel(conversation, &home)?;
        if let Some(thread) = thread.filter(|_| conversation != crate::envoy::settings::AGENT_COMMS)
        {
            let value = ok(self.api(
                "conversations.replies",
                &[
                    ("channel", thread.conversation.clone()),
                    ("ts", thread.ts.clone()),
                    ("limit", "1".into()),
                ],
            )?)?;
            let root = value["messages"]
                .as_array()
                .and_then(|m| m.iter().find(|m| m["ts"] == thread.ts.as_str()))
                .ok_or("thread root missing")?;
            self.home_member(string(root, "user")?, &home)?;
        }
        Ok(())
    }

    pub fn auto_reply_link(&mut self, event: &InboundEvent) -> Result<String, String> {
        let thread_link = match &event.permalink {
            Some(link) => link.clone(),
            None => {
                let value = self.api(
                    "chat.getPermalink",
                    &[
                        ("channel", event.conversation.clone()),
                        (
                            "message_ts",
                            event.thread_ts.clone().unwrap_or_else(|| event.ts.clone()),
                        ),
                    ],
                )?;
                if value["ok"] != true {
                    return Err("thread link lookup failed".into());
                }
                value["permalink"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("thread link missing")?
                    .to_owned()
            }
        };
        let link = url::Url::parse(&thread_link).map_err(|_| "thread link is invalid")?;
        if link.scheme() != "https"
            || !link.host_str().is_some_and(|h| h.ends_with(".slack.com"))
            || !link.username().is_empty()
            || link.password().is_some()
        {
            return Err("thread link is not a Slack link".into());
        }
        crate::envoy::secrets::scan(&thread_link)?;
        Ok(thread_link)
    }

    pub fn resolve_destination(
        &mut self,
        conversation: &str,
        thread: Option<Thread>,
    ) -> Result<ResolvedDestination, String> {
        super::super::requests::refuse_user(conversation, &self.settings.user_id)?;
        validate_conversation(conversation)?;
        let mut person = false;
        if conversation.starts_with('D') {
            let user = match self.dm_lookup("conversations.info", &[("channel", conversation.into())]) {
                Ok(value) => value["channel"]["user"]
                    .as_str()
                    .filter(|user| is_member_id(user))
                    .ok_or("DM recipient could not be verified")?
                    .to_owned(),
                Err(error) if scope_unavailable(&error) => self
                    .retained_dm_recipient(conversation)
                    .ok_or_else(|| format!(
                        "Cannot verify DM recipient: conversations.info failed ({error}) and retained events have no unique recipient. Add Slack scope im:read to a supported token, then reconfigure or restart Envoy."
                    ))?,
                Err(error) => return Err(error),
            };
            super::super::requests::refuse_user(&user, &self.settings.user_id)?;
            let info = self.dm_lookup("users.info", &[("user", user)])
                .map_err(|error| {
                    if scope_unavailable(&error) {
                        format!("Cannot verify DM recipient is a non-bot human: users.info failed ({error}). Add Slack scope users:read to a supported token, then reconfigure or restart Envoy.")
                    } else {
                        error
                    }
                })?;
            person = info["user"]["is_bot"] == false
                && info["user"]["is_app_user"] != true
                && info["user"]["deleted"] != true;
        }
        // The check costs Slack calls and only the ruling reads it.
        let internal = if self.settings.ruling {
            self.internal_route(conversation, thread.as_ref())
        } else {
            Err("the ruling is off".into())
        };
        Ok(ResolvedDestination {
            conversation: conversation.into(),
            person,
            internal,
            thread,
        })
    }
}

fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("identity field {key} missing"))
}

fn flag(v: &Value, key: &str) -> Result<bool, String> {
    v[key]
        .as_bool()
        .ok_or_else(|| format!("identity field {key} missing"))
}

fn ok(v: Value) -> Result<Value, String> {
    if v["ok"] == true {
        Ok(v)
    } else {
        Err("Slack identity lookup failed".into())
    }
}

fn scope_unavailable(error: &str) -> bool {
    error.contains("missing_scope") || error.contains("not_allowed_token_type")
}

pub fn parse_subscriptions(output: &str, now: i64) -> Result<Vec<(Thread, String)>, String> {
    let mut out = Vec::new();
    for line in output
        .lines()
        .filter(|l| !l.trim().is_empty() && *l != "no active subscriptions")
    {
        let identity = line.split("  ").next().unwrap_or_default();
        if identity.ends_with(" (channel)") {
            continue;
        }
        let mut words = identity.split_whitespace();
        let conversation = words.next().ok_or("Malformed subscription row")?;
        let ts = words.next().ok_or("Malformed subscription timestamp")?;
        validate_conversation(conversation)?;
        validate_ts(ts)?;
        let expires = line
            .split("  ")
            .find_map(|s| s.strip_prefix("expires="))
            .ok_or("Missing subscription expiry")?;
        if expires != "never"
            && expires
                .parse::<jiff::Timestamp>()
                .map_err(|_| "Invalid subscription expiry")?
                .as_millisecond()
                <= now
        {
            continue;
        }
        let label = if let Some(start) = line.find("  label=") {
            let mut de = serde_json::Deserializer::from_str(&line[start + 8..]);
            String::deserialize(&mut de).map_err(|_| "Malformed subscription label")?
        } else {
            format!("{conversation} {ts}")
        };
        if label.starts_with("envoy:") {
            continue;
        }
        out.push((
            Thread {
                conversation: conversation.into(),
                ts: ts.into(),
            },
            label,
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
