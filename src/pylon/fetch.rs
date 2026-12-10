//! Reads the open Pylon issues through {user}'s logged-in Ego Lite browser: a fixed script run
//! by `ego-browser nodejs` opens its own space, loads Pylon's "My issues" view and reads the
//! issue lists the app itself fetches there (so no request of its own is sent and no cookie or
//! token is ever read), prints one result line and closes the space. Nothing in Pylon is
//! clicked, typed or changed.

use super::Issue;
use serde::Deserialize;
use std::process::Command;
use std::time::Duration;

/// The script; it prints its result on one line after [`MARK`].
pub const SCRIPT: &str = include_str!("fetch.mjs");
const MARK: &str = "PYLON_WATCH_RESULT ";
/// Longest a sweep's browser work may take before it is abandoned.
const TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// Ego Lite isn't signed in to Pylon; {user} has to sign in once.
    SignedOut,
    /// Ego Lite, the script or Pylon failed.
    Failed(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignedOut => write!(f, "Ego Lite is not signed in to Pylon"),
            Self::Failed(e) => write!(f, "{e}"),
        }
    }
}

#[derive(Debug, Deserialize)]
struct Result {
    signed_in: bool,
    #[serde(default)]
    issues: Vec<Issue>,
    #[serde(default)]
    error: Option<String>,
}

/// Runs the script and returns the open issues assigned to {user} or their team.
pub fn fetch() -> std::result::Result<Vec<Issue>, FetchError> {
    let mut command = Command::new("ego-browser");
    command.arg("nodejs").env("PATH", crate::login_path::path());
    let output = crate::subprocess::output(&mut command, SCRIPT.as_bytes(), TIMEOUT)
        .map_err(|e| FetchError::Failed(format!("ego-browser: {e}")))?;
    parse(
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
    )
}

fn parse(stdout: &str, stderr: &str) -> std::result::Result<Vec<Issue>, FetchError> {
    // `ego-browser` prints the script's console output on stderr.
    let lines = || stdout.lines().chain(stderr.lines());
    let Some(line) = lines().rev().find_map(|l| l.strip_prefix(MARK)) else {
        let why = lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("no output");
        return Err(FetchError::Failed(format!(
            "the Pylon script printed no result: {}",
            why.chars().take(300).collect::<String>()
        )));
    };
    let result: Result = serde_json::from_str(line)
        .map_err(|e| FetchError::Failed(format!("reading the Pylon result: {e}")))?;
    match (result.signed_in, result.error) {
        (false, _) => Err(FetchError::SignedOut),
        (true, Some(e)) => Err(FetchError::Failed(e)),
        (true, None) => Ok(result.issues),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_result_line_decides_and_other_output_is_ignored() {
        let ok = "{ taskSpaceId: 31 }\nPYLON_WATCH_RESULT {\"signed_in\":true,\"issues\":[\
                  {\"number\":4005,\"customer\":\"NN07\",\"state\":\"new\",\"updated_ms\":1,\
                  \"messages\":[{\"at_ms\":1,\"side\":\"customer\"}]}]}\n";
        let issues = parse(ok, "").unwrap();
        assert_eq!((issues[0].number, issues[0].messages.len()), (4005, 1));
        assert_eq!(parse("", ok), Ok(issues), "ego-browser logs on stderr");
        assert_eq!(
            parse("PYLON_WATCH_RESULT {\"signed_in\":false}", ""),
            Err(FetchError::SignedOut)
        );
        assert_eq!(
            parse(
                "PYLON_WATCH_RESULT {\"signed_in\":true,\"error\":\"HTTP 500\"}",
                ""
            ),
            Err(FetchError::Failed("HTTP 500".into()))
        );
        let Err(FetchError::Failed(why)) = parse("", "Error: Ego Lite is not running\n") else {
            panic!("expected a failure");
        };
        assert!(why.ends_with("Ego Lite is not running"));
    }

    #[test]
    fn the_script_only_reads() {
        for write in [
            "POST",
            "PUT",
            "PATCH",
            "DELETE",
            ".click(",
            ".fill(",
            ".type(",
            ".press(",
            "document.cookie",
            "cookies(",
            ".headers",
            "fetch(",
            "keyboard.",
            "mouse.",
        ] {
            assert!(
                !SCRIPT.contains(write),
                "the Pylon script must not use {write}"
            );
        }
        assert!(
            SCRIPT.contains("finish({ keep: [] })"),
            "the space is always closed"
        );
    }
}
