use super::*;
use crate::envoy::gmail::fixtures::{KARL, Mail, attachment, multipart, part};
use crate::envoy::gmail::parse::message;

fn config() -> NoiseConfig {
    NoiseConfig::new(
        &[KARL.into(), "karl.alias@example.com".into()],
        vec!["vip@example.org".into(), "@partner.example.org".into()],
        vec!["@loud.example.org".into(), "pest@example.org".into()],
    )
}

fn verdict(mail: Mail) -> Verdict {
    classify(&message(&mail.json()).unwrap(), &config())
}

fn from(sender: &str) -> Mail {
    Mail::new("18c0b1", "18c0b0", 1_791_300_000_000).from(sender)
}

fn filtered(reason: &str) -> Verdict {
    Verdict::Filter(reason.into())
}

#[test]
fn home_domain_comes_from_the_users_address() {
    assert_eq!(config().home_domains, ["@example.com"]);
    let elsewhere = NoiseConfig::new(
        &[KARL.into(), "karl@mail.example.org".into()],
        vec![],
        vec![],
    );
    assert_eq!(
        elsewhere.home_domains,
        ["@example.com"],
        "an alias makes no colleagues"
    );
    let m = message(
        &from("anyone@mail.example.org")
            .labels(&["INBOX", "CATEGORY_PROMOTIONS"])
            .json(),
    )
    .unwrap();
    assert_eq!(classify(&m, &elsewhere), filtered("Promotions tab"));
}

#[test]
fn spam_trash_drafts_and_the_users_own_mail_are_skipped() {
    for labels in [["SPAM"], ["TRASH"], ["DRAFT"]] {
        assert_eq!(
            verdict(from("Avery <avery@example.org>").labels(&labels)),
            Verdict::Skip
        );
    }
    let sent = from("Avery <avery@example.org>").labels(&["SENT"]);
    assert_eq!(verdict(sent), Verdict::Own);
    assert_eq!(verdict(from("Karl <KARL@example.com>")), Verdict::Own);
    assert_eq!(verdict(from("karl.alias@example.com")), Verdict::Own);
    assert_eq!(
        verdict(from(KARL).labels(&["DRAFT"])),
        Verdict::Skip,
        "a draft is no reply"
    );
    assert_eq!(
        verdict(from("vip@example.org").labels(&["SPAM"])),
        Verdict::Skip,
        "skip outranks the allow list"
    );
}

#[test]
fn allow_list_matches_addresses_and_domains_before_any_filter() {
    let newsletter = |sender: &str| {
        from(sender)
            .header("List-Id", "<news.example.org>")
            .labels(&["INBOX", "CATEGORY_PROMOTIONS"])
    };
    assert_eq!(verdict(newsletter("VIP@example.org")), Verdict::Show);
    assert_eq!(
        verdict(newsletter("news@partner.example.org")),
        Verdict::Show
    );
    assert_eq!(
        verdict(newsletter("news@notpartner.example.org")),
        filtered("Promotions tab")
    );
}

#[test]
fn colleagues_show_unless_no_reply_or_a_list() {
    let colleague = || from("Sam Colleague <sam@example.com>");
    assert_eq!(
        verdict(colleague().labels(&["INBOX", "CATEGORY_UPDATES"])),
        Verdict::Show,
        "a colleague outranks the Updates tab"
    );
    assert_eq!(
        verdict(colleague().header("List-Id", "<eng.example.com>")),
        filtered("mailing list")
    );
    assert_eq!(
        verdict(from("no-reply@example.com")),
        filtered("no-reply sender")
    );
    assert_eq!(
        verdict(from("sam@example.com.example.org").labels(&["INBOX", "CATEGORY_UPDATES"])),
        filtered("Updates tab"),
        "a lookalike domain is no colleague"
    );
}

#[test]
fn each_filter_rule_names_its_reason() {
    for (label, tab) in [
        ("CATEGORY_PROMOTIONS", "Promotions tab"),
        ("CATEGORY_SOCIAL", "Social tab"),
        ("CATEGORY_UPDATES", "Updates tab"),
        ("CATEGORY_FORUMS", "Forums tab"),
    ] {
        assert_eq!(
            verdict(from("shop@example.org").labels(&["INBOX", label])),
            filtered(tab)
        );
    }
    let stranger = || from("Lee <lee@example.org>");
    assert_eq!(
        verdict(stranger().header("List-Unsubscribe", "<mailto:u@example.org>")),
        filtered("mailing list")
    );
    for p in ["bulk", "list", "junk"] {
        assert_eq!(
            verdict(stranger().header("Precedence", p)),
            filtered(&format!("Precedence: {p}"))
        );
    }
    assert_eq!(
        verdict(stranger().header("Precedence", "first-class")),
        Verdict::Show
    );
    assert_eq!(
        verdict(stranger().header("Auto-Submitted", "auto-replied; owner=x")),
        filtered("automatic message")
    );
    assert_eq!(
        verdict(stranger().header("Auto-Submitted", "No")),
        Verdict::Show
    );
    let invite = multipart(
        "multipart/mixed",
        vec![
            part("text/plain", "Invitation"),
            attachment("invite.ics", "text/calendar", 1),
        ],
    );
    assert_eq!(
        verdict(stranger().payload(invite)),
        filtered("calendar notification")
    );
    assert_eq!(
        verdict(from("Pest <PEST@example.org>")),
        filtered("muted sender")
    );
    assert_eq!(
        verdict(from("anyone@loud.example.org")),
        filtered("muted sender")
    );
    assert_eq!(verdict(stranger()), Verdict::Show);
}

#[test]
fn no_reply_local_parts_are_recognised_without_tags() {
    for sender in [
        "noreply@example.org",
        "no-reply+abc@example.org",
        "DoNotReply@example.org",
        "do_not_reply@example.org",
        "accounts-noreply@example.org",
        "notifications@example.org",
        "notification+x@example.org",
        "mailer-daemon@example.org",
        "bounces+123@example.org",
    ] {
        assert_eq!(
            verdict(from(sender)),
            filtered("no-reply sender"),
            "{sender}"
        );
    }
    for sender in ["noah@example.org", "replies@example.org", "bob@example.org"] {
        assert_eq!(verdict(from(sender)), Verdict::Show, "{sender}");
    }
}

#[test]
fn a_muted_colleague_still_shows_because_show_comes_first() {
    let config = NoiseConfig {
        mute: vec!["sam@example.com".into()],
        ..config()
    };
    let m = message(&from("sam@example.com").json()).unwrap();
    assert_eq!(classify(&m, &config), Verdict::Show);
}
