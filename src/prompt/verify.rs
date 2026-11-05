use super::*;
use serde_json::Value;

type Check<T> = Result<T, &'static str>;

struct Rows<'a> {
    rows: Vec<(usize, &'a str)>,
    start: usize,
}
impl<'a> Rows<'a> {
    fn new(lines: &'a [String]) -> Self {
        Self {
            start: lines.len(),
            rows: lines
                .iter()
                .enumerate()
                .filter(|(_, r)| !r.trim().is_empty())
                .map(|(i, r)| (i, r.as_str()))
                .collect(),
        }
    }
    fn pop(&mut self) -> Check<(usize, &'a str)> {
        let row = self.rows.pop().ok_or("Missing expected row")?;
        self.start = row.0;
        Ok(row)
    }
    fn exact(&mut self, expected: &str) -> Check<()> {
        (self.pop()?.1.trim() == expected)
            .then_some(())
            .ok_or("Unexpected row")
    }
    fn rule(&mut self, glyph: char) -> Check<()> {
        let row = self.pop()?.1.trim();
        (row.chars().count() >= 3 && row.chars().all(|c| c == glyph))
            .then_some(())
            .ok_or("Missing rule")
    }
}
fn ungutter(row: &str) -> &str {
    row.trim().strip_prefix("│ ").unwrap_or(row.trim())
}
fn rendered(text: &str) -> String {
    use pulldown_cmark::{Event, Parser};
    let mut result = String::new();
    for event in Parser::new(text) {
        match event {
            Event::Text(t) | Event::Code(t) => result.push_str(&t),
            Event::SoftBreak | Event::HardBreak | Event::End(_) => result.push(' '),
            _ => {}
        }
    }
    result
}

// Prose may be rendered or clipped; executable subjects use the line matcher below.
fn body(rows: &mut Rows<'_>, expected: &str) -> Check<bool> {
    let compact = |text: &str| {
        text.chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
    };
    let expected = compact(expected);
    let mut visible = String::new();
    let mut ellipsis = false;
    while let Some((_, row)) = rows.rows.last() {
        let mut part = ungutter(row);
        if visible.is_empty()
            && let Some(prefix) = part.strip_suffix('…')
        {
            part = prefix;
            ellipsis = true;
        }
        visible = format!("{}{visible}", compact(part));
        if visible.is_empty()
            || !(if ellipsis {
                expected.contains(&visible)
            } else {
                expected.ends_with(&visible)
            })
        {
            return Err("Unexpected row in source text");
        }
        rows.pop()?;
        if expected.starts_with(&visible) && (ellipsis || visible == expected) {
            return Ok(!ellipsis);
        }
    }
    (!visible.is_empty())
        .then_some(false)
        .ok_or("Visible text does not match source")
}

fn executable(parts: &[&str], expected: &str, wrap_width: usize) -> Check<()> {
    let mut parts = parts.iter();
    for mut line in expected.split_terminator('\n') {
        loop {
            let part = *parts.next().ok_or("Incomplete executable subject")?;
            if part == line || part == line.trim_end_matches([' ', '\t']) {
                break;
            }
            let rest = line.strip_prefix(part).ok_or("Executable line mismatch")?;
            let width = part.len();
            let next = rest.strip_prefix(' ').unwrap_or(rest);
            // Captures wrap words before the edge, or split a word exactly at the edge.
            if wrap_width == 0
                || !line.is_ascii()
                || part.is_empty()
                || width > wrap_width
                || (width < wrap_width
                    && !(rest.starts_with(' ')
                        && width + 1 + next.split(' ').next().unwrap_or("").len() > wrap_width))
            {
                return Err("Unexpected executable line break");
            }
            line = next;
        }
    }
    if parts.next().is_some() {
        return Err("Extra executable row");
    }
    Ok(())
}

fn normalize_header(row: &str, labels: &[String]) -> Check<String> {
    let mut result = row.to_owned();
    let mut at =
        row.len() - row.trim_start().len() + if labels.len() > 1 { "←  ".len() } else { 0 };
    for label in labels {
        let end = at + "☐".len();
        if !matches!(result.get(at..end), Some("☐" | "☒")) {
            return Err("Header checkbox mismatch");
        }
        result.replace_range(at..end, "☐");
        at = end + 1 + label.len() + 2;
    }
    Ok(result)
}

fn option(id: u32, label: &str, description: &str, role: OptionRole) -> PromptOption {
    PromptOption {
        id,
        label: label.into(),
        description: description.into(),
        preview: None,
        key: u8::try_from(id).ok().filter(|n| *n <= 9),
        selected: false,
        cursor: false,
        role,
    }
}

