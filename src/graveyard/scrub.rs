//! Masks token-shaped secrets in text taken from a transcript. Each match keeps its prefix and
//! two more characters, and the rest becomes `***`. A PEM private key keeps only its header,
//! and a password in a URL is masked whole. Matches start anywhere, even mid-word, as in a
//! URL-encoded `%3Dghp_…`.

/// Characters of the secret kept after its prefix.
const KEEP: usize = 2;
const MASK: &str = "***";

/// A secret that starts with a fixed prefix.
struct Shape {
    prefix: &'static str,
    /// Shortest body (after the prefix) that counts as a secret.
    min_body: usize,
    body: fn(u8) -> bool,
    /// The body must hold a digit, which keeps kebab-case prose such as `sk-learn-compatible`
    /// out.
    digit: bool,
}

const fn shape(prefix: &'static str, min_body: usize, body: fn(u8) -> bool) -> Shape {
    Shape {
        prefix,
        min_body,
        body,
        digit: false,
    }
}

const fn with_digit(prefix: &'static str, min_body: usize, body: fn(u8) -> bool) -> Shape {
    Shape {
        digit: true,
        ..shape(prefix, min_body, body)
    }
}

fn word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}
fn upper(b: u8) -> bool {
    b.is_ascii_uppercase() || b.is_ascii_digit()
}
fn dotted(b: u8) -> bool {
    word(b) || b == b'.'
}
fn bearer(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b)
}

/// Longer prefixes first, so `sk-ant-` wins over `sk-`.
const SHAPES: &[Shape] = &[
    shape("github_pat_", 10, word),
    shape("ghp_", 10, word),
    shape("gho_", 10, word),
    shape("ghu_", 10, word),
    shape("ghs_", 10, word),
    shape("ghr_", 10, word),
    shape("xoxa-", 10, word),
    shape("xoxb-", 10, word),
    shape("xoxc-", 10, word),
    shape("xoxd-", 10, word),
    shape("xoxe-", 10, word),
    shape("xoxp-", 10, word),
    shape("xoxr-", 10, word),
    shape("xoxs-", 10, word),
    shape("xapp-", 10, word),
    shape("glpat-", 16, word),
    shape("lin_api_", 20, word),
    with_digit("npm_", 20, word),
    shape("sk_live_", 16, word),
    shape("sk_test_", 16, word),
    shape("rk_live_", 16, word),
    shape("rk_test_", 16, word),
    with_digit("sk-ant-", 20, word),
    with_digit("sk-", 20, word),
    with_digit("ya29.", 20, dotted),
    shape("AKIA", 16, upper),
    shape("ASIA", 16, upper),
    shape("AIza", 30, word),
    shape("eyJ", 16, dotted),
];

