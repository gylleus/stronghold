use super::*;
use crate::detect::PromptKind;

pub fn parse_screen(lines: &[String], agent: Option<&AgentIdentity>) -> Option<PendingPrompt> {
    let rows: Vec<&str> = lines.iter().map(|l| l.trim_end()).collect();
    let end = rows.iter().rposition(|l| !is_blank(l))? + 1;
    let rows = &rows[..end];
    let tail: Vec<String> = rows
        .iter()
        .rev()
        .filter(|l| !is_blank(l))
        .take(TAIL_ROWS)
        .map(|l| l.to_lowercase())
        .collect();
    let start = if contains_any(&tail, MENU_HINTS) {
        0
    } else {
        end.saturating_sub(SCREEN_WINDOW)
    };
    let window = &rows[start..];
    let from = window
        .iter()
        .rposition(|l| is_input_line(l, agent))
        .map_or(0, |i| i + 1);
    let legacy = legacy_region(&window[from..]);
    let lower = rows.iter().map(|r| r.to_lowercase()).collect::<Vec<_>>();

    if let Some(prompt) = special(rows, &lower, agent, legacy.clone()) {
        return Some(prompt);
    }
    let notes = tail.iter().any(|r| r.contains("tab or esc to clear notes"));
    let preview_menu = agent == Some(&AgentIdentity::Claude)
        && rows
            .last()
            .is_some_and(|row| row.contains("n to add notes"));
    let from = rows
        .iter()
        .enumerate()
        .rev()
        .find(|(_, l)| {
            is_input_line(l, agent)
                && !(notes && l.trim() == "›")
                && !(preview_menu
                    && l.trim().trim_start_matches(CURSORS).trim() == "Chat about this")
        })
        .map_or(0, |(i, _)| i + 1);
    if let Some(header) = rows[..from]
        .iter()
        .position(|row| is_permission_heading(row))
    {
        let mut prompt = parse_region(&rows[header..], agent, legacy, notes)?;
        prompt.answerability =
            Answerability::ViewOnly("Ambiguous permission dialog boundaries".into());
        return Some(prompt);
    }
    parse_region(&rows[from..], agent, legacy, notes)
}

pub(crate) fn parse_preview(text: &str) -> Option<PendingPrompt> {
    let rows = text.lines().map(str::trim_end).collect::<Vec<_>>();
    parse_region(&rows, None, legacy_region(&rows), false)
}

fn empty(
    kind: Kind,
    question: String,
    agent: Option<&AgentIdentity>,
    legacy: Option<PromptKind>,
) -> PendingPrompt {
    PendingPrompt {
        kind,
        question,
        options: vec![],
        progress: Progress::default(),
        permission: None,
        plan: None,
        plan_path: None,
        clipped_start: false,
        source: TextSource::Screen,
        answerability: Answerability::ViewOnly("Unverified controls".into()),
        fingerprint: Fingerprint(String::new()),
        input_mode: InputMode::Menu,
        choose_with_cursor: false,
        text: None,
        clipped: false,
        agent: agent.cloned(),
        legacy,
    }
}

fn rule(row: &str) -> bool {
    let row = row.trim();
    row.chars().count() >= 3 && row.chars().all(|c| "─━╌-═│╭╮╰╯".contains(c))
}

fn permission_heading(row: &str) -> &str {
    row.trim()
        .split_once(" · from the ")
        .map_or(row.trim(), |(heading, _)| heading)
}

fn is_permission_heading(row: &str) -> bool {
    matches!(
        permission_heading(row),
        "Bash command" | "Create file" | "Edit file" | "Tool use"
    ) || row
        .trim()
        .starts_with("Would you like to run the following command")
        || row
            .trim()
            .starts_with("Would you like to make the following edits")
}

fn footer(row: &str) -> bool {
    let r = row.trim().to_lowercase();
    r.starts_with("enter to select")
        || r.starts_with("enter to confirm")
        || r.starts_with("enter select")
        || r.starts_with("enter submit")
        || r.starts_with("esc to ")
        || r.starts_with("tab to ")
        || r.starts_with("tab or esc")
        || r.starts_with("press enter")
}

