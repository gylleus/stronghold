//! Source I/O (Slack subprocesses, Gmail reads) is serialized here; the UI only sends work and
//! drains results.

use super::BridgeStatus;
use super::channel::{Channel, InboundEvent, OutboundMessage, SendReceipt};
use super::gmail::{self, GmailHealth, GmailIo, GmailPoller};
use super::inbox::Inbox;
use super::settings::{EnvoySettings, Source};
use super::slack::{SlackChannel, SlackIo};
use crate::control::{ControlError, ErrorCode, Reply};
use crossbeam_channel::{Receiver, Sender, unbounded};
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

pub enum Work {
    /// The permalink of `event`'s thread, for the auto-reply record `id`.
    RecordLink {
        id: String,
        event: InboundEvent,
    },
    VerifyAutoReply {
        id: String,
        revision: u64,
        event: InboundEvent,
    },
    Configure(Option<EnvoySettings>),
    Watches(Vec<super::slack::threads::Watch>),
    RecordedReplies(Vec<String>),
    Adopt,
    Remove(super::requests::Thread),
    Resolve {
        command: super::control::EnvoyCommand,
        /// The request's thread, whose root author an internal route needs checked.
        thread: Option<super::requests::Thread>,
        reply: Reply,
    },
    BindingPreview {
        command: super::control::EnvoyCommand,
        requester: Box<super::requests::Requester>,
        thread: super::requests::Thread,
        reply: Reply,
    },
    Forwarded(Vec<String>),
    DeleteEvents(Vec<String>),
    Send {
        id: String,
        message: OutboundMessage,
    },
    Thread {
        event: InboundEvent,
        note: Option<super::notes::ThreadNote>,
        /// The thread's fact-finder jobs, as their result lines show them.
        fact_finders: serde_json::Value,
        reply: Reply,
    },
    /// `envoy_thread`: the thread `conversation:ts`, answered through `reply`.
    ThreadAt {
        conversation: String,
        ts: String,
        note: Option<super::notes::ThreadNote>,
        reply: Reply,
    },
    /// Open ask `item`'s thread `<conversation>:<ts>`, read to see whether the user replied.
    AskThread {
        item: String,
        thread: String,
    },
    /// Types a filtered Gmail message to the Envoy after all.
    ShowFiltered(String),
    /// Settings for the send check while no session is attached.
    Policy(EnvoySettings),
}

/// A read of an open ask's thread, for the app's check whether the user replied.
pub struct ThreadRead {
    pub item: String,
    /// The ask's thread, `<conversation>:<ts>`.
    pub thread: String,
    /// The thread's root ts and messages.
    pub result: Result<(String, Vec<InboundEvent>), String>,
}

pub enum Update {
    RecordLink {
        id: String,
        result: Result<String, String>,
    },
    AutoReplyVerified {
        id: String,
        revision: u64,
        result: Result<super::auto_reply::Identity, String>,
    },
    SendCancelled {
        id: String,
    },
    DeletedEvents {
        ids: Vec<String>,
        result: Result<(), String>,
    },
    Polled {
        inbox: Inbox,
        events: Vec<InboundEvent>,
        bridge: BridgeStatus,
        notices: Vec<String>,
        /// When this poll ran: the app's liveness signal for the loop.
        polled_at_ms: i64,
    },
    Sent {
        id: String,
        result: Result<SendReceipt, String>,
    },
    Watches {
        watches: Vec<super::slack::threads::Watch>,
        result: Result<(), String>,
    },
    Removed {
        thread: super::requests::Thread,
        result: Result<(), String>,
    },
    Adopted(Result<Vec<(super::requests::Thread, String)>, String>),
    Resolved {
        command: super::control::EnvoyCommand,
        reply: Reply,
        result: Result<super::slack::threads::ResolvedDestination, String>,
    },
    BindingPreview {
        command: super::control::EnvoyCommand,
        requester: Box<super::requests::Requester>,
        reply: Reply,
        result: Result<super::requests::BindingPreview, String>,
    },
    AskThread(ThreadRead),
    /// The user's member id as `auth.test` reports it, resolved on each configure.
    UserId(String),
    /// Gmail's health whenever it changes.
    Gmail(GmailHealth),
    GmailError(String),
    /// Failed polls still prove that the worker is alive.
    PollError {
        error: String,
        polled_at_ms: i64,
    },
    Error(String),
}

