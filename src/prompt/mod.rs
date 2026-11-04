//! Screen authority, transcript text, and guarded input for a pending CLI dialog.

pub mod guard;
pub(crate) mod screen;
mod sources;
mod transcript;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::orca::AgentIdentity;
pub use guard::{Answer, AnswerOutcome, PromptIo, PromptTarget, Refusal, TranscriptRef, answer};
pub use screen::parse_screen;
pub use sources::{HookPrompt, enrich, load_hook, load_pending};
pub use transcript::{is_prompt_tool, parse_pending};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Question,
    MultiSelect,
    Review,
    Permission,
    Plan,
    Trust,
    Bypass,
    Queued,
    Menu,
    Confirm,
    Password,
    Auth,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum TextSource {
    Screen,
    Hook(String),
    Transcript(String),
    ScreenFallback(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "reason", rename_all = "snake_case")]
pub enum Answerability {
    Supported,
    ViewOnly(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionRole {
    Answer,
    FreeText,
    Chat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptOption {
    /// Stable position in this dialog; not necessarily a keyboard shortcut.
    pub id: u32,
    pub label: String,
    pub description: String,
    pub preview: Option<String>,
    pub key: Option<u8>,
    pub selected: bool,
    pub cursor: bool,
    pub role: OptionRole,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub current: Option<usize>,
    pub total: Option<usize>,
    pub tabs: Vec<String>,
    pub review: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionSubject {
    /// Verbatim screen rows, preserving command whitespace and diff line boundaries.
    pub rows: Vec<String>,
    pub command: Option<String>,
    pub file: Option<String>,
    pub diff: Option<String>,
    pub tool: Option<String>,
    pub arguments: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputMode {
    Menu,
    Text,
    Notes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPrompt {
    pub kind: Kind,
    pub question: String,
    pub options: Vec<PromptOption>,
    pub progress: Progress,
    pub permission: Option<PermissionSubject>,
    pub plan: Option<String>,
    pub plan_path: Option<String>,
    /// The screen begins partway through the question or plan.
    pub clipped_start: bool,
    pub source: TextSource,
    pub answerability: Answerability,
    pub fingerprint: Fingerprint,
    pub input_mode: InputMode,
    /// The native dialog requires cursor movement and Enter instead of digit shortcuts.
    pub choose_with_cursor: bool,
    pub text: Option<String>,
    pub clipped: bool,
    pub agent: Option<AgentIdentity>,
    #[serde(skip)]
    pub(crate) legacy: Option<crate::detect::PromptKind>,
}

impl PendingPrompt {
    pub fn option(&self, id: u32) -> Option<&PromptOption> {
        self.options.iter().find(|o| o.id == id)
    }

    pub fn supported(&self) -> bool {
        self.answerability == Answerability::Supported
    }

    pub(crate) fn refresh_fingerprint(&mut self) {
        let options: Vec<_> = self
            .options
            .iter()
            .map(|o| {
                (
                    o.id,
                    if o.role == OptionRole::FreeText {
                        "<text>".into()
                    } else {
                        prose(&o.label)
                    },
                    prose(&o.description),
                    o.key,
                    o.role,
                )
            })
            .collect();
        let value = serde_json::json!({
            "kind": self.kind,
            "question": prose(&self.question),
            "options": options,
            "progress": self.progress,
            "subject": self.permission.as_ref().map(|p| &p.rows),
            "plan": self.plan.as_deref().map(prose),
            "plan_path": self.plan_path,
            "clipped_start": self.clipped_start,
            "choose_with_cursor": self.choose_with_cursor,
            "agent": self.agent,
        });
        self.fingerprint = Fingerprint(format!("{:x}", Sha256::digest(value.to_string())));
    }
}

pub(crate) fn prose(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn clipped(text: &str) -> bool {
    text.contains('…') || text.lines().any(|l| l.trim_end().ends_with("..."))
}

#[cfg(test)]
mod tests;
