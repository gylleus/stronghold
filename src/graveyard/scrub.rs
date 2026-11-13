//! Masks token-shaped secrets in text taken from a transcript. Each match keeps its prefix and
//! two more characters, and the rest becomes `***`. A PEM private key keeps only its header.

/// Characters of the secret kept after its prefix.
const KEEP: usize = 2;
const MASK: &str = "***";

/// A secret that starts with a fixed prefix.
struct Shape {
    prefix: &'static str,
    /// Shortest body (after the prefix) that counts as a secret.
    min_body: usize,
    body: fn(u8) -> bool,
}

fn word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}
fn upper(b: u8) -> bool {
    b.is_ascii_uppercase() || b.is_ascii_digit()
}
fn jwt(b: u8) -> bool {
    word(b) || b == b'.'
}
fn bearer(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b)
}

/// Longer prefixes first, so `sk-ant-` wins over `sk-`.
const SHAPES: &[Shape] = &[
    Shape {
        prefix: "github_pat_",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "ghp_",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "gho_",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "ghu_",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "ghs_",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "ghr_",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "xoxa-",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "xoxb-",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "xoxp-",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "xoxr-",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "xoxs-",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "xapp-",
        min_body: 10,
        body: word,
    },
    Shape {
        prefix: "glpat-",
        min_body: 16,
        body: word,
    },
    Shape {
        prefix: "sk-ant-",
        min_body: 16,
        body: word,
    },
    Shape {
        prefix: "sk-",
        min_body: 16,
        body: word,
    },
    Shape {
        prefix: "AKIA",
        min_body: 16,
        body: upper,
    },
    Shape {
        prefix: "ASIA",
        min_body: 16,
        body: upper,
    },
    Shape {
        prefix: "AIza",
        min_body: 30,
        body: word,
    },
    Shape {
        prefix: "eyJ",
        min_body: 16,
        body: jwt,
    },
];

/// `text` with every token-shaped secret masked.
pub fn scrub(text: &str) -> String {
    let text = &mask_private_keys(text);
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        let boundary = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        match boundary.then(|| secret_at(bytes, i)).flatten() {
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
    if shape.prefix == "eyJ" {
        while end > start && rest[end - 1] == b'.' {
            end -= 1;
        }
        let segments = rest[..end].split(|b| *b == b'.');
        if segments.clone().count() < 3 || segments.clone().any(|s| s.len() < 4) {
            return None;
        }
    }
    (end - start >= shape.min_body).then_some((i + start + KEEP, i + end))
}

/// `Bearer <token>`, any case, with at least 16 token characters.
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
    let len = rest[start..].iter().take_while(|b| bearer(**b)).count();
    (gap > 0 && len >= 16).then_some((start + KEEP, start + len))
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
            ("key=sk-proj-abcdefghijklmnopqrstuvwx", "key=sk-pr***"),
            ("sk-ant-api03-abcdefghijklmnopqrstu", "sk-ant-ap***"),
            ("aws AKIAABCDEFGHIJKLMNOP.", "aws AKIAAB***."),
            (
                "Authorization: Bearer abc.def-ghi_jkl.mno",
                "Authorization: Bearer ab***",
            ),
            (
                "authorization: bearer  tok3n-value-xyz0",
                "authorization: bearer  to***",
            ),
            ("xapp-1-A0000000000-1111", "xapp-1-***"),
            ("glpat-abcdefghijklmnopqrst", "glpat-ab***"),
            ("ASIAABCDEFGHIJKLMNOP", "ASIAAB***"),
            ("AIzaSyA-abcdefghijklmnopqrstuvwxyz0123", "AIzaSy***"),
            (
                "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl.",
                "jwt eyJhb***.",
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
            "ghp_short",
            "AKIA lowercase akiaabcdefghijklmnop",
            "the bearer of bad news",
            "Bearer authentication",
            "eyJa.b.c is not a jwt",
            "eyJust.one.dot",
            "eyJhbGciOiJIUzI1NiJ9 has no dots",
            "xoxb-",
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
            scrub("é ghp_abcdefghijklmnop ü sk-abcdefghijklmnopqrst ✓"),
            "é ghp_ab*** ü sk-ab*** ✓"
        );
    }
}