pub struct Worker {
    tx: Sender<Work>,
    rx: Receiver<Update>,
    cancelled: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
}

impl Worker {
    pub fn spawn(
        path: PathBuf,
        inbox: Inbox,
        io: impl SlackIo + 'static,
        bridge: PathBuf,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        Self::spawn_with(path, inbox, io, gmail::Offline, bridge, wake)
    }

    pub fn spawn_with(
        path: PathBuf,
        inbox: Inbox,
        io: impl SlackIo + 'static,
        gmail: impl GmailIo + 'static,
        bridge: PathBuf,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, commands) = unbounded();
        let (results, rx) = unbounded();
        let cancelled =
            std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashSet::new()));
        let worker_cancelled = cancelled.clone();
        std::thread::spawn(move || {
            let inbox_path = path.clone();
            let mut slack = SlackChannel::new(io, inbox, path, bridge, EnvoySettings::default());
            let mut gmail = GmailPoller::new(gmail);
            let mut gmail_health = GmailHealth::Off;
            let mut active = false;
            // A second write check after the app's: no send reaches a read-only source.
            let mut writable = EnvoySettings::default();
            let mut published: Option<(Inbox, BridgeStatus, Vec<String>)> = None;
            let mut published_at_ms: Option<i64> = None;
            let mut last_error: Option<String> = None;
            loop {
                if gmail.health() != gmail_health {
                    gmail_health = gmail.health();
                    let _ = results.send(Update::Gmail(gmail_health));
                    wake();
                }
                match commands.recv_timeout(Duration::from_secs(2)) {
                    Ok(Work::Configure(settings)) => {
                        active = settings.is_some();
                        published = None;
                        gmail.configure(settings.as_ref().and_then(gmail::config));
                        if let Some(settings) = settings {
                            writable.clone_from(&settings);
                            slack.configure(settings);
                            match slack.resolve_user_id() {
                                Ok(Some(id)) => {
                                    let _ = results.send(Update::UserId(id));
                                    wake();
                                }
                                Ok(None) => {}
                                Err(e) => log::warn!(
                                    "envoy: {user}'s Slack id not resolved: {e}",
                                    user = crate::user::name()
                                ),
                            }
                        }
                    }
                    Ok(Work::Watches(watches)) => {
                        let result = slack.watches(watches.clone());
                        let _ = results.send(Update::Watches { watches, result });
                        wake();
                    }
                    Ok(Work::RecordedReplies(keys)) => {
                        if let Err(e) = slack.acknowledge_replies(&keys) {
                            let _ = results.send(Update::Error(e));
                            wake();
                        }
                    }
                    Ok(Work::Adopt) => {
                        let _ = results.send(Update::Adopted(
                            slack.list_subscriptions(crate::control::server::now_ms()),
                        ));
                        wake();
                    }
                    Ok(Work::Remove(thread)) => {
                        let result = slack.remove_subscription(&thread);
                        let _ = results.send(Update::Removed { thread, result });
                        wake();
                    }
                    Ok(Work::Resolve {
                        command,
                        thread,
                        reply,
                    }) => {
                        let result = slack.resolve_destination(
                            command.args["conversation"].as_str().unwrap_or_default(),
                            thread,
                        );
                        let _ = results.send(Update::Resolved {
                            command,
                            reply,
                            result,
                        });
                        wake();
                    }
                    Ok(Work::BindingPreview {
                        command,
                        requester,
                        thread,
                        reply,
                    }) => {
                        let result = slack.binding_preview(&thread);
                        let _ = results.send(Update::BindingPreview {
                            command,
                            requester,
                            reply,
                            result,
                        });
                        wake();
                    }
                    Ok(Work::Forwarded(ids)) => {
                        if let Err(e) = slack.mark_forwarded(&ids) {
                            let _ = results.send(Update::Error(e));
                            wake();
                        }
                    }
                    Ok(Work::DeleteEvents(ids)) => {
                        let result = slack.delete_events(&ids);
                        let _ = results.send(Update::DeletedEvents { ids, result });
                        wake();
                    }
                    Ok(Work::RecordLink { id, event }) => {
                        let result = slack.auto_reply_link(&event);
                        let _ = results.send(Update::RecordLink { id, result });
                        wake();
                    }
                    Ok(Work::VerifyAutoReply {
                        id,
                        revision,
                        event,
                    }) => {
                        let result = slack.verify_auto_reply(&event);
                        let _ = results.send(Update::AutoReplyVerified {
                            id,
                            revision,
                            result,
                        });
                        wake();
                    }
                    Ok(Work::Send { id, message }) => {
                        // Cancellation can overtake sends waiting in the command queue.
                        if worker_cancelled.lock().unwrap().remove(&id) {
                            let _ = results.send(Update::SendCancelled { id });
                            wake();
                            continue;
                        }
                        let result = writable
                            .check_write(&message.conversation)
                            .and_then(|()| slack.send(&message));
                        if results.send(Update::Sent { id, result }).is_err() {
                            break;
                        }
                        wake();
                    }
                    Ok(Work::Thread {
                        event,
                        note,
                        fact_finders,
                        reply,
                    }) => {
                        let live = if Source::of_conversation(&event.conversation) == Source::Gmail
                        {
                            gmail
                                .read_thread(&slack.inbox, &event.conversation)
                                .map(|(_, thread)| thread)
                        } else {
                            slack.thread(&event)
                        };
                        reply.send(Ok(thread_reply(
                            json!({"event": event, "note": note, "fact_finders": fact_finders}),
                            live,
                            || slack.inbox.thread(&event),
                        )));
                    }
                    Ok(Work::ThreadAt {
                        conversation,
                        ts,
                        note,
                        reply,
                    }) => {
                        let (root, live) =
                            match read_thread(&mut slack, &mut gmail, &conversation, &ts) {
                                Ok((root, mut thread)) => {
                                    slack.add_later_dm_messages(&conversation, &root, &mut thread);
                                    (root, Ok(thread))
                                }
                                Err(error) => (ts.clone(), Err(error)),
                            };
                        reply.send(Ok(thread_reply(
                            json!({"key": format!("{conversation}:{root}"), "note": note}),
                            live,
                            || slack.inbox.thread_at(&conversation, &ts),
                        )));
                    }
                    Ok(Work::AskThread { item, thread }) => {
                        let result = thread
                            .split_once(':')
                            .ok_or_else(|| format!("Bad thread {thread}"))
                            .and_then(|(conversation, ts)| {
                                read_thread(&mut slack, &mut gmail, conversation, ts)
                            });
                        let _ = results.send(Update::AskThread(ThreadRead {
                            item,
                            thread,
                            result,
                        }));
                        wake();
                    }
                    Ok(Work::Policy(settings)) => writable = settings,
                    Ok(Work::ShowFiltered(id)) => {
                        if let Err(error) = gmail.show(&mut slack.inbox, &inbox_path, &id) {
                            let _ = results.send(Update::GmailError(error));
                            wake();
                        }
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                }
                if active {
                    let now_ms = crate::control::server::now_ms();
                    gmail.poll(&mut slack.inbox, &inbox_path, now_ms);
                    let update = match slack.poll(now_ms) {
                        Ok(mut batch) => {
                            batch.events.extend(gmail.take_events());
                            batch.notices.extend_from_slice(gmail.notices());
                            let bridge = slack.health();
                            let unchanged =
                                published.as_ref().is_some_and(|(inbox, status, notices)| {
                                    inbox == &slack.inbox
                                        && *status == bridge
                                        && *notices == batch.notices
                                });
                            if unchanged
                                && last_error.is_none()
                                && !heartbeat_due(published_at_ms, now_ms)
                            {
                                continue;
                            }
                            last_error = None;
                            published = Some((slack.inbox.clone(), bridge, batch.notices.clone()));
                            published_at_ms = Some(now_ms);
                            Update::Polled {
                                inbox: slack.inbox.clone(),
                                events: batch.events,
                                bridge,
                                notices: batch.notices,
                                polled_at_ms: now_ms,
                            }
                        }
                        Err(e) => {
                            let Some(update) =
                                poll_error_update(e, &mut last_error, &mut published_at_ms, now_ms)
                            else {
                                continue;
                            };
                            update
                        }
                    };
                    if results.send(update).is_err() {
                        break;
                    }
                    wake();
                }
            }
        });
        Self { tx, rx, cancelled }
    }

    #[cfg(test)]
    pub(crate) fn test_pair() -> (Self, Receiver<Work>, Sender<Update>) {
        let (tx, commands) = unbounded();
        let (results, rx) = unbounded();
        (
            Self {
                tx,
                rx,
                cancelled: Default::default(),
            },
            commands,
            results,
        )
    }

    pub fn cancel_send(&self, id: &str) {
        self.cancelled.lock().unwrap().insert(id.into());
    }

    pub fn clear_cancelled(&self, id: &str) {
        self.cancelled.lock().unwrap().remove(id);
    }

    pub fn submit(&self, work: Work) -> Result<(), String> {
        self.tx.send(work).map_err(|e| {
            if let Work::Thread { reply, .. } | Work::ThreadAt { reply, .. } = e.0 {
                reply.send(Err(ControlError::new(
                    ErrorCode::Unavailable,
                    "Envoy worker stopped",
                )));
            }
            "Envoy worker stopped".into()
        })
    }
    pub fn updates(&self) -> Vec<Update> {
        self.rx.try_iter().collect()
    }
}