fn body(rows: &[&str]) -> String {
    rows.iter()
        .filter(|r| !rule(r))
        .map(|r| r.trim().trim_start_matches('│').trim())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn special(
    rows: &[&str],
    lower: &[String],
    agent: Option<&AgentIdentity>,
    legacy: Option<PromptKind>,
) -> Option<PendingPrompt> {
    let tail_start = rows.len().saturating_sub(60);
    let tail = &lower[tail_start..];
    let last = lower.last()?.trim();
    if is_freeform(last) {
        let mut p = empty(
            Kind::Password,
            rows.last()?.trim().to_string(),
            agent,
            legacy,
        );
        p.answerability = Answerability::ViewOnly("Enter secrets in Screen".into());
        p.refresh_fingerprint();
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
            let mut p = empty(Kind::Auth, redact(&body(&rows[start..])), agent, legacy);
            p.answerability = Answerability::ViewOnly("Authentication requires Screen".into());
            p.refresh_fingerprint();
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
            let mut p = empty(Kind::Error, body(&rows[at..]), agent, legacy);
            p.answerability = Answerability::ViewOnly("Resolve the error in Screen".into());
            p.refresh_fingerprint();
            return Some(p);
        }
    }
    let unnumbered = rows
        .iter()
        .rposition(|r| r.trim().trim_start_matches(CURSORS).trim() == "No, exit");
    if let Some(no) = unnumbered.filter(|n| rows.len() - n <= 5) {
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
                legacy,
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
            p.refresh_fingerprint();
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
            let mut p = empty(Kind::Queued, count.to_string(), agent, legacy);
            p.answerability = Answerability::Supported;
            p.refresh_fingerprint();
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

fn parse_region(
    rows: &[&str],
    agent: Option<&AgentIdentity>,
    legacy: Option<PromptKind>,
    notes: bool,
) -> Option<PendingPrompt> {
    let lower = rows.iter().map(|r| r.to_lowercase()).collect::<Vec<_>>();
    let digit_column = |row: &str| row.chars().position(|c| c.is_ascii_digit());
    let option_column = rows
        .iter()
        .rev()
        .find(|row| parse_option(row).is_some_and(|o| o.cursor))
        .or_else(|| rows.iter().rev().find(|row| parse_option(row).is_some()))
        .and_then(|row| digit_column(row));
    // Descriptions may contain numbered lists indented beyond the actual option column.
    let menu_rows: Vec<_> = rows
        .iter()
        .map(|row| {
            if parse_option(row).is_some() && digit_column(row) != option_column {
                ""
            } else {
                *row
            }
        })
        .collect();
    let Some(menu) = find_menu(&menu_rows, &lower) else {
        return legacy.clone().map(|kind| {
            let prompt_kind = match kind {
                PromptKind::Permission { .. } => Kind::Permission,
                PromptKind::MultiSelect { .. } => Kind::MultiSelect,
                PromptKind::Choice { .. } => Kind::Menu,
                PromptKind::Confirm => Kind::Confirm,
                PromptKind::FreeformQuestion => Kind::Password,
            };
            let mut p = empty(prompt_kind, body(rows), agent, legacy);
            p.refresh_fingerprint();
            p
        });
    };
    let first = menu.first_row;
    let headers: Vec<_> = rows[..first]
        .iter()
        .enumerate()
        .filter_map(|(i, row)| is_permission_heading(row).then_some(i))
        .collect();
    let header = headers.first().copied();
    let plan_opening = rows[..first]
        .iter()
        .position(|r| r.trim() == "Ready to code?" || *r == "• Proposed Plan");
    let previous_footer = rows[..first].iter().rposition(|row| footer(row));
    // Payload text can imitate headers and footers; never cut a permission subject there.
    let ambiguous_permission = headers.len() > 1
        || header.zip(previous_footer).is_some_and(|(h, f)| f > h)
        || header.zip(plan_opening).is_some_and(|(h, p)| p < h)
        || header.is_some_and(|h| {
            rows[h..first].iter().any(|r| {
                r.trim() == "Implement this plan?"
                    || r.trim().starts_with("Claude has written up a plan")
            })
        });
    if !ambiguous_permission && let Some(previous_footer) = previous_footer {
        return parse_region(&rows[previous_footer + 1..], agent, legacy, notes);
    }
    let sync = rows[..first].iter().rposition(|row| {
        if agent == Some(&AgentIdentity::Claude) {
            return false;
        }
        let Some(fraction) = row
            .trim()
            .strip_prefix("Question ")
            .and_then(|s| s.split_whitespace().next())
        else {
            return false;
        };
        fraction.split_once('/').is_some_and(|(a, b)| {
            !a.is_empty()
                && !b.is_empty()
                && a.bytes().all(|c| c.is_ascii_digit())
                && b.bytes().all(|c| c.is_ascii_digit())
        })
    });
    let queued = rows[..first]
        .iter()
        .rposition(|r| r.contains("Queued follow-up inputs"));
    let tab_rows: Vec<_> = (0..first)
        .filter(|&at| {
            let r = rows[at].trim();
            agent != Some(&AgentIdentity::Codex)
                && at > 0
                && rule(rows[at - 1])
                && (r.starts_with('☐') || r.starts_with('☒') || r.starts_with("← "))
                && (r.contains('☐') || r.contains('☒'))
        })
        .collect();
    let tabs = tab_rows.first().copied();
    let plan = rows[..first].iter().rposition(|r| {
        r.trim() == "Implement this plan?"
            || r.trim().starts_with("Claude has written up a plan")
            || (tabs.is_none() && sync.is_none() && r.trim().contains("Would you like to proceed?"))
    });
    let sync = sync.filter(|_| plan.is_none());
    let tabs = tabs.filter(|_| plan.is_none());
    let review = rows[..first]
        .iter()
        .rposition(|r| r.trim() == "Review your answers");
    let start = header
        .or(sync)
        .or(queued)
        .or(tabs)
        .or(plan)
        .or(review)
        .unwrap_or_else(|| {
            rows[..first]
                .iter()
                .rposition(|r| rule(r))
                .map_or(0, |i| i + 1)
        });
    let mut p = empty(
        if header.is_some() {
            Kind::Permission
        } else if review.is_some() {
            Kind::Review
        } else if plan.is_some() {
            Kind::Plan
        } else if matches!(legacy, Some(PromptKind::MultiSelect { .. })) {
            Kind::MultiSelect
        } else if sync.is_some() || tabs.is_some() || queued.is_some() {
            Kind::Question
        } else {
            Kind::Menu
        },
        body(&rows[start..first]),
        agent,
        legacy,
    );
    if let Some(at) = sync {
        if let Some(fraction) = rows[at].split_whitespace().nth(1)
            && let Some((a, b)) = fraction.split_once('/')
        {
            p.progress.current = a.parse().ok();
            p.progress.total = b.parse().ok();
        }
        p.question = body(&rows[at + 1..first]);
    } else if let Some(at) = tabs {
        let tab = rows[at].trim_matches(['←', '→', ' ']);
        p.progress.tabs = tab
            .split(['☐', '☒', '✔'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        p.progress.total = Some(
            p.progress
                .tabs
                .iter()
                .filter(|s| s.as_str() != "Submit")
                .count(),
        );
        p.question = body(&rows[at + 1..first]);
    } else if let Some(at) = queued {
        p.question = body(&rows[at + 1..first]);
    }
    // Claude question controls can survive after the question header scrolls away.
    if tabs.is_none()
        && matches!(p.kind, Kind::Menu | Kind::MultiSelect)
        && agent == Some(&AgentIdentity::Claude)
        && rows
            .last()
            .is_some_and(|row| row.contains("Enter to select"))
        && rows.iter().any(|row| {
            row.trim().trim_start_matches(CURSORS).trim() == "Chat about this"
                || parse_option(row).is_some_and(|o| o.label == "Chat about this")
        })
    {
        if p.kind == Kind::Menu {
            p.kind = Kind::Question;
        }
        p.clipped_start = true;
    }
    p.progress.review = p.kind == Kind::Review;
    let preview_column = rows[first..]
        .iter()
        .find_map(|row| row.chars().position(|c| c == '┌'));
    p.choose_with_cursor = agent == Some(&AgentIdentity::Claude)
        && preview_column.is_some()
        && rows
            .last()
            .is_some_and(|row| row.contains("n to add notes"));
    let parsed: Vec<(usize, MenuOption<'_>)> = menu_rows
        .iter()
        .enumerate()
        .skip(first)
        .filter_map(|(i, r)| parse_option(r).map(|o| (i, o)))
        .collect();
    for (position, (at, option)) in parsed.iter().enumerate() {
        if option.number != position as u32 + 1 {
            break;
        }
        let raw_label = strip_checkbox(option.label).unwrap_or(option.label).trim();
        let is_last = position + 1 == parsed.len();
        let before_chat = position + 2 == parsed.len()
            && parsed
                .last()
                .is_some_and(|(_, o)| o.label == "Chat about this");
        let free_text = match agent {
            Some(AgentIdentity::Claude) => {
                raw_label.starts_with("Type something") && (is_last || before_chat)
            }
            Some(AgentIdentity::Codex) => {
                matches!(raw_label, "None of the above" | "Other") && is_last
            }
            _ => false,
        };
        let role = if free_text {
            OptionRole::FreeText
        } else if raw_label == "Chat about this"
            && is_last
            && rows.get(at.saturating_sub(1)).is_some_and(|row| rule(row))
        {
            OptionRole::Chat
        } else {
            OptionRole::Answer
        };
        let end = parsed.get(position + 1).map_or(rows.len(), |(i, _)| *i);
        let option_row = preview_column.map_or_else(
            || rows[*at].to_string(),
            |column| rows[*at].chars().take(column).collect::<String>(),
        );
        let mut description = option_row
            .split_once("  ")
            .and_then(|_| {
                let text = option_row
                    .trim_start()
                    .trim_start_matches(CURSORS)
                    .trim_start();
                let text = strip_checkbox(text).unwrap_or(text);
                text.split_once(". ")
                    .and_then(|(_, l)| l.trim().split_once("  ").map(|(_, d)| d.trim().to_owned()))
            })
            .unwrap_or_default();
        if description.contains(['┌', '│']) {
            description.clear();
        }
        let extra = rows[*at + 1..end]
            .iter()
            .map(|row| {
                preview_column.map_or_else(
                    || row.to_string(),
                    |column| row.chars().take(column).collect::<String>(),
                )
            })
            .take_while(|r| {
                !rule(r)
                    && !footer(r)
                    && !r.contains("Chat about this")
                    && !r.trim().starts_with('›')
            })
            .filter(|r| r.trim() != "Next" && !r.contains('│'))
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if !extra.is_empty() {
            if !description.is_empty() {
                description.push('\n');
            }
            description.push_str(&extra);
        }
        p.options.push(PromptOption {
            id: option.number,
            label: raw_label.to_owned(),
            description,
            preview: None,
            key: (!p.choose_with_cursor)
                .then(|| {
                    u8::try_from(option.number)
                        .ok()
                        .filter(|n| (1..=9).contains(n))
                })
                .flatten(),
            selected: rows[*at].contains("[✔]")
                || rows[*at].contains("[✓]")
                || rows[*at].contains("[x]")
                || rows[*at].contains('☑'),
            cursor: option.cursor,
            role,
        });
    }
    if p.choose_with_cursor
        && let Some(row) = rows
            .iter()
            .find(|row| row.trim().trim_start_matches(CURSORS).trim() == "Chat about this")
    {
        let cursor = row.trim_start().starts_with(CURSORS);
        if cursor {
            for option in &mut p.options {
                option.cursor = false;
            }
        }
        p.options.push(PromptOption {
            id: p.options.len() as u32 + 1,
            label: "Chat about this".into(),
            description: String::new(),
            preview: None,
            key: None,
            selected: false,
            cursor,
            role: OptionRole::Chat,
        });
    }
    if notes {
        p.input_mode = InputMode::Notes;
    }
    if matches!(p.kind, Kind::Question | Kind::MultiSelect)
        && rows.last().is_some_and(|r| r.contains("ctrl+g to edit"))
    {
        p.input_mode = InputMode::Text;
        if let Some(o) = p.options.iter_mut().find(|o| o.cursor) {
            o.role = OptionRole::FreeText;
            p.text = (!o.label.starts_with("Type something")).then(|| o.label.clone());
        }
    }
    let preview = rows[first..]
        .iter()
        .filter_map(|r| r.find('│').map(|i| r[i..].trim_matches(['│', ' '])))
        .collect::<Vec<_>>()
        .join("\n");
    if !preview.is_empty()
        && let Some(o) = p
            .options
            .iter_mut()
            .find(|o| o.cursor && o.role == OptionRole::Answer)
    {
        o.preview = Some(preview);
    }
    if let Some(at) = header {
        let subject_start = if ambiguous_permission { 0 } else { at };
        let subject_rows = rows[subject_start..first]
            .iter()
            .map(|r| r.trim_end().to_string())
            .collect::<Vec<_>>();
        let mut subject = PermissionSubject {
            rows: subject_rows,
            ..Default::default()
        };
        let heading = permission_heading(rows[at]);
        let rules: Vec<_> = (at + 1..first).filter(|i| rule(rows[*i])).collect();
        let payload = if rules.len() >= 2 {
            Some(body(&rows[rules[0] + 1..rules[1]]))
        } else {
            None
        };
        if heading == "Bash command" {
            subject.command = payload.clone();
        }
        if heading.contains("run the following command") {
            subject.command = rows[at..first]
                .iter()
                .filter_map(|r| r.trim().strip_prefix("$ "))
                .next()
                .map(str::to_owned);
        }
        if matches!(heading, "Edit file" | "Create file") {
            subject.file = rows.get(at + 1).map(|r| r.trim().to_string());
            subject.diff = payload.clone();
        }
        if heading == "Tool use" {
            subject.tool = rows.get(at + 1).map(|r| r.trim().to_string());
            subject.arguments = payload;
        }
        p.permission = Some(subject);
        let boundary = if matches!(
            heading,
            "Bash command" | "Create file" | "Edit file" | "Tool use"
        ) {
            rules.len() >= 2
        } else {
            p.permission.as_ref().is_some_and(|s| s.command.is_some())
        };
        if boundary
            && !p
                .permission
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .any(|r| clipped(r))
        {
            p.answerability = Answerability::Supported;
        }
    } else if p.kind == Kind::Plan {
        p.plan_path = rows
            .last()
            .filter(|row| row.trim().starts_with("ctrl+g to edit"))
            .and_then(|row| row.rsplit_once(" · "))
            .map(|(_, path)| path.trim().to_string());
        if let Some(at) = rows[..first].iter().position(|r| *r == "• Proposed Plan") {
            let question = plan.unwrap_or(first);
            let end = (at + 1..question)
                .rev()
                .find(|i| !rows[*i].trim().is_empty())
                .filter(|i| rows[*i].trim().starts_with("Worked for "))
                .unwrap_or(question);
            p.plan = Some(body(&rows[at + 1..end]));
            p.answerability = Answerability::Supported;
        } else {
            let rules: Vec<_> = (0..first)
                .filter(|i| rows[*i].trim().starts_with("╌╌╌"))
                .collect();
            let opening = (0..first).find(|i| {
                rows[*i].trim() == "Ready to code?"
                    && rows
                        .get(i + 1)
                        .is_some_and(|r| r.trim() == "Here is Claude's plan:")
                    && rows.get(i + 2).is_some_and(|r| r.trim().starts_with("╌╌╌"))
            });
            if rules.len() == 2 && opening.is_some_and(|at| rules[0] == at + 2) {
                p.plan = Some(body(&rows[rules[0] + 1..rules[1]]));
                p.answerability = Answerability::Supported;
            } else if p.plan_path.is_some()
                && p.question.starts_with("Claude has written up a plan")
                && let [end] = rules[..]
            {
                p.plan = Some(body(&rows[..end]));
                p.clipped_start = true;
            }
        }
    } else if matches!(p.kind, Kind::Question | Kind::MultiSelect | Kind::Review)
        || p.question.starts_with("Select Model and Effort")
        || p.question.starts_with("Select Reasoning Level")
    {
        p.answerability = Answerability::Supported;
    }
    if let Some(identity) = agent {
        let agent = if *identity == AgentIdentity::Claude {
            crate::spawn::Agent::Claude
        } else {
            crate::spawn::Agent::Codex
        };
        let dialog = rows[start..]
            .iter()
            .map(|r| r.to_string())
            .collect::<Vec<_>>();
        match crate::spawn::verify::classify_screen(
            &dialog,
            agent,
            &crate::spawn::verify::Expect::Ready,
        ) {
            crate::spawn::verify::ScreenVerdict::TrustPrompt => p.kind = Kind::Trust,
            crate::spawn::verify::ScreenVerdict::BypassModal => p.kind = Kind::Bypass,
            _ => {}
        }
    }
    p.clipped = p.clipped_start
        || p.options
            .iter()
            .any(|o| o.role == OptionRole::Answer && clipped(&o.label))
        || clipped(&p.question)
        || p.plan.as_deref().is_some_and(clipped)
        || p.permission
            .as_ref()
            .is_some_and(|s| s.rows.iter().any(|r| clipped(r)));
    if p.clipped {
        p.answerability = Answerability::ViewOnly(
            if p.question.is_empty() && p.plan.is_none() {
                "Question text is not visible on screen"
            } else {
                "Only part of the prompt is visible"
            }
            .into(),
        );
    }
    if matches!(p.kind, Kind::Question | Kind::MultiSelect) && p.question.is_empty() {
        p.answerability = Answerability::ViewOnly("Question text is not visible on screen".into());
    }
    if tab_rows.len() > 1 && matches!(p.kind, Kind::Question | Kind::MultiSelect) {
        p.answerability = Answerability::ViewOnly("Ambiguous question dialog boundaries".into());
    }
    if ambiguous_permission {
        p.answerability = Answerability::ViewOnly("Ambiguous permission dialog boundaries".into());
    }
    p.refresh_fingerprint();
    Some(p)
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
