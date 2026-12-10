//! Limits on text agents send {user} through MCP tools: short lines, and no commit hashes or
//! internal ids.

/// Size limits for one agent-written field.
pub struct Limit {
    pub field: &'static str,
    pub tool: &'static str,
    /// Max non-blank lines.
    pub lines: usize,
    /// Characters per line.
    pub line: usize,
    /// Characters, newlines included, as a schema `maxLength` counts.
    pub total: usize,
    /// How to fix an over-long text.
    pub fix: &'static str,
}

pub const REPORT: Limit = Limit {
    field: "summary",
    tool: "report_to_karl",
    lines: 4,
    line: 100,
    total: 300,
    fix: "Use a headline and at most 3 short lines, and link the rest",
};
pub const NOTIFY_TITLE: Limit = Limit {
    field: "title",
    tool: "notify",
    lines: 1,
    line: 80,
    total: 80,
    fix: "Say what {user} must do and put the rest in message",
};
pub const NOTIFY_MESSAGE: Limit = Limit {
    field: "message",
    tool: "notify",
    lines: 3,
    line: 200,
    total: 200,
    fix: "Keep what {user} needs to act and link the rest",
};
pub const ASK_QUESTION: Limit = Limit {
    field: "question",
    tool: "ask_user",
    lines: 1,
    line: 150,
    total: 150,
    fix: "Ask one question and put the options in context",
};
pub const ASK_CONTEXT: Limit = Limit {
    field: "context",
    tool: "ask_user",
    lines: 4,
    line: 300,
    total: 300,
    fix: "Give numbered options with your recommendation and link the rest",
};
pub const STATUS: Limit = Limit {
    field: "summary",
    tool: "set_status",
    lines: 2,
    line: 160,
    total: 160,
    fix: "Say what you are doing now and what you wait on",
};

impl Limit {
    /// The error says what broke, by how much, and how to fix it.
    pub fn check(&self, raw: &str) -> Result<(), String> {
        let text = raw.trim();
        let lines: Vec<usize> = text
            .lines()
            .map(|l| l.trim().chars().count())
            .filter(|&n| n > 0)
            .collect();
        let over = |n: usize, max: usize, unit: &str| {
            format!(
                "The {} is {n} {unit}; keep it to {max}. {}, then call {} again.",
                self.field, self.fix, self.tool
            )
        };
        if lines.len() > self.lines {
            return Err(over(lines.len(), self.lines, "lines"));
        }
        let total = raw.chars().count();
        if total > self.total {
            return Err(over(total, self.total, "characters"));
        }
        if let Some((i, &n)) = lines.iter().enumerate().find(|(_, n)| **n > self.line) {
            return Err(if i == 0 {
                format!(
                    "Headline is {n} characters; keep line 1 to {} (about 15 words) and lead with \
                     what {{user}} must do. Move details into ≤3 short lines or the linked doc, \
                     then call {} again.",
                    self.line, self.tool
                )
            } else {
                format!(
                    "Line {} is {n} characters; keep each line to {}. Move details into the \
                     linked doc, then call {} again.",
                    i + 1,
                    self.line,
                    self.tool
                )
            });
        }
        let hits = jargon(text);
        if hits.is_empty() {
            return Ok(());
        }
        let list: Vec<String> = hits
            .iter()
            .map(|(token, why)| format!("\"{token}\" ({why})"))
            .collect();
        let (it, carries) = if hits.len() == 1 {
            ("it", "carries it")
        } else {
            ("them", "carries them")
        };
        Err(format!(
            "Remove {}: {{user}} doesn't need {it} to act; the link {carries}.",
            list.join(" and ")
        ))
    }
}

/// Lowercase, single-spaced, without trailing punctuation.
pub fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace())
        .to_owned()
}

const ID_PREFIXES: [&str; 9] = [
    "term_",
    "term:",
    "dispatch:",
    "dispatch_",
    "gate_",
    "msg_",
    "run_",
    "task_",
    "sub:",
];
const URL_SCHEMES: [&str; 3] = ["http://", "https://", "file://"];

