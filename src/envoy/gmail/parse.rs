//! A Gmail `format=full` message as plain data: headers, a readable body and attachment metadata.
//! Attachment contents are never fetched.

use base64::Engine;
use base64::alphabet::URL_SAFE;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use serde_json::Value;

use crate::envoy::channel::Attachment;
use crate::envoy::slack::flatten::CUT;
use crate::prompt::prose;

/// Characters of body text kept.
pub const MAX_TEXT: usize = 20_000;

/// Gmail pads base64url bodies inconsistently.
const BODY: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mailbox {
    pub name: String,
    /// Lowercased.
    pub address: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedMessage {
    pub id: String,
    pub thread_id: String,
    pub labels: Vec<String>,
    pub internal_ms: i64,
    pub from: Mailbox,
    pub to: Vec<Mailbox>,
    pub cc: Vec<Mailbox>,
    pub subject: String,
    pub list_id: bool,
    pub list_unsubscribe: bool,
    pub precedence: Option<String>,
    pub auto_submitted: Option<String>,
    /// An invitation or calendar notification.
    pub calendar: bool,
    pub text: String,
    pub attachments: Vec<Attachment>,
}

impl ParsedMessage {
    pub fn has_label(&self, label: &str) -> bool {
        self.labels.iter().any(|l| l == label)
    }
}

pub fn message(v: &Value) -> Result<ParsedMessage, String> {
    let id = v["id"].as_str().filter(|id| super::is_id(id));
    let thread = v["threadId"].as_str().filter(|id| super::is_id(id));
    let (Some(id), Some(thread_id)) = (id, thread) else {
        return Err("no valid ids".into());
    };
    let internal_ms = v["internalDate"]
        .as_str()
        .and_then(|d| d.parse::<i64>().ok())
        .filter(|ms| *ms > 0)
        .ok_or("no internalDate")?;
    let payload = &v["payload"];
    let get = |name: &str| header(payload, name);
    let mut body = Body::default();
    walk(payload, &mut body);
    let text = match (body.plain, body.html) {
        (Some(plain), _) => decode(plain),
        (None, Some(html)) => html_text(&decode(html)),
        (None, None) => String::new(),
    };
    let from = get("From")
        .map(mailboxes)
        .and_then(|m| m.into_iter().next())
        .unwrap_or_default();
    Ok(ParsedMessage {
        id: id.into(),
        thread_id: thread_id.into(),
        labels: v["labelIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        internal_ms,
        calendar: body.calendar || from.address == "calendar-notification@google.com",
        from,
        to: get("To").map(mailboxes).unwrap_or_default(),
        cc: get("Cc").map(mailboxes).unwrap_or_default(),
        subject: get("Subject").map(prose).unwrap_or_default(),
        list_id: get("List-Id").is_some(),
        list_unsubscribe: get("List-Unsubscribe").is_some(),
        precedence: get("Precedence").map(|p| p.trim().to_ascii_lowercase()),
        auto_submitted: get("Auto-Submitted").map(|p| p.trim().to_ascii_lowercase()),
        text: clean(&text),
        attachments: body.attachments,
    })
}

fn header<'a>(part: &'a Value, name: &str) -> Option<&'a str> {
    part["headers"].as_array()?.iter().find(|h| {
        h["name"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    })?["value"]
        .as_str()
}

/// An address-list header. Commas inside quotes or angle brackets don't split.
pub fn mailboxes(header: &str) -> Vec<Mailbox> {
    let mut pieces = vec![String::new()];
    let (mut quoted, mut angle) = (false, false);
    for c in header.chars() {
        match c {
            '"' if !angle => quoted = !quoted,
            '<' if !quoted => angle = true,
            '>' if !quoted => angle = false,
            ',' if !quoted && !angle => {
                pieces.push(String::new());
                continue;
            }
            _ => {}
        }
        pieces.last_mut().expect("one piece").push(c);
    }
    pieces
        .iter()
        .filter_map(|piece| {
            let piece = piece.trim();
            let (name, address) = match (piece.rfind('<'), piece.rfind('>')) {
                (Some(open), Some(close)) if open < close => {
                    (&piece[..open], &piece[open + 1..close])
                }
                _ => ("", piece),
            };
            let address = address.trim().to_ascii_lowercase();
            address.contains('@').then(|| Mailbox {
                name: prose(name.trim().trim_matches('"')).replace("\\\"", "\""),
                address,
            })
        })
        .collect()
}

#[derive(Default)]
struct Body<'a> {
    plain: Option<&'a Value>,
    html: Option<&'a Value>,
    attachments: Vec<Attachment>,
    calendar: bool,
}

