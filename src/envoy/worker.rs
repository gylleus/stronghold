//! Source I/O (Slack subprocesses, Gmail reads) is serialized here; the UI only sends work and
//! drains results.

use super::BridgeStatus;
use super::channel::{Channel, InboundEvent, OutboundMessage, SendReceipt};
use super::gmail::{self, GmailHealth, GmailIo, GmailSource};
use super::inbox::Inbox;
use super::settings::EnvoySettings;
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
            let mut gmail = GmailSource::new(gmail);
            let mut gmail_health = GmailHealth::Off;
            let mut active = false;
            let mut published: Option<(Inbox, BridgeStatus, Vec<String>)> = None;
            let mut published_at_ms: Option<i64> = None;
            let mut last_error: Option<String> = None;
            loop {
                match commands.recv_timeout(Duration::from_secs(2)) {
                    Ok(Work::Configure(settings)) => {
                        active = settings.is_some();
                        published = None;
                        gmail.configure(settings.as_ref().and_then(gmail::config));
                        if gmail.health() != gmail_health {
                            gmail_health = gmail.health();
                            let _ = results.send(Update::Gmail(gmail_health));
                            wake();
                        }
                        if let Some(settings) = settings {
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
                        let result = slack.send(&message);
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
                        let live = if gmail::thread_of(&event.conversation).is_some() {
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
                        let read = if gmail::thread_of(&conversation).is_some() {
                            gmail.read_thread(&slack.inbox, &conversation)
                        } else {
                            slack.read_thread(&conversation, &ts)
                        };
                        let (root, live) = match read {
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
                                if gmail::thread_of(conversation).is_some() {
                                    gmail.read_thread(&slack.inbox, conversation)
                                } else {
                                    slack.read_thread(conversation, ts)
                                }
                            });
                        let _ = results.send(Update::AskThread(ThreadRead {
                            item,
                            thread,
                            result,
                        }));
                        wake();
                    }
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
                    if gmail.health() != gmail_health {
                        gmail_health = gmail.health();
                        let _ = results.send(Update::Gmail(gmail_health));
                        wake();
                    }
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
