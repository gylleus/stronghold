use super::*;
use crate::detect::PromptKind;

/// Both the poller and guarded reads use the same 120 nonblank row window.
/// Blank rows inside it remain payload, including blank command lines.
pub fn screen_window(lines: &[String]) -> &[String] {
    let end = lines
        .iter()
        .rposition(|r| !is_blank(r))
        .map_or(0, |i| i + 1);
    let start = lines[..end]
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, r)| !is_blank(r))
        .nth(119)
        .map_or(0, |(i, _)| i);
    &lines[start..end]
}

pub(crate) fn detect_legacy(lines: &[String], agent: Option<&AgentIdentity>) -> Option<PromptKind> {
    let rows: Vec<_> = lines.iter().map(|r| r.trim_end()).collect();
    let end = rows.iter().rposition(|r| !is_blank(r))? + 1;
    let tail: Vec<_> = rows[..end]
        .iter()
        .rev()
        .filter(|r| !is_blank(r))
        .take(TAIL_ROWS)
        .map(|r| r.to_lowercase())
        .collect();
    let start = if contains_any(&tail, MENU_HINTS) {
        0
    } else {
        end.saturating_sub(SCREEN_WINDOW)
    };
    let window = &rows[start..end];
    let from = window
        .iter()
        .rposition(|r| is_input_line(r, agent))
        .map_or(0, |i| i + 1);
    legacy_region(&window[from..])
}

pub(crate) fn parse_preview(text: &str) -> Option<PromptKind> {
    legacy_region(&text.lines().collect::<Vec<_>>())
}

pub fn parse_screen(lines: &[String], agent: Option<&AgentIdentity>) -> Option<PendingPrompt> {
    let rows: Vec<_> = screen_window(lines).iter().map(|r| r.trim_end()).collect();
    let legacy = detect_legacy(lines, agent);
    let lower = rows.iter().map(|r| r.to_lowercase()).collect::<Vec<_>>();
    let mut p = if let Some(p) = special(&rows, &lower, agent) {
        p
    } else {
        parse_dialog(&rows, agent, legacy)?
    };
    p.rows = rows.iter().map(|r| r.to_string()).collect();
    if p.kind == Kind::Auth {
        p.rows = redact(&p.rows.join("\n"))
            .lines()
            .map(str::to_owned)
            .collect();
    }
    if p.fingerprint_rows.is_empty() {
        p.fingerprint_rows = rows.iter().map(|r| r.to_string()).collect();
    }
    if matches!(p.kind, Kind::Trust | Kind::Bypass) {
        for row in p.fingerprint_rows.iter_mut().rev().skip(1).take(2) {
            *row = row.replace('❯', " ");
        }
    }
    p.refresh_fingerprint();
    Some(p)
}

fn empty(kind: Kind, question: String, agent: Option<&AgentIdentity>) -> PendingPrompt {
    PendingPrompt {
        kind,
        question: Some(question),
        rows: vec![],
        options: vec![],
        progress: Progress::default(),
        permission: None,
        plan: None,
        plan_path: None,
        clipped_start: false,
        source: TextSource::Screen,
        answerability: Answerability::ViewOnly("Unverified controls".into()),
        fingerprint: Fingerprint(String::new()),
        fingerprint_rows: vec![],
        controls_verified: false,
        input_mode: InputMode::Menu,
        choose_with_cursor: false,
        text: None,
        clipped: false,
        agent: agent.cloned(),
    }
}

fn rule(row: &str) -> bool {
    let r = row.trim();
    r.chars().count() >= 3 && r.chars().all(|c| "─━╌-═│╭╮╰╯".contains(c))
}
fn solid(row: &str) -> bool {
    let r = row.trim();
    r.len() >= 9 && r.chars().all(|c| c == '─')
}
fn body(rows: &[&str]) -> String {
    rows.join("\n")
}
fn permission_heading(row: &str) -> &str {
    row.trim()
        .split_once(" · from the ")
        .map_or(row.trim(), |(h, _)| h)
}
fn is_permission_heading(row: &str) -> bool {
    matches!(
        permission_heading(row),
        "Bash command"
            | "Create file"
            | "Overwrite file"
            | "Edit file"
            | "Tool use"
            | "Would you like to run the following command?"
            | "Would you like to make the following edits?"
    )
}
fn footer(row: &str) -> bool {
    let r = row.trim().to_lowercase();
    [
        "enter to select",
        "enter to confirm",
        "enter select",
        "enter submit",
        "esc to cancel",
        "esc to go back",
        "tab to add notes",
        "tab or esc to clear notes",
        "press enter to confirm",
        "ctrl+g to edit",
    ]
    .iter()
    .any(|s| r.starts_with(s))
}