/// `text` with every token-shaped secret masked.
pub fn scrub(text: &str) -> String {
    let text = &mask_url_credentials(&mask_private_keys(text));
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        match secret_at(bytes, i) {
            Some((keep, end)) => {
                // Every byte of a match is ASCII, so both ends are char boundaries.
                out.push_str(&text[copied..keep]);
                out.push_str(MASK);
                copied = end;
                i = end;
            }
            None => i += 1,
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// For a secret starting at `i`: the end of the part kept in clear, and the end of the secret.
fn secret_at(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    let rest = &bytes[i..];
    if let Some(found) = bearer_at(rest) {
        return Some((i + found.0, i + found.1));
    }
    let shape = SHAPES
        .iter()
        .find(|s| rest.starts_with(s.prefix.as_bytes()))?;
    let start = shape.prefix.len();
    let mut end = start
        + rest[start..]
            .iter()
            .take_while(|b| (shape.body)(**b))
            .count();
    // A full stop after a token ends the sentence, not the token.
    while end > start && rest[end - 1] == b'.' {
        end -= 1;
    }
    let body = &rest[start..end];
    if shape.prefix == "eyJ" {
        let segments = rest[..end].split(|b| *b == b'.');
        if segments.clone().count() < 3 || segments.clone().any(|s| s.len() < 4) {
            return None;
        }
    }
    let digit_ok = !shape.digit || body.iter().any(u8::is_ascii_digit);
    (body.len() >= shape.min_body && digit_ok).then_some((i + start + KEEP, i + end))
}

/// `Bearer <token>`, any case, where the token is at least 20 characters with a digit.
fn bearer_at(rest: &[u8]) -> Option<(usize, usize)> {
    const WORD: &[u8] = b"bearer";
    if rest.len() <= WORD.len() || !rest[..WORD.len()].eq_ignore_ascii_case(WORD) {
        return None;
    }
    let gap = rest[WORD.len()..]
        .iter()
        .take_while(|b| **b == b' ' || **b == b'\t')
        .count();
    let start = WORD.len() + gap;
    let token = &rest[start..];
    let len = token.iter().take_while(|b| bearer(**b)).count();
    let shaped = len >= 20 && token[..len].iter().any(u8::is_ascii_digit);
    (gap > 0 && shaped).then_some((start + KEEP, start + len))
}

/// Replaces each `-----BEGIN … PRIVATE KEY-----` block, through its END line, with its header
/// and `***`.
fn mask_private_keys(text: &str) -> String {
    const BEGIN: &str = "-----BEGIN ";
    const DASHES: &str = "-----";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(BEGIN) {
        let after = start + BEGIN.len();
        let Some(header_end) = rest[after..].find(DASHES).map(|i| after + i + DASHES.len()) else {
            break;
        };
        let header = &rest[start..header_end];
        if !header.contains("PRIVATE KEY") {
            out.push_str(&rest[..header_end]);
            rest = &rest[header_end..];
            continue;
        }
        let end = rest[header_end..]
            .find("-----END ")
            .and_then(|i| {
                let from = header_end + i + "-----END ".len();
                rest[from..].find(DASHES).map(|j| from + j + DASHES.len())
            })
            .unwrap_or(rest.len());
        out.push_str(&rest[..header_end]);
        out.push_str(MASK);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Masks the password in `scheme://user:password@host`.
fn mask_url_credentials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("://") {
        let start = i + "://".len();
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let end = tail
            .find(|c: char| c == '/' || c.is_whitespace() || "\"'<>`".contains(c))
            .unwrap_or(tail.len());
        let authority = &tail[..end];
        let password = authority
            .rfind('@')
            .and_then(|at| Some((authority[..at].find(':')?, at)))
            .filter(|(colon, at)| *at > colon + 1);
        match password {
            Some((colon, at)) => {
                out.push_str(&authority[..=colon]);
                out.push_str(MASK);
                out.push_str(&authority[at..]);
            }
            None => out.push_str(authority),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::scrub;

    #[test]
    fn masks_each_token_shape_keeping_a_short_prefix() {
        let cases = [
            (
                "token ghp_abcdefghijklmnopqrstuvwxyz0123456789 ok",
                "token ghp_ab*** ok",
            ),
            ("gho_ABCDEFGHIJKLMNOP", "gho_AB***"),
            (
                "github_pat_11ABCDEFG0123456789_abcdefXYZ",
                "github_pat_11***",
            ),
            (
                "slack xoxb-1234567890-abcdefghij end",
                "slack xoxb-12*** end",
            ),
            ("xoxp-0000000000-1111111111", "xoxp-00***"),
            ("xoxs-abcdefghijkl", "xoxs-ab***"),
            ("xoxe-1-abcdefghijkl", "xoxe-1-***"),
            ("xoxc-0000000000-abc", "xoxc-00***"),
            ("xoxd-abcdefghijkl", "xoxd-ab***"),
            ("xapp-1-A0000000000-1111", "xapp-1-***"),
            ("glpat-abcdefghijklmnopqrst", "glpat-ab***"),
            ("key=sk-proj-abc123defghijklmnopqrstu", "key=sk-pr***"),
            ("sk-ant-api03-abcdefghijklmnopqrstu", "sk-ant-ap***"),
            ("sk_live_51Habcdefghijklmnop", "sk_live_51***"),
            ("rk_live_51Habcdefghijklmnop", "rk_live_51***"),
            ("npm_abcdefghij0123456789abcdefghij", "npm_ab***"),
            ("lin_api_abcdefghijklmnopqrstuvwxyz", "lin_api_ab***"),
            ("ya29.a0AfH6SMBxyz0123456789abcdef.", "ya29.a0***."),
            ("aws AKIAABCDEFGHIJKLMNOP.", "aws AKIAAB***."),
            ("ASIAABCDEFGHIJKLMNOP", "ASIAAB***"),
            ("AIzaSyA-abcdefghijklmnopqrstuvwxyz0123", "AIzaSy***"),
            (
                "Authorization: Bearer abc123.def-ghi_jkl.mno",
                "Authorization: Bearer ab***",
            ),
            (
                "authorization: bearer  tok3n-value-xyz0-abcd",
                "authorization: bearer  to***",
            ),
            (
                "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl.",
                "jwt eyJhb***.",
            ),
            (
                "url?t%3Dghp_abcdefghijklmnopqrstuvwxyz0123456789",
                "url?t%3Dghp_ab***",
            ),
            (
                "git clone https://bot:hunter2secret@example.com/a.git",
                "git clone https://bot:***@example.com/a.git",
            ),
            (
                "postgres://app:pw@db:5432/x",
                "postgres://app:***@db:5432/x",
            ),
        ];
        for (input, want) in cases {
            assert_eq!(scrub(input), want, "{input}");
        }
    }

    #[test]
    fn leaves_lookalikes_alone() {
        for text in [
            "a task-runner and a desk-lamp",
            "sk-learn is a library",
            "a sk-learn-compatible-estimator-wrapper",
            "ghp_short",
            "AKIA lowercase akiaabcdefghijklmnop",
            "the bearer of bad news",
            "send a bearer token with bearer credentials",
            "Bearer authentication-header-value",
            "eyJust.one.dot",
            "eyJhbGciOiJIUzI1NiJ9 has no dots",
            "eyJa.b.c is not a jwt",
            "xoxb-",
            "npm_config_cache",
            "https://user@example.com and https://example.com:8080/x",
            "café ghp_ täst",
        ] {
            assert_eq!(scrub(text), text);
        }
    }

    #[test]
    fn private_key_blocks_keep_only_their_header() {
        let key = "a\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaA\n-----END OPENSSH PRIVATE KEY-----\nz";
        assert_eq!(scrub(key), "a\n-----BEGIN OPENSSH PRIVATE KEY-----***\nz");
        let cert = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----";
        assert_eq!(scrub(cert), cert);
        assert_eq!(
            scrub("-----BEGIN RSA PRIVATE KEY-----\ncut off"),
            "-----BEGIN RSA PRIVATE KEY-----***"
        );
    }

    #[test]
    fn keeps_surrounding_unicode_and_masks_every_match() {
        assert_eq!(
            scrub("é ghp_abcdefghijklmnop ü sk-abcdefghij0123456789 ✓"),
            "é ghp_ab*** ü sk-ab*** ✓"
        );
    }
}
