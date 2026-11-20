//! Per-source parts of the pending-draft card: title, source badge and recipient rows.

use eframe::egui::Color32;

use crate::envoy::channel::InboundEvent;
use crate::envoy::drafts::{Draft, DraftKind};
use crate::envoy::inbox::Inbox;
use crate::envoy::settings::Source;

/// Badge text and tone for a message source.
pub fn source_badge(channel_kind: &str, dark: bool) -> (&'static str, Color32) {
    match channel_kind {
        "slack" => ("Slack", crate::ui::clan_view::envoy_color(dark)),
        "gmail" => ("Email", email_color(dark)),
        _ => (
            "Message",
            crate::ui::notifications::severity_color(crate::notify::Severity::Info, dark),
        ),
    }
}

/// Rose: apart from Slack's teal, the default blue and the PR purple.
fn email_color(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(0xe8, 0x7a, 0xb0)
    } else {
        Color32::from_rgb(0xa8, 0x32, 0x6e)
    }
}

/// Label/value rows: who a draft addresses, or the mail a proposal came from.
pub fn recipient_lines(draft: &Draft, inbox: &Inbox) -> Vec<(String, String)> {
    let anchor = anchor(draft, inbox);
    let kind = channel_kind(draft, anchor);
    let mut lines = match (kind, draft.destination()) {
        // There are no email drafts: these rows name the mail.
        ("gmail", _) => anchor.map(email_lines).unwrap_or_default(),
        ("slack", Some(conversation)) => {
            let mut to = Vec::new();
            if let Some(person) = person(draft, anchor) {
                to.push(person.to_owned());
            }
            to.push(place(kind, conversation));
            // Where it lands is the draft's own thread, not the replied-to message's.
            if draft.thread_ts.is_some() {
                to.push("reply in thread".into());
            } else if !is_dm(conversation) {
                to.push("new message".into());
            }
            vec![("To".to_owned(), to.join(" · "))]
        }
        (_, Some(conversation)) => vec![("To".to_owned(), conversation.to_owned())],
        (_, None) => return Vec::new(),
    };
    if let Some(link) = draft.request.as_ref().filter(|r| r.agent) {
        lines.push(("Asked by".into(), link.requester.clone()));
    }
    lines
}

/// From and Subject of an email event; nothing for other events.
fn email_lines(event: &InboundEvent) -> Vec<(String, String)> {
    let Some(email) = &event.email else {
        return Vec::new();
    };
    vec![
        ("From".to_owned(), sender(&event.user_name, &email.from)),
        ("Subject".to_owned(), email.subject.clone()),
    ]
}

/// "Name <address>", or the bare address when there is no other name.
pub(super) fn sender(name: &str, address: &str) -> String {
    let name = name.trim();
    if name.is_empty() || name == address {
        address.to_owned()
    } else {
        format!("{name} <{address}>")
    }
}

/// The card title, e.g. "Reply to Avery" or "Message to #agent-comms".
pub fn draft_title(draft: &Draft, inbox: &Inbox) -> String {
    let anchor = anchor(draft, inbox);
    let kind = channel_kind(draft, anchor);
    let place = draft.destination().map(|c| place(kind, c));
    let subject = anchor
        .filter(|_| kind == "gmail")
        .and_then(|e| e.email.as_ref())
        .map(|m| m.subject.trim())
        .filter(|s| !s.is_empty());
    match (draft.kind, first_name(draft, anchor), place) {
        (DraftKind::TaskProposal, ..) => match subject {
            Some(subject) => format!("Task for the King: {subject}"),
            None => "Task for the King".into(),
        },
        (DraftKind::LedgerProposal, ..) => "Ledger entry".into(),
        (DraftKind::Reply, Some(name), _) => format!("Reply to {name}"),
        (DraftKind::Reply, None, Some(place)) => format!("Reply in {place}"),
        (DraftKind::Reply, None, None) => "Reply".into(),
        (DraftKind::Outgoing, _, place) => format!("Message to {}", place.unwrap_or_default()),
    }
}

/// Who Send addresses by name: the replied-to person or a named channel; `None` when only an
/// id is known.
pub(super) fn send_to<'a>(draft: &Draft, anchor: Option<&'a InboundEvent>) -> Option<&'a str> {
    first_name(draft, anchor).or_else(|| {
        let conversation = draft.destination()?;
        channel_name(channel_kind(draft, anchor), conversation)
    })
}

