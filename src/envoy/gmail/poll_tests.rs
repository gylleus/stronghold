use super::*;
use crate::envoy::gmail::fixtures::{FakeGmail, KARL, Mail, attachment, multipart, part};
use serde_json::json;

const NOW: i64 = 1_791_300_000_000;
const MINUTE: i64 = 60_000;
const HISTORY: &str =
    "users/me/history?startHistoryId=100&historyTypes=messageAdded&maxResults=500";

struct Rig {
    source: GmailPoller<FakeGmail>,
    inbox: Inbox,
    dir: tempfile::TempDir,
}

impl Rig {
    fn new() -> Self {
        let mut fake = FakeGmail::default();
        fake.on(
            "users/me/profile",
            Ok(json!({"emailAddress": "Karl@Example.com", "historyId": "100"})),
        );
        fake.on(
            "users/me/settings/sendAs",
            Ok(json!({"sendAs": [{"sendAsEmail": KARL}, {"sendAsEmail": "k.alias@example.com"}]})),
        );
        let mut source = GmailPoller::new(fake);
        source.configure(Some(GmailSource {
            enabled: true,
            mute: vec!["@loud.example.org".into()],
            ..Default::default()
        }));
        Self {
            source,
            inbox: Inbox::default(),
            dir: tempfile::tempdir().unwrap(),
        }
    }

    /// The rig after its first enable at `NOW`.
    fn enabled() -> Self {
        let mut rig = Self::new();
        rig.poll(NOW);
        assert_eq!(rig.inbox.gmail.history_id, Some(100));
        rig
    }

    fn fake(&mut self) -> &mut FakeGmail {
        &mut self.source.io
    }

    fn path(&self) -> std::path::PathBuf {
        self.dir.path().join("inbox.json")
    }

    fn poll(&mut self, now: i64) -> Vec<InboundEvent> {
        let path = self.path();
        self.source.poll(&mut self.inbox, &path, now);
        self.source.take_events()
    }

    /// A history page adding `ids`, ending at history id `latest`.
    fn history(&mut self, ids: &[&str], latest: u64) {
        self.fake()
            .on("users/me/history", Ok(history(ids, latest, None)));
    }

    fn thread(&mut self, thread: &str, first_ms: i64) {
        self.fake().on(
            &format!("users/me/threads/{thread}"),
            Ok(json!({"id": thread, "messages": [{"id": "f1", "internalDate": first_ms.to_string()}]})),
        );
    }
}

fn history(ids: &[&str], latest: u64, next: Option<&str>) -> Value {
    let added: Vec<_> = ids
        .iter()
        .map(|id| json!({"message": {"id": id, "threadId": "a0", "labelIds": ["INBOX"]}}))
        .collect();
    let mut v = json!({"history": [{"id": "101", "messagesAdded": added}], "historyId": latest.to_string()});
    if let Some(token) = next {
        v["nextPageToken"] = json!(token);
    }
    v
}

fn colleague(id: &str, thread: &str, ms: i64) -> Mail {
    Mail::new(id, thread, ms)
        .from("Sam Colleague <sam@example.com>")
        .header("Subject", "Acme preload")
        .plain("Can you check the acme preload today?")
}

fn assert_read_only(calls: &[String]) {
    for call in calls {
        assert!(call.starts_with("users/me/"), "{call}");
        assert!(!call.contains("labelId"), "{call}");
    }
}

#[test]
fn first_enable_reads_only_the_profile_and_backfills_nothing() {
    let mut rig = Rig::new();
    assert!(rig.poll(NOW).is_empty());
    let state = &rig.inbox.gmail;
    assert_eq!(state.address, KARL);
    assert_eq!(state.own(), [KARL, "k.alias@example.com"]);
    assert_eq!(state.history_id, Some(100));
    assert_eq!(state.enabled_ms, Some(NOW));
    assert_eq!(
        rig.fake().calls(),
        ["users/me/profile?", "users/me/settings/sendAs?"]
    );
    assert_eq!(rig.source.health(), GmailHealth::Ok);
    assert_eq!(
        Inbox::load(&rig.path()).unwrap(),
        rig.inbox,
        "saved with the cursor"
    );
}

