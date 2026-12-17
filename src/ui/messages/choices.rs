//! Prose choices reuse the terminal's numbered-option lexer, without treating
//! prose as a live terminal menu. Ambiguous text remains completely intact.
#[derive(Debug, PartialEq)]
pub struct Choices {
    pub question: String,
    pub options: Vec<String>,
}

pub fn parse(text: &str) -> Option<Choices> {
    if text.contains("```") {
        return None;
    }
    let mut starts = Vec::new();
    for (i, c) in text.char_indices() {
        if c.is_ascii_digit()
            && (i == 0 || text[..i].ends_with(char::is_whitespace))
            && crate::detect::parse_option(&text[i..]).is_some()
        {
            starts.push(i);
        }
    }
    if starts.len() < 2 || starts.len() > 9 {
        return None;
    }
    let first = starts[0];
    let prefix = &text[..first];
    if !prefix.trim_end().ends_with('?') && !prefix.ends_with('\n') && !prefix.trim().is_empty() {
        return None;
    }
    let mut options = Vec::new();
    for (i, start) in starts.iter().copied().enumerate() {
        let raw = text[start..starts.get(i + 1).copied().unwrap_or(text.len())].trim();
        if raw.contains('\n') {
            return None;
        }
        let option = crate::detect::parse_option(raw)?;
        // The screen lexer drops descriptions after double spaces. Prose may not.
        let full_label = raw.split_once(['.', ')'])?.1.trim();
        if option.number != i as u32 + 1 || option.label != full_label {
            return None;
        }
        options.push(format!("{}. {}", option.number, option.label));
    }
    Some(Choices {
        question: prefix.trim().into(),
        options,
    })
}