fn walk<'a>(part: &'a Value, body: &mut Body<'a>) {
    let mime = part["mimeType"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    body.calendar |= mime == "text/calendar";
    let name = part["filename"].as_str().map(prose).unwrap_or_default();
    if !name.is_empty() {
        body.calendar |= name.to_ascii_lowercase().ends_with(".ics");
        body.attachments.push(Attachment {
            size: part["body"]["size"].as_u64().unwrap_or(0),
            name,
            mime,
        });
        return;
    }
    if let Some(parts) = part["parts"].as_array() {
        for p in parts {
            walk(p, body);
        }
    } else if mime == "text/plain" {
        body.plain.get_or_insert(part);
    } else if mime == "text/html" {
        body.html.get_or_insert(part);
    }
}

fn decode(part: &Value) -> String {
    let data = part["body"]["data"].as_str().unwrap_or_default();
    BODY.decode(data)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

/// Body text the Envoy reads: invisible characters and quoted history gone, capped.
fn clean(text: &str) -> String {
    let text: String = text.chars().filter(|c| !invisible(*c)).collect();
    let lines: Vec<&str> = text.lines().collect();
    let mut kept: Vec<&str> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        let next = lines.get(i + 1).map_or("", |l| l.trim());
        if t == "-----Original Message-----"
            || (t.starts_with("On ") && (t.ends_with("wrote:") || next.ends_with("wrote:")))
        {
            break;
        }
        if t.starts_with('>') {
            continue;
        }
        if t.is_empty() && kept.last().is_some_and(|l| l.trim().is_empty()) {
            continue;
        }
        kept.push(line.trim_end());
    }
    let mut text = kept.join("\n").trim().to_owned();
    if let Some((at, _)) = text.char_indices().nth(MAX_TEXT) {
        text.truncate(at);
        text.push_str(CUT);
    }
    text
}

/// Control and format characters that hide or reorder text; newlines and tabs stay.
fn invisible(c: char) -> bool {
    (c.is_control() && !matches!(c, '\n' | '\t'))
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
            | '\u{8e2}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{110bd}'
            | '\u{110cd}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e007f}')
}

