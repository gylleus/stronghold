//! Readable plain text of a Slack message, including what bots put in attachments and blocks.

use serde_json::Value;

/// Characters of flattened text kept per message.
const MAX_CHARS: usize = 4_000;
/// Ends a text cut at [`MAX_CHARS`].
pub const CUT: &str = "…(cut)";

/// Starts the line before a shared message: `Shared message:` or `Shared message from <name>:`.
pub const SHARED_LABEL: &str = "Shared message";
/// The line before a link or app preview.
pub const PREVIEW_LABEL: &str = "Link preview:";

/// `text`, own attachments, blocks and files, then labelled shares and previews made
/// [`inert`]; joined by newlines and cut at [`MAX_CHARS`].
pub(super) fn text(message: &Value) -> String {
    let mut out = Pieces::default();
    let text = s(&message["text"]);
    out.push(text);
    let mut quoted = Vec::new();
    for a in list(&message["attachments"]) {
        match quote_label(a) {
            Some(label) => quoted.push((label, a)),
            None => attachment(a).iter().for_each(|part| out.push(part)),
        }
    }
    for piece in blocks(&message["blocks"], text) {
        out.push(&piece);
    }
    for f in list(&message["files"]) {
        out.push(&file(f));
    }
    for (label, a) in quoted {
        let parts: Vec<_> = attachment(a).iter().map(|p| inert(p)).collect();
        out.quote(label, &parts);
    }
    let mut out = out.pieces.join("\n");
    if let Some((at, _)) = out.char_indices().nth(MAX_CHARS) {
        out.truncate(at);
        out.push_str(CUT);
    }
    out
}

/// The author's own words in flattened [`text`]: everything before the first share or preview.
/// A poster can type a label line, so this may drop their words but never adds any.
pub fn own_text(text: &str) -> &str {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if is_label(line.trim_end_matches('\n')) {
            return text[..at].trim_end();
        }
        at += line.len();
    }
    text
}

/// Whether `line` is a whole share or preview label line.
pub(super) fn is_label(line: &str) -> bool {
    line == PREVIEW_LABEL
        || line
            .strip_prefix(SHARED_LABEL)
            .is_some_and(|rest| rest == ":" || (rest.starts_with(" from ") && rest.ends_with(':')))
}

/// The label line of an attachment that shares a message or previews a link; `None` for the
/// post's own.
fn quote_label(a: &Value) -> Option<String> {
    if a["is_msg_unfurl"] == true || a["is_share"] == true {
        let from = inert(s(&a["author_name"]));
        Some(format!("{}:", joined(SHARED_LABEL, " from ", &from, "")))
    } else if a["is_app_unfurl"] == true
        || !s(&a["from_url"]).is_empty()
        || !s(&a["original_url"]).is_empty()
    {
        Some(PREVIEW_LABEL.to_owned())
    } else {
        None
    }
}

/// An attachment's parts in order; `fallback` only when it has nothing else.
fn attachment(a: &Value) -> Vec<String> {
    let mut parts = vec![
        s(&a["pretext"]).to_owned(),
        joined(s(&a["title"]), " (", s(&a["title_link"]), ")"),
        s(&a["text"]).to_owned(),
    ];
    parts.extend(list(&a["fields"]).map(|f| joined(s(&f["title"]), ": ", s(&f["value"]), "")));
    parts.push(s(&a["footer"]).to_owned());
    parts.extend(blocks(&a["blocks"], s(&a["text"])));
    if parts.iter().all(|p| p.trim().is_empty()) {
        parts = vec![s(&a["fallback"]).to_owned()];
    }
    parts
}

/// `text` with `<@U…>` and `<!subteam^S…>` written as `[user U…]` and `[group S…]`.
fn inert(text: &str) -> String {
    let mut parts = text.split('<');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (tag, rest) = part.split_once('>').unwrap_or_default();
        let id = tag.split('|').next().unwrap_or_default();
        match (id.strip_prefix('@'), id.strip_prefix("!subteam^")) {
            (Some(user), _) => out += &format!("[user {user}]{rest}"),
            (_, Some(group)) => out += &format!("[group {group}]{rest}"),
            _ => {
                out.push('<');
                out += part;
            }
        }
    }
    out
}

