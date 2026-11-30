use super::*;
use serde_json::json;

#[derive(Default)]
struct Fake {
    subscriptions: usize,
    broken: Option<String>,
    recipient: Option<String>,
    conversation_error: Option<String>,
    user_error: Option<String>,
    calls: Vec<String>,
    user_lookups: Vec<String>,
    bot: bool,
    app: bool,
    deleted: bool,
    root: Option<Value>,
    /// `conversations.info` for a channel, and the home team `auth.test` reports.
    channel_info: Option<Value>,
    member: Option<Value>,
}
impl SlackSender for Fake {
    fn send(&mut self, _: &OutboundMessage) -> Result<SendReceipt, String> {
        panic!("ingestion must not send")
    }
}
impl SlackIo for Fake {
    fn api(&mut self, method: &str, params: &[(&str, String)]) -> Result<Value, String> {
        self.calls.push(method.into());
        if method == "chat.getPermalink" {
            let channel = &params.iter().find(|(k, _)| *k == "channel").unwrap().1;
            let ts = &params
                .iter()
                .find(|(k, _)| *k == "message_ts")
                .unwrap()
                .1
                .replace('.', "");
            return Ok(
                json!({"ok":true,"permalink":format!("https://example.slack.com/archives/{channel}/p{ts}")}),
            );
        }
        if method == "auth.test" && self.channel_info.is_some() {
            return Ok(json!({"ok":true,"team_id":"THOME"}));
        }
        if method == "conversations.info" {
            if let Some(error) = &self.conversation_error {
                return Err(error.clone());
            }
            if let Some(info) = &self.channel_info {
                return Ok(json!({"ok":true,"channel":info}));
            }
            return Ok(
                json!({"ok":true,"channel":{"user":self.recipient.as_deref().unwrap_or("UKARL")}}),
            );
        }
        if method == "users.info" {
            self.user_lookups.push(
                params
                    .iter()
                    .find(|(key, _)| *key == "user")
                    .unwrap()
                    .1
                    .clone(),
            );
            if let Some(error) = &self.user_error {
                return Err(error.clone());
            }
            if let Some(member) = &self.member {
                return Ok(json!({"ok":true,"user":member}));
            }
            return Ok(
                json!({"ok":true,"user":{"is_bot":self.bot,"is_app_user":self.app,"deleted":self.deleted}}),
            );
        }
        if method != "conversations.replies" {
            return Ok(json!({"ok":true,"messages":{"matches":[],"paging":{"pages":1}}}));
        }
        let channel = params
            .iter()
            .find(|(k, _)| *k == "channel")
            .unwrap()
            .1
            .clone();
        if self.broken.as_ref() == Some(&channel) {
            return Err("fixture denied".into());
        }
        if params
            .iter()
            .any(|(key, value)| *key == "limit" && value == "1")
        {
            let ts = &params.iter().find(|(k, _)| *k == "ts").unwrap().1;
            let mut root = self
                .root
                .clone()
                .unwrap_or_else(|| json!({"text":"Root context\nSecond line"}));
            root["ts"] = json!(ts);
            return Ok(json!({"ok":true,"messages":[root]}));
        }
        Ok(
            json!({"ok":true,"messages":[ {"ts":"2.000001","thread_ts":"1.000001","user":"UOTHER","text":"Fixture reply"}]}),
        )
    }
    fn subscribe(&mut self, _: &Path, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn thread_subscription(
        &mut self,
        bridge: &Path,
        _: &Thread,
        _: Option<&str>,
    ) -> Result<(), String> {
        assert!(bridge.join("fixture").exists());
        self.subscriptions += 1;
        Ok(())
    }
}
fn channel(dir: &Path) -> SlackChannel<Fake> {
    let bridge = dir.join("bridge");
    std::fs::create_dir_all(bridge.join("threads")).unwrap();
    std::fs::write(bridge.join("fixture"), "").unwrap();
    std::fs::write(bridge.join("heartbeat"), "1970-01-01T00:00:00Z").unwrap();
    SlackChannel::new(
        Fake::default(),
        Inbox::default(),
        dir.join("inbox.json"),
        bridge,
        EnvoySettings {
            channels: Vec::new(),
            dry_run: false,
            ..Default::default()
        },
    )
}
fn watch(id: &str, channel: &str) -> Watch {
    Watch {
        request_id: id.into(),
        thread: Thread {
            conversation: channel.into(),
            ts: "1.000001".into(),
        },
        after_us: 1_000_001,
        borrowed: false,
    }
}
fn reply(n: usize) -> InboundEvent {
    InboundEvent {
        channel_kind: "slack".into(),
        conversation: "D123".into(),
        ts: format!("{n}.000001"),
        thread_ts: Some("1.000001".into()),
        user: "UOTHER".into(),
        user_name: "Avery".into(),
        text: "fixture".into(),
        kind: EventKind::ThreadReply,
        permalink: None,
        email: None,
    }
}

#[test]
fn durable_handoff_ignores_display_floor_and_applies_backpressure() {
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    channel.watches(vec![watch("r", "D123")]).unwrap();
    assert!(channel.capture_reply(&reply(2)));
    for n in 10_000..12_100 {
        let mut unrelated = reply(n);
        unrelated.conversation = "COTHER".into();
        channel.inbox.insert(unrelated);
    }
    assert!(channel.inbox.get(&reply(2).id()).is_none());
    assert!(
        channel.capture_reply(&reply(3)),
        "late reply below global display floor survives"
    );
    channel.inbox.save(&channel.path).unwrap();
    let restored = Inbox::load(&channel.path).unwrap();
    assert_eq!(restored.pending_replies.len(), 2);
    channel.inbox = restored;
    assert!(channel.capture_reply(&reply(2)));
    assert_eq!(channel.inbox.pending_replies.len(), 2);
    for n in 4..MAX_PENDING + 2 {
        assert!(channel.capture_reply(&reply(n)));
    }
    assert_eq!(channel.inbox.pending_replies.len(), MAX_PENDING);
    assert!(!channel.capture_reply(&reply(MAX_PENDING + 2)));
    channel
        .acknowledge_replies(&[channel.inbox.pending_replies[0].key()])
        .unwrap();
    assert!(channel.capture_reply(&reply(MAX_PENDING + 2)));
}

#[test]
fn installation_catches_fast_reply_even_after_channel_cursor_and_display_eviction() {
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    for n in 10_000..12_100 {
        channel.inbox.insert(reply(n));
    }
    channel.watches(vec![watch("r", "D123")]).unwrap();
    channel.poll(10).unwrap();
    assert_eq!(channel.inbox.pending_replies.len(), 1);
    assert_eq!(channel.inbox.pending_replies[0].event.ts, "2.000001");
    assert_eq!(
        channel.inbox.pending_replies[0].event.permalink.as_deref(),
        Some("https://example.slack.com/archives/D123/p2000001")
    );
    let restored = Inbox::load(&channel.path).unwrap();
    assert_eq!(restored.pending_replies, channel.inbox.pending_replies);
    channel.watches(vec![watch("r", "D123")]).unwrap();
    channel.poll(11).unwrap();
    assert_eq!(channel.inbox.pending_replies.len(), 1);
}

#[test]
fn routing_verifies_dm_recipient_and_refuses_karl() {
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    channel.settings.user_id = "UKARL".into();
    assert!(
        channel
            .resolve_destination("D123", None)
            .unwrap_err()
            .contains("ask_user")
    );
    assert_eq!(
        channel
            .resolve_destination("C123", None)
            .unwrap()
            .conversation,
        "C123"
    );
}

#[test]
fn broken_thread_does_not_starve_other_watches_and_feed_errors_repair() {
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    channel.io.broken = Some("D111".into());
    channel
        .watches(vec![watch("a", "D111"), watch("b", "D222")])
        .unwrap();
    let batch = channel.poll(10).unwrap();
    assert!(!batch.notices.is_empty());
    assert!(
        channel
            .inbox
            .pending_replies
            .iter()
            .any(|r| r.request_id == "b")
    );
    let before = channel.io.subscriptions;
    std::fs::write(
        channel.bridge.join("threads/D222-1.000001.jsonl"),
        "{\"type\":\"error\",\"reason\":\"membership\"}\n",
    )
    .unwrap();
    channel.poll(11).unwrap();
    assert!(!channel.inbox.thread_watches["b"].subscribed);
    channel.poll(120_100).unwrap();
    assert!(channel.io.subscriptions > before);
}

#[test]
fn adoption_parser_uses_cli_identities_not_paths_and_rejects_partial_garbage() {
    let output = "C123 (channel)  expires=never  file=/ignored\nD123 1.000001  label=\"Avery  test\"  created=?  expires=never  last_activity=-  file=/do/not/read\nD456 2.000001  expires=1970-01-01T00:00:00Z\n";
    let parsed = parse_subscriptions(output, 1).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].1, "Avery  test");
    assert!(parse_subscriptions(&format!("{output}malformed\n"), 1).is_err());
    assert!(
        parse_subscriptions("no active subscriptions\n", 0)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn borrowed_watch_reads_without_relabeling_or_resubscribing() {
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    let mut borrowed = watch("adopted", "D123");
    borrowed.borrowed = true;
    channel.watches(vec![borrowed.clone()]).unwrap();
    assert!(channel.inbox.thread_watches["adopted"].subscribed);
    std::fs::write(channel.bridge.join("threads/D123-1.000001.jsonl"),
        "{\"type\":\"reply\",\"channel\":\"D123\",\"ts\":\"2.000001\",\"thread_ts\":\"1.000001\",\"user\":\"UOTHER\",\"text\":\"Borrowed reply\"}\n{\"type\":\"error\",\"reason\":\"membership\"}\n").unwrap();
    channel.poll(10).unwrap();
    assert_eq!(channel.inbox.pending_replies.len(), 1);
    channel.watches(vec![borrowed]).unwrap();
    channel.poll(120_100).unwrap();
    assert_eq!(channel.io.subscriptions, 0);
    assert!(channel.inbox.thread_watches["adopted"].subscribed);
}

#[test]
fn dm_person_classification_rejects_bots_and_app_users() {
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    channel.io.recipient = Some("UPERSON".into());
    assert!(channel.resolve_destination("D123", None).unwrap().person);
    channel.io.bot = true;
    assert!(!channel.resolve_destination("D123", None).unwrap().person);
    channel.io.bot = false;
    channel.io.app = true;
    assert!(!channel.resolve_destination("D123", None).unwrap().person);
    assert!(!channel.resolve_destination("C123", None).unwrap().person);
}

#[test]
fn adoption_skips_envoy_labels_and_preview_only_reads_root_context() {
    let parsed = parse_subscriptions("D123 1.000001  label=\"envoy:request-1\"  expires=never\nD456 2.000001  label=\"Borrowed\"  expires=never\n", 0).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].0.conversation, "D456");
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    let thread = watch("r", "D123").thread;
    let preview = channel.binding_preview(&thread).unwrap();
    assert_eq!(preview.thread, thread);
    assert_eq!(preview.first_line, "Root context");
    assert_eq!(
        preview.slack_link,
        "https://example.slack.com/archives/D123/p1000001"
    );
    assert_eq!(channel.io.subscriptions, 0);
    assert!(channel.inbox.thread_watches.is_empty());
    channel.io.root = Some(json!({"subtype":"bot_message","bot_id":"B1","text":"",
        "attachments":[{"title":"Disk full on db-1","text":"97% used","fallback":"Disk full"}]}));
    let preview = channel.binding_preview(&thread).unwrap();
    assert_eq!(preview.first_line, "Disk full on db-1");
    channel.io.root = Some(json!({"subtype":"bot_message","bot_id":"B1"}));
    let preview = channel.binding_preview(&thread).unwrap();
    assert_eq!(preview.first_line, "(Empty thread root)");
    channel.io.root = Some(json!({"user":"U2","text":"",
        "attachments":[{"is_share":true,"author_name":"Casey","text":"Deploy is stuck"}]}));
    let preview = channel.binding_preview(&thread).unwrap();
    assert_eq!(preview.first_line, "Deploy is stuck");
}