fn finish(
    mut p: PendingPrompt,
    lines: &[String],
    expected: Option<&ExpectedPrompt>,
    start: usize,
) -> PendingPrompt {
    p.source = TextSource::Structured;
    p.answerability = Answerability::Supported;
    p.expected = expected.cloned();
    if expected.is_none() {
        p.rows = lines.to_vec();
    }
    if let Some(subject) = p.permission.as_mut() {
        if subject.rows.is_empty() {
            subject.rows = [&subject.file, &subject.command, &subject.diff]
                .into_iter()
                .filter_map(|s| s.clone())
                .collect();
        }
        p.question = Some(format!(
            "Allow {}?",
            subject.tool.as_deref().unwrap_or("this tool")
        ));
    }
    if p.kind == Kind::Plan {
        p.question = Some("Approve this plan?".into());
    }
    p.fingerprint_rows = lines[start..].to_vec();
    for (o, &at) in p.options.iter().zip(&p.option_rows) {
        let row = &mut p.fingerprint_rows[at - start];
        if o.cursor
            && let Some(at) = row.find(['❯', '›'])
        {
            row.replace_range(at..at + row[at..].chars().next().unwrap().len_utf8(), " ");
        }
        if p.kind == Kind::MultiSelect
            && let Some(at) = row.find(&format!("{}. [", o.id))
        {
            let at = at + format!("{}. [", o.id).len();
            if let Some(end) = row[at..].find(']') {
                row.replace_range(at..at + end, " ");
            }
        }
    }
    p.can_cancel = p
        .fingerprint_rows
        .last()
        .is_some_and(|r| r.to_ascii_lowercase().contains("esc to cancel"));
    p.refresh_fingerprint();
    p
}

// The column and checkbox position come from the chosen native layout, never a label.
fn take_option(
    rows: &mut Rows<'_>,
    p: &mut PendingPrompt,
    mut option: PromptOption,
    column: usize,
    multi: bool,
    preview: bool,
) -> Check<()> {
    let glyph = if p.agent == Some(AgentIdentity::Claude) {
        '❯'
    } else {
        '›'
    };
    let plain = format!("{}{}. ", " ".repeat(column), option.id);
    let cursor = format!(
        "{}{} {}. ",
        " ".repeat(column.saturating_sub(2)),
        glyph,
        option.id
    );
    let expected = format!("{}\n{}", option.label, option.description);
    let mut remaining = expected.as_str();
    loop {
        let (index, original) = rows.pop()?;
        let row = if preview {
            original
                .get(
                    ..original
                        .char_indices()
                        .nth(34)
                        .map_or(original.len(), |(i, _)| i),
                )
                .ok_or("Preview column")?
        } else {
            original
        };
        let prefix = if row.starts_with(&cursor) {
            option.cursor = true;
            &cursor
        } else {
            &plain
        };
        if let Some(mut label) = row.strip_prefix(prefix) {
            if multi {
                let mut found = false;
                for (mark, selected) in [
                    ("[ ] ", false),
                    ("[✔] ", true),
                    ("[x] ", true),
                    ("[✓] ", true),
                ] {
                    if let Some(rest) = label.strip_prefix(mark) {
                        label = rest;
                        option.selected = selected;
                        found = true;
                        break;
                    }
                }
                if !found {
                    return Err("Missing checkbox at native position");
                }
            }
            if p.kind == Kind::Plan && option.role == OptionRole::FreeText && option.cursor {
                p.input_mode = InputMode::Text;
            }
            if option.role == OptionRole::FreeText && p.input_mode == InputMode::Text {
                if !option.cursor {
                    return Err("Text editor cursor moved");
                }
                p.text = Some(if label.trim() == option.label {
                    String::new()
                } else {
                    label.trim_end().into()
                });
            } else if label.trim() != remaining.trim()
                && !(p.agent == Some(AgentIdentity::Codex)
                    && remaining
                        .trim_end()
                        .split_once('\n')
                        .is_some_and(|(name, description)| {
                            label.strip_prefix(name).is_some_and(|rest| {
                                rest.starts_with("  ") && rest.trim_start() == description
                            })
                        }))
            {
                return Err("Option text differs from source");
            }
            p.option_rows.push(index);
            p.options.push(option);
            return Ok(());
        }
        if !row.starts_with(&" ".repeat(column + 3)) {
            return Err("Unexpected row between options");
        }
        remaining = remaining
            .trim_end()
            .strip_suffix(row.trim())
            .ok_or("Unexpected option continuation")?;
    }
}

fn take_options(
    rows: &mut Rows<'_>,
    p: &mut PendingPrompt,
    options: Vec<PromptOption>,
    column: usize,
    multi: bool,
    preview: bool,
) -> Check<()> {
    for o in options.into_iter().rev() {
        take_option(rows, p, o, column, multi, preview)?;
    }
    p.options.reverse();
    p.option_rows.reverse();
    if p.options.iter().filter(|o| o.cursor).count() != 1 {
        return Err("Expected one native cursor");
    }
    Ok(())
}