struct NativeOption<'a> {
    column: usize,
    number: u32,
    cursor: bool,
    label: &'a str,
    checked: Option<bool>,
}
fn native_option(row: &str, glyph: char) -> Option<NativeOption<'_>> {
    let column = row.chars().position(|c| c.is_ascii_digit())?;
    let prefix: String = row.chars().take(column).collect();
    if !prefix.chars().all(|c| c == ' ' || c == glyph) || prefix.matches(glyph).count() > 1 {
        return None;
    }
    let rest = &row[prefix.len()..];
    let (number, label) = rest.split_once(". ")?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let checked = ["[ ]", "[x]", "[X]", "[✓]", "[✔]", "☐", "☑", "☒"]
        .iter()
        .find(|m| label.starts_with(**m))
        .map(|m| !matches!(*m, "[ ]" | "☐"));
    Some(NativeOption {
        column,
        number: number.parse().ok()?,
        cursor: prefix.contains(glyph),
        label,
        checked,
    })
}

struct NativeMenu {
    options: Vec<usize>,
    end: usize,
    chat: Option<usize>,
    preview: Option<usize>,
    notes: bool,
    review: bool,
}
fn native_menu(rows: &[&str], glyph: char) -> Option<NativeMenu> {
    let last = rows.len().checked_sub(1)?;
    let review = glyph == '❯'
        && rows[last].trim_start_matches([' ', glyph]) == "2. Cancel"
        && last > 0
        && rows[last - 1].trim_start_matches([' ', glyph]) == "1. Submit answers"
        && rows[..last - 1]
            .iter()
            .any(|r| r.trim() == "Review your answers");
    if !review && !footer(rows[last]) {
        return None;
    }
    let notes = rows[last].trim() == "tab or esc to clear notes | enter to submit answer";
    let mut end = if review { rows.len() } else { last };
    if notes {
        if rows.get(end.checked_sub(1)?)?.trim() != "›" {
            return None;
        }
        end -= 1;
    }
    let mut chat = None;
    if glyph == '❯' && end >= 2 {
        let r = rows[end - 1];
        let label = native_option(r, glyph)
            .map(|o| o.label)
            .unwrap_or_else(|| r.trim_start_matches([' ', glyph]));
        if label == "Chat about this" && solid(rows[end - 2]) {
            chat = Some(end - 1);
            end -= 2;
        }
    }
    // Anchor at the bottom option, never at a cursor found in agent-written text.
    let bottom = (0..end)
        .rev()
        .find(|&i| native_option(rows[i], glyph).is_some())?;
    let option = native_option(rows[bottom], glyph)?;
    let column = option.column;
    let deeper = |r: &str| is_blank(r) || r.chars().take_while(|c| *c == ' ').count() > column;
    if !rows[bottom + 1..end].iter().all(|r| deeper(r)) {
        return None;
    }
    let mut options = vec![bottom];
    let mut number = option.number;
    for at in (0..bottom).rev() {
        if number == 1 {
            break;
        }
        if let Some(o) = native_option(rows[at], glyph).filter(|o| o.column == column) {
            if o.number + 1 != number {
                return None;
            }
            options.push(at);
            number = o.number;
        } else if !deeper(rows[at]) {
            return None;
        }
    }
    if number != 1 || options.len() < 2 {
        return None;
    }
    options.reverse();
    if let Some(at) = chat
        && let Some(o) = native_option(rows[at], glyph)
        && (o.column != column || o.number != options.len() as u32 + 1)
    {
        return None;
    }
    if review
        && (options.len() != 2
            || !options
                .iter()
                .any(|&i| native_option(rows[i], glyph).unwrap().cursor))
    {
        return None;
    }
    let preview = (glyph == '❯' && rows[last].contains("n to add notes"))
        .then(|| {
            rows[options[0]..end]
                .iter()
                .find_map(|r| r.chars().position(|c| c == '┌'))
        })
        .flatten();
    Some(NativeMenu {
        options,
        end,
        chat,
        preview,
        notes,
        review,
    })
}

