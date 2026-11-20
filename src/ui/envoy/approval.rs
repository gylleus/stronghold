//! Per-source parts of the pending-draft card: title, source badge and recipient rows.

use eframe::egui::Color32;

use crate::envoy::channel::InboundEvent;
use crate::envoy::drafts::{Draft, DraftKind};
use crate::envoy::inbox::Inbox;

/// Badge text and tone for a message source.
pub fn source_badge(channel_kind: &str, dark: bool) -> (&'static str, Color32) {
    match channel_kind {
        "slack" => ("Slack", crate::ui::clan_view::envoy_color(dark)),
        _ => (
            "Message",
            crate::ui::notifications::severity_color(crate::notify::Severity::Info, dark),
        ),
    }
}

/// Label/value recipient rows for a draft, per source.
pub fn recipient_lines(draft: &Draft, inbox: &Inbox) -> Vec<(String, String)> {
    let Some(conversation) = draft.destination() else {
        return Vec::new();
    };
    let anchor = anchor(draft, inbox);
    let kind = channel_kind(draft, anchor);
    let mut lines = match kind {
        "slack" => {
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
        _ => vec![("To".to_owned(), conversation.to_owned())],
    };
    if let Some(link) = draft.request.as_ref().filter(|r| r.agent) {
        lines.push(("Asked by".into(), link.requester.clone()));
    }
    lines
}

/// The card title, e.g. "Reply to Avery" or "Message to #agent-comms".
pub fn draft_title(draft: &Draft, inbox: &Inbox) -> String {
    let anchor = anchor(draft, inbox);
    let place = draft
        .destination()
        .map(|c| place(channel_kind(draft, anchor), c));
    match (draft.kind, first_name(draft, anchor), place) {
        (DraftKind::TaskProposal, ..) => "Task for the King".into(),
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

/// The message a draft answers: the replied-to event, else the root of the thread it posts in.
pub(super) fn anchor<'a>(draft: &Draft, inbox: &'a Inbox) -> Option<&'a InboundEvent> {
    let (conversation, ts) = match &draft.in_reply_to {
        Some(target) => (target.conversation.as_str(), target.ts.as_str()),
        None => (draft.conversation.as_deref()?, draft.thread_ts.as_deref()?),
    };
    // Newest first: drafts answer recent messages.
    inbox
        .events()
        .iter()
        .rev()
        .find(|e| e.conversation == conversation && e.ts == ts)
}

/// The source a draft goes out on; "" when unknown.
pub(super) fn channel_kind<'a>(draft: &Draft, anchor: Option<&'a InboundEvent>) -> &'a str {
    // Drafts store no channel kind; a Slack conversation id implies Slack.
    match anchor {
        Some(event) => &event.channel_kind,
        None if draft
            .destination()
            .is_some_and(|c| crate::envoy::slack::validate_conversation(c).is_ok()) =>
        {
            "slack"
        }
        None => "",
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

pub(super) fn message_link_text(channel_kind: &str) -> &'static str {
    match channel_kind {
        "slack" => "Open Slack message",
        _ => "Open message",
    }
}

pub(super) fn thread_link_text(channel_kind: &str) -> &'static str {
    match channel_kind {
        "slack" => "Open Slack thread",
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
}