#[test]
fn removed_watches_keep_thread_ownership_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    channel.watches(vec![watch("request", "C123")]).unwrap();
    channel.watches(vec![]).unwrap();
    let inbox = Inbox::load(&channel.path).unwrap();
    assert!(inbox.thread_watches.is_empty());
    assert!(inbox.user_threads.contains("C123:1.000001"));
}

#[test]
fn dm_scope_failure_uses_retained_sender_and_caches_the_failure() {
    for code in ["missing_scope", "not_allowed_token_type"] {
        let dir = tempfile::tempdir().unwrap();
        let mut channel = channel(dir.path());
        channel.settings.user_id = "UKARL".into();
        channel.io.conversation_error = Some(format!("Slack API: {code}"));
        channel.inbox.insert(reply(2));
        for _ in 0..2 {
            assert!(channel.resolve_destination("D123", None).unwrap().person);
        }
        assert_eq!(
            channel
                .io
                .calls
                .iter()
                .filter(|m| *m == "conversations.info")
                .count(),
            1
        );
        assert_eq!(
            channel
                .io
                .calls
                .iter()
                .filter(|m| *m == "users.info")
                .count(),
            2
        );
        assert_eq!(channel.io.user_lookups, ["UOTHER", "UOTHER"]);
        channel.configure(channel.settings.clone());
        assert!(channel.resolve_destination("D123", None).unwrap().person);
        assert_eq!(
            channel
                .io
                .calls
                .iter()
                .filter(|m| *m == "conversations.info")
                .count(),
            2
        );
    }
}

