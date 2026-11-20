//! File targets in prose. Detection is lexical: never probe the filesystem while drawing.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Location {
    pub path: PathBuf,
    pub line: Option<usize>,
}

impl Location {
    pub fn resolve(value: &str, base: Option<&Path>) -> Option<Self> {
        let crate::links::Target::Local(path) = crate::links::resolve(value, base)? else {
            return None;
        };
        let decoded;
        let mut fragment_line = None;
        let text = if value
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
        {
            let url = url::Url::parse(value).ok()?;
            fragment_line = url
                .fragment()
                .and_then(|s| s.strip_prefix('L'))
                .and_then(|s| s.parse().ok());
            decoded = url.to_file_path().ok()?.to_str()?.to_owned();
            decoded.as_str()
        } else {
            decoded = percent_encoding::percent_decode_str(value)
                .decode_utf8()
                .ok()?
                .into_owned();
            decoded.as_str()
        };
        let mut numbers = text.rsplit(':');
        let last = numbers.next()?.parse::<usize>().ok();
        let previous = numbers.next().and_then(|s| s.parse::<usize>().ok());
        Some(Self {
            path,
            line: fragment_line
                .or(last.map(|n| previous.unwrap_or(n)))
                .filter(|n| *n > 0),
        })
    }

    pub fn url(&self) -> Option<String> {
        let mut url = url::Url::from_file_path(&self.path).ok()?;
        if let Some(line) = self.line {
            url.set_fragment(Some(&format!("L{line}")));
        }
        Some(url.into())
    }
}

pub fn explicit(value: &str) -> bool {
    value.starts_with('/')
        || value.starts_with("~/")
        || value
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("file://"))
}

/// Length of an absolute/home/file URL at a token boundary. Spaces require quotes,
/// backticks or a Markdown destination; bare whitespace ends a path, as in Orca.
pub fn path_len(text: &str, start: usize) -> Option<usize> {
    let rest = text.get(start..)?;
    if !explicit(rest) {
        return None;
    }
    let before = text[..start].chars().next_back();
    if before.is_some_and(|c| {
        !c.is_whitespace() && !matches!(c, '(' | '[' | '{' | '<' | '"' | '\'' | '`' | '=')
    }) {
        return None;
    }
    let quote = before.filter(|c| matches!(c, '"' | '\'' | '`' | '<'));
    let end_quote = quote.map(|c| if c == '<' { '>' } else { c });
    let end = rest
        .find(|c: char| {
            c == '\n'
                || c == '\r'
                || end_quote.map_or_else(
                    || c.is_whitespace() || matches!(c, '"' | '`' | '<' | '>' | '|'),
                    |q| c == q,
                )
        })
        .unwrap_or(rest.len());
    if end > 4096 {
        return None;
    }
    let candidate = if quote.is_some() {
        &rest[..end]
    } else {
        trim(&rest[..end])
    };
    if matches!(candidate, "/" | "~/") || candidate.starts_with("//") {
        return None;
    }
    Location::resolve(candidate, None).map(|_| candidate.len())
}

fn trim(mut text: &str) -> &str {
    loop {
        let next = crate::ui::chat::trim_url(text);
        if next.ends_with('}') && next.matches('}').count() > next.matches('{').count() {
            text = &next[..next.len() - 1];
        } else {
            return next;
        }
    }
}

pub fn ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if let Some(len) = path_len(text, i) {
            ranges.push(i..i + len);
            i += len;
        } else {
            i += text[i..].chars().next().unwrap().len_utf8();
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prose_punctuation_unicode_spaces_and_locations() {
        for (text, expected) in [
            (
                "See /tmp/report.md, then ~/notes.md:42.",
                vec!["/tmp/report.md", "~/notes.md:42"],
            ),
            ("('/tmp/My report.md:9')", vec!["/tmp/My report.md:9"]),
            (
                "`~/My notes/report.md` and \"/tmp/a b.txt\"",
                vec!["~/My notes/report.md", "/tmp/a b.txt"],
            ),
            (
                "(file:///tmp/a%20b.md:12),",
                vec!["file:///tmp/a%20b.md:12"],
            ),
            ("Report: /tmp/a_(b).md).", vec!["/tmp/a_(b).md"]),
            ("é {/tmp/räksmörgås.md},", vec!["/tmp/räksmörgås.md"]),
            (
                "https://example.com/a.md src/foo.rs a/b / ~/ //server/file",
                vec![],
            ),
            ("file://remote/tmp/a.md javascript:/tmp/a", vec![]),
        ] {
            assert_eq!(
                ranges(text)
                    .iter()
                    .map(|r| &text[r.clone()])
                    .collect::<Vec<_>>(),
                expected,
                "{text}"
            );
        }
    }

    #[test]
    fn locations_round_trip_without_losing_line_or_spaces() {
        for target in [
            "/tmp/a b.md:12",
            "file:///tmp/a%20b.md:12:3",
            "file:///tmp/a%20b.md#L12",
        ] {
            let location = Location::resolve(target, None).unwrap();
            assert_eq!(location.path, Path::new("/tmp/a b.md"));
            assert_eq!(location.line, Some(12));
            assert_eq!(
                Location::resolve(&location.url().unwrap(), None),
                Some(location)
            );
        }
        let colon_name = Location::resolve("/tmp/report:12:draft.md", None).unwrap();
        assert_eq!(colon_name.path, Path::new("/tmp/report:12:draft.md"));
        assert_eq!(colon_name.line, None);
        assert_eq!(
            Location::resolve("../next.md:3", Some(Path::new("/tmp/reports")))
                .unwrap()
                .path,
            Path::new("/tmp/reports/../next.md")
        );
    }
}
