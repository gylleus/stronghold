//! Recognise a whole, literal read-only shell chain. Never execute or guess at a
//! mixed chain: one unknown stage makes the entire operation opaque.
use super::Kind;

pub(super) fn classify(command: &str) -> Option<Kind> {
    let mut stages = Vec::new();
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '$' | '`' | '>' | '<' | '(' | ')') {
            return None;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else {
                word.push(c);
            }
        } else {
            match c {
                '\'' | '"' => quote = Some(c),
                '\\' => {
                    word.push(chars.next()?);
                }
                ';' | '\n' | '|' | '&' => {
                    if c == '&' && chars.next() != Some('&') {
                        return None;
                    }
                    if c == '|' && chars.peek() == Some(&'|') {
                        return None;
                    }
                    if !word.is_empty() {
                        words.push(std::mem::take(&mut word));
                    }
                    if words.is_empty() {
                        return None;
                    }
                    stages.push(std::mem::take(&mut words));
                }
                c if c.is_whitespace() => {
                    if !word.is_empty() {
                        words.push(std::mem::take(&mut word));
                    }
                }
                c => word.push(c),
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if !word.is_empty() {
        words.push(word);
    }
    if !words.is_empty() {
        stages.push(words);
    }
    if stages.is_empty() {
        return None;
    }
    let mut kind = Kind::Read;
    for words in stages {
        let program = words[0].rsplit('/').next()?;
        let args = &words[1..];
        let current = match program {
            "cat" | "head" | "tail" | "wc" | "cut" => Kind::Read,
            "sort"
                if !args.iter().any(|s| {
                    (s.starts_with('-') && !s.starts_with("--") && s.contains('o'))
                        || s.starts_with("--output")
                        || s.starts_with("--compress-program")
                }) =>
            {
                Kind::Read
            }
            "sed"
                if args.len() >= 2
                    && args[0] == "-n"
                    && args[1].ends_with('p')
                    && args[1][..args[1].len() - 1]
                        .chars()
                        .all(|c| c.is_ascii_digit() || c == ',')
                    && args[2..].iter().all(|arg| !arg.starts_with('-')) =>
            {
                Kind::Read
            }
            "rg" | "grep" if !args.iter().any(|s| s.starts_with("--pre")) => Kind::Search,
            "ls" | "tree"
                if !args
                    .iter()
                    .any(|s| s.starts_with('-') && !s.starts_with("--") && s.contains('o')) =>
            {
                Kind::Search
            }
            "find" | "fd"
                if !args.iter().any(|s| {
                    matches!(
                        s.as_str(),
                        "-exec"
                            | "-execdir"
                            | "-delete"
                            | "-ok"
                            | "-okdir"
                            | "-fprint"
                            | "-fprint0"
                            | "-fprintf"
                            | "-fls"
                            | "-x"
                            | "-X"
                            | "--exec"
                            | "--exec-batch"
                    ) || s.starts_with("--exec=")
                        || s.starts_with("--exec-batch=")
                        || (program == "fd"
                            && s.starts_with('-')
                            && !s.starts_with("--")
                            && (s.contains('x') || s.contains('X')))
                }) =>
            {
                Kind::Search
            }
            _ => return None,
        };
        kind = kind.max(current);
    }
    Some(kind)
}