/// An unchanged poll is still reported this often, so the app can tell a quiet loop from a
/// wedged one (see [`crate::envoy::POLL_STALE_MS`]).
pub const HEARTBEAT_MS: i64 = 60_000;

/// Whether an unchanged poll result must be published anyway.
pub fn heartbeat_due(published_at_ms: Option<i64>, now_ms: i64) -> bool {
    published_at_ms.is_none_or(|at| now_ms.saturating_sub(at) >= HEARTBEAT_MS)
}

fn poll_error_update(
    error: String,
    last_error: &mut Option<String>,
    published_at_ms: &mut Option<i64>,
    now_ms: i64,
) -> Option<Update> {
    if last_error.as_ref() == Some(&error) && !heartbeat_due(*published_at_ms, now_ms) {
        return None;
    }
    *last_error = Some(error.clone());
    *published_at_ms = Some(now_ms);
    Some(Update::PollError {
        error,
        polled_at_ms: now_ms,
    })
}

/// The root ts and messages of the thread `ts` is in, from whichever source holds it.
fn read_thread<I: SlackIo, G: GmailIo>(
    slack: &mut SlackChannel<I>,
    gmail: &mut GmailPoller<G>,
    conversation: &str,
    ts: &str,
) -> Result<(String, Vec<InboundEvent>), String> {
    if Source::of_conversation(conversation) == Source::Gmail {
        gmail.read_thread(&slack.inbox, conversation)
    } else {
        slack.read_thread(conversation, ts)
    }
}