/// The message a draft answers or came from: the replied-to event, the root of the thread it
/// posts in, else `draft.event`.
pub(super) fn anchor<'a>(draft: &Draft, inbox: &'a Inbox) -> Option<&'a InboundEvent> {
    let (conversation, ts) = match (&draft.in_reply_to, &draft.conversation, &draft.thread_ts) {
        (Some(target), ..) => (target.conversation.as_str(), target.ts.as_str()),
        (None, Some(conversation), Some(ts)) => (conversation.as_str(), ts.as_str()),
        _ => draft.event.as_deref()?.split_once(':')?,
    };
    // Newest first: drafts answer recent messages.
    inbox
        .events()
        .iter()
        .rev()
        .find(|e| e.conversation == conversation && e.ts == ts)
}

/// The source a draft goes out on or came from; "" when unknown.
pub(super) fn channel_kind<'a>(draft: &Draft, anchor: Option<&'a InboundEvent>) -> &'a str {
    // Drafts store no channel kind; a Slack conversation id implies Slack, a proposal's link its
    // source.
    match (anchor, draft.destination()) {
        (Some(event), _) => &event.channel_kind,
        (None, None) => link_kind(draft.slack_link.as_deref()),
        (None, Some(c)) if crate::envoy::slack::validate_conversation(c).is_ok() => "slack",
        (None, Some(_)) => "",
    }
}

/// The source a message link points into; "" for anything else.
pub(super) fn link_kind(link: Option<&str>) -> &'static str {
    match link {
        Some(link) if Source::of_reference(link) == Source::Gmail => "gmail",
        Some(link) if crate::envoy::requests::Thread::from_link(link).is_ok() => "slack",
        _ => "",
    }
}

/// The source a conversation id belongs to.
pub(super) fn conversation_kind(conversation: &str) -> &'static str {
    match Source::of_conversation(conversation) {
        Source::Slack => "slack",
        Source::Gmail => "gmail",
    }
}

/// The replied-to person's display name, unless it is empty or just their user id.
fn person<'a>(draft: &Draft, anchor: Option<&'a InboundEvent>) -> Option<&'a str> {
    anchor
        .filter(|_| draft.kind == DraftKind::Reply)
        .map(|e| (e.user_name.trim(), e.user.as_str()))
        .filter(|(name, id)| !name.is_empty() && name != id)
        .map(|(name, _)| name)
}

fn first_name<'a>(draft: &Draft, anchor: Option<&'a InboundEvent>) -> Option<&'a str> {
    person(draft, anchor)?.split_whitespace().next()
}

fn is_dm(conversation: &str) -> bool {
    conversation.starts_with('D')
}

/// A conversation's name, when the app holds one.
fn channel_name(channel_kind: &str, conversation: &str) -> Option<&'static str> {
    match channel_kind {
        "slack" if conversation == crate::envoy::settings::AGENT_COMMS => Some("#agent-comms"),
        _ => None,
    }
}

/// A conversation by name, "direct message" for a Slack DM, else its id.
pub(super) fn place(channel_kind: &str, conversation: &str) -> String {
    match (channel_kind, channel_name(channel_kind, conversation)) {
        (_, Some(name)) => name.into(),
        ("slack", None) if is_dm(conversation) => "direct message".into(),
        _ => conversation.into(),
    }
}

/// How an approved message leaves.
pub(super) fn send_mode(channel_kind: &str) -> Option<String> {
    match channel_kind {
        "slack" => Some(format!("Will post as {}", crate::user::name())),
        _ => None,
    }
}

/// The text of a link to a message in its source.
pub fn link_text(channel_kind: &str) -> &'static str {
    match channel_kind {
        "slack" => "Open in Slack",
        "gmail" => "Open in Gmail",
        _ => "Open message",
    }
}