#[test]
fn dm_scope_failure_without_unique_recipient_names_im_read() {
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    channel.settings.user_id = "UKARL".into();
    channel.io.conversation_error = Some("Slack API: missing_scope".into());
    for user in ["UKARL", "", "UOTHER", "UAMBIGUOUS"] {
        let mut event = reply(channel.inbox.events().len() + 2);
        event.user = user.into();
        channel.inbox.insert(event);
        if user != "UOTHER" {
            let error = channel.resolve_destination("D123", None).unwrap_err();
            assert!(error.contains("im:read"), "{error}");
            assert!(error.contains("recipient"), "{error}");
        }
    }
    assert_eq!(channel.io.calls, ["conversations.info"]);
}

#[test]
fn dm_scope_fallback_still_rejects_bots_and_apps() {
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    channel.io.conversation_error = Some("Slack API: missing_scope".into());
    channel.inbox.insert(reply(2));
    channel.io.bot = true;
    assert!(!channel.resolve_destination("D123", None).unwrap().person);
    channel.io.bot = false;
    channel.io.app = true;
    assert!(!channel.resolve_destination("D123", None).unwrap().person);
    channel.io.app = false;
    channel.io.deleted = true;
    assert!(!channel.resolve_destination("D123", None).unwrap().person);
}