/// `head` with the thread a tool returns: the live read trimmed, or what the inbox kept when the
/// read failed.
fn thread_reply(
    mut head: serde_json::Value,
    live: Result<Vec<InboundEvent>, String>,
    cached: impl FnOnce() -> Vec<InboundEvent>,
) -> serde_json::Value {
    let (thread, error) = match live {
        Ok(thread) => (thread, None),
        Err(error) => (cached(), Some(error)),
    };
    let (thread, omitted) = trim_thread(thread);
    head["thread"] = json!(thread);
    head["omitted"] = json!(omitted);
    head["complete"] = json!(error.is_none());
    if let Some(error) = error {
        head["error"] = json!(error);
    }
    head
}

/// Thread messages kept: the root and the latest ones.
const THREAD_KEEP: usize = 15;
/// Characters kept of each thread message.
const THREAD_TEXT: usize = 1_500;

/// The root and the last [`THREAD_KEEP`] messages, each cut to [`THREAD_TEXT`] characters, and
/// how many were left out: agent threads run to hundreds of long messages.
pub fn trim_thread(mut thread: Vec<InboundEvent>) -> (Vec<InboundEvent>, usize) {
    let omitted = thread.len().saturating_sub(THREAD_KEEP + 1);
    if omitted > 0 {
        thread.drain(1..=omitted);
    }
    for e in &mut thread {
        if e.text.chars().count() > THREAD_TEXT {
            e.text = e.text.chars().take(THREAD_TEXT).collect::<String>() + "…";
        }
    }
    (thread, omitted)
}

