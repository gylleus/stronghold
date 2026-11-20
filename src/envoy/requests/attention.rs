//! Whether a request waits on the user.

use super::{Request, Status};

/// A routing decision, an unowned thread, a reply for the user, or a drafted or failed turn.
pub fn needs_attention(request: &Request) -> bool {
    needs_decision(request)
        || (open(request)
            && (unsent(request.status) || request.turns.iter().any(|t| unsent(t.status))))
}

/// Like [`needs_attention`], but a request whose only reason is an unsent turn defers to that
/// turn's draft while it is `queued`.
pub fn needs_attention_except(request: &Request, queued: impl Fn(&str) -> bool) -> bool {
    needs_decision(request)
        || (open(request)
            && request
                .turns
                .iter()
                .any(|t| unsent(t.status) && t.draft_id.as_deref().is_none_or(|id| !queued(id))))
}

/// An open request with a routing proposal, no owning dwarf, or a reply delivered to the user.
fn needs_decision(request: &Request) -> bool {
    open(request)
        && (request.binding_proposal.is_some()
            || (request.bound_requester().is_none() && !request.orphan_kept)
            || request.deliveries.iter().any(|d| d.inbox))
}

fn unsent(status: Status) -> bool {
    matches!(status, Status::Drafted | Status::Failed)
}

fn open(request: &Request) -> bool {
    !request.settled && !request.close_requested
}

/// An open request owned by a dwarf, with no turns yet.
#[cfg(test)]
pub(crate) fn fixture(id: &str) -> Request {
    Request {
        id: id.into(),
        to: "Release review".into(),
        requester: Some(
            super::Requester::from_origin(crate::review::mark::Origin {
                terminal_handle: Some("build".into()),
                ..Default::default()
            })
            .unwrap(),
        ),
        binding_approved: true,
        binding_sequence: 0,
        binding_proposal: None,
        turns: vec![],
        thread: None,
        status: Status::Sent,
        settled: false,
        adopted_ms: None,
        reply_after_us: None,
        orphan_kept: false,
        close_requested: false,
        deliveries: vec![],
    }
}

#[cfg(test)]
pub(crate) fn fixture_turn(status: Status, draft_id: Option<&str>) -> super::Turn {
    super::Turn {
        id: 1,
        ask: "Review abc012".into(),
        karl_asked: None,
        why: "Unblock the release".into(),
        urgency: "normal".into(),
        expect_reply: true,
        created_ms: 1,
        status,
        draft_id: draft_id.map(Into::into),
        forwarded: false,
        dry_run: false,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envoy::requests::{BindingPreview, BindingProposal, Delivery, Thread};

    #[test]
    fn every_reason_needs_an_open_request() {
        type Reason = (&'static str, fn(&mut Request));
        let reasons: [Reason; 7] = [
            ("nothing", |_| {}),
            ("binding", |r| {
                r.binding_proposal = Some(BindingProposal {
                    id: 1,
                    requester: r.requester.clone().unwrap(),
                    reason: "Review belongs here".into(),
                    preview: BindingPreview {
                        thread: Thread {
                            conversation: "C123".into(),
                            ts: "1.000001".into(),
                        },
                        first_line: "Root context".into(),
                        slack_link: String::new(),
                    },
                });
            }),
            ("unowned", |r| r.requester = None),
            ("adopted", |r| {
                r.requester = None;
                r.adopted_ms = Some(1);
            }),
            ("inbox", |r| {
                r.deliveries.push(Delivery {
                    id: "d1".into(),
                    text: "Reply".into(),
                    event: None,
                    delivered: false,
                    dry_run: false,
                    inbox: true,
                })
            }),
            ("drafted", |r| {
                r.turns.push(fixture_turn(Status::Drafted, Some("d1")));
                r.status = Status::Drafted;
            }),
            ("failed", |r| {
                r.turns.push(fixture_turn(Status::Failed, Some("d1")))
            }),
        ];
        for (name, reason) in reasons {
            for (settled, close_requested) in [(false, false), (true, false), (false, true)] {
                let mut r = fixture("envoy-request-1");
                reason(&mut r);
                r.settled = settled;
                r.close_requested = close_requested;
                let open = !settled && !close_requested;
                let decision = open && matches!(name, "binding" | "unowned" | "adopted" | "inbox");
                let case = format!("{name} {settled} {close_requested}");
                assert_eq!(needs_attention(&r), open && name != "nothing", "{case}");
                assert_eq!(needs_decision(&r), decision, "{case}");
                assert_eq!(needs_attention_except(&r, |_| true), decision, "{case}");
                assert_eq!(
                    needs_attention_except(&r, |_| false),
                    needs_attention(&r),
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn a_kept_orphan_no_longer_asks_for_an_owner() {
        let mut r = fixture("envoy-request-1");
        r.requester = None;
        r.orphan_kept = true;
        assert!(!needs_decision(&r));
        assert!(!needs_attention(&r));
    }
}
