//! Proposed knowledge stays in the Inbox until the user approves its current revision.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::drafts::{Draft, DraftKind, DraftStatus};
use super::secrets;

pub const NOTE_TYPES: &[&str] = &["finding", "decision", "how-to", "contact", "context"];

pub const EMAIL_REFUSED: &str = "Email content never goes to the Ledger";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerAction {
    Write,
    Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditOperation {
    Append,
    Prepend,
    FindReplace,
    ReplaceSection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub action: LedgerAction,
    pub title: String,
    pub directory: String,
    pub note_type: String,
    pub body: Option<String>,
    pub identifier: Option<String>,
    pub operation: Option<EditOperation>,
    pub content: Option<String>,
    pub find_text: Option<String>,
    pub section: Option<String>,
}

fn bounded(text: &str, name: &str, max: usize) -> Result<(), String> {
    if text.trim().is_empty() || text.len() > max {
        return Err(format!("{name} must contain 1–{max} bytes"));
    }
    Ok(())
}

fn entry_path(identifier: &str) -> Result<&str, String> {
    let path = identifier.strip_prefix("memory://").unwrap_or(identifier);
    let parts: Vec<_> = path.split('/').collect();
    if parts.len() != 2
        || parts
            .iter()
            .any(|p| p.trim().is_empty() || matches!(*p, "." | ".."))
        || path.contains('\\')
        || path.chars().any(char::is_control)
    {
        return Err("identifier must name a folder and entry".into());
    }
    Ok(path)
}

fn hidden(c: char) -> bool {
    match c {
        '\u{ad}'
        | '\u{34f}'
        | '\u{61c}'
        | '\u{180e}'
        | '\u{200b}'
        | '\u{200e}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{e000}'..='\u{f8ff}'
        | '\u{feff}'
        | '\u{fff9}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e007f}'
        | '\u{f0000}'..='\u{ffffd}'
        | '\u{100000}'..='\u{10fffd}' => true,
        '\n' | '\t' => false,
        _ => c.is_control(),
    }
}

// Scan before parsing so malformed fields get the same secret refusal.
fn scan_fields(value: &Value) -> Result<(), String> {
    match value {
        Value::String(text) => {
            secrets::scan(text)?;
            // Bidi overrides and hidden tag text could conceal what the user approves.
            if text.chars().any(hidden) {
                let error = "Hidden formatting or private-use characters cannot be reviewed";
                return Err(error.into());
            }
            Ok(())
        }
        Value::Array(values) => values.iter().try_for_each(scan_fields),
        Value::Object(fields) => fields.iter().try_for_each(|(key, value)| {
            secrets::scan(key)?;
            scan_fields(value)
        }),
        _ => Ok(()),
    }
}

impl Proposal {
    pub fn parse(args: &Value) -> Result<(Self, String, String), String> {
        scan_fields(args)?;
        let mut fields = args
            .as_object()
            .cloned()
            .ok_or("Expected proposal fields")?;
        let rationale = fields
            .remove("rationale")
            .and_then(|v| v.as_str().map(str::to_owned))
            .ok_or("rationale is required")?;
        let link = fields
            .remove("slack_link")
            .and_then(|v| v.as_str().map(str::to_owned))
            .ok_or("slack_link is required")?;
        for name in ["origin", "id", "revision"] {
            fields.remove(name);
        }
        let proposal: Self = serde_json::from_value(Value::Object(fields))
            .map_err(|_| "Invalid Ledger proposal fields")?;
        proposal.validate(&rationale, &link)?;
        Ok((proposal, rationale, link))
    }

    pub fn validate(&self, rationale: &str, link: &str) -> Result<(), String> {
        let fields = serde_json::to_string(self).unwrap_or_default();
        if [link, rationale, &fields].into_iter().any(|text| {
            super::settings::Source::of_reference(text) == super::settings::Source::Gmail
        }) {
            return Err(EMAIL_REFUSED.into());
        }
        scan_fields(&json!(self))?;
        scan_fields(&json!([rationale, link]))?;
        bounded(&self.title, "title", 200)?;
        bounded(&self.directory, "directory", 80)?;
        bounded(rationale, "rationale", 4_000)?;
        bounded(link, "slack_link", 2_000)?;
        if self.title.chars().any(char::is_control) {
            return Err("title must be a single line".into());
        }
        if !self
            .directory
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err("directory must be a plain folder name".into());
        }
        if !NOTE_TYPES.contains(&self.note_type.as_str()) {
            return Err("Unsupported note_type".into());
        }
        let url =
            url::Url::parse(link).map_err(|_| "slack_link must be an HTTPS Slack message URL")?;
        let path: Vec<_> = url.path().split('/').collect();
        if link.chars().any(char::is_control)
            || url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || !url
                .host_str()
                .is_some_and(|h| h.ends_with(".slack.com") && h != ".slack.com")
            || path.len() != 4
            || path[1] != "archives"
            || super::slack::validate_conversation(path[2]).is_err()
            || !path[3]
                .strip_prefix('p')
                .is_some_and(|ts| !ts.is_empty() && ts.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err("slack_link must be an HTTPS Slack message URL".into());
        }
        for (name, field, limit) in [
            ("body", self.body.as_deref(), 20_000),
            ("identifier", self.identifier.as_deref(), 500),
            ("content", self.content.as_deref(), 20_000),
            ("find_text", self.find_text.as_deref(), 20_000),
            ("section", self.section.as_deref(), 200),
        ] {
            if let Some(text) = field {
                bounded(text, name, limit)?;
            }
        }
        let valid = match self.action {
            LedgerAction::Write => {
                self.body.is_some()
                    && self.identifier.is_none()
                    && self.operation.is_none()
                    && self.content.is_none()
                    && self.find_text.is_none()
                    && self.section.is_none()
            }
            LedgerAction::Edit => {
                self.body.is_none()
                    && self.identifier.is_some()
                    && self.content.is_some()
                    && match self.operation {
                        Some(EditOperation::Append | EditOperation::Prepend) => {
                            self.find_text.is_none() && self.section.is_none()
                        }
                        Some(EditOperation::FindReplace) => {
                            self.find_text.is_some() && self.section.is_none()
                        }
                        Some(EditOperation::ReplaceSection) => {
                            self.find_text.is_none() && self.section.is_some()
                        }
                        None => false,
                    }
            }
        };
        if !valid {
            return Err("Fields do not match the Ledger action or edit operation".into());
        }
        if let Some(identifier) = &self.identifier {
            entry_path(identifier)?;
        }
        if self
            .text()
            .trim_start()
            .lines()
            .next()
            .is_some_and(|s| s.trim_end() == "---")
        {
            return Err("Ledger content must not start with YAML frontmatter".into());
        }
        Ok(())
    }

    // Append and prepend can create notes; bind an existing path before review.
    pub fn resolve(
        &mut self,
        mut client: impl FnMut(&str, Value) -> Result<Value, String>,
    ) -> Result<(), String> {
        let Some(identifier) = &self.identifier else {
            return Ok(());
        };
        let identifier = entry_path(identifier)?;
        let note = client(
            "read_note",
            json!({"identifier":identifier,"project":"ledger","output_format":"json"}),
        )?;
        let path = note["file_path"]
            .as_str()
            .ok_or("Ledger edit target was not found")?;
        entry_path(path)?;
        let title = note["title"]
            .as_str()
            .ok_or("Ledger edit target has no title")?;
        let (folder, _) = path
            .split_once('/')
            .ok_or("Ledger edit target has no folder")?;
        if !note["content"].is_string()
            || !(identifier == path
                || Some(identifier) == path.strip_suffix(".md")
                || Some(identifier) == note["permalink"].as_str()
                || identifier == format!("{folder}/{title}"))
        {
            return Err("Ledger edit target did not resolve exactly".into());
        }
        self.identifier = Some(path.into());
        self.directory = folder.into();
        self.title = title.into();
        Ok(())
    }

    fn separate_provenance(&self) -> bool {
        self.action == LedgerAction::Edit && self.operation != Some(EditOperation::Append)
    }

    pub fn text(&self) -> &str {
        self.body
            .as_deref()
            .or(self.content.as_deref())
            .unwrap_or_default()
    }

    pub fn call(&self, provenance: &str) -> (&'static str, Value) {
        let content = if self.separate_provenance() {
            self.text().to_owned()
        } else {
            format!("{}\n\n{provenance}", self.text())
        };
        match self.action {
            LedgerAction::Write => (
                "write_note",
                json!({
                    "title":self.title, "directory":self.directory, "note_type":self.note_type,
                    "content":content, "overwrite":false, "project":"ledger", "output_format":"json"
                }),
            ),
            LedgerAction::Edit => {
                let mut args = json!({"identifier":self.identifier,"operation":self.operation,
                    "content":content,"project":"ledger","output_format":"json"});
                if let Some(find) = &self.find_text {
                    args["find_text"] = json!(find);
                    args["expected_replacements"] = json!(1);
                }
                if let Some(section) = &self.section {
                    args["section"] = json!(section);
                }
                ("edit_note", args)
            }
        }
    }
}