#[cfg(test)]
mod trim_tests {
    use super::*;

    #[test]
    fn cancellation_overtakes_queued_send_and_worker_deletes_when_inactive() {
        struct Io {
            started: std::sync::mpsc::Sender<String>,
            resume: std::sync::mpsc::Receiver<()>,
        }
        impl super::super::slack::SlackSender for Io {
            fn send(&mut self, message: &OutboundMessage) -> Result<SendReceipt, String> {
                self.started.send(message.text.clone()).unwrap();
                self.resume.recv().unwrap();
                Ok(SendReceipt {
                    conversation: message.conversation.clone(),
                    ts: "1.000001".into(),
                })
            }
        }
        impl SlackIo for Io {
            fn api(&mut self, _: &str, _: &[(&str, String)]) -> Result<serde_json::Value, String> {
                panic!("inactive worker polled Slack")
            }
            fn subscribe(&mut self, _: &std::path::Path, _: &str) -> Result<(), String> {
                panic!("inactive worker subscribed")
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let (started, sent) = std::sync::mpsc::channel();
        let (resume, blocked) = std::sync::mpsc::channel();
        let worker = Worker::spawn(
            dir.path().join("inbox.json"),
            Inbox::default(),
            Io {
                started,
                resume: blocked,
            },
            dir.path().join("bridge"),
            || {},
        );
        let send = |id: &str| Work::Send {
            id: id.into(),
            message: OutboundMessage {
                conversation: "C123".into(),
                thread_ts: None,
                text: id.into(),
            },
        };
        worker.submit(send("already-started")).unwrap();
        assert_eq!(
            sent.recv_timeout(Duration::from_secs(5)).unwrap(),
            "already-started"
        );
        worker.submit(send("deleted")).unwrap();
        worker.cancel_send("deleted");
        worker
            .submit(Work::DeleteEvents(vec!["C123:1.000001".into()]))
            .unwrap();
        resume.send(()).unwrap();
        loop {
            match worker.rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                Update::Sent { id, result } => {
                    assert_eq!(id, "already-started");
                    assert!(result.is_ok());
                }
                Update::SendCancelled { id } => {
                    assert_eq!(id, "deleted");
                }
                Update::DeletedEvents { result, .. } => {
                    result.unwrap();
                    break;
                }
                _ => panic!("unexpected update"),
            }
        }
        assert!(sent.try_recv().is_err());
        assert!(
            Inbox::load(&dir.path().join("inbox.json"))
                .unwrap()
                .is_deleted("C123:1.000001")
        );
    }

    #[test]
    fn an_unchanged_poll_is_still_reported_once_a_minute() {
        assert!(heartbeat_due(None, 1_000));
        assert!(!heartbeat_due(Some(1_000), 1_000 + HEARTBEAT_MS - 1));
        assert!(heartbeat_due(Some(1_000), 1_000 + HEARTBEAT_MS));
    }

    #[test]
    fn repeated_poll_errors_still_publish_liveness() {
        let mut error = None;
        let mut published = None;
        assert!(matches!(
            poll_error_update("save failed".into(), &mut error, &mut published, 1000),
            Some(Update::PollError { .. })
        ));
        assert!(
            poll_error_update("save failed".into(), &mut error, &mut published, 1001).is_none()
        );
        assert!(
            matches!(poll_error_update("save failed".into(), &mut error, &mut published, 1000 + HEARTBEAT_MS), Some(Update::PollError { polled_at_ms, .. }) if polled_at_ms == 1000 + HEARTBEAT_MS)
        );
        assert!(
            poll_error_update(
                "different error".into(),
                &mut error,
                &mut published,
                1001 + HEARTBEAT_MS
            )
            .is_some()
        );
    }

    #[test]
    fn long_threads_keep_the_root_and_the_latest_messages_cut_short() {
        let thread: Vec<InboundEvent> = (0..40)
            .map(|i| {
                let mut e: InboundEvent = serde_json::from_value(json!({
                    "channel_kind":"slack","conversation":"C1","ts":format!("{i}.000001"),
                    "thread_ts":"0.000001","user":"U1","user_name":"a","text":"x".repeat(i * 100),
                    "kind":"thread_reply","permalink":null
                }))
                .unwrap();
                e.ts = format!("{i}.000001");
                e
            })
            .collect();
        let (kept, omitted) = trim_thread(thread);
        assert_eq!(omitted, 24);
        assert_eq!(kept.len(), 16);
        assert_eq!(kept[0].ts, "0.000001");
        assert_eq!(kept[1].ts, "25.000001");
        assert_eq!(kept[15].text.chars().count(), THREAD_TEXT + 1);
    }
}

#[cfg(test)]
mod gmail_tests {
    use super::*;
    use crate::envoy::gmail::fixtures::{FakeGmail, KARL, Mail};
    use crate::envoy::gmail::{FilteredMail, GmailError};
    use std::sync::{Arc, Mutex};