/// Readable text of an HTML body, without hidden elements, scripts, styles or quoted history.
pub fn html_text(html: &str) -> String {
    let mut out = String::new();
    // The hidden element being skipped, and how deep its own tag name nests inside it.
    let mut skip: Option<(String, usize)> = None;
    let mut rest = html;
    while !rest.is_empty() {
        let Some(open) = rest.find('<') else {
            if skip.is_none() {
                push_text(&mut out, rest);
            }
            break;
        };
        if skip.is_none() {
            push_text(&mut out, &rest[..open]);
        }
        rest = &rest[open..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let Some(tag) = Tag::parse(rest) else {
            if skip.is_none() {
                out.push('<');
            }
            rest = &rest[1..];
            continue;
        };
        rest = &rest[tag.len..];
        if let Some((name, depth)) = &mut skip {
            if tag.name == *name && !tag.void() {
                if tag.closing {
                    *depth -= 1;
                } else {
                    *depth += 1;
                }
                if *depth == 0 {
                    skip = None;
                }
            }
            continue;
        }
        if !tag.closing && !tag.void() && tag.hidden() {
            skip = Some((tag.name, 1));
            continue;
        }
        if tag.name == "br" || tag.block() {
            out.push('\n');
        } else if matches!(tag.name.as_str(), "td" | "th") && !tag.closing {
            out.push(' ');
        }
    }
    out.lines().map(prose).collect::<Vec<_>>().join("\n")
}

fn push_text(out: &mut String, text: &str) {
    let text = entities(text);
    let mut space = out.ends_with([' ', '\n']) || out.is_empty();
    for c in text.chars() {
        if c.is_whitespace() {
            if !space {
                out.push(' ');
                space = true;
            }
        } else {
            out.push(c);
            space = false;
        }
    }
}

struct Tag {
    name: String,
    closing: bool,
    attrs: String,
    /// Bytes of the tag in the input, `<` to `>`.
    len: usize,
}

impl Tag {
    fn parse(s: &str) -> Option<Self> {
        let body = s.strip_prefix('<')?;
        let (closing, body) = match body.strip_prefix('/') {
            Some(b) => (true, b),
            None => (false, body),
        };
        let name_len = body
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(body.len());
        if name_len == 0 && !body.starts_with('!') {
            return None;
        }
        let mut quote = None;
        let end = s
            .char_indices()
            .skip(1)
            .find_map(|(i, c)| match (quote, c) {
                (None, '"' | '\'') => {
                    quote = Some(c);
                    None
                }
                (Some(q), c) if c == q => {
                    quote = None;
                    None
                }
                (None, '>') => Some(i),
                _ => None,
            })?;
        Some(Self {
            name: body[..name_len].to_ascii_lowercase(),
            closing,
            attrs: s[1 + usize::from(closing) + name_len..end].to_ascii_lowercase(),
            len: end + 1,
        })
    }

    fn void(&self) -> bool {
        self.name.is_empty()
            || self.attrs.trim_end().ends_with('/')
            || matches!(
                self.name.as_str(),
                "area"
                    | "base"
                    | "br"
                    | "col"
                    | "embed"
                    | "hr"
                    | "img"
                    | "input"
                    | "link"
                    | "meta"
                    | "param"
                    | "source"
                    | "track"
                    | "wbr"
            )
    }

    fn block(&self) -> bool {
        matches!(
            self.name.as_str(),
            "p" | "div"
                | "tr"
                | "li"
                | "ul"
                | "ol"
                | "table"
                | "section"
                | "article"
                | "header"
                | "footer"
                | "hr"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
        )
    }

    fn hidden(&self) -> bool {
        if matches!(
            self.name.as_str(),
            "script" | "style" | "head" | "title" | "template" | "blockquote"
        ) {
            return true;
        }
        let attrs: String = self.attrs.chars().filter(|c| !c.is_whitespace()).collect();
        let zero = |prop: &str| {
            attrs.match_indices(prop).any(|(i, _)| {
                attrs[i + prop.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| c != '.' && !c.is_ascii_digit())
            })
        };
        // `hidden` alone, not as part of another attribute name or value.
        self.attrs
            .split(|c: char| c.is_whitespace() || c == '/')
            .any(|a| a == "hidden" || a.starts_with("hidden="))
            || attrs.contains("aria-hidden=\"true\"")
            || attrs.contains("gmail_quote")
            || attrs.contains("display:none")
            || attrs.contains("visibility:hidden")
            || zero("font-size:0")
            || zero("max-height:0")
            || zero("opacity:0")
    }
}

fn entities(text: &str) -> String {
    if !text.contains('&') {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest.find(';').filter(|end| *end <= 10).and_then(|end| {
            let name = &rest[1..end];
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                "mdash" => '—',
                "ndash" => '–',
                "hellip" => '…',
                "rsquo" => '’',
                "lsquo" => '‘',
                "ldquo" => '“',
                "rdquo" => '”',
                _ => {
                    let code = match name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok(),
                        None => name.strip_prefix('#').and_then(|d| d.parse().ok()),
                    };
                    char::from_u32(code?)?
                }
            };
            Some((c, end + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "parse_tests.rs"]
mod tests;