pub fn provenance(draft: &Draft, approved_at: Option<i64>) -> String {
    let date = |ms| {
        jiff::Timestamp::from_millisecond(ms)
            .map(|ts| ts.strftime("%Y-%m-%d %H:%M:%S UTC").to_string())
            .unwrap_or_else(|_| ms.to_string())
    };
    format!(
        "Source: Slack via the Envoy — {} · proposed {} · approved by {} {}",
        draft.slack_link.as_deref().unwrap_or_default(),
        date(
            draft
                .history
                .last()
                .map_or(draft.created_ms, |revision| revision.revised_ms)
        ),
        draft.approved_by.clone().unwrap_or_else(crate::user::name),
        approved_at
            .map(date)
            .unwrap_or_else(|| "on approval".into())
    )
}

#[derive(Debug, thiserror::Error)]
pub enum DeliveryError {
    #[error("{0}")]
    Other(String),
    #[error("Edit applied, but provenance append was not confirmed")]
    ProvenanceAppend,
}

impl From<String> for DeliveryError {
    fn from(error: String) -> Self {
        Self::Other(error)
    }
}

impl From<&str> for DeliveryError {
    fn from(error: &str) -> Self {
        Self::Other(error.into())
    }
}

pub fn deliver(
    draft: &Draft,
    mut client: impl FnMut(&str, Value) -> Result<Value, String>,
) -> Result<(), DeliveryError> {
    if draft.kind != DraftKind::LedgerProposal || draft.status != DraftStatus::Approved {
        return Err("Ledger write requires approval".into());
    }
    let proposal = draft.ledger.as_ref().ok_or("Missing Ledger proposal")?;
    let footer = provenance(draft, draft.approved_at);
    let (name, args) = proposal.call(&footer);
    if proposal.action == LedgerAction::Edit {
        // Refuse a target that moved or resolved differently since the user reviewed it.
        let mut resolved = proposal.clone();
        resolved.resolve(&mut client)?;
        if resolved != *proposal {
            return Err("Ledger edit target changed; request a revised proposal".into());
        }
    }
    check_receipt(client(name, args)?)?;
    if proposal.separate_provenance() {
        let result = client(
            "edit_note",
            json!({
                "identifier":proposal.identifier,"operation":"append","content":footer,
                "project":"ledger","output_format":"json"
            }),
        )
        .and_then(check_receipt);
        if result.is_err() {
            return Err(DeliveryError::ProvenanceAppend);
        }
    }
    Ok(())
}

fn check_receipt(result: Value) -> Result<(), String> {
    if !result["error"].is_null()
        || result["fileCreated"] == true
        || !["title", "file_path"]
            .iter()
            .all(|key| result[*key].as_str().is_some_and(|s| !s.is_empty()))
    {
        return Err("Missing or unexpected write receipt".into());
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reservation {
    pub id: String,
    pub title: String,
    pub at_ms: i64,
}

#[cfg(test)]
mod tests;