    const AT: i64 = 1_791_300_000_000;

    /// Slack with nothing to say: every API call fails; sends are recorded.
    struct QuietSlack(Arc<Mutex<Vec<String>>>);

    impl super::super::slack::SlackSender for QuietSlack {
        fn send(&mut self, message: &OutboundMessage) -> Result<SendReceipt, String> {
            self.0.lock().unwrap().push(message.conversation.clone());
            Ok(SendReceipt {
                conversation: message.conversation.clone(),
                ts: "1.000001".into(),
            })
        }
    }

    impl SlackIo for QuietSlack {
        fn api(&mut self, _: &str, _: &[(&str, String)]) -> Result<serde_json::Value, String> {
            Err("Slack API: offline".into())
        }
        fn subscribe(&mut self, _: &std::path::Path, _: &str) -> Result<(), String> {
            Err("offline".into())
        }
    }

    struct Rig {
        worker: Worker,
        sent: Arc<Mutex<Vec<String>>>,
        _dir: tempfile::TempDir,
    }

    /// A worker whose Gmail was enabled before, so its first poll reads history.
    fn rig(gmail: FakeGmail, filtered: Vec<FilteredMail>) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let mut inbox = Inbox::default();
        inbox.gmail.address = KARL.into();
        inbox.gmail.history_id = Some(100);
        inbox.gmail.enabled_ms = Some(1);
        inbox.gmail.filtered = filtered;
        let sent = Arc::new(Mutex::new(Vec::new()));
        let worker = Worker::spawn_with(
            dir.path().join("inbox.json"),
            inbox,
            QuietSlack(sent.clone()),
            gmail,
            dir.path().join("bridge"),
            || {},
        );
        Rig {
            worker,
            sent,
            _dir: dir,
        }
    }

    fn settings(gmail: bool) -> EnvoySettings {
        let mut settings = EnvoySettings::default();
        settings.sources.gmail.enabled = gmail;
        settings
    }