#[test]
fn history_pages_queue_new_mail_and_move_the_cursor() {
    let mut rig = Rig::enabled();
    rig.fake()
        .on(HISTORY, Ok(history(&["a1"], 150, Some("p2"))));
    rig.fake().on(
        &format!("{HISTORY}&pageToken=p2"),
        Ok(history(&["a2"], 160, None)),
    );
    rig.fake().mail(&colleague("a1", "a0", NOW + 1_000));
    rig.fake()
        .mail(&colleague("a2", "a0", NOW + 2_000).plain("Second"));
    rig.thread("a0", NOW + 1_000);
    assert!(rig.poll(NOW + 1).is_empty(), "the interval is honoured");
    let events = rig.poll(NOW + MINUTE);
    assert_eq!(events.len(), 2);
    let (root, reply) = (&events[0], &events[1]);
    assert_eq!(root.conversation, "gmail_a0");
    assert_eq!(root.ts, "1791300001.000000");
    assert_eq!(
        root.thread_ts, None,
        "the thread's first message is its root"
    );
    assert_eq!(reply.thread_ts.as_deref(), Some("1791300001.000000"));
    assert_eq!(root.kind, EventKind::Email);
    assert_eq!(root.channel_kind, "gmail");
    assert_eq!(
        (root.user.as_str(), root.user_name.as_str()),
        ("sam@example.com", "Sam Colleague")
    );
    assert_eq!(
        root.permalink.as_deref(),
        Some("https://mail.google.com/mail/?authuser=karl@example.com#all/a0")
    );
    let email = root.email.as_ref().unwrap();
    assert_eq!(
        (email.message_id.as_str(), email.subject.as_str()),
        ("a1", "Acme preload")
    );
    assert_eq!(email.to, [KARL]);
    assert_eq!(rig.inbox.gmail.history_id, Some(160));
    assert!(rig.inbox.gmail.pending.is_empty());
    let calls = rig.fake().calls();
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.starts_with("users/me/threads/a0"))
            .count(),
        1,
        "the root is read once per thread"
    );
    assert_read_only(&calls);
    assert_eq!(Inbox::load(&rig.path()).unwrap(), rig.inbox);
}

#[test]
fn the_users_own_mail_marks_the_thread_and_is_never_an_event() {
    let mut rig = Rig::enabled();
    rig.history(&["b2"], 120);
    rig.fake().mail(
        &Mail::new("b2", "b0", NOW + 5_000)
            .from("Karl <k.alias@example.com>")
            .labels(&["SENT"])
            .plain("Thanks, will do"),
    );
    rig.thread("b0", NOW + 1_000);
    assert!(rig.poll(NOW + MINUTE).is_empty());
    assert!(
        rig.inbox
            .user_threads
            .contains("gmail_b0:1791300001.000000")
    );
    assert!(rig.inbox.events().is_empty());
}

#[test]
fn an_expired_cursor_resyncs_from_a_fresh_profile_and_recent_mail() {
    let mut rig = Rig::enabled();
    rig.fake().on(HISTORY, Err(GmailError::NotFound));
    rig.fake().on(
        "users/me/profile",
        Ok(json!({"emailAddress": KARL, "historyId": "900"})),
    );
    let after = NOW / 1000 - 600;
    rig.fake().on(
        &format!("users/me/messages?q={{in:inbox in:sent}} after:{after}&maxResults=500"),
        Ok(json!({"messages": [{"id": "c2", "threadId": "c0"}, {"id": "c1", "threadId": "c0"}]})),
    );
    rig.poll(NOW + MINUTE);
    assert_eq!(rig.inbox.gmail.history_id, Some(900));
    assert!(
        rig.inbox.gmail.pending.is_empty(),
        "both fetched; missing mail counts as deleted"
    );
    let calls = rig.fake().calls();
    let fetched: Vec<_> = calls
        .iter()
        .filter(|c| c.starts_with("users/me/messages/"))
        .collect();
    assert_eq!(
        fetched,
        [
            "users/me/messages/c1?format=full",
            "users/me/messages/c2?format=full"
        ],
        "oldest first"
    );
}

#[test]
fn a_failing_read_waits_behind_the_rest_and_is_given_up_after_a_day() {
    let mut rig = Rig::enabled();
    rig.history(&["d1", "d2"], 130);
    rig.fake().on(
        "users/me/messages/d1",
        Err(GmailError::Other("HTTP 500".into())),
    );
    rig.fake().mail(&colleague("d2", "d0", NOW + 1_000));
    rig.thread("d0", NOW + 1_000);
    let events = rig.poll(NOW + MINUTE);
    assert_eq!(events.len(), 1, "d2 doesn't wait for d1");
    assert_eq!(rig.inbox.gmail.pending, ["d1"]);
    assert_eq!(rig.source.health(), GmailHealth::Error);
    assert_eq!(rig.source.notices(), ["Gmail: error (HTTP 500)"]);
    rig.poll(NOW + 2 * MINUTE);
    assert_eq!(rig.inbox.gmail.pending, ["d1"], "kept within a day");
    rig.poll(NOW + MINUTE + GIVE_UP_AFTER_MS);
    assert!(rig.inbox.gmail.pending.is_empty(), "given up after a day");
    assert_eq!(rig.source.health(), GmailHealth::Ok);
}