pub fn verify(
    lines: &[String],
    agent: Option<&AgentIdentity>,
    expected: &ExpectedPrompt,
) -> Check<PendingPrompt> {
    let lines = screen_window(lines);
    match (agent, expected.tool_name.as_str()) {
        (Some(AgentIdentity::Claude), "AskUserQuestion")
        | (Some(AgentIdentity::Codex), "request_user_input" | "request_user_input_async") => {
            let questions = expected.tool_input["questions"]
                .as_array()
                .ok_or("Missing questions")?;
            let mut matches = vec![];
            for (index, question) in questions.iter().enumerate() {
                if let Ok(p) = question_prompt(lines, agent, expected, question, index, questions) {
                    matches.push(p);
                }
            }
            if matches.len() == 1 {
                return Ok(matches.remove(0));
            }
            if matches.is_empty() && expected.tool_name == "request_user_input_async" {
                return queued(lines, agent, expected, questions);
            }
            Err(if matches.is_empty() {
                "No question matches"
            } else {
                "Multiple questions match"
            })
        }
        (Some(AgentIdentity::Claude), "ExitPlanMode") => plan(lines, agent, expected),
        (Some(AgentIdentity::Claude), "Bash" | "Write" | "Edit" | "WebFetch") => {
            permission(lines, agent, expected)
        }
        (Some(AgentIdentity::Codex), "exec" | "exec_command") => command(lines, agent, expected),
        _ => Err("Uncaptured tool layout"),
    }
}