    fn mailbox(messages: &[Mail]) -> FakeGmail {
        let mut fake = FakeGmail::default();
        fake.on(
            "users/me/profile",
            Ok(json!({"emailAddress": KARL, "historyId": "100"})),
        );
        let added: Vec<_> = messages
            .iter()
            .map(|m| json!({"message": {"id": m.json()["id"], "labelIds": ["INBOX"]}}))
            .collect();
        fake.on(
            "users/me/history",
            Ok(json!({"history": [{"messagesAdded": added}], "historyId": "120"})),
        );
        let thread: Vec<_> = messages.iter().map(Mail::json).collect();
        fake.on(
            "users/me/threads/a0",
            Ok(json!({"id": "a0", "messages": thread})),
        );
        for m in messages {
            fake.mail(m);
        }
        fake
    }

    fn mail(id: &str, ms: i64) -> Mail {
        Mail::new(id, "a0", ms)
            .from("Sam Colleague <sam@example.com>")
            .header("Subject", "Acme preload")
            .plain("Can you check it?")
    }

    impl Rig {
        fn next(&self, mut pick: impl FnMut(Update) -> Option<Update>) -> Update {
            loop {
                let update = self
                    .worker
                    .rx
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap();
                if let Some(update) = pick(update) {
                    return update;
                }
            }
        }

        fn polled_with_events(&self) -> (Inbox, Vec<InboundEvent>, Vec<String>) {
            match self.next(|u| match u {
                Update::Polled { ref events, .. } if !events.is_empty() => Some(u),
                _ => None,
            }) {
                Update::Polled {
                    inbox,
                    events,
                    notices,
                    ..
                } => (inbox, events, notices),
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn gmail_needing_login_never_stops_slack_polling() {
        let mut fake = FakeGmail::default();
        fake.on("users/me/profile", Err(GmailError::NeedsLogin));
        let rig = rig(fake, vec![]);
        rig.worker
            .submit(Work::Configure(Some(settings(true))))
            .unwrap();
        let (mut health, mut notices) = (None, None);
        while health.is_none() || notices.is_none() {
            match rig.next(Some) {
                Update::Gmail(h) => health = Some(h),
                Update::Polled { notices: n, .. } => notices = Some(n),
                _ => {}
            }
        }
        assert_eq!(health, Some(GmailHealth::NeedsLogin));
        let notices = notices.unwrap();
        assert!(
            notices.contains(&"Gmail: needs login".to_owned()),
            "{notices:?}"
        );
        assert!(
            notices.iter().any(|n| n.contains("Slack")),
            "Slack still polled: {notices:?}"
        );
    }

    #[test]
    fn gmail_mail_is_published_while_slack_calls_fail() {
        let rig = rig(mailbox(&[mail("a1", AT)]), vec![]);
        rig.worker
            .submit(Work::Configure(Some(settings(true))))
            .unwrap();
        let (inbox, events, _) = rig.polled_with_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].conversation, "gmail_a0");
        assert!(inbox.get(&events[0].id()).is_some());
        assert_eq!(inbox.gmail.history_id, Some(120));
    }