fn parse_dialog(
    rows: &[&str],
    agent: Option<&AgentIdentity>,
    legacy: Option<PromptKind>,
) -> Option<PendingPrompt> {
    let glyph = match agent {
        Some(AgentIdentity::Claude) => '❯',
        Some(AgentIdentity::Codex) => '›',
        _ => '\0',
    };
    let Some(menu) = native_menu(rows, glyph) else {
        return legacy.clone().map(|_| empty(Kind::Menu, body(rows), agent));
    };
    let first = menu.options[0];
    let above = &rows[..first];
    let approval = above.last().map(|r| r.trim()).unwrap_or("");
    let mut p = empty(Kind::Menu, body(above), agent);
    p.controls_verified = true;
    p.fingerprint_rows = rows.iter().map(|r| r.to_string()).collect();
    p.choose_with_cursor = menu.preview.is_some();
    let mut option_rows = menu.options.clone();
    if let Some(at) = menu.chat {
        option_rows.push(at);
    }
    for (index, &at) in option_rows.iter().enumerate() {
        let native = native_option(rows[at], glyph);
        let left: String = rows[at]
            .chars()
            .take(menu.preview.unwrap_or(usize::MAX))
            .collect();
        let text = native_option(&left, glyph)
            .map(|o| o.label)
            .unwrap_or("Chat about this");
        let checked = native.as_ref().and_then(|o| o.checked);
        let text = strip_checkbox(text).unwrap_or(text);
        let (label, inline) = if glyph == '›' {
            text.split_once("  ").unwrap_or((text, ""))
        } else {
            (text, "")
        };
        let last = index + 1 == menu.options.len();
        let role = if Some(at) == menu.chat {
            OptionRole::Chat
        } else if last
            && (label.starts_with("Type something")
                || (glyph == '›' && matches!(label, "None of the above" | "Other")))
        {
            OptionRole::FreeText
        } else {
            OptionRole::Answer
        };
        let end = menu.options.get(index + 1).copied().unwrap_or(menu.end);
        let mut description = vec![inline.trim().to_owned()];
        if at < end {
            description.extend(
                rows[at + 1..end]
                    .iter()
                    .map(|r| {
                        r.chars()
                            .take(menu.preview.unwrap_or(usize::MAX))
                            .collect::<String>()
                    })
                    .filter(|r| !(last && checked.is_some() && r.trim() == "Next"))
                    .map(|r| r.trim().to_owned()),
            );
        }
        let cursor = native
            .as_ref()
            .map_or_else(|| rows[at].trim_start().starts_with(glyph), |o| o.cursor);
        p.options.push(PromptOption {
            id: index as u32 + 1,
            label: label.trim().into(),
            description: description.join("\n").trim().into(),
            preview: None,
            key: (!p.choose_with_cursor)
                .then_some(index as u8 + 1)
                .filter(|n| *n <= 9),
            selected: checked == Some(true),
            cursor,
            role,
        });
        let mut normalized = left.replacen(glyph, " ", 1);
        if let Some(o) = native
            && o.checked.is_some()
        {
            let prefix = normalized.find(". ").unwrap() + 2;
            let rest = &normalized[prefix..];
            let end = if rest.starts_with('[') {
                rest.find(']').unwrap() + 1
            } else {
                rest.chars().next().unwrap().len_utf8()
            };
            normalized = format!("{}[ ]{}", &normalized[..prefix], &rest[end..]);
        }
        p.fingerprint_rows[at] = normalized.trim_end().into();
    }
    if let Some(column) = menu.preview {
        // Only the native preview gutter follows cursor movement; all left-column rows remain.
        for at in first..menu.end {
            p.fingerprint_rows[at] = p.fingerprint_rows[at]
                .chars()
                .take(column)
                .collect::<String>()
                .trim_end()
                .into();
        }
        let preview = rows[first..menu.end]
            .iter()
            .map(|r| r.chars().skip(column).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        if let Some(o) = p.options.iter_mut().find(|o| o.cursor) {
            o.preview = Some(preview);
        }
        if p.options
            .last()
            .is_some_and(|o| o.role == OptionRole::Chat && o.cursor)
        {
            for o in p.options.iter_mut().rev().skip(1) {
                o.cursor = false;
            }
        }
    }
    let tabs: Vec<_> = above
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            glyph == '❯'
                && *i > 0
                && solid(rows[*i - 1])
                && r.contains(['☐', '☒'])
                && (r.trim().starts_with(['☐', '☒']) || r.trim().starts_with("← "))
        })
        .map(|(i, _)| i)
        .collect();
    let headings: Vec<_> = above
        .iter()
        .enumerate()
        .filter(|(_, r)| is_permission_heading(r))
        .map(|(i, _)| i)
        .collect();
    let plan = approval == "Implement this plan?"
        || approval
            == "Claude has written up a plan and is ready to execute. Would you like to proceed?";
    if menu.review {
        p.kind = Kind::Review;
        p.progress.review = true;
        p.answerability = Answerability::Supported;
    } else if plan {
        p.kind = Kind::Plan;
        p.question = Some(approval.into());
        parse_plan(&mut p, above, rows.last().unwrap());
        if !headings.is_empty() {
            p.answerability = Answerability::ViewOnly("Conflicting dialog headings".into());
            p.controls_verified = false;
        }
    } else if approval.starts_with("Do you want to ")
        || (glyph == '›'
            && rows.last().unwrap().trim() == "Press enter to confirm or esc to cancel")
    {
        p.kind = Kind::Permission;
        parse_permission(&mut p, above, &headings, glyph);
    } else if glyph == '❯' && (menu.chat.is_some() || !tabs.is_empty()) {
        p.kind = if menu
            .options
            .iter()
            .any(|&i| native_option(rows[i], glyph).unwrap().checked.is_some())
        {
            Kind::MultiSelect
        } else {
            Kind::Question
        };
        if tabs.len() == 1 {
            let at = tabs[0];
            p.question = Some(
                rows[at + 1..first]
                    .iter()
                    .map(|r| r.trim().trim_start_matches('│').trim())
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            p.progress.tabs = rows[at]
                .trim_matches(['←', '→', ' '])
                .split(['☐', '☒', '✔'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            p.progress.total = Some(p.progress.tabs.iter().filter(|s| *s != "Submit").count());
            p.fingerprint_rows[at] = p.fingerprint_rows[at].replace('☒', "☐");
            p.answerability = Answerability::Supported;
        } else if tabs.is_empty()
            && !above
                .iter()
                .any(|r| footer(r) || is_input_line(r, agent) || parse_option(r).is_some())
        {
            p.question = Some(
                above
                    .iter()
                    .map(|r| r.trim().trim_start_matches('│').trim())
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            p.clipped_start = true;
        } else {
            p.question = None;
            p.controls_verified = false;
            p.clipped_start = tabs.is_empty();
        }
    } else if glyph == '›'
        && matches!(
            approval,
            "Select Model and Effort" | "Select Reasoning Level"
        )
    {
        p.question = Some(approval.into());
        p.answerability = Answerability::Supported;
    } else if glyph == '›' {
        let starts: Vec<_> = above
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.trim().starts_with("Question ") || r.trim() == "• Queued follow-up inputs"
            })
            .map(|(i, _)| i)
            .collect();
        if let [at] = starts[..] {
            p.kind = Kind::Question;
            p.question = Some(body(&above[at + 1..]));
            if let Some((a, b)) = rows[at]
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.split_once('/'))
            {
                p.progress.current = a.parse().ok();
                p.progress.total = b.parse().ok();
            }
            p.answerability = Answerability::Supported;
        }
    }
    if menu.notes {
        p.input_mode = InputMode::Notes;
    }
    if matches!(p.kind, Kind::Question | Kind::MultiSelect)
        && rows.last().unwrap().contains("ctrl+g to edit")
    {
        p.input_mode = InputMode::Text;
        if let Some(o) = p.options.iter_mut().find(|o| o.cursor) {
            o.role = OptionRole::FreeText;
            p.text = (!o.label.starts_with("Type something")).then(|| o.label.clone());
        }
    }
    p.clipped = p.clipped_start
        || p.options
            .iter()
            .any(|o| o.role == OptionRole::Answer && clipped(&o.label))
        || p.question.as_deref().is_some_and(clipped)
        || p.plan.as_deref().is_some_and(clipped)
        || p.permission
            .as_ref()
            .is_some_and(|s| s.rows.iter().any(|r| clipped(r)));
    if p.clipped {
        p.answerability = Answerability::ViewOnly("Only part of the prompt is visible".into());
    }
    if p.question.as_ref().is_none_or(|s| s.trim().is_empty()) {
        p.answerability = Answerability::ViewOnly("Question boundaries are not visible".into());
    }
    Some(p)
}