#[test]
fn login_needed_is_a_steady_notice_and_never_stops_the_caller() {
    let mut rig = Rig::enabled();
    rig.fake().on(HISTORY, Err(GmailError::NeedsLogin));
    rig.poll(NOW + MINUTE);
    assert_eq!(rig.source.health(), GmailHealth::NeedsLogin);
    assert_eq!(rig.source.notices(), ["Gmail: needs login"]);
    let calls = rig.fake().calls().len();
    rig.poll(NOW + MINUTE + 2_000);
    assert_eq!(rig.fake().calls().len(), calls, "not due yet");
    assert_eq!(
        rig.source.notices(),
        ["Gmail: needs login"],
        "the notice stays between polls"
    );
    rig.source.configure(None);
    assert_eq!(rig.source.health(), GmailHealth::Off);
    assert!(rig.source.notices().is_empty());
}

#[test]
fn unparsable_and_deleted_mail_is_dropped_and_old_mail_is_never_ingested() {
    let mut rig = Rig::enabled();
    rig.history(&["e1", "e2", "e3"], 140);
    rig.fake().on(
        "users/me/messages/e1",
        Ok(json!({"id": "e1", "threadId": "e0"})),
    );
    rig.fake().mail(&colleague("e3", "e0", NOW - 1));
    assert!(rig.poll(NOW + MINUTE).is_empty());
    assert!(rig.inbox.gmail.pending.is_empty());
    assert!(rig.inbox.events().is_empty());
}

#[test]
fn a_failed_save_rolls_back_and_reports_without_events() {
    let mut rig = Rig::enabled();
    rig.history(&["f1"], 150);
    rig.fake().mail(&colleague("f1", "f0", NOW + 1_000));
    rig.thread("f0", NOW + 1_000);
    std::fs::write(rig.dir.path().join("blocker"), "").unwrap();
    let before = rig.inbox.clone();
    let path = rig.dir.path().join("blocker/inbox.json");
    rig.source.poll(&mut rig.inbox, &path, NOW + MINUTE);
    assert!(rig.source.take_events().is_empty());
    assert_eq!(rig.inbox, before);
    assert_eq!(rig.source.health(), GmailHealth::Error);
    assert!(rig.source.notices()[0].starts_with("Gmail: Cannot save Envoy inbox"));
}

#[test]
fn filtered_mail_is_listed_without_a_body_and_can_be_shown() {
    let mut rig = Rig::enabled();
    rig.history(&["91", "92"], 150);
    rig.fake().mail(
        &Mail::new("91", "90", NOW + 1_000)
            .from("Weekly <news@example.org>")
            .header("Subject", "This week")
            .header("List-Unsubscribe", "<mailto:u@example.org>")
            .plain("Secret newsletter body"),
    );
    rig.fake()
        .mail(&colleague("92", "99", NOW + 2_000).from("x@loud.example.org"));
    rig.thread("90", NOW + 1_000);
    rig.thread("99", NOW + 2_000);
    assert!(rig.poll(NOW + MINUTE).is_empty());
    let filtered = &rig.inbox.gmail.filtered;
    assert_eq!(filtered.len(), 2);
    assert_eq!(
        (
            filtered[0].from.as_str(),
            filtered[0].subject.as_str(),
            filtered[0].reason.as_str()
        ),
        ("news@example.org", "This week", "mailing list")
    );
    assert_eq!(filtered[1].reason, "muted sender");
    let stored = std::fs::read_to_string(rig.path()).unwrap();
    assert!(!stored.contains("Secret newsletter body"));
    let path = rig.path();
    rig.source.show(&mut rig.inbox, &path, "91").unwrap();
    let shown = rig.source.take_events();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].text, "Secret newsletter body");
    assert_eq!(rig.inbox.gmail.filtered.len(), 1);
    assert!(rig.source.show(&mut rig.inbox, &path, "91").is_err());
    assert_eq!(Inbox::load(&path).unwrap(), rig.inbox);
}

