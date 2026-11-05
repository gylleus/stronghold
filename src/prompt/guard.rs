use std::path::PathBuf;
use std::time::Duration;

use super::*;
use crate::actions::Key;
use crate::chat::Transcript;
use crate::orca::{
    OrcaClient, ReadSource, Terminal, TerminalInput, TerminalRead, TerminalSend, TerminalStatus,
    processes::AgentProcess,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptTarget {
    pub handle: String,
    pub agent: AgentIdentity,
    pub incarnation_id: String,
}

impl PromptTarget {
    pub fn from_terminal(terminal: &Terminal) -> Option<Self> {
        Some(Self {
            handle: terminal.handle.clone(),
            agent: terminal.effective_identity()?.clone(),
            incarnation_id: terminal.incarnation_id.clone()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptRef {
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Answer {
    Choose(u32),
    SetSelection { options: Vec<u32>, advance: bool },
    Text { option: u32, text: String },
    WithNote { option: u32, text: String },
    Advance,
    OpenQueued,
    ChatAboutThis,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    Read(String),
    Identity,
    ScreenUnavailable,
    NoPrompt,
    Changed,
    Unsupported,
    InvalidAnswer,
    TextUnavailable,
    StateChanged,
    EffectNotObserved,
    SendRejected,
    DeliveryUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerOutcome {
    pub sent: usize,
    pub total: usize,
    pub refusal: Option<Refusal>,
}

impl AnswerOutcome {
    pub fn complete(&self) -> bool {
        self.refusal.is_none()
    }
    pub fn message(&self) -> String {
        match &self.refusal {
            None => format!("{} of {} input steps accepted", self.sent, self.total),
            Some(Refusal::DeliveryUnknown) => format!(
                "{} steps accepted; delivery of the next step is unknown",
                self.sent
            ),
            Some(reason) => format!(
                "{} of {} steps sent; refused: {reason:?}",
                self.sent, self.total
            ),
        }
    }
}

pub trait PromptIo {
    fn identity(&self, handle: &str) -> Result<Terminal, String>;
    fn read_screen(&self, handle: &str) -> Result<TerminalRead, String>;
    fn read_hook(&self, _source: &TranscriptRef) -> Option<HookPrompt> {
        None
    }
    fn read_transcript(&self, source: &TranscriptRef) -> Result<Transcript, String>;
    fn send(&self, handle: &str, input: &TerminalInput) -> Result<TerminalSend, String>;
    fn pause(&self) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub struct OrcaPromptIo<'a> {
    pub client: &'a OrcaClient,
}

impl PromptIo for OrcaPromptIo<'_> {
    fn identity(&self, handle: &str) -> Result<Terminal, String> {
        let client = self.client.clone().timeout(Duration::from_secs(2));
        let mut terminal = client
            .terminal_list()
            .map_err(|e| e.to_string())?
            .terminals
            .into_iter()
            .find(|t| t.handle == handle)
            .ok_or("Terminal disappeared")?;
        terminal.agent_process = client
            .agent_processes(std::slice::from_ref(&terminal))
            .map_err(|e| e.to_string())?
            .remove(handle)
            .unwrap_or(AgentProcess::Unknown);
        Ok(terminal)
    }
    fn read_screen(&self, handle: &str) -> Result<TerminalRead, String> {
        self.client
            .clone()
            .timeout(Duration::from_secs(2))
            .terminal_read_screen(handle)
            .map_err(|e| e.to_string())
    }

    fn read_hook(&self, source: &TranscriptRef) -> Option<HookPrompt> {
        load_hook(source, &crate::claude::hook::data_dir())
    }
    fn read_transcript(&self, source: &TranscriptRef) -> Result<Transcript, String> {
        crate::chat::history::load(&source.path).map_err(|e| e.to_string())
    }
    fn send(&self, handle: &str, input: &TerminalInput) -> Result<TerminalSend, String> {
        self.client
            .terminal_send(handle, input)
            .map_err(|e| e.to_string())
    }
}

fn read(
    io: &dyn PromptIo,
    target: &PromptTarget,
) -> Result<(TerminalRead, PendingPrompt), Refusal> {
    let terminal = io.identity(&target.handle).map_err(Refusal::Read)?;
    if terminal.handle != target.handle
        || terminal.incarnation_id.as_deref() != Some(target.incarnation_id.as_str())
        || !terminal.connected
        || !terminal.writable
        || !matches!(&terminal.agent_process, AgentProcess::Running { agent, foreground: true } if agent == &target.agent)
    {
        return Err(Refusal::Identity);
    }
    let screen = io.read_screen(&target.handle).map_err(Refusal::Read)?;
    if screen.handle != target.handle
        || screen.source != Some(ReadSource::Screen)
        || screen.limited
        || screen.status != Some(TerminalStatus::Running)
    {
        return Err(Refusal::ScreenUnavailable);
    }
    let prompt = parse_screen(&screen.tail, Some(&target.agent)).ok_or(Refusal::NoPrompt)?;
    Ok((screen, prompt))
}

#[derive(Clone, PartialEq)]
struct State {
    mode: InputMode,
    cursor: Option<u32>,
    checked: Vec<(u32, bool)>,
    buffer: Buffer,
}

#[derive(Clone, PartialEq)]
enum Buffer {
    Empty,
    NotesPlaceholder,
    Exact(String),
}

impl State {
    fn matches(&self, read: &TerminalRead, prompt: &PendingPrompt) -> bool {
        let buffer = if prompt.input_mode == InputMode::Text {
            prompt.text.as_deref().unwrap_or("")
        } else {
            read.draft.as_deref().unwrap_or("")
        };
        self.mode == prompt.input_mode
            && self
                .cursor
                .is_none_or(|id| prompt.option(id).is_some_and(|o| o.cursor))
            && self
                .checked
                .iter()
                .all(|(id, selected)| prompt.option(*id).is_some_and(|o| o.selected == *selected))
            && match &self.buffer {
                Buffer::Empty => buffer.is_empty(),
                Buffer::NotesPlaceholder => buffer.is_empty() || buffer == "Add notes",
                Buffer::Exact(text) => buffer == text,
            }
    }
}

struct Step {
    input: TerminalInput,
    before: State,
}

fn steps(prompt: &PendingPrompt, answer: &Answer) -> Result<Vec<Step>, Refusal> {
    let mut state = State {
        mode: InputMode::Menu,
        cursor: None,
        checked: vec![],
        buffer: Buffer::Empty,
    };
    if prompt.input_mode != InputMode::Menu {
        return Err(Refusal::StateChanged);
    }
    let mut steps = Vec::new();
    let add = |steps: &mut Vec<Step>, state: &State, input| {
        steps.push(Step {
            input,
            before: state.clone(),
        })
    };
    let digit = |id| -> Result<TerminalInput, Refusal> {
        Ok(TerminalInput::key(Key::Digit(
            prompt
                .option(id)
                .and_then(|o| o.key)
                .ok_or(Refusal::InvalidAnswer)?,
        )))
    };
    let navigate = |steps: &mut Vec<Step>, state: &mut State, id: u32| -> Result<(), Refusal> {
        let to = prompt
            .options
            .iter()
            .position(|o| o.id == id)
            .ok_or(Refusal::InvalidAnswer)?;
        let mut at = prompt
            .options
            .iter()
            .position(|o| o.cursor)
            .ok_or(Refusal::StateChanged)?;
        while at != to {
            state.cursor = Some(prompt.options[at].id);
            let key = if at < to { Key::Down } else { Key::Up };
            add(steps, state, TerminalInput::key(key));
            if at < to { at += 1 } else { at -= 1 }
        }
        state.cursor = Some(id);
        Ok(())
    };
    match answer {
        Answer::Cancel if prompt.kind != Kind::Queued => {
            add(&mut steps, &state, TerminalInput::key(Key::Escape))
        }
        Answer::OpenQueued if prompt.kind == Kind::Queued => {
            add(
                &mut steps,
                &state,
                TerminalInput {
                    text: Some("\x1b[1;2D".into()),
                    enter: false,
                    interrupt: false,
                },
            );
        }
        Answer::Choose(id) => {
            let option = prompt.option(*id).ok_or(Refusal::InvalidAnswer)?;
            if option.role == OptionRole::FreeText || prompt.kind == Kind::MultiSelect {
                return Err(Refusal::InvalidAnswer);
            }
            if prompt.choose_with_cursor {
                if option.id > 9 {
                    return Err(Refusal::InvalidAnswer);
                }
                navigate(&mut steps, &mut state, *id)?;
                add(&mut steps, &state, TerminalInput::enter_key());
            } else {
                add(&mut steps, &state, digit(*id)?);
            }
        }
        Answer::ChatAboutThis => {
            let option = prompt
                .options
                .iter()
                .find(|o| o.role == OptionRole::Chat)
                .ok_or(Refusal::Unsupported)?;
            if prompt.choose_with_cursor {
                if option.id > 9 {
                    return Err(Refusal::InvalidAnswer);
                }
                navigate(&mut steps, &mut state, option.id)?;
                add(&mut steps, &state, TerminalInput::enter_key());
            } else {
                add(&mut steps, &state, digit(option.id)?);
            }
        }
        Answer::SetSelection { options, advance } if prompt.kind == Kind::MultiSelect => {
            if options.iter().any(|id| {
                prompt
                    .option(*id)
                    .is_none_or(|o| o.role != OptionRole::Answer || o.key.is_none())
            }) {
                return Err(Refusal::InvalidAnswer);
            }
            state.checked = prompt
                .options
                .iter()
                .filter(|o| o.role == OptionRole::Answer)
                .map(|o| (o.id, o.selected))
                .collect();
            for option in &prompt.options {
                if option.role != OptionRole::Answer
                    || option.selected == options.contains(&option.id)
                {
                    continue;
                }
                add(&mut steps, &state, digit(option.id)?);
                state
                    .checked
                    .iter_mut()
                    .find(|(id, _)| *id == option.id)
                    .unwrap()
                    .1 = !option.selected;
            }
            if *advance {
                add(&mut steps, &state, TerminalInput::key(Key::Tab));
            }
        }
        Answer::Advance if !prompt.progress.tabs.is_empty() => {
            add(&mut steps, &state, TerminalInput::key(Key::Tab))
        }
        Answer::Text { option, text } if prompt.agent == Some(AgentIdentity::Claude) => {
            if text.is_empty()
                || text.chars().any(char::is_control)
                || prompt
                    .option(*option)
                    .is_none_or(|o| o.role != OptionRole::FreeText)
            {
                return Err(Refusal::InvalidAnswer);
            }
            add(&mut steps, &state, digit(*option)?);
            state.mode = InputMode::Text;
            state.cursor = Some(*option);
            add(
                &mut steps,
                &state,
                TerminalInput {
                    text: Some(text.clone()),
                    enter: false,
                    interrupt: false,
                },
            );
            state.buffer = Buffer::Exact(text.clone());
            add(&mut steps, &state, TerminalInput::enter_key());
        }
        Answer::WithNote { option, text }
            if prompt.agent == Some(AgentIdentity::Codex) && prompt.progress.current.is_some() =>
        {
            if text.is_empty()
                || text.chars().any(char::is_control)
                || prompt.option(*option).is_none_or(|o| {
                    !matches!(o.role, OptionRole::Answer | OptionRole::FreeText) || o.key.is_none()
                })
            {
                return Err(Refusal::InvalidAnswer);
            }
            navigate(&mut steps, &mut state, *option)?;
            add(&mut steps, &state, TerminalInput::key(Key::Tab));
            state.mode = InputMode::Notes;
            state.buffer = Buffer::NotesPlaceholder;
            add(
                &mut steps,
                &state,
                TerminalInput {
                    text: Some(text.clone()),
                    enter: false,
                    interrupt: false,
                },
            );
            state.buffer = Buffer::Exact(text.clone());
            add(&mut steps, &state, TerminalInput::enter_key());
        }
        _ => return Err(Refusal::Unsupported),
    }
    Ok(steps)
}

/// Accepted writes are counted; an uncertain send is never retried.
pub fn answer(
    io: &dyn PromptIo,
    target: &PromptTarget,
    fingerprint: &Fingerprint,
    transcript: Option<&TranscriptRef>,
    answer: &Answer,
) -> AnswerOutcome {
    let mut outcome = AnswerOutcome {
        sent: 0,
        total: 0,
        refusal: None,
    };
    outcome.refusal = run(io, target, fingerprint, transcript, answer, &mut outcome).err();
    outcome
}

/// Predict only native editor changes caused by our accepted key; every other row still matches.
fn expected_after(
    screen: &TerminalRead,
    prompt: &PendingPrompt,
    next: &State,
) -> Result<Vec<Fingerprint>, Refusal> {
    let mut rows = screen.tail.clone();
    while rows.last().is_some_and(|r| r.trim().is_empty()) {
        rows.pop();
    }
    if prompt.input_mode == InputMode::Menu && next.mode == InputMode::Text {
        let footer = rows.last_mut().ok_or(Refusal::NoPrompt)?;
        *footer = footer.replace(
            " · Esc to cancel",
            " · ctrl+g to edit in VS Code · Esc to cancel",
        );
    }
    let inserted = prompt.input_mode == InputMode::Menu && next.mode == InputMode::Notes;
    if inserted {
        let footer = rows.last_mut().ok_or(Refusal::NoPrompt)?;
        let indent = footer.len() - footer.trim_start().len();
        *footer = format!(
            "{}tab or esc to clear notes | enter to submit answer",
            " ".repeat(indent)
        );
        rows.insert(rows.len() - 1, "›".into());
    }
    if next.mode == InputMode::Text
        && let Buffer::Exact(text) = &next.buffer
    {
        let id = next.cursor.ok_or(Refusal::StateChanged)?;
        let option = prompt.option(id).ok_or(Refusal::InvalidAnswer)?;
        let suffix = format!("{id}. {}", option.label);
        let at = rows
            .iter()
            .rposition(|r| r.trim_start_matches([' ', '❯']) == suffix)
            .ok_or(Refusal::StateChanged)?;
        let prefix = rows[at].find(". ").ok_or(Refusal::StateChanged)? + 2;
        rows[at].truncate(prefix);
        rows[at].push_str(text);
    }
    let mut fingerprints = vec![
        parse_screen(&rows, prompt.agent.as_ref())
            .ok_or(Refusal::NoPrompt)?
            .fingerprint,
    ];
    // A newly inserted editor row can scroll exactly one old viewport row out.
    if inserted && screen.truncated {
        rows.remove(0);
        if let Some(p) = parse_screen(&rows, prompt.agent.as_ref()) {
            fingerprints.push(p.fingerprint);
        }
    }
    Ok(fingerprints)
}

fn run(
    io: &dyn PromptIo,
    target: &PromptTarget,
    fingerprint: &Fingerprint,
    transcript: Option<&TranscriptRef>,
    answer: &Answer,
    outcome: &mut AnswerOutcome,
) -> Result<(), Refusal> {
    let (_, mut prompt) = read(io, target)?;
    if &prompt.fingerprint != fingerprint {
        return Err(Refusal::Changed);
    }
    if prompt.clipped {
        if let Some(source) = transcript {
            let hook = io.read_hook(source);
            prompt = enrich(prompt, hook.as_ref(), None);
            if !matches!(prompt.source, TextSource::Hook(_)) {
                let transcript = io.read_transcript(source).ok();
                prompt = enrich(prompt, None, transcript.as_ref());
            }
        }
        if !matches!(
            prompt.source,
            TextSource::Hook(_) | TextSource::Transcript(_)
        ) {
            return Err(Refusal::TextUnavailable);
        }
    }
    if !prompt.supported() {
        return Err(Refusal::Unsupported);
    }
    let steps = steps(&prompt, answer)?;
    outcome.total = steps.len();
    let mut previous: Option<(State, Vec<Fingerprint>)> = None;
    let mut expected = vec![fingerprint.clone()];
    for (index, step) in steps.iter().enumerate() {
        let mut matched = None;
        let mut ready = false;
        for attempt in 0..=25 {
            let (screen, current) = read(io, target)?;
            if !expected.contains(&current.fingerprint) {
                if previous.as_ref().is_some_and(|(old, fp)| {
                    fp.contains(&current.fingerprint) && old.matches(&screen, &current)
                }) {
                    if attempt < 25 {
                        io.pause();
                    }
                    continue;
                }
                return Err(Refusal::Changed);
            }
            if step.before.matches(&screen, &current) {
                ready = true;
                matched = Some((screen, current));
                break;
            }
            if previous
                .as_ref()
                .is_none_or(|(old, _)| !old.matches(&screen, &current))
            {
                return Err(Refusal::StateChanged);
            }
            if attempt < 25 {
                io.pause();
            }
        }
        if !ready {
            return Err(Refusal::EffectNotObserved);
        }
        let next = if let Some(next) = steps.get(index + 1) {
            let (screen, current) = matched.as_ref().unwrap();
            expected_after(screen, current, &next.before)?
        } else {
            expected.clone()
        };
        let receipt = io
            .send(&target.handle, &step.input)
            .map_err(|_| Refusal::DeliveryUnknown)?;
        if receipt.accepted == Some(false) {
            return Err(Refusal::SendRejected);
        }
        if receipt.accepted != Some(true) && receipt.bytes_written.unwrap_or(0) == 0 {
            return Err(Refusal::DeliveryUnknown);
        }
        outcome.sent += 1;
        previous = Some((step.before.clone(), expected));
        expected = next;
    }
    Ok(())
}