fn parse_permission(p: &mut PendingPrompt, rows: &[&str], headings: &[usize], glyph: char) {
    let mut subject = PermissionSubject {
        rows: rows.iter().map(|r| r.to_string()).collect(),
        ..Default::default()
    };
    p.question = None;
    if let [at] = *headings {
        subject.rows = rows[at..].iter().map(|r| r.to_string()).collect();
        let heading = permission_heading(rows[at]);
        let approval = rows.last().unwrap().trim();
        if glyph == '›' && heading == "Would you like to run the following command?" {
            // Reason text may itself start with '$'; retain the entire first-dollar suffix.
            if let Some(start) =
                (at + 1..rows.len()).find(|&i| rows[i].trim_start().starts_with("$ "))
            {
                subject.command = Some(body(&rows[start..]));
                p.answerability = Answerability::Supported;
            }
        } else {
            let expected = match heading {
                "Bash command" | "Tool use" => Some("Do you want to proceed?".to_owned()),
                "Create file" | "Overwrite file" | "Edit file" => {
                    subject.file = rows.get(at + 1).map(|r| r.trim().to_owned());
                    let file = subject
                        .file
                        .as_deref()
                        .and_then(|s| std::path::Path::new(s).file_name())
                        .and_then(|s| s.to_str());
                    file.map(|f| {
                        format!(
                            "Do you want to {} {f}?",
                            match heading {
                                "Create file" => "create",
                                "Overwrite file" => "overwrite",
                                _ => "make this edit to",
                            }
                        )
                    })
                }
                _ => None,
            };
            let boundaries: Vec<_> = (at + 1..rows.len() - 1)
                .filter(|&i| rule(rows[i]))
                .collect();
            // More than two delimiters is ambiguous, so no shorter payload field is exposed.
            if expected.as_deref() == Some(approval)
                && let [start, end] = boundaries[..]
            {
                let payload = Some(body(&rows[start + 1..end]));
                match heading {
                    "Bash command" => subject.command = payload,
                    "Tool use" => {
                        subject.tool = rows.get(at + 1).map(|r| r.trim().into());
                        subject.arguments = payload;
                    }
                    _ => subject.diff = payload,
                }
                p.question = Some(approval.into());
                p.answerability = Answerability::Supported;
            }
        }
    }
    // The complete subject is the fallback when its type or boundaries are ambiguous.
    if p.supported() && p.question.is_none() {
        p.question = Some(rows[headings[0]].trim().into());
    }
    p.permission = Some(subject);
}