    #[test]
    fn gmail_off_polls_nothing_and_reads_no_threads() {
        let fake = mailbox(&[mail("a1", AT)]);
        let calls = fake.calls.clone();
        let rig = rig(fake, vec![]);
        rig.worker
            .submit(Work::Configure(Some(settings(false))))
            .unwrap();
        rig.next(|u| matches!(u, Update::Polled { .. }).then_some(u));
        let (reply, answer) = crate::control::commands::Reply::pair();
        rig.worker
            .submit(Work::ThreadAt {
                conversation: "gmail_a0".into(),
                ts: "1791300000.000000".into(),
                note: None,
                reply,
            })
            .unwrap();
        let answer = answer
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(answer["error"], "Gmail is off or the Envoy isn't running");
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn gmail_threads_route_to_gmail_for_every_thread_read() {
        let messages = [
            mail("a1", AT),
            Mail::new("a2", "a0", AT + 60_000)
                .from(KARL)
                .labels(&["SENT"])
                .plain("Done"),
        ];
        let rig = rig(mailbox(&messages), vec![]);
        rig.worker
            .submit(Work::Configure(Some(settings(true))))
            .unwrap();
        let (_, events, _) = rig.polled_with_events();
        let (reply, answer) = crate::control::commands::Reply::pair();
        rig.worker
            .submit(Work::Thread {
                event: events[0].clone(),
                note: None,
                fact_finders: json!([]),
                reply,
            })
            .unwrap();
        let answer = answer
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(answer["complete"], true);
        assert_eq!(answer["thread"].as_array().unwrap().len(), 2);
        let (reply, answer) = crate::control::commands::Reply::pair();
        rig.worker
            .submit(Work::ThreadAt {
                conversation: "gmail_a0".into(),
                ts: "1791300000.000000".into(),
                note: None,
                reply,
            })
            .unwrap();
        let answer = answer
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(answer["key"], "gmail_a0:1791300000.000000");
        assert_eq!(answer["thread"][1]["user"], KARL);
        rig.worker
            .submit(Work::AskThread {
                item: "ask1".into(),
                thread: "gmail_a0:1791300000.000000".into(),
            })
            .unwrap();
        let read = match rig.next(|u| matches!(u, Update::AskThread(_)).then_some(u)) {
            Update::AskThread(read) => read,
            _ => unreachable!(),
        };
        let (root, thread) = read.result.unwrap();
        assert_eq!(root, "1791300000.000000");
        assert_eq!(thread[1].user, KARL);
    }

    #[test]
    fn showing_filtered_mail_publishes_it_on_the_next_tick() {
        let news = Mail::new("a1", "a0", AT)
            .from("news@example.org")
            .header("List-Id", "<n.example.org>")
            .plain("This week");
        let mut fake = mailbox(&[]);
        fake.mail(&news);
        let filtered = FilteredMail {
            message_id: "a1".into(),
            thread_id: "a0".into(),
            at_ms: crate::control::server::now_ms(),
            ..Default::default()
        };
        let rig = rig(fake, vec![filtered]);
        rig.worker
            .submit(Work::Configure(Some(settings(true))))
            .unwrap();
        rig.worker.submit(Work::ShowFiltered("a1".into())).unwrap();
        let (inbox, events, _) = rig.polled_with_events();
        assert_eq!(events[0].text, "This week");
        assert!(inbox.gmail.filtered.is_empty());
    }

    #[test]
    fn the_worker_refuses_sends_to_read_only_sources() {
        let rig = rig(FakeGmail::default(), vec![]);
        let send = |conversation: &str| Work::Send {
            id: conversation.into(),
            message: OutboundMessage {
                conversation: conversation.into(),
                thread_ts: None,
                text: "hi".into(),
            },
        };
        let result = |rig: &Rig| match rig.next(|u| matches!(u, Update::Sent { .. }).then_some(u)) {
            Update::Sent { result, .. } => result,
            _ => unreachable!(),
        };
        rig.worker.submit(send("gmail_a0")).unwrap();
        assert_eq!(result(&rig), Err(Source::Gmail.refusal()));
        rig.worker.submit(send("C123")).unwrap();
        assert!(result(&rig).is_ok());
        let mut off = settings(false);
        off.sources.slack.write = false;
        rig.worker.submit(Work::Configure(Some(off))).unwrap();
        rig.worker.submit(send("C123")).unwrap();
        assert_eq!(result(&rig), Err(Source::Slack.refusal()));
        rig.worker.submit(Work::Policy(settings(false))).unwrap();
        rig.worker.submit(send("C123")).unwrap();
        assert!(
            result(&rig).is_ok(),
            "settings saved while detached reach the check"
        );
        assert_eq!(*rig.sent.lock().unwrap(), ["C123", "C123"]);
    }
}