fn question_prompt(
    lines: &[String],
    agent: Option<&AgentIdentity>,
    expected: &ExpectedPrompt,
    q: &Value,
    index: usize,
    questions: &[Value],
) -> Check<PendingPrompt> {
    let claude = agent == Some(&AgentIdentity::Claude);
    let asynchronous = expected.tool_name == "request_user_input_async";
    let text = q["question"]
        .as_str()
        .or_else(|| q["title"].as_str())
        .ok_or("Missing question text")?;
    let values = q["options"].as_array().ok_or("Missing options")?;
    let multi = claude && q["multiSelect"].as_bool() == Some(true);
    let preview = claude && values.iter().any(|v| v["preview"].is_string());
    let mut p = screen::empty(agent);
    p.kind = if multi {
        Kind::MultiSelect
    } else {
        Kind::Question
    };
    p.question = Some(text.into());
    p.progress = Progress {
        current: Some(index + 1),
        total: Some(questions.len()),
        tabs: questions
            .iter()
            .filter_map(|q| q["header"].as_str().map(str::to_owned))
            .collect(),
        review: false,
    };
    p.choose_with_cursor = preview;
    let mut rows = Rows::new(lines);
    let footer = rows.pop()?.1.trim();
    let native_footer = if claude {
        if preview {
            "Enter to select · ↑/↓ to navigate · n to add notes · Esc to cancel"
        } else if questions.len() > 1 {
            "Enter to select · Tab/Arrow keys to navigate · Esc to cancel"
        } else {
            "Enter to select · ↑/↓ to navigate · Esc to cancel"
        }
    } else if asynchronous {
        "enter submit   ⌃] skip   ⇧→ main prompt"
    } else if questions.len() > 1 {
        "tab to add notes | enter to submit answer | ←/→ to navigate questions | esc to interrupt"
    } else {
        "tab to add notes | enter to submit answer | esc to interrupt"
    };
    if footer == native_footer {
    } else if claude
        && footer == native_footer.replace(" · Esc", " · ctrl+g to edit in VS Code · Esc")
    {
        p.input_mode = if preview {
            InputMode::Notes
        } else {
            InputMode::Text
        };
    } else if !claude
        && !asynchronous
        && footer == "tab or esc to clear notes | enter to submit answer"
    {
        p.input_mode = InputMode::Notes;
        rows.exact("›")?;
    } else {
        return Err("Footer does not match layout");
    }

    if claude {
        let chat_id = values.len() as u32 + if preview { 1 } else { 2 };
        if preview {
            let (at, chat) = rows.pop()?;
            if !matches!(chat, "  Chat about this" | "❯ Chat about this") {
                return Err("Missing preview chat row");
            }
            let mut o = option(chat_id, "Chat about this", "", OptionRole::Chat);
            o.cursor = chat.starts_with('❯');
            o.key = None;
            p.options.push(o);
            p.option_rows.push(at);
        } else {
            take_option(
                &mut rows,
                &mut p,
                option(chat_id, "Chat about this", "", OptionRole::Chat),
                2,
                false,
                false,
            )?;
        }
        rows.rule('─')?;
    }
    let mut options = vec![];
    for (i, value) in values.iter().enumerate() {
        let label = value
            .as_str()
            .or_else(|| value["label"].as_str())
            .ok_or("Missing label")?;
        let mut o = option(
            i as u32 + 1,
            label,
            if preview {
                ""
            } else {
                value["description"].as_str().unwrap_or("")
            },
            OptionRole::Answer,
        );
        o.preview = value["preview"].as_str().map(str::to_owned);
        if preview {
            o.key = None;
        }
        options.push(o);
    }
    if preview {
        preview_panel(&mut rows, &options, p.input_mode)?;
    } else {
        if multi {
            rows.exact("Next")?;
        }
        options.push(option(
            values.len() as u32 + 1,
            if claude {
                if multi {
                    "Type something"
                } else {
                    "Type something."
                }
            } else if asynchronous {
                "Other"
            } else {
                "None of the above"
            },
            if !claude && !asynchronous {
                "Optionally, add details in notes (tab)"
            } else {
                ""
            },
            OptionRole::FreeText,
        ));
    }
    take_options(
        &mut rows,
        &mut p,
        options,
        if claude { 2 } else { 4 },
        multi,
        preview,
    )?;
    body(&mut rows, text)?;
    let mut verified_header = None;
    if !rows.rows.is_empty() {
        if claude {
            let header = if questions.len() == 1 {
                format!(
                    "☐ {}",
                    q["header"].as_str().ok_or("Missing question header")?
                )
            } else {
                format!(
                    "←  {}  ✔ Submit  →",
                    questions
                        .iter()
                        .map(|q| format!("☐ {}", q["header"].as_str().unwrap_or("")))
                        .collect::<Vec<_>>()
                        .join("  ")
                )
            };
            let (at, row) = rows.pop()?;
            let normalized = normalize_header(row, &p.progress.tabs)?;
            if normalized.trim() != header {
                return Err("Question header mismatch");
            }
            verified_header = Some((at, normalized));
            rows.rule('─')?;
        } else if asynchronous {
            rows.exact("• Queued follow-up inputs")?;
        } else {
            let header = rows.pop()?.1.trim();
            let prefix = format!("Question {}/{} (", index + 1, questions.len());
            let count = header
                .strip_prefix(&prefix)
                .and_then(|s| s.strip_suffix(" unanswered)"))
                .and_then(|s| s.parse::<usize>().ok())
                .ok_or("Question position mismatch")?;
            if count == 0 || count > questions.len() {
                return Err("Question count mismatch");
            }
        }
    }
    // Descriptions hidden by the preview still come from the source for the card.
    for (o, v) in p.options.iter_mut().zip(values) {
        o.description = v["description"].as_str().unwrap_or("").into();
    }
    let mut p = finish(p, lines, Some(expected), rows.start);
    if let Some((at, header)) = verified_header {
        p.fingerprint_rows[at - rows.start] = header;
        p.refresh_fingerprint();
    }
    Ok(p)
}

fn preview_panel(rows: &mut Rows<'_>, options: &[PromptOption], mode: InputMode) -> Check<()> {
    let note = rows.pop()?.1;
    let wanted = if mode == InputMode::Notes {
        "Notes: Add notes on this design…"
    } else {
        "Notes: press n to add notes"
    };
    if note != format!("{}{wanted}", " ".repeat(34)) {
        return Err("Uncaptured preview notes layout");
    }
    let (_, bottom) = rows.pop()?;
    let bottom = bottom
        .strip_prefix(&" ".repeat(34))
        .ok_or("Preview gutter")?;
    if !bottom
        .strip_prefix('└')
        .and_then(|r| r.strip_suffix('┘'))
        .is_some_and(|r| !r.is_empty() && r.chars().all(|c| c == '─'))
    {
        return Err("Preview border");
    }
    let count = options.len();
    if count != 2 {
        return Err("Uncaptured preview height");
    }
    let tail = rows
        .rows
        .get(rows.rows.len().saturating_sub(count)..)
        .ok_or("Preview options")?;
    for (i, (_, row)) in tail.iter().enumerate() {
        let boundary = row
            .char_indices()
            .nth(34)
            .map(|(at, _)| at)
            .ok_or("Preview column")?;
        let right = row.get(boundary..).ok_or("Preview column")?;
        let valid = if i == 0 {
            right
                .strip_prefix('┌')
                .and_then(|r| r.strip_suffix('┐'))
                .is_some_and(|r| !r.is_empty() && r.chars().all(|c| c == '─'))
        } else {
            right.trim()
                == "│ (preview cannot be shown in full — compare the option labels and descriptions instead) │"
        };
        if !valid {
            return Err("Uncaptured preview content");
        }
    }
    Ok(())
}