fn parse_plan(p: &mut PendingPrompt, rows: &[&str], footer: &str) {
    p.plan_path = footer
        .trim()
        .strip_prefix("ctrl+g to edit")
        .and_then(|r| r.rsplit_once(" · "))
        .map(|(_, p)| p.to_owned());
    if p.agent == Some(AgentIdentity::Codex) {
        let starts: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| **r == "• Proposed Plan")
            .map(|(i, _)| i)
            .collect();
        if let [start] = starts[..] {
            p.plan = Some(body(&rows[start + 1..rows.len() - 1]));
            p.answerability = Answerability::Supported;
        }
    } else {
        let boundaries: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.trim().starts_with("╌╌╌") && rule(r))
            .map(|(i, _)| i)
            .collect();
        if let [start, end] = boundaries[..] {
            if start >= 2
                && rows[start - 2].trim() == "Ready to code?"
                && rows[start - 1].trim() == "Here is Claude's plan:"
            {
                p.plan = Some(body(&rows[start + 1..end]));
                p.answerability = Answerability::Supported;
            }
        } else if let [end] = boundaries[..]
            && p.plan_path.is_some()
        {
            p.plan = Some(body(&rows[..end]));
            p.clipped_start = true;
        }
    }
}

fn special(
    rows: &[&str],
    lower: &[String],
    agent: Option<&AgentIdentity>,
) -> Option<PendingPrompt> {
    let tail_start = rows.len().saturating_sub(60);
    let tail = &lower[tail_start..];
    let last = lower.last()?.trim();
    if is_freeform(last) {
        let mut p = empty(Kind::Password, rows.last()?.trim().to_string(), agent);
        p.answerability = Answerability::ViewOnly("Enter secrets in Screen".into());
        return Some(p);
    }
    if let Some(at) = tail.iter().rposition(|r| {
        r.trim() == "select login method:"
            || r.trim().starts_with("sign in with chatgpt to use codex")
            || r.trim().starts_with("authentication failed")
    }) {
        let at = tail_start + at;
        let historical = rows[at..].iter().any(|r| is_input_line(r, agent))
            || (lower[at].trim().starts_with("authentication failed")
                && find_menu(&rows[at..], &lower[at..]).is_some());
        if !historical {
            let start = at.saturating_sub(2);
            let mut p = empty(Kind::Auth, redact(&body(&rows[start..])), agent);
            p.answerability = Answerability::ViewOnly("Authentication requires Screen".into());

            return Some(p);
        }
    }
    if let Some(at) = tail.iter().rposition(|r| {
        let r = r.trim();
        r.starts_with("api error:")
            || r.starts_with("error:")
            || r.starts_with("you've hit your limit")
            || r.starts_with("rate limit reached")
    }) {
        let at = tail_start + at;
        if agent.is_some()
            && !rows[at..].iter().any(|r| is_input_line(r, agent))
            && find_menu(&rows[at..], &lower[at..]).is_none()
        {
            let mut p = empty(Kind::Error, body(&rows[at..]), agent);
            p.answerability = Answerability::ViewOnly("Resolve the error in Screen".into());

            return Some(p);
        }
    }
    let unnumbered = rows
        .iter()
        .rposition(|r| r.trim().trim_start_matches(CURSORS).trim() == "No, exit");
    if let Some(no) = unnumbered.filter(|n| {
        agent == Some(&AgentIdentity::Claude)
            && rows.len() - n == 3
            && rows[*n..*n + 2]
                .iter()
                .all(|r| !r.trim_start().starts_with(['›', '>', '▶']))
    }) {
        let bypass = tail.iter().any(|r| r.contains("bypass permissions mode"));
        let trust = tail
            .iter()
            .any(|r| r.contains("quick safety check") || r.contains("trust this folder"));
        let yes = if bypass {
            "Yes, I accept"
        } else {
            "Yes, I trust this folder"
        };
        if (bypass || trust)
            && rows
                .get(no + 1)
                .is_some_and(|r| r.trim().trim_start_matches(CURSORS).trim() == yes)
            && footer(rows.last()?)
        {
            let start = rows[..no]
                .iter()
                .rposition(|r| rule(r))
                .map_or(tail_start, |i| i + 1);
            let mut p = empty(
                if bypass { Kind::Bypass } else { Kind::Trust },
                body(&rows[start..no]),
                agent,
            );
            p.choose_with_cursor = true;
            for (id, label) in ["No, exit", yes].into_iter().enumerate() {
                p.options.push(PromptOption {
                    id: id as u32 + 1,
                    label: label.into(),
                    description: String::new(),
                    preview: None,
                    key: None,
                    selected: false,
                    cursor: rows[no + id].trim_start().starts_with(CURSORS),
                    role: OptionRole::Answer,
                });
            }
            p.answerability = Answerability::Supported;

            return Some(p);
        }
    }
    if let Some(composer) = rows
        .iter()
        .rposition(|r| r.trim() == "› Ask Codex to do anything" || r.trim() == "›")
    {
        let before = &rows[composer.saturating_sub(4)..composer];
        if before.iter().any(|r| r.contains("⇧← to answer"))
            && before.iter().any(|r| r.contains("Queued follow-up inputs"))
        {
            let count = before
                .iter()
                .find(|r| r.trim_start().starts_with('?'))
                .map(|r| r.split('·').next().unwrap_or(r).trim())
                .unwrap_or("Queued question");
            let mut p = empty(Kind::Queued, count.to_string(), agent);
            p.answerability = Answerability::Supported;

            return Some(p);
        }
    }
    None
}

