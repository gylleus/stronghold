use url::Url;

pub(super) fn url(raw: &str) -> String {
    let Ok(mut u) = Url::parse(raw) else {
        return "[invalid URL]".into();
    };
    if u.cannot_be_a_base() {
        return "[URL hidden]".into();
    }
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.set_query(None);
    u.set_fragment(None);
    u.to_string()
}

pub(super) fn text(raw: &str, secrets: &[String]) -> String {
    let mut safe = raw.to_owned();
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        if secret.chars().count() >= 8 {
            safe = safe.replace(secret, "[redacted]");
        } else {
            let boundary = |c: char| c.is_whitespace() || "\"'()[]{}=,;".contains(c);
            let mut next = String::new();
            let mut end = 0;
            for (at, _) in safe.match_indices(secret) {
                let after = at + secret.len();
                if safe[..at].chars().next_back().is_none_or(boundary)
                    && safe[after..].chars().next().is_none_or(boundary)
                {
                    next.push_str(&safe[end..at]);
                    next.push_str("[redacted]");
                    end = after;
                }
            }
            next.push_str(&safe[end..]);
            safe = next;
        }
    }
    safe.split_whitespace()
        .map(|word| {
            if word.contains("://") {
                let start = word.find("://").unwrap();
                let prefix = word[..start]
                    .rfind(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '.'))
                    .map_or(0, |p| p + 1);
                format!("{}{}", &word[..prefix], url(&word[prefix..]))
            } else {
                word.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(500)
        .collect()
}

pub(super) fn stderr(raw: &str, secrets: &[String]) -> String {
    raw.lines()
        .rev()
        .take(20)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            if [
                "authorization",
                "bearer ",
                "password",
                "secret",
                "api_key",
                "apikey",
                "token",
                "cookie",
            ]
            .iter()
            .any(|key| lower.contains(key))
            {
                "[credential-bearing line hidden]".into()
            } else {
                text(line, secrets)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn oauth_identity(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then(|| url.to_string())
}