fn plan(
    lines: &[String],
    agent: Option<&AgentIdentity>,
    expected: &ExpectedPrompt,
) -> Check<PendingPrompt> {
    let input = &expected.tool_input;
    let plan = input["plan"].as_str().ok_or("Missing plan")?;
    let path = input["planFilePath"].as_str().ok_or("Missing plan path")?;
    let mut p = screen::empty(agent);
    p.kind = Kind::Plan;
    p.plan = Some(plan.into());
    p.plan_path = Some(path.into());
    let mut rows = Rows::new(lines);
    let footer = rows.pop()?.1.trim();
    let visible_path = footer
        .strip_prefix("ctrl+g to edit in VS Code · ")
        .ok_or("Plan footer")?;
    let relative = visible_path.strip_prefix("~/").unwrap_or(visible_path);
    if path != visible_path
        && (relative.starts_with('/') || !path.ends_with(&format!("/{relative}")))
    {
        return Err("Plan path mismatch");
    }

    rows.exact("shift+tab to approve with this feedback")?;
    take_options(
        &mut rows,
        &mut p,
        vec![
            option(1, "Yes, and use auto mode", "", OptionRole::Answer),
            option(2, "Yes, manually approve edits", "", OptionRole::Answer),
            option(3, "Tell Claude what to change", "", OptionRole::FreeText),
        ],
        3,
        false,
        false,
    )?;
    rows.exact("Claude has written up a plan and is ready to execute. Would you like to proceed?")?;
    rows.rule('─')?;
    rows.rule('╌')?;
    let rendered_rows: Vec<String> = rows
        .rows
        .iter()
        .map(|(_, r)| rendered(ungutter(r)))
        .collect();
    let mut rendered_body = Rows::new(&rendered_rows);
    body(&mut rendered_body, &rendered(plan))?;
    while rows.rows.len() > rendered_body.rows.len() {
        rows.pop()?;
    }
    if !rows.rows.is_empty() {
        rows.rule('╌')?;
        rows.exact("Here is Claude's plan:")?;
        rows.exact("Ready to code?")?;
        rows.rule('─')?;
    }
    Ok(finish(p, lines, Some(expected), rows.start))
}