#[test]
fn dm_user_scope_failure_names_users_read_and_is_cached() {
    for code in ["missing_scope", "not_allowed_token_type"] {
        let dir = tempfile::tempdir().unwrap();
        let mut channel = channel(dir.path());
        channel.io.conversation_error = Some("Slack API: missing_scope".into());
        channel.io.user_error = Some(format!("Slack API: {code}"));
        channel.inbox.insert(reply(2));
        for _ in 0..2 {
            let error = channel.resolve_destination("D123", None).unwrap_err();
            assert!(error.contains("users:read"), "{error}");
            assert!(error.contains(code), "{error}");
        }
        assert_eq!(channel.io.calls, ["conversations.info", "users.info"]);
        channel.io.user_error = None;
        channel.configure(channel.settings.clone());
        assert!(channel.resolve_destination("D123", None).unwrap().person);
    }
}

#[test]
fn dm_lookup_transient_errors_do_not_fall_back_or_cache() {
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    channel.io.conversation_error = Some("Slack API: internal_error".into());
    channel.inbox.insert(reply(2));
    for _ in 0..2 {
        assert!(
            channel
                .resolve_destination("D123", None)
                .unwrap_err()
                .contains("internal_error")
        );
    }
    assert_eq!(
        channel.io.calls,
        ["conversations.info", "conversations.info"]
    );
}