pub(super) fn thread_link_text(channel_kind: &str) -> &'static str {
    match channel_kind {
        "slack" => "Open thread in Slack",
        "gmail" => "Open thread in Gmail",
        _ => "Open thread",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envoy::channel::EventKind;
    use crate::envoy::drafts::{ReplyTo, RequestLink};

    fn event(conversation: &str, ts: &str, kind: &str) -> InboundEvent {
        InboundEvent {
            channel_kind: kind.into(),
            conversation: conversation.into(),
            ts: ts.into(),
            thread_ts: None,
            user: "U123".into(),
            user_name: "Avery Lane".into(),
            text: "Hello".into(),
            kind: EventKind::Mention,
            permalink: None,
            email: None,
        }
    }

    fn reply(conversation: &str, thread_ts: Option<&str>) -> Draft {
        Draft::reply(
            ReplyTo {
                conversation: conversation.into(),
                ts: "1.000001".into(),
            },
            thread_ts.map(Into::into),
            "Sure".into(),
            "Asked".into(),
            0,
        )
    }

    fn agent_request(conversation: &str) -> Draft {
        let link = RequestLink {
            id: "request-1".into(),
            turn_id: 1,
            original_ask: "Review abc012def".into(),
            requester: "Build dwarf".into(),
            why: "Review".into(),
            agent: true,
            karl_asked: None,
        };
        Draft::outgoing(
            conversation.into(),
            None,
            link.verbatim(),
            "Review".into(),
            link,
            0,
        )
    }

    fn ledger() -> Draft {
        let args = serde_json::json!({"action":"write","title":"Owner","directory":"stronghold",
            "note_type":"finding","body":"Avery owns reviews.","rationale":"Confirmed.",
            "slack_link":"https://example.slack.com/archives/C123/p1790000000000001"});
        let (proposal, why, link) = crate::envoy::ledger::Proposal::parse(&args).unwrap();
        Draft::ledger(proposal, why, link, 0)
    }

    fn lines(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    #[test]
    fn source_badge_names_slack_and_falls_back_for_other_sources() {
        for dark in [true, false] {
            assert_eq!(
                source_badge("slack", dark),
                ("Slack", crate::ui::clan_view::envoy_color(dark))
            );
            assert_eq!(
                source_badge("pigeon", dark),
                (
                    "Message",
                    crate::ui::notifications::severity_color(crate::notify::Severity::Info, dark)
                )
            );
        }
        assert_ne!(
            source_badge("slack", true).1,
            source_badge("slack", false).1
        );
    }

    #[test]
    fn slack_recipients_name_person_place_and_thread() {
        let mut inbox = Inbox::default();
        inbox.insert(event("C123", "1.000001", "slack"));
        inbox.insert(event("D123", "1.000001", "slack"));
        assert_eq!(
            recipient_lines(&reply("C123", Some("1.000001")), &inbox),
            lines(&[("To", "Avery Lane · C123 · reply in thread")])
        );
        assert_eq!(
            recipient_lines(&reply("C123", None), &inbox),
            lines(&[("To", "Avery Lane · C123 · new message")])
        );
        assert_eq!(
            recipient_lines(&reply("D123", None), &inbox),
            lines(&[("To", "Avery Lane · direct message")])
        );
        assert_eq!(
            recipient_lines(&reply("C999", Some("1.000001")), &inbox),
            lines(&[("To", "C999 · reply in thread")]),
            "the replied-to message is gone"
        );
        assert_eq!(
            recipient_lines(&agent_request(crate::envoy::settings::AGENT_COMMS), &inbox),
            lines(&[
                ("To", "#agent-comms · new message"),
                ("Asked by", "Build dwarf")
            ])
        );
    }

    #[test]
    fn other_sources_use_the_default_arm_and_proposals_have_no_recipient() {
        let mut inbox = Inbox::default();
        inbox.insert(event("C123", "1.000001", "pigeon"));
        assert_eq!(
            recipient_lines(&reply("C123", Some("1.000001")), &inbox),
            lines(&[("To", "C123")])
        );
        assert_eq!(
            recipient_lines(&agent_request("robin@example.com"), &Inbox::default()),
            lines(&[("To", "robin@example.com"), ("Asked by", "Build dwarf")])
        );
        let task = Draft::proposal("Do it".into(), None, "Why".into(), String::new(), 0);
        assert!(recipient_lines(&task, &inbox).is_empty());
        assert!(recipient_lines(&ledger(), &inbox).is_empty());
        assert_eq!(channel_kind(&reply("C123", None), None), "slack");
        assert_eq!(channel_kind(&agent_request("robin@example.com"), None), "");
    }

    #[test]
    fn draft_title_names_each_kind_by_its_recipient() {
        let mut inbox = Inbox::default();
        inbox.insert(event("C123", "1.000001", "slack"));
        assert_eq!(draft_title(&reply("C123", None), &inbox), "Reply to Avery");
        assert_eq!(
            draft_title(&reply("C999", None), &inbox),
            "Reply in C999",
            "the replied-to message is gone"
        );
        let mut nameless = event("C123", "1.000001", "slack");
        nameless.user_name = "U123".into();
        let mut ids_only = Inbox::default();
        ids_only.insert(nameless);
        assert_eq!(
            draft_title(&reply("C123", None), &ids_only),
            "Reply in C123"
        );
        assert_eq!(
            draft_title(&agent_request(crate::envoy::settings::AGENT_COMMS), &inbox),
            "Message to #agent-comms"
        );
        assert_eq!(
            draft_title(&agent_request("C555"), &inbox),
            "Message to C555"
        );
        let task = Draft::proposal("Do it".into(), None, "Why".into(), String::new(), 0);
        assert_eq!(draft_title(&task, &inbox), "Task for the King");
        assert_eq!(draft_title(&ledger(), &inbox), "Ledger entry");
    }

    fn email() -> InboundEvent {
        let mut email = event("gmail_18c0ffee", "1790000000.000001", "gmail");
        email.kind = EventKind::Email;
        email.user = "avery@example.org".into();
        email.permalink = Some(crate::envoy::gmail::link("18c0ffee", "owner@example.com"));
        email.email = Some(Box::new(crate::envoy::channel::EmailMeta {
            from: "avery@example.org".into(),
            subject: "Q4 export fails".into(),
            ..Default::default()
        }));
        email
    }

    fn email_task(event: &InboundEvent) -> Draft {
        let mut task = Draft::proposal(
            "Fix the Q4 export".into(),
            None,
            "Asked in a card answer".into(),
            event.permalink.clone().unwrap(),
            0,
        );
        task.event = Some(event.id());
        task
    }

    #[test]
    fn email_proposals_get_the_email_badge_subject_title_and_from_rows() {
        for dark in [true, false] {
            let (text, color) = source_badge("gmail", dark);
            assert_eq!(text, "Email");
            assert_ne!(color, source_badge("slack", dark).1);
            assert_ne!(color, source_badge("", dark).1);
        }
        let event = email();
        let task = email_task(&event);
        let mut inbox = Inbox::default();
        inbox.insert(event.clone());
        assert_eq!(anchor(&task, &inbox), Some(&event));
        assert_eq!(channel_kind(&task, anchor(&task, &inbox)), "gmail");
        assert_eq!(
            draft_title(&task, &inbox),
            "Task for the King: Q4 export fails"
        );
        assert_eq!(
            recipient_lines(&task, &inbox),
            lines(&[
                ("From", "Avery Lane <avery@example.org>"),
                ("Subject", "Q4 export fails")
            ])
        );
        let mut nameless = event.clone();
        nameless.user_name = "avery@example.org".into();
        assert_eq!(email_lines(&nameless)[0].1, "avery@example.org");
    }

    #[test]
    fn a_proposal_keeps_its_source_from_the_link_once_the_event_is_gone() {
        let gone = Inbox::default();
        let task = email_task(&email());
        assert_eq!(channel_kind(&task, anchor(&task, &gone)), "gmail");
        assert_eq!(draft_title(&task, &gone), "Task for the King");
        assert!(recipient_lines(&task, &gone).is_empty());
        let slack = Draft::proposal(
            "Rerun the suite".into(),
            None,
            "Asked".into(),
            "https://example.slack.com/archives/C123/p1790000000000001".into(),
            0,
        );
        assert_eq!(channel_kind(&slack, None), "slack");
        assert!(recipient_lines(&slack, &gone).is_empty());
        assert_eq!(channel_kind(&ledger(), None), "slack");
        for link in [
            Some("https://example.slack.com.example.org/archives/C1/p1790000000000001"),
            Some("http://example.slack.com/archives/C1/p1790000000000001"),
            Some("request envoy-request-7"),
            None,
        ] {
            assert_eq!(link_kind(link), "", "{link:?}");
        }
        assert_eq!(conversation_kind("gmail_18c0ffee"), "gmail");
        assert_eq!(conversation_kind("C123"), "slack");
    }

    #[test]
    fn link_texts_name_the_source() {
        assert_eq!(link_text("slack"), "Open in Slack");
        assert_eq!(link_text("gmail"), "Open in Gmail");
        assert_eq!(link_text(""), "Open message");
        assert_eq!(thread_link_text("gmail"), "Open thread in Gmail");
    }
}