fn permission(
    lines: &[String],
    agent: Option<&AgentIdentity>,
    expected: &ExpectedPrompt,
) -> Check<PendingPrompt> {
    let input = &expected.tool_input;
    let tool = expected.tool_name.as_str();
    let file = input["file_path"].as_str();
    let basename = file.and_then(|p| p.rsplit('/').next()).unwrap_or("");
    let mut p = screen::empty(agent);
    p.kind = Kind::Permission;
    p.permission = Some(PermissionSubject {
        command: input["command"].as_str().map(str::to_owned),
        file: file.map(str::to_owned),
        diff: if tool == "Edit" {
            Some(format!(
                "{}\n→\n{}",
                input["old_string"].as_str().ok_or("Missing old text")?,
                input["new_string"].as_str().ok_or("Missing new text")?
            ))
        } else {
            input["content"].as_str().map(str::to_owned)
        },
        tool: Some(tool.into()),
        arguments: Some(input.to_string()),
        ..Default::default()
    });
    let mut rows = Rows::new(lines);
    if tool != "WebFetch"
        && !matches!(
            rows.pop()?.1.trim(),
            "Esc to cancel · Tab to amend"
                | "Esc to cancel · Tab to amend · ctrl+x ctrl+k twice to stop background agents"
        )
    {
        return Err("Permission footer mismatch");
    }

    // Native rule labels vary with the requested grant; preserve their complete wording.
    let mut templates = vec![
        vec!["Yes", "No"],
        vec![
            "Yes",
            "Yes, and switch to accept edits (auto-approve file edits and common file commands) for this session (shift+tab)",
            "No",
        ],
    ];
    for count in 2..=4 {
        let label = |offset: usize, id: usize| {
            rows.rows
                .get(rows.rows.len().checked_sub(offset)?)
                .and_then(|(_, row)| {
                    row.strip_prefix(&format!("   {id}. "))
                        .or_else(|| row.strip_prefix(&format!(" ❯ {id}. ")))
                })
        };
        let Some(no) = label(1, count).filter(|s| {
            matches!(
                *s,
                "No" | "No, and tell Claude what to do differently"
                    | "No, and tell Claude what to do differently (esc)"
            )
        }) else {
            continue;
        };
        let mut template = vec!["Yes"];
        for id in 2..count {
            let Some(middle) = label(count - id + 1, id).filter(|s| {
                (id == 2
                    && (s.starts_with("Yes, and don’t ask again for: ")
                        || (tool == "WebFetch" && s.starts_with("Yes, and don't ask again for "))))
                    || *s
                        == "Yes, and switch to auto mode · auto mode handles these prompts for you"
            }) else {
                break;
            };
            template.push(middle);
        }
        template.push(no);
        if template.len() == count {
            templates.push(template);
        }
    }
    let mut matched = None;
    for template in templates {
        let mut attempt = Rows {
            rows: rows.rows.clone(),
            start: rows.start,
        };
        let mut candidate = p.clone();
        if take_options(
            &mut attempt,
            &mut candidate,
            template
                .iter()
                .enumerate()
                .map(|(i, l)| option(i as u32 + 1, l, "", OptionRole::Answer))
                .collect(),
            3,
            false,
            false,
        )
        .is_ok()
        {
            matched = Some((attempt, candidate));
            break;
        }
    }
    let (mut rows, mut p) = matched.ok_or("Permission options mismatch")?;
    if tool == "WebFetch" {
        let url = url::Url::parse(input["url"].as_str().ok_or("Missing URL")?)
            .map_err(|_| "Invalid URL")?;
        let host = url.host_str().ok_or("Missing URL host")?;
        let request = format!(
            "prompt: {}",
            input["prompt"].as_str().ok_or("Missing fetch prompt")?
        );
        let address = format!("url: {url}");
        rows.exact("Do you want to allow Claude to fetch this content?")?;
        rows.rule('╌')?;
        rows.exact(&request)?;
        rows.exact(&address)?;
        rows.rule('╌')?;
        rows.exact(&format!("Claude wants to fetch content from {host}"))?;
        rows.exact("Fetch")?;
        rows.rule('─')?;
        p.permission.as_mut().unwrap().rows = vec![address, request];
    } else if tool == "Bash" {
        rows.exact("Do you want to proceed?")?;
        if rows
            .rows
            .last()
            .is_some_and(|(_, r)| r.trim() == "This command requires approval")
        {
            rows.exact("This command requires approval")?;
        }
        if rows
            .rows
            .last()
            .is_some_and(|(_, r)| r.trim() == "/permissions to update rules")
        {
            rows.exact("/permissions to update rules")?;
            rows.exact("Permission rule Bash requires confirmation for this command.")?;
        }
        if rows
            .rows
            .last()
            .is_some_and(|(_, r)| r.trim() == "/permissions to let auto mode decide")
        {
            rows.exact("/permissions to let auto mode decide")?;
            rows.exact("Ask rule Bash overrides auto mode for this command.")?;
        }
        let width = rows
            .rows
            .last()
            .ok_or("Missing command rule")?
            .1
            .chars()
            .count()
            .saturating_sub(4);
        rows.rule('╌')?;
        let start = rows
            .rows
            .iter()
            .rposition(|(_, row)| row.chars().all(|c| c == '╌'))
            .ok_or("Missing command upper boundary")?
            + 1;
        let gutter = if rows
            .rows
            .get(start)
            .is_some_and(|(_, r)| r.starts_with(" │"))
        {
            " │ "
        } else {
            " "
        };
        let parts = rows.rows[start..]
            .iter()
            .map(|(_, row)| {
                row.strip_prefix(gutter)
                    .or_else(|| (*row == gutter.trim_end()).then_some(""))
                    .ok_or("Command gutter mismatch")
            })
            .collect::<Check<Vec<_>>>()?;
        executable(
            &parts,
            input["command"].as_str().ok_or("Missing command")?,
            width,
        )?;
        while rows.rows.len() > start {
            rows.pop()?;
        }
        rows.rule('╌')?;
        body(
            &mut rows,
            input["description"]
                .as_str()
                .ok_or("Missing command description")?,
        )?;
        if rows.rows.last().is_some_and(|(_, r)| r.trim() == "Tip: auto mode handles these prompts for you — choose \"switch to auto mode\" below") {
                rows.pop()?;
            }
        if !matches!(
            rows.pop()?.1.trim(),
            "Bash command" | "Bash command · from the general-purpose agent"
        ) {
            return Err("Bash heading mismatch");
        }
        rows.rule('─')?;
    } else {
        let question = rows.pop()?.1.trim();
        let allowed = if tool == "Edit" {
            vec![format!("Do you want to make this edit to {basename}?")]
        } else {
            vec![
                format!("Do you want to create {basename}?"),
                format!("Do you want to overwrite {basename}?"),
            ]
        };
        if !allowed.iter().any(|s| s == question) {
            return Err("File approval mismatch");
        }
        rows.rule('╌')?;
        let content = if tool == "Write" {
            input["content"].as_str()
        } else {
            input["new_string"].as_str()
        }
        .ok_or("Missing new content")?;
        let mut added = Vec::new();
        while let Some((_, row)) = rows.rows.last() {
            let row = row.trim_start();
            let n = row.bytes().take_while(|b| b.is_ascii_digit()).count();
            let Some(rest) = row.get(n..).and_then(|s| s.strip_prefix(' ')) else {
                break;
            };
            let rest = if question.contains("create") {
                rest
            } else {
                let Some(r) = rest.strip_prefix('+') else {
                    break;
                };
                r
            };
            added.push(rest);
            rows.pop()?;
        }
        added.reverse();
        executable(&added, content, 0)?;
        let mut removed = Vec::new();
        while let Some((_, row)) = rows.rows.last() {
            let row = row.trim_start();
            let n = row.bytes().take_while(|b| b.is_ascii_digit()).count();
            let Some(rest) = row.get(n..).and_then(|s| s.strip_prefix(" -")) else {
                break;
            };
            removed.push(rest);
            rows.pop()?;
        }
        if tool == "Edit" {
            removed.reverse();
            executable(
                &removed,
                input["old_string"].as_str().ok_or("Missing old content")?,
                0,
            )?;
        }
        rows.rule('╌')?;
        let visible_path = rows.pop()?.1.trim();
        if !file_path_matches(
            visible_path,
            file.ok_or("Missing file path")?,
            expected.cwd.as_deref(),
        ) {
            return Err("File path mismatch");
        }
        rows.exact(if tool == "Edit" {
            "Edit file"
        } else if question.contains("overwrite") {
            "Overwrite file"
        } else {
            "Create file"
        })?;
        rows.rule('─')?;
    }
    Ok(finish(p, lines, Some(expected), rows.start))
}

