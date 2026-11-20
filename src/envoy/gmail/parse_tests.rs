use super::*;
use crate::envoy::gmail::fixtures::{Mail, attachment, multipart, part};
use serde_json::json;

fn parse(mail: Mail) -> ParsedMessage {
    message(&mail.json()).unwrap()
}

fn avery() -> Mail {
    Mail::new("18c0a1", "18c0a0", 1_791_300_000_123).from("Avery Example <avery@example.org>")
}

#[test]
fn headers_ids_and_time_are_read() {
    let m = parse(
        avery()
            .header("Subject", "Grüße zum   Wochenende")
            .header("Cc", "Sam Example <SAM@example.org>")
            .header("List-Id", "<news.example.org>")
            .header("Precedence", " Bulk ")
            .header("Auto-Submitted", "auto-generated"),
    );
    assert_eq!((m.id.as_str(), m.thread_id.as_str()), ("18c0a1", "18c0a0"));
    assert_eq!(m.internal_ms, 1_791_300_000_123);
    assert_eq!(m.from.name, "Avery Example");
    assert_eq!(m.from.address, "avery@example.org");
    assert_eq!(m.to[0].address, "karl@example.com");
    assert_eq!(m.cc[0].address, "sam@example.org");
    assert_eq!(m.subject, "Grüße zum Wochenende");
    assert!(m.list_id && !m.list_unsubscribe);
    assert_eq!(m.precedence.as_deref(), Some("bulk"));
    assert_eq!(m.auto_submitted.as_deref(), Some("auto-generated"));
    assert_eq!(m.labels, ["INBOX", "UNREAD"]);
}

#[test]
fn messages_without_valid_ids_or_time_are_refused() {
    for v in [
        json!({"id": "18c0a1", "threadId": "../x", "internalDate": "1"}),
        json!({"id": "ZZ", "threadId": "18c0a0", "internalDate": "1"}),
        json!({"id": "18c0a1", "threadId": "18c0a0"}),
    ] {
        assert!(message(&v).is_err());
    }
}

#[test]
fn address_lists_keep_quoted_commas_together() {
    let list = mailboxes(
        r#""Example, Avery" <avery@example.org>, sam@example.org, Lee <LEE@Example.com>, undisclosed-recipients:;"#,
    );
    let got: Vec<_> = list
        .iter()
        .map(|m| (m.name.as_str(), m.address.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("Example, Avery", "avery@example.org"),
            ("", "sam@example.org"),
            ("Lee", "lee@example.com"),
        ]
    );
}

#[test]
fn plain_text_is_preferred_over_html() {
    let m = parse(avery().payload(multipart(
        "multipart/alternative",
        vec![
            part("text/html", "<p>From <b>HTML</b></p>"),
            part("text/plain", "From plain"),
        ],
    )));
    assert_eq!(m.text, "From plain");
}

#[test]
fn html_drops_hidden_elements_scripts_styles_and_invisible_characters() {
    let html = r#"<html><head><title>T</title><style>p{color:red}</style></head><body>
        <div style="display: none">hidden preheader</div>
        <span style="font-size:0px">zero font</span>
        <span style="font-size:0.9em">small but visible</span>
        <p hidden>attribute hidden</p>
        <div aria-hidden="true"><div>nested hidden</div></div>
        <script>alert('x')</script>
        <p>Can you review&nbsp;api#694 &amp; merge?</p>
        <p>Thanks,<br>Avery&#x200B;&#8203;&#xE0041;&#x2066;</p>
        <img src="x" hidden><p>after an image</p>
        <!-- a comment -->
        <div class="gmail_quote">On Mon wrote: old text</div>
        </body></html>"#;
    let m = parse(avery().payload(part("text/html", html)));
    assert_eq!(
        m.text,
        "small but visible\nCan you review api#694 & merge?\n\nThanks,\nAvery\n\nafter an image"
    );
}

#[test]
fn nested_multiparts_find_the_body_and_list_attachments_without_their_contents() {
    let m = parse(avery().payload(multipart(
        "multipart/mixed",
        vec![
            multipart(
                "multipart/alternative",
                vec![
                    part("text/plain", "See attached."),
                    part("text/html", "<p>x</p>"),
                ],
            ),
            attachment("Q3 report.pdf", "application/pdf", 48_213),
        ],
    )));
    assert_eq!(m.text, "See attached.");
    assert_eq!(
        m.attachments,
        [Attachment {
            name: "Q3 report.pdf".into(),
            size: 48_213,
            mime: "application/pdf".into()
        }]
    );
    assert!(!m.calendar);
}

#[test]
fn quoted_history_is_trimmed() {
    for (body, want) in [
        (
            "Sounds good.\n\nOn Mon, 3 Nov 2026 at 10:00, Avery <avery@example.org> wrote:\n> old",
            "Sounds good.",
        ),
        (
            "Sounds good.\n\nOn Mon, 3 Nov 2026 at 10:00, Avery Example <\navery@example.org> wrote:\n> old",
            "Sounds good.",
        ),
        ("Inline\n> quoted\n> more\nreply", "Inline\nreply"),
        ("Top\n\n-----Original Message-----\nFrom: someone", "Top"),
    ] {
        assert_eq!(parse(avery().plain(body)).text, want);
    }
}

#[test]
fn text_is_capped() {
    let m = parse(avery().plain(&"x".repeat(MAX_TEXT + 50)));
    assert_eq!(m.text.chars().count(), MAX_TEXT + CUT.chars().count());
    assert!(
        m.text.ends_with(CUT),
        "a cut text may have lost an agent's signature"
    );
}

#[test]
fn padded_and_unpadded_bodies_decode() {
    let mut padded = part("text/plain", "");
    padded["body"]["data"] = json!("aGk=");
    assert_eq!(parse(avery().payload(padded)).text, "hi");
}

#[test]
fn calendar_parts_ics_files_and_google_calendar_mark_calendar_mail() {
    let invite = multipart(
        "multipart/mixed",
        vec![
            part("text/plain", "Invitation"),
            part("text/calendar", "BEGIN:VCALENDAR"),
        ],
    );
    assert!(parse(avery().payload(invite)).calendar);
    let ics = multipart(
        "multipart/mixed",
        vec![
            part("text/plain", "x"),
            attachment("invite.ics", "application/ics", 900),
        ],
    );
    assert!(parse(avery().payload(ics)).calendar);
    assert!(parse(avery().from("Google Calendar <calendar-notification@google.com>")).calendar);
}

#[test]
fn entities_and_stray_angle_brackets_survive() {
    assert_eq!(
        html_text("a < b &lt; c &#65;&#x42; &bogus; &"),
        "a < b < c AB &bogus; &"
    );
}
