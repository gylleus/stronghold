use super::*;
use sha2::{Digest, Sha256};

pub(super) fn token(prompt: &PendingPrompt) -> Fingerprint {
    let value = serde_json::json!({
        "agent": prompt.agent,
        "kind": prompt.kind,
        "expected": prompt.expected,
        "question": prompt.progress.current,
        "controls": prompt.fingerprint_rows,
    });
    Fingerprint(format!("{:x}", Sha256::digest(value.to_string())))
}