#[test]
fn filtered_entries_expire_after_a_week() {
    let mut rig = Rig::enabled();
    rig.inbox.gmail.filtered = (0..3)
        .map(|n| FilteredMail {
            message_id: format!("{n}"),
            at_ms: NOW - n * 4 * 86_400_000,
            ..Default::default()
        })
        .collect();
    rig.history(&[], 101);
    rig.poll(NOW + MINUTE);
    let kept: Vec<_> = rig
        .inbox
        .gmail
        .filtered
        .iter()
        .map(|f| f.message_id.as_str())
        .collect();
    assert_eq!(kept, ["0", "1"]);
}

#[test]
fn thread_reads_drop_drafts_and_junk_and_file_sent_mail_under_the_account() {
    let mut rig = Rig::enabled();
    let thread = json!({"id": "b0", "messages": [
        colleague("b1", "b0", NOW + 1_000).json(),
        Mail::new("b2", "b0", NOW + 2_000).from("k.alias@example.com").labels(&["SENT"]).plain("On it").json(),
        Mail::new("b3", "b0", NOW + 3_000).from(KARL).labels(&["DRAFT"]).plain("unsent").json(),
        colleague("b4", "b0", NOW + 4_000).labels(&["SPAM"]).json(),
    ]});
    rig.fake().on("users/me/threads/b0", Ok(thread));
    let (root, events) = rig.source.read_thread(&rig.inbox, "gmail_b0").unwrap();
    assert_eq!(root, "1791300001.000000");
    let users: Vec<_> = events.iter().map(|e| e.user.as_str()).collect();
    assert_eq!(users, ["sam@example.com", KARL]);
    assert_eq!(events[1].thread_ts.as_deref(), Some(root.as_str()));
    assert!(rig.source.read_thread(&rig.inbox, "C123").is_err());
    assert!(rig.source.read_thread(&rig.inbox, "gmail_../x").is_err());
    rig.source.configure(None);
    assert!(
        rig.source.read_thread(&rig.inbox, "gmail_b0").is_err(),
        "off reads nothing"
    );
}

#[test]
fn another_account_starts_over() {
    let mut rig = Rig::enabled();
    rig.inbox.gmail.pending = vec!["old".into()];
    rig.fake().on(
        "users/me/profile",
        Ok(json!({"emailAddress": "other@example.org", "historyId": "700"})),
    );
    rig.source.configure(Some(GmailSource {
        enabled: true,
        ..Default::default()
    }));
    rig.poll(NOW + MINUTE);
    let state = &rig.inbox.gmail;
    assert_eq!(state.address, "other@example.org");
    assert_eq!(state.history_id, Some(700));
    assert_eq!(state.enabled_ms, Some(NOW + MINUTE));
    assert!(state.pending.is_empty());
}

#[test]
fn a_failed_save_after_an_account_change_checks_the_account_again() {
    let mut rig = Rig::enabled();
    rig.fake().on(
        "users/me/profile",
        Ok(json!({"emailAddress": "other@example.org", "historyId": "700"})),
    );
    rig.source.configure(Some(GmailSource {
        enabled: true,
        ..Default::default()
    }));
    std::fs::write(rig.dir.path().join("blocker"), "").unwrap();
    let blocked = rig.dir.path().join("blocker/inbox.json");
    rig.source.poll(&mut rig.inbox, &blocked, NOW + MINUTE);
    assert_eq!(rig.inbox.gmail.address, KARL, "rolled back");
    rig.source.next_poll_ms = 0;
    rig.poll(NOW + 2 * MINUTE);
    assert_eq!(rig.inbox.gmail.address, "other@example.org");
    assert_eq!(rig.inbox.gmail.history_id, Some(700));
}

#[test]
fn attachments_are_listed_but_never_fetched() {
    let mut rig = Rig::enabled();
    rig.history(&["71"], 150);
    rig.fake()
        .mail(&colleague("71", "70", NOW + 1_000).payload(multipart(
            "multipart/mixed",
            vec![
                part("text/plain", "See attached"),
                attachment("plan.pdf", "application/pdf", 900),
            ],
        )));
    rig.thread("70", NOW + 1_000);
    let events = rig.poll(NOW + MINUTE);
    assert_eq!(
        events[0].email.as_ref().unwrap().attachments[0].name,
        "plan.pdf"
    );
    assert!(!rig.fake().calls().iter().any(|c| c.contains("attachments")));
}