fn redact(text: &str) -> String {
    text.lines()
        .map(|line| {
            let lower = line.to_lowercase();
            if lower.contains("http")
                || lower.contains("code:")
                || lower.contains("token")
                || lower.contains("api key:")
            {
                "[authentication details available in Screen]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Default detection window after trailing blanks are dropped; live menu footers extend it.
pub const SCREEN_WINDOW: usize = 30;

/// Non-blank rows at the bottom searched for a prompt that has no numbered menu.
const TAIL_ROWS: usize = 8;

/// Rows above a menu's first option searched for the question that makes it a permission.
const QUESTION_ROWS_ABOVE_MENU: usize = 12;

/// Most non-option rows (option descriptions, separators) allowed between two options.
const MAX_OPTION_GAP: usize = 4;

/// Lower-cased fragments that only appear in a permission or approval dialog.
const PERMISSION_MARKERS: &[&str] = &[
    // Claude Code tool permissions.
    "do you want to proceed?",
    "do you want to make this edit",
    "do you want to create",
    "do you want to allow",
    "do you want to overwrite",
    "tab to amend",
    // Claude Code plan approval.
    "would you like to proceed?",
    // Codex approvals.
    "would you like to run the following command",
    "would you like to make the following edits",
    "allow command?",
];

/// Lower-cased footer hints of a selection menu.
const CHOICE_HINTS: &[&str] = &[
    "enter to select",
    "↑/↓ to navigate",
    "space to select",
    "space to toggle",
];
const MULTI_SELECT_HINTS: &[&str] = &["space to select", "space to toggle"];

/// Lower-cased hints that make a numbered list a live menu even without a visible cursor.
const MENU_HINTS: &[&str] = &[
    "enter to select",
    "space to select",
    "space to toggle",
    "↑/↓ to navigate",
    "press enter to confirm",
    "enter to confirm",
    "esc to cancel",
    "esc to go back",
];

/// Lower-cased hints of a confirmation without a menu.
const CONFIRM_HINTS: &[&str] = &["press enter to confirm", "press enter to continue"];

/// Lower-cased endings of a yes/no question line (after trailing `:`, `?` and spaces).
const CONFIRM_SUFFIXES: &[&str] = &[
    "[y/n]",
    "(y/n)",
    "[yes/no]",
    "(yes/no)",
    "(yes/no/[fingerprint])",
];

/// Glyphs that mark the selected option of a menu.
const CURSORS: &[char] = &['❯', '›', '▶', '>'];

pub(crate) fn is_blank(line: &str) -> bool {
    line.chars().all(|c| c.is_whitespace())
}

/// Legacy input-line heuristic. Structured parsing handles unnumbered modal cursors
/// and the Codex notes editor separately, since they reuse these glyphs.
pub(crate) fn is_input_line(line: &str, agent: Option<&AgentIdentity>) -> bool {
    let glyphs: &[char] = match agent {
        Some(AgentIdentity::Claude) => &['❯'],
        Some(AgentIdentity::Codex) => &['›'],
        _ => &['❯', '›'],
    };
    line.trim_start().starts_with(glyphs) && parse_option(line).is_none()
}

/// One numbered menu row: `❯ 1. Yes`, `  2. No, and tell Claude …`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MenuOption<'a> {
    pub(crate) cursor: bool,
    pub(crate) number: u32,
    pub(crate) label: &'a str,
}

pub(crate) fn parse_option(line: &str) -> Option<MenuOption<'_>> {
    let mut rest = line.trim_start();
    let mut cursor = false;
    if let Some(stripped) = rest.strip_prefix(CURSORS) {
        cursor = true;
        rest = stripped.trim_start();
    }
    // Accept checkbox prefixes as well as checkboxes in the numbered label.
    rest = strip_checkbox(rest).unwrap_or(rest);
    let digits = rest.find(|c: char| !c.is_ascii_digit())?;
    if digits == 0 || digits > 2 {
        return None;
    }
    let number = rest[..digits].parse().ok()?;
    let after = rest[digits..].strip_prefix(['.', ')'])?;
    if !after.starts_with(char::is_whitespace) {
        return None;
    }
    // Codex puts an option's description on the same row, after a run of spaces.
    let label = after.trim().split("  ").next().unwrap_or("").trim();
    if label.is_empty() {
        return None;
    }
    Some(MenuOption {
        cursor,
        number,
        label,
    })
}

fn strip_checkbox(text: &str) -> Option<&str> {
    ["[ ]", "[x]", "[X]", "[✓]", "[✔]", "☐", "☑", "☒"]
        .iter()
        .find_map(|mark| text.strip_prefix(mark))
        .map(str::trim_start)
}

fn has_checkbox(line: &str) -> bool {
    let rest = line.trim_start().trim_start_matches(CURSORS).trim_start();
    strip_checkbox(rest).is_some()
        || parse_option(line).is_some_and(|o| strip_checkbox(o.label).is_some())
}

/// A numbered menu: options `1..n` in order, at most [`MAX_OPTION_GAP`] rows apart.
struct Menu {
    /// Row of option 1.
    first_row: usize,
    options: Vec<String>,
}

/// The last live menu in `rows`: anchored on the selected option, or on the last option when a
/// menu hint is shown.
fn find_menu(rows: &[&str], lower: &[String]) -> Option<Menu> {
    let parsed: Vec<Option<MenuOption>> = rows.iter().map(|l| parse_option(l)).collect();
    let anchor = parsed
        .iter()
        .rposition(|o| o.as_ref().is_some_and(|o| o.cursor))
        .or_else(|| {
            contains_any(lower, MENU_HINTS)
                .then(|| parsed.iter().rposition(Option::is_some))
                .flatten()
        })?;
    let number_at = |row: usize| parsed[row].as_ref().map(|o| o.number);

    // Walk back to option 1.
    let mut first_row = anchor;
    let mut number = number_at(anchor)?;
    while number > 1 {
        let lo = first_row.saturating_sub(MAX_OPTION_GAP + 1);
        first_row = (lo..first_row)
            .rev()
            .find(|&r| number_at(r) == Some(number - 1))?;
        number -= 1;
    }
    if number != 1 {
        return None;
    }

    // Collect forward while the numbering continues.
    let mut options = Vec::new();
    let mut row = first_row;
    let mut next = 1;
    loop {
        let label = parsed[row].as_ref()?.label;
        let rest = rows[row]
            .trim_start()
            .trim_start_matches(CURSORS)
            .trim_start();
        let label = if let Some(without_box) = strip_checkbox(rest) {
            format!("{} {label}", rest[..rest.len() - without_box.len()].trim())
        } else {
            label.to_string()
        };
        options.push(label);
        next += 1;
        let hi = (row + MAX_OPTION_GAP + 2).min(rows.len());
        match (row + 1..hi).find(|&r| number_at(r) == Some(next)) {
            Some(r) => row = r,
            None => break,
        }
    }
    (options.len() >= 2).then_some(Menu { first_row, options })
}

fn contains_any(lower: &[String], markers: &[&str]) -> bool {
    lower.iter().any(|l| markers.iter().any(|m| l.contains(m)))
}

/// A yes/no menu such as Claude's "1. Yes / 2. Yes, and don't ask again / 3. No".
fn is_approval_menu(options: &[String]) -> bool {
    let starts = |o: &String, word: &str| {
        let o = o.to_lowercase();
        o == word || o.starts_with(&format!("{word},")) || o.starts_with(&format!("{word} "))
    };
    options.first().is_some_and(|o| starts(o, "yes")) && options.iter().any(|o| starts(o, "no"))
}

fn ends_with_confirm(lower: &str) -> bool {
    let trimmed = lower.trim_end_matches(|c: char| c == ':' || c == '?' || c.is_whitespace());
    CONFIRM_SUFFIXES.iter().any(|s| trimmed.ends_with(s))
}

fn is_freeform(lower: &str) -> bool {
    let trimmed = lower.trim();
    trimmed.ends_with(':') && (trimmed.contains("password") || trimmed.contains("passphrase"))
}

/// Classifies the active region of a screen (or a preview).
fn legacy_region(rows: &[&str]) -> Option<PromptKind> {
    let lower: Vec<String> = rows.iter().map(|l| l.to_lowercase()).collect();
    if let Some(menu) = find_menu(rows, &lower) {
        let question =
            &lower[menu.first_row.saturating_sub(QUESTION_ROWS_ABOVE_MENU)..menu.first_row];
        let menu_rows = &lower[menu.first_row..];
        let approval = is_approval_menu(&menu.options) && !contains_any(menu_rows, CHOICE_HINTS);
        return Some(
            if contains_any(menu_rows, MULTI_SELECT_HINTS)
                || rows[menu.first_row..].iter().any(|l| has_checkbox(l))
            {
                PromptKind::MultiSelect {
                    options: menu.options,
                }
            } else if approval || contains_any(question, PERMISSION_MARKERS) {
                PromptKind::Permission {
                    options: menu.options,
                }
            } else {
                PromptKind::Choice {
                    options: menu.options,
                }
            },
        );
    }

    let mut tail: Vec<String> = lower
        .iter()
        .rev()
        .filter(|l| !is_blank(l))
        .take(TAIL_ROWS)
        .cloned()
        .collect();
    tail.reverse();
    if contains_any(&tail, PERMISSION_MARKERS) {
        return Some(PromptKind::Permission {
            options: Vec::new(),
        });
    }
    if contains_any(&tail, CHOICE_HINTS) {
        // An incomplete menu must not renumber a visible suffix (e.g. 4/5) as 1/2.
        // The UI keeps raw screen and key controls available when options are unknown.
        let options = Vec::new();
        return Some(if contains_any(&tail, MULTI_SELECT_HINTS) {
            PromptKind::MultiSelect { options }
        } else {
            PromptKind::Choice { options }
        });
    }
    let last_two = &tail[tail.len().saturating_sub(2)..];
    if last_two.iter().any(|l| ends_with_confirm(l)) || contains_any(&tail, CONFIRM_HINTS) {
        return Some(PromptKind::Confirm);
    }
    if tail.last().is_some_and(|l| is_freeform(l)) {
        return Some(PromptKind::FreeformQuestion);
    }
    None
}
