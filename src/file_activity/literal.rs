//! A literal-only decoder, not a JavaScript interpreter.
use serde_json::Value;

pub(super) fn value(source: &str) -> Option<Value> {
    let mut json = String::new();
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '\'' | '"') {
            let quote = c;
            let mut string = String::new();
            loop {
                match chars.next()? {
                    c if c == quote => break,
                    '\\' => string.push(match chars.next()? {
                        '\'' => '\'',
                        '"' => '"',
                        '\\' => '\\',
                        '/' => '/',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'u' => {
                            let hex: String = chars.by_ref().take(4).collect();
                            if hex.len() != 4 {
                                return None;
                            }
                            char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
                        }
                        _ => return None,
                    }),
                    '\n' | '\r' => return None,
                    c => string.push(c),
                }
            }
            json.push_str(&serde_json::to_string(&string).ok()?);
        } else if c.is_ascii_alphabetic() || c == '_' {
            let mut word = String::from(c);
            while chars
                .peek()
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
            {
                word.push(chars.next()?);
            }
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
            if chars.peek() == Some(&':') {
                json.push_str(&serde_json::to_string(&word).ok()?);
            } else if matches!(word.as_str(), "true" | "false" | "null") {
                json.push_str(&word);
            } else {
                return None;
            }
        } else {
            json.push(c);
        }
    }
    serde_json::from_str(&json).ok()
}