/// Who posted: `user_name` or `username`; for a bot, its name, its first own attachment's
/// author, else `bot <bot_id>`.
pub(super) fn author(message: &Value) -> Option<String> {
    let bot = s(&message["bot_id"]);
    let named = first_set([s(&message["user_name"]), s(&message["username"])]);
    if named.is_some() || bot.is_empty() {
        return named.map(str::to_owned);
    }
    let own = list(&message["attachments"]).find(|a| quote_label(a).is_none());
    let name = first_set([
        s(&message["bot_profile"]["name"]),
        own.map_or("", |a| s(&a["author_name"])),
    ]);
    Some(name.map_or_else(|| format!("bot {bot}"), str::to_owned))
}

fn first_set<const N: usize>(names: [&str; N]) -> Option<&str> {
    names.into_iter().find(|n| !n.is_empty())
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// Pieces of text, skipping one an earlier piece already contains: bots repeat `text` in their
/// blocks, and Slack may store that `text` with its line breaks collapsed.
#[derive(Default)]
struct Pieces {
    pieces: Vec<String>,
    /// Each piece with its whitespace squashed, one per line.
    seen: String,
}

impl Pieces {
    fn push(&mut self, piece: &str) {
        let piece = piece.trim();
        let key = piece.split_whitespace().collect::<Vec<_>>().join(" ");
        if !key.is_empty() && !self.seen.contains(&key) {
            self.seen.push_str(&key);
            self.seen.push('\n');
            self.pieces.push(piece.to_owned());
        }
    }

    /// `label` and the new `parts` after it, or nothing when every part is a repeat.
    fn quote(&mut self, label: String, parts: &[String]) {
        let before = self.pieces.len();
        for part in parts {
            self.push(part);
        }
        if self.pieces.len() > before {
            self.pieces.insert(before, label);
        }
    }
}

/// `a{open}b{close}`, or whichever of `a` and `b` is set.
fn joined(a: &str, open: &str, b: &str, close: &str) -> String {
    if a.is_empty() || b.is_empty() {
        format!("{a}{b}")
    } else {
        format!("{a}{open}{b}{close}")
    }
}

/// `rich_text` only when `text` is blank: human posts carry the same words in `text`, in a
/// different notation.
fn blocks(blocks: &Value, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for b in list(blocks) {
        match s(&b["type"]) {
            "header" | "section" => {
                out.push(s(&b["text"]["text"]).to_owned());
                out.extend(list(&b["fields"]).map(|f| s(&f["text"]).to_owned()));
            }
            "context" => {
                let texts: Vec<_> = list(&b["elements"])
                    .map(|e| s(&e["text"]))
                    .filter(|t| !t.is_empty())
                    .collect();
                out.push(texts.join(" "));
            }
            "rich_text" if text.trim().is_empty() => {
                let mut rich = String::new();
                rich_text(b, &mut rich);
                out.push(rich);
            }
            _ => {}
        }
    }
    out
}

/// Rich text in Slack's `text` notation (`<@U…>`, `<url|text>`, `:name:`), a line per section.
fn rich_text(element: &Value, out: &mut String) {
    for leaf in list(&element["elements"]) {
        let piece = match s(&leaf["type"]) {
            "user" => format!("<@{}>", s(&leaf["user_id"])),
            "usergroup" => format!("<!subteam^{}>", s(&leaf["usergroup_id"])),
            "channel" => format!("<#{}>", s(&leaf["channel_id"])),
            "broadcast" => format!("<!{}>", s(&leaf["range"])),
            "emoji" => format!(":{}:", s(&leaf["name"])),
            "link" => format!("<{}>", joined(s(&leaf["url"]), "|", s(&leaf["text"]), "")),
            kind if kind.starts_with("rich_text") => {
                rich_text(leaf, out);
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                continue;
            }
            _ => s(&leaf["text"]).to_owned(),
        };
        out.push_str(&piece);
    }
}

/// File metadata, from an object or a bare name.
fn file(f: &Value) -> String {
    if let Some(name) = f.as_str() {
        return format!("File: {name}");
    }
    let name = first_set([s(&f["name"]), s(&f["title"])]).unwrap_or("unnamed");
    let line = joined(&format!("File: {name}"), " (", s(&f["mimetype"]), ")");
    joined(&line, " ", s(&f["permalink"]), "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn root() -> Value {
        super::super::tests::bot_alert_thread()["messages"][0].clone()
    }

    #[test]
    fn alert_attachment_gives_title_link_and_text_without_fallback() {
        let text = text(&root());
        assert!(text.starts_with(
            "[FIRING:1] CheckoutErrorRateHigh prod-eu (monitoring/prometheus warning acme) \
             (http://alertmanager.example.com:9093/#/alerts?receiver=slack)\n"
        ));
        assert!(text.contains("*checkout: acme failing on 97.50% of requests*"));
        assert!(text.contains("roll back the latest release"));
        assert!(!text.contains(" | <http"), "fallback left out: {text}");
        assert_eq!(author(&root()).as_deref(), Some("bot B0ALERTS01"));
    }

    #[test]
    fn attachment_parts_fields_and_footer_in_order_and_fallback_alone() {
        let message = json!({"text": "Deploy report", "bot_id": "B1", "attachments": [
            {"pretext": "Nightly", "title": "Build 42", "text": "All green",
             "fields": [{"title": "Env", "value": "prod"}, {"title": "", "value": "solo"}],
             "footer": "CI bot", "fallback": "Build 42 passed", "author_name": "Jenkins"},
            {"fallback": "Only a fallback"}
        ]});
        assert_eq!(
            text(&message),
            "Deploy report\nNightly\nBuild 42\nAll green\nEnv: prod\nsolo\nCI bot\nOnly a fallback"
        );
        assert_eq!(author(&message).as_deref(), Some("Jenkins"));
    }

    #[test]
    fn blocks_only_post_reads_header_section_fields_and_context() {
        let message = json!({"text": "", "bot_id": "B1", "bot_profile": {"name": "Grafana"},
        "blocks": [
            {"type": "header", "text": {"type": "plain_text", "text": "Disk full"}},
            {"type": "divider"},
            {"type": "section", "text": {"type": "mrkdwn", "text": "*db-1* at 97%"},
             "fields": [{"type": "mrkdwn", "text": "*Team*\nsearch"}]},
            {"type": "context", "elements": [
                {"type": "image", "image_url": "https://example.com/i.png", "alt_text": "logo"},
                {"type": "mrkdwn", "text": "Fired 10:00"}, {"type": "plain_text", "text": "UTC"}]},
            {"type": "actions", "elements": [{"type": "button", "text": {"text": "Ack"}}]}
        ]});
        assert_eq!(
            text(&message),
            "Disk full\n*db-1* at 97%\n*Team*\nsearch\nFired 10:00 UTC"
        );
        assert_eq!(author(&message).as_deref(), Some("Grafana"));
    }

    #[test]
    fn app_unfurls_read_their_blocks_instead_of_the_fallback() {
        let message = json!({"user": "U2", "text": "<https://tracker.example.com/T-9>",
            "attachments": [{"is_app_unfurl": true, "fallback": "[no preview available]",
                "blocks": [
                    {"type": "section", "text": {"type": "mrkdwn", "text": "*T-9 Fix login*"}},
                    {"type": "context", "elements": [{"type": "mrkdwn", "text": "In review"}]},
                    {"type": "actions", "elements": []}]}]});
        assert_eq!(
            text(&message),
            "<https://tracker.example.com/T-9>\nLink preview:\n*T-9 Fix login*\nIn review"
        );
    }

    #[test]
    fn shared_messages_come_last_labelled_with_inert_tags() {
        let message = json!({"user": "U2", "text": "<@U0SAM0001> what does this mean?",
            "files": [{"name": "graph.png"}],
            "attachments": [{"is_msg_unfurl": true, "author_name": "Casey",
                "text": "<@U0KARL0001|karl> can you check <!subteam^S1|@oncall>? <#C9> <https://example.com>",
                "blocks": [{"type": "context", "elements": [{"type": "mrkdwn", "text": "Posted in #ops"}]}],
                "fallback": "[quoted]"}]});
        let text = text(&message);
        assert_eq!(
            text,
            "<@U0SAM0001> what does this mean?\nFile: graph.png\nShared message from Casey:\n\
             [user U0KARL0001] can you check [group S1]? <#C9> <https://example.com>\nPosted in #ops"
        );
        assert_eq!(
            own_text(&text),
            "<@U0SAM0001> what does this mean?\nFile: graph.png"
        );
        let anonymous = json!({"text": "", "attachments": [{"is_share": true, "text": "Hi"}]});
        assert_eq!(super::text(&anonymous), "Shared message:\nHi");
        assert_eq!(own_text(&super::text(&anonymous)), "");
    }

    #[test]
    fn inert_skips_stray_brackets_and_keeps_other_tags_and_multibyte_text() {
        assert_eq!(
            inert("lat < 5ms <@U1> x <<@U2>> <!subteam^S1|@ops> <#C9> <!here> é <@U3"),
            "lat < 5ms [user U1] x <[user U2]> [group S1] <#C9> <!here> é <@U3"
        );
    }

    #[test]
    fn own_text_stops_only_at_whole_label_lines() {
        let text = "Shared messages from the old bot?\nLink preview: soon\nShared message from x\n\
                    Shared message from Casey:\nquoted";
        assert_eq!(
            own_text(text),
            "Shared messages from the old bot?\nLink preview: soon\nShared message from x"
        );
        assert_eq!(own_text("mine\nShared message:\nquoted"), "mine");
        assert_eq!(own_text("mine\nLink preview:\nquoted"), "mine");
        assert_eq!(own_text("plain words\nmore"), "plain words\nmore");
    }

    #[test]
    fn link_previews_are_labelled_with_inert_tags() {
        let message = json!({"user": "U2", "text": "<https://tracker.example.com/T-9>",
            "attachments": [{"from_url": "https://tracker.example.com/T-9", "title": "Fix login",
                "text": "<@U0KARL0001> please review", "fallback": "Fix login"}]});
        assert_eq!(
            text(&message),
            "<https://tracker.example.com/T-9>\nLink preview:\nFix login\n[user U0KARL0001] please review"
        );
    }

    #[test]
    fn a_preview_that_only_repeats_the_post_adds_no_label() {
        let message = json!({"text": "see <https://example.com/a>", "attachments": [
            {"from_url": "https://example.com/a", "fallback": "https://example.com/a"}]});
        assert_eq!(text(&message), message["text"]);
    }

    #[test]
    fn files_show_metadata_from_objects_and_bridge_names() {
        let message = json!({"text": "Logs attached", "files": [
            {"name": "trace.log", "title": "Trace", "mimetype": "text/plain",
             "permalink": "https://example.slack.com/files/U1/F1/trace.log", "url_private": "x"},
            {"title": "Untitled sheet"}, {}, "screenshot.png"
        ]});
        assert_eq!(
            text(&message),
            "Logs attached\n\
             File: trace.log (text/plain) https://example.slack.com/files/U1/F1/trace.log\n\
             File: Untitled sheet\nFile: unnamed\nFile: screenshot.png"
        );
    }

    #[test]
    fn rich_text_only_when_text_is_blank() {
        let styled = json!([{"type": "rich_text", "elements": [{"type": "rich_text_section",
            "elements": [{"type": "text", "text": "Heads up", "style": {"bold": true}},
                {"type": "text", "text": " and "},
                {"type": "text", "text": "thanks", "style": {"italic": true}}]}]}]);
        let human = json!({"user": "U2", "text": "*Heads up* and _thanks_", "blocks": styled});
        assert_eq!(text(&human), human["text"]);
        let blocks = json!([{"type": "rich_text", "elements": [
            {"type": "rich_text_section", "elements": [
                {"type": "user", "user_id": "U0KARL0001"},
                {"type": "text", "text": " see "},
                {"type": "link", "url": "https://github.com/acme-org/app/pull/7", "text": "the PR"},
                {"type": "text", "text": " "}, {"type": "emoji", "name": "eyes"}]},
            {"type": "rich_text_list", "elements": [
                {"type": "rich_text_section", "elements": [{"type": "text", "text": "one"}]},
                {"type": "rich_text_section", "elements": [
                    {"type": "usergroup", "usergroup_id": "S1"}, {"type": "channel", "channel_id": "C9"},
                    {"type": "broadcast", "range": "here"}]}]},
            {"type": "rich_text_quote", "elements": [{"type": "text", "text": "quoted"}]}
        ]}]);
        let bare = json!({"user": "U2", "text": " ", "blocks": blocks});
        assert_eq!(
            text(&bare),
            "<@U0KARL0001> see <https://github.com/acme-org/app/pull/7|the PR> :eyes:\n\
             one\n<!subteam^S1><#C9><!here>\nquoted"
        );
    }

    #[test]
    fn block_copies_of_text_are_not_repeated() {
        let message = json!({"text": "Part one\nPart two\n_from the agent_", "blocks": [
            {"type": "section", "text": {"type": "mrkdwn", "text": "Part one\n"}},
            {"type": "section", "text": {"type": "mrkdwn", "text": "Part two"}},
            {"type": "context", "elements": [{"type": "mrkdwn", "text": "_from the agent_"}]}
        ]});
        assert_eq!(text(&message), message["text"]);
        let collapsed = json!({"text": "Question?  Facts: • one", "blocks": [
            {"type": "section", "text": {"type": "mrkdwn", "text": "Question?\n\nFacts:\n• one"}}]});
        assert_eq!(text(&collapsed), collapsed["text"]);
    }

    #[test]
    fn text_is_cut_at_the_cap_on_a_char_boundary() {
        let exact = "é".repeat(MAX_CHARS);
        assert_eq!(text(&json!({ "text": exact.as_str() })), exact);
        let over = text(&json!({ "text": format!("{exact}é") }));
        assert_eq!(over, format!("{exact}…(cut)"));
        let long = text(&json!({"text": "Head", "attachments": [{"text": "x".repeat(5_000)}]}));
        assert!(long.starts_with("Head\nxxx") && long.ends_with("x…(cut)"));
        assert_eq!(long.chars().count(), MAX_CHARS + "…(cut)".chars().count());
    }

    #[test]
    fn author_names_bots_but_never_credits_a_human_with_a_shared_author() {
        let all = json!({"user_name": "Avery", "username": "hook", "bot_profile": {"name": "App"}, "bot_id": "B1"});
        assert_eq!(author(&all).as_deref(), Some("Avery"));
        let hook = json!({"username": "hook", "bot_id": "B1"});
        assert_eq!(author(&hook).as_deref(), Some("hook"));
        let app = json!({"user": "U1", "bot_id": "B1", "bot_profile": {"name": "helper-bot"}});
        assert_eq!(author(&app).as_deref(), Some("helper-bot"));
        let bare = json!({"user_name": "", "bot_id": "B1"});
        assert_eq!(author(&bare).as_deref(), Some("bot B1"));
        let share =
            json!({"user": "U1", "attachments": [{"author_name": "Casey", "is_msg_unfurl": true}]});
        assert_eq!(author(&share), None);
        let bot_share = json!({"bot_id": "B1", "attachments": [
            {"author_name": "Casey", "is_share": true}, {"author_name": "Deploys"}]});
        assert_eq!(author(&bot_share).as_deref(), Some("Deploys"));
    }
}