#[test]
fn showing_mail_the_inbox_refuses_keeps_its_filtered_entry() {
    let mut rig = Rig::enabled();
    rig.history(&["95"], 150);
    let news = Mail::new("95", "94", NOW + 1_000)
        .from("news@example.org")
        .header("List-Id", "<n.example.org>");
    rig.fake().mail(&news);
    rig.thread("94", NOW + 1_000);
    rig.poll(NOW + MINUTE);
    rig.inbox.delete(&["gmail_94:1791300001.000000".into()]);
    let path = rig.path();
    assert!(rig.source.show(&mut rig.inbox, &path, "95").is_err());
    assert_eq!(rig.inbox.gmail.filtered.len(), 1);
    assert!(rig.source.take_events().is_empty());
}

/// A mixed inbox through the real poller: each message's verdict and the line the Envoy is typed.
#[test]
fn mixed_inbox_is_classified_and_typed() {
    let mut rig = Rig::enabled();
    let mails = [
        colleague("e01", "e00", NOW + 1_000),
        Mail::new("e02", "e02", NOW + 2_000)
            .from("Acme Weekly <news@example.org>")
            .header("Subject", "Ten tips for October")
            .header("List-Unsubscribe", "<mailto:unsub@example.org>")
            .labels(&["INBOX", "CATEGORY_PROMOTIONS"])
            .plain("Newsletter body"),
        Mail::new("e03", "e03", NOW + 3_000)
            .from("Build Bot <notifications@ci.example.org>")
            .header("Subject", "Build 812 passed")
            .plain("Build passed"),
        Mail::new("e04", "e04", NOW + 4_000)
            .from("Lee Organizer <lee@example.org>")
            .header("Subject", "Invitation: Q4 planning")
            .payload(multipart(
                "multipart/mixed",
                vec![
                    part("text/plain", "You are invited"),
                    attachment("invite.ics", "text/calendar", 1_200),
                ],
            )),
        Mail::new("e05", "e00", NOW + 5_000)
            .from("Karl <karl@example.com>")
            .labels(&["SENT"])
            .plain("Checked: the acme preload ran at 06:15."),
        Mail::new("e06", "e06", NOW + 6_000)
            .from("Avery Partner <avery@example.org>")
            .header("To", "sam@example.com")
            .header("Cc", "karl@example.com")
            .header("Subject", "Contract draft")
            .plain(
                "Sam, the draft is attached. Karl for visibility.\n\nOn Mon, Avery wrote:\n> older",
            ),
    ];
    let ids: Vec<&str> = ["e01", "e02", "e03", "e04", "e05", "e06"].to_vec();
    rig.history(&ids, 200);
    for mail in &mails {
        rig.fake().mail(mail);
    }
    for (thread, first) in [
        ("e00", 1_000),
        ("e02", 2_000),
        ("e03", 3_000),
        ("e04", 4_000),
        ("e06", 6_000),
    ] {
        rig.thread(thread, NOW + first);
    }
    let events = rig.poll(NOW + MINUTE);
    let own = rig.inbox.gmail.own();
    for e in &events {
        let meta = e.email.as_ref().unwrap();
        println!(
            "SHOW     {}{}",
            e.summary(),
            crate::envoy::addressee::email(meta, &own, false).annotation()
        );
    }
    for f in &rig.inbox.gmail.filtered {
        println!(
            "FILTERED {} <{}> — {:?}: {}",
            f.message_id, f.from, f.subject, f.reason
        );
    }
    for t in &rig.inbox.user_threads {
        println!("OWN      thread {t} marked as the user's");
    }
    let shown: Vec<_> = events
        .iter()
        .map(|e| e.email.as_ref().unwrap().message_id.as_str())
        .collect();
    assert_eq!(shown, ["e01", "e06"]);
    let reasons: Vec<_> = rig
        .inbox
        .gmail
        .filtered
        .iter()
        .map(|f| (f.message_id.as_str(), f.reason.as_str()))
        .collect();
    assert_eq!(
        reasons,
        [
            ("e02", "Promotions tab"),
            ("e03", "no-reply sender"),
            ("e04", "calendar notification")
        ]
    );
    assert!(
        rig.inbox
            .user_threads
            .contains("gmail_e00:1791300001.000000")
    );
    assert_eq!(
        events[1].text,
        "Sam, the draft is attached. Karl for visibility."
    );
    assert!(events[0].summary().starts_with(
        "Envoy event: email from Sam Colleague in gmail_e00: Acme preload — Can you check"
    ));
}