#[test]
fn dm_scope_fallback_uses_pending_replies_but_not_other_conversations_or_deleted_events() {
    let dir = tempfile::tempdir().unwrap();
    let mut channel = channel(dir.path());
    channel.io.conversation_error = Some("Slack API: missing_scope".into());
    let mut unrelated = reply(2);
    unrelated.conversation = "D456".into();
    channel.inbox.insert(unrelated);
    assert!(
        channel
            .resolve_destination("D123", None)
            .unwrap_err()
            .contains("im:read")
    );
    channel.watches(vec![watch("r", "D123")]).unwrap();
    channel.capture_reply(&reply(3));
    assert!(channel.resolve_destination("D123", None).unwrap().person);
    assert_eq!(channel.io.user_lookups, ["UOTHER"]);
    channel.inbox.delete(&[reply(3).id()]);
    assert!(
        channel
            .resolve_destination("D123", None)
            .unwrap_err()
            .contains("im:read")
    );
}

#[test]
fn agent_routes_are_internal_only_in_unshared_home_channels_with_a_member_root() {
    let home = json!({"is_ext_shared":false,"is_pending_ext_shared":false,"is_org_shared":false,"is_shared":false,"is_mpim":false,"is_im":false,"context_team_id":"THOME","shared_team_ids":["THOME"]});
    let member = json!({"team_id":"THOME","is_restricted":false,"is_ultra_restricted":false,"deleted":false,"is_bot":false});
    let thread = Thread {
        conversation: "C123".into(),
        ts: "1.000001".into(),
    };
    let resolve = |info: Value, user: Value, thread: Option<Thread>| {
        let dir = tempfile::tempdir().unwrap();
        let mut channel = channel(dir.path());
        channel.io.channel_info = Some(info);
        channel.io.member = Some(user);
        channel.io.root = Some(json!({"user":"UROOT","text":"Root"}));
        channel
            .resolve_destination("C123", thread)
            .unwrap()
            .internal
    };
    assert_eq!(resolve(home.clone(), member.clone(), None), Ok(()));
    assert_eq!(
        resolve(home.clone(), member.clone(), Some(thread.clone())),
        Ok(())
    );
    let mut shared = home.clone();
    shared["is_ext_shared"] = json!(true);
    assert_eq!(
        resolve(shared, member.clone(), None),
        Err("channel is shared or not an internal channel".into())
    );
    let mut other = home.clone();
    other["context_team_id"] = json!("TOTHER");
    assert_eq!(
        resolve(other, member.clone(), None),
        Err("channel belongs to another team".into())
    );
    let mut guest = member.clone();
    guest["is_restricted"] = json!(true);
    assert_eq!(
        resolve(home.clone(), guest, Some(thread)),
        Err("thread root author is a guest or deleted".into())
    );
    let dir = tempfile::tempdir().unwrap();
    let mut dm = channel(dir.path());
    dm.io.recipient = Some("UPERSON".into());
    assert_eq!(
        dm.resolve_destination("D123", None).unwrap().internal,
        Err("DMs are not agent channels".into())
    );
}