fn file_path_matches(visible: &str, path: &str, cwd: Option<&str>) -> bool {
    fn absolute(path: &str, cwd: &str) -> std::path::PathBuf {
        use std::path::{Component, Path};
        let path = Path::new(cwd).join(path);
        let mut result = std::path::PathBuf::new();
        for component in path.components() {
            match component {
                Component::ParentDir => {
                    result.pop();
                }
                Component::CurDir => {}
                other => result.push(other.as_os_str()),
            }
        }
        if let Ok(relative) = result.strip_prefix("/private/tmp") {
            return Path::new("/tmp").join(relative);
        }
        result
    }
    if visible == path {
        return true;
    }
    if let Some(cwd) = cwd {
        return absolute(visible, cwd) == absolute(path, cwd);
    }
    visible.starts_with('/')
        && path.starts_with('/')
        && absolute(visible, "/") == absolute(path, "/")
}

fn command(
    lines: &[String],
    agent: Option<&AgentIdentity>,
    expected: &ExpectedPrompt,
) -> Check<PendingPrompt> {
    let input = sources::command_input(expected).ok_or("Nonliteral exec call")?;
    if input["sandbox_permissions"] != "require_escalated" {
        return Err("Not an approval request");
    }
    let cmd = input["cmd"].as_str().ok_or("Missing command")?;
    let prefix = input["prefix_rule"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_else(|| cmd.into());
    let mut p = screen::empty(agent);
    p.kind = Kind::Permission;
    p.permission = Some(PermissionSubject {
        command: Some(cmd.into()),
        tool: Some("exec_command".into()),
        arguments: Some(input.to_string()),
        ..Default::default()
    });
    let mut rows = Rows::new(lines);
    rows.exact("Press enter to confirm or esc to cancel")?;
    take_options(
        &mut rows,
        &mut p,
        vec![
            option(1, "Yes, proceed (y)", "", OptionRole::Answer),
            option(
                2,
                &format!("Yes, and don't ask again for commands that start with `{prefix}` (p)"),
                "",
                OptionRole::Answer,
            ),
            option(
                3,
                "No, and tell Codex what to do differently (esc)",
                "",
                OptionRole::Answer,
            ),
        ],
        2,
        false,
        false,
    )?;
    let start = rows
        .rows
        .iter()
        .rposition(|(_, row)| row.starts_with("  $ "))
        .ok_or("Missing command start")?;
    let parts = rows.rows[start..]
        .iter()
        .map(|(_, row)| row.strip_prefix("  ").ok_or("Command gutter mismatch"))
        .collect::<Check<Vec<_>>>()?;
    executable(&parts, &format!("$ {cmd}"), 0)?;
    while rows.rows.len() > start {
        rows.pop()?;
    }
    body(
        &mut rows,
        &format!(
            "Reason: {}",
            input["justification"].as_str().ok_or("Missing reason")?
        ),
    )?;
    rows.exact("Environment: local")?;
    rows.exact("Would you like to run the following command?")?;
    Ok(finish(p, lines, Some(expected), rows.start))
}

pub(super) fn static_prompt(
    lines: &[String],
    agent: Option<&AgentIdentity>,
) -> Option<PendingPrompt> {
    if agent != Some(&AgentIdentity::Claude) {
        return None;
    }
    let lines = screen_window(lines);
    for (kind, column, yes) in [
        (Kind::Trust, 3, "Yes, I trust this folder"),
        (Kind::Bypass, 4, "Yes, I accept"),
    ] {
        let mut rows = Rows::new(lines);
        if rows.exact("Enter to confirm · Esc to cancel").is_err() {
            continue;
        }
        let mut p = screen::empty(agent);
        p.kind = kind;
        p.choose_with_cursor = true;
        let mut valid = true;
        for (id, label) in [(2, yes), (1, "No, exit")] {
            let Ok((at, row)) = rows.pop() else {
                valid = false;
                break;
            };
            let plain = format!("{}{label}", " ".repeat(column));
            let cursor = format!("{}❯ {label}", " ".repeat(column - 2));
            if row != plain && row != cursor {
                valid = false;
                break;
            }
            let mut o = option(id, label, "", OptionRole::Answer);
            o.key = None;
            o.cursor = row == cursor;
            p.options.push(o);
            p.option_rows.push(at);
        }
        if valid && p.options.iter().filter(|o| o.cursor).count() == 1 {
            p.options.reverse();
            p.option_rows.reverse();
            p.question = Some(
                if kind == Kind::Trust {
                    "Trust this folder?"
                } else {
                    "Accept bypass permissions?"
                }
                .into(),
            );
            while rows
                .rows
                .last()
                .is_some_and(|(_, r)| !r.trim().chars().all(|c| c == '─'))
            {
                rows.pop().ok()?;
            }
            rows.rule('─').ok()?;
            return Some(finish(p, lines, None, rows.start));
        }
    }
    let mut rows = Rows::new(lines);
    let mut p = screen::empty(agent);
    p.kind = Kind::Review;
    if take_options(
        &mut rows,
        &mut p,
        vec![
            option(1, "Submit answers", "", OptionRole::Answer),
            option(2, "Cancel", "", OptionRole::Answer),
        ],
        2,
        false,
        false,
    )
    .is_ok()
        && rows.exact("Ready to submit your answers?").is_ok()
    {
        p.question = Some("Ready to submit your answers?".into());
        p.progress.review = true;
        while rows
            .rows
            .last()
            .is_some_and(|(_, r)| !r.trim().chars().all(|c| c == '─'))
        {
            rows.pop().ok()?;
        }
        rows.rule('─').ok()?;
        return Some(finish(p, lines, None, rows.start));
    }
    None
}

fn queued(
    lines: &[String],
    agent: Option<&AgentIdentity>,
    expected: &ExpectedPrompt,
    questions: &[Value],
) -> Check<PendingPrompt> {
    let mut rows = Rows::new(lines);
    let footer = rows.pop()?.1;
    if !matches!(
        prose(footer).as_str(),
        "? for shortcuts" | "? for shortcuts ⚠ 1 warning · f2 to view"
    ) {
        return Err("Queue footer mismatch");
    }
    // The native status slot carries model, directory and turn title, never answer text.
    let status = rows.pop()?.1;
    if !status.starts_with("  GPT-") || status.split(" · ").count() != 3 {
        return Err("Uncaptured queue status layout");
    }
    rows.exact("› Ask Codex to do anything")?;
    rows.exact("⇧← to answer")?;
    let (count_at, count_raw) = rows.pop()?;
    let count_row = count_raw.trim();
    let count = format!(
        "? {} {}",
        questions.len(),
        if questions.len() == 1 {
            "question"
        } else {
            "questions"
        }
    );
    if count_row != count {
        let age = count_row
            .strip_prefix(&format!("{count} · "))
            .and_then(|s| s.strip_suffix('s'))
            .ok_or("Queue count mismatch")?;
        if age.is_empty() || !age.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Queue age mismatch");
        }
    }
    rows.exact("• Queued follow-up inputs")?;
    let mut p = screen::empty(agent);
    p.kind = Kind::Queued;
    p.question = Some(
        questions
            .iter()
            .map(|q| q["title"].as_str().ok_or("Missing async title"))
            .collect::<Check<Vec<_>>>()?
            .join("\n\n"),
    );
    let mut p = finish(p, lines, Some(expected), rows.start);
    if let Some((head, _)) = count_raw.split_once(" · ") {
        p.fingerprint_rows[count_at - rows.start] =
            format!("{head}{}", &count_raw[count_raw.trim_end().len()..]);
    }
    p.refresh_fingerprint();
    Ok(p)
}