/// Hash-, UUID- and id-like tokens outside URLs and file paths, with why each is flagged.
fn jargon(text: &str) -> Vec<(&str, &'static str)> {
    let mut hits = Vec::new();
    for chunk in text.split_whitespace() {
        let bare = chunk.trim_start_matches(['(', '<', '[', '`', '"', '\'']);
        if ["/", "~/", "./", "../"].iter().any(|p| bare.starts_with(p)) {
            continue;
        }
        let url = URL_SCHEMES.iter().filter_map(|s| chunk.find(s)).min();
        let s = &chunk[..url.unwrap_or(chunk.len())];
        let b = s.as_bytes();
        let mut i = 0;
        // `i` only ever stops at the start of an ASCII-alphanumeric word.
        while i < b.len() {
            if !b[i].is_ascii_alphanumeric() {
                i += 1;
                continue;
            }
            let word = i + run(&b[i..], u8::is_ascii_alphanumeric);
            let hit = if let Some(end) = id_len(&b[i..]) {
                Some((i + end, "looks like an internal id"))
            } else if is_uuid(&b[i..]) {
                Some((i + 36, "looks like a UUID"))
            } else {
                is_hash(&b[i..word]).then_some((word, "looks like a commit hash"))
            };
            match hit {
                Some((end, why)) => {
                    hits.push((&s[i..end], why));
                    i = end;
                }
                None => i = word,
            }
        }
    }
    hits
}

fn run(b: &[u8], pred: fn(&u8) -> bool) -> usize {
    b.iter().take_while(|c| pred(c)).count()
}

/// An id prefix, then 6+ alphanumerics with a digit (so tool names such as `run_lorekeeper`
/// pass); the length covers any `-_:` tail such as a handle's UUID.
fn id_len(b: &[u8]) -> Option<usize> {
    ID_PREFIXES.iter().find_map(|p| {
        let rest = b.strip_prefix(p.as_bytes())?;
        let n = run(rest, u8::is_ascii_alphanumeric);
        (n >= 6 && rest[..n].iter().any(u8::is_ascii_digit)).then(|| {
            p.len()
                + n
                + run(&rest[n..], |c| {
                    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':')
                })
        })
    })
}

fn is_uuid(b: &[u8]) -> bool {
    let mut i = 0;
    for (k, len) in [8, 4, 4, 4, 12].into_iter().enumerate() {
        if k > 0 {
            if b.get(i) != Some(&b'-') {
                return false;
            }
            i += 1;
        }
        if !b
            .get(i..i + len)
            .is_some_and(|g| g.iter().all(u8::is_ascii_hexdigit))
        {
            return false;
        }
        i += len;
    }
    !b.get(i).is_some_and(u8::is_ascii_alphanumeric)
}

/// 7–40 lowercase hex digits with at least one digit and one letter, as git prints a SHA.
fn is_hash(word: &[u8]) -> bool {
    (7..=40).contains(&word.len())
        && word.iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        && word.iter().any(u8::is_ascii_digit)
        && word.iter().any(u8::is_ascii_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: usize) -> String {
        "x".repeat(n)
    }

    #[test]
    fn every_limit_holds_at_its_boundary_and_breaks_one_over() {
        for limit in [
            &REPORT,
            &NOTIFY_TITLE,
            &NOTIFY_MESSAGE,
            &ASK_QUESTION,
            &ASK_CONTEXT,
            &STATUS,
        ] {
            let name = format!("{} {}", limit.tool, limit.field);
            assert!(limit.check(&line(limit.line)).is_ok(), "{name}");
            let err = limit.check(&line(limit.line + 1)).unwrap_err();
            assert!(
                err.contains(&format!("{} characters", limit.line + 1)),
                "{name}: {err}"
            );
            assert!(err.contains(limit.tool), "{name}: {err}");

            let at = vec!["x"; limit.lines].join("\n");
            assert!(limit.check(&at).is_ok(), "{name}");
            let over = vec!["x"; limit.lines + 1].join("\n");
            let err = limit.check(&over).unwrap_err();
            assert!(
                err.contains(&format!("is {} lines", limit.lines + 1)),
                "{name}: {err}"
            );
            assert!(limit.check(&at.replace('\n', "\n\n  \n")).is_ok(), "{name}");
        }
    }

    #[test]
    fn report_total_counts_every_character_up_to_300() {
        let summary = |last: usize| [line(100), line(99), line(last)].join("\n");
        assert_eq!(summary(98).chars().count(), 299);
        assert!(REPORT.check(&summary(99)).is_ok());
        // Counted as the schema's maxLength counts: surrounding whitespace too.
        assert!(REPORT.check(&format!("{} ", summary(99))).is_err());
        let err = REPORT.check(&summary(100)).unwrap_err();
        assert!(
            err.starts_with("The summary is 301 characters; keep it to 300."),
            "{err}"
        );
    }

    #[test]
    fn long_headline_and_long_detail_lines_say_how_to_fix_them() {
        let err = REPORT.check(&format!("{}\n- ok", line(142))).unwrap_err();
        assert_eq!(
            err,
            "Headline is 142 characters; keep line 1 to 100 (about 15 words) and lead with what \
             {user} must do. Move details into ≤3 short lines or the linked doc, then call \
             report_to_karl again."
        );
        let err = REPORT
            .check(&format!("PR ready\n- ok\n- {}", line(99)))
            .unwrap_err();
        assert!(
            err.starts_with("Line 3 is 101 characters; keep each line to 100."),
            "{err}"
        );
        assert!(
            REPORT
                .check(&format!("PR ready\n- ok\n- {}", line(98)))
                .is_ok()
        );
    }

    #[test]
    fn hashes_uuids_and_internal_ids_are_rejected() {
        for (text, token, what) in [
            ("CI green at e84e836.", "e84e836", "a commit hash"),
            ("ready at 311d28a0f05f", "311d28a0f05f", "a commit hash"),
            (
                "id 550e8400-e29b-41d4-a716-446655440000 failed",
                "550e8400-e29b-41d4-a716-446655440000",
                "a UUID",
            ),
            (
                "Waiting on gate_4f7fe513036f",
                "gate_4f7fe513036f",
                "an internal id",
            ),
            (
                "(term_d3326e27) is stuck",
                "term_d3326e27",
                "an internal id",
            ),
            (
                "run_4aacfeb73635 done",
                "run_4aacfeb73635",
                "an internal id",
            ),
            (
                "worker term_0c5b615f-ca84-4f5c-96a4-8af49477ff0f",
                "term_0c5b615f-ca84-4f5c-96a4-8af49477ff0f",
                "an internal id",
            ),
            (
                "node dispatch:abc123def",
                "dispatch:abc123def",
                "an internal id",
            ),
            ("from sub:a1b2c3d4", "sub:a1b2c3d4", "an internal id"),
        ] {
            assert_eq!(
                REPORT.check(text).unwrap_err(),
                format!(
                    "Remove \"{token}\" (looks like {what}): {{user}} doesn't need it to act; \
                     the link carries it."
                ),
                "{text}"
            );
        }
        let err = STATUS
            .check("Rebased on e84e836; waiting on task_6a700f17069a")
            .unwrap_err();
        assert_eq!(
            err,
            "Remove \"e84e836\" (looks like a commit hash) and \"task_6a700f17069a\" (looks like \
             an internal id): {user} doesn't need them to act; the link carries them."
        );
    }

    #[test]
    fn versions_dates_numbers_tickets_words_and_urls_pass() {
        for text in [
            "Shipped v0.1.52 on 2026-12-10",
            "PR #15911 is ready",
            "ACME-4483 still In Progress; bead myr-uiq4.1 and myr-96y9",
            "deadbeef cafe facade 1234567 Dec2026 E84E836",
            "Merge https://github.com/o/r/commit/311d28a0f05f now?",
            "See (https://example.com/runs/run_4aacfeb73635) and file:///tmp/e84e836.md",
            "Review in ~/reports/pr-e84e836.md and (/tmp/run_4aacfeb73635/log)",
            "Ran run_lorekeeper and task_update; terminal_count is 12",
            "Slack <@U0ACME0001> in C0ACME0001 at 1791300000.000001",
        ] {
            assert_eq!(REPORT.check(text), Ok(()), "{text}");
        }
        // 41 hex characters is past a SHA-1.
        assert!(REPORT.check(&format!("{}1", "a".repeat(40))).is_ok());
    }

    #[test]
    fn normalized_ignores_case_spacing_and_trailing_punctuation() {
        assert_eq!(
            normalized("  PR   ready:\n new columns.  "),
            "pr ready: new columns"
        );
        assert_eq!(normalized("Done!!"), normalized("done"));
        assert_ne!(normalized("Done, merged"), normalized("Done"));
    }
}
