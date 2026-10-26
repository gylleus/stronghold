//! Link destinations shared by chat, reports and notifications.

use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    Web(String),
    Local(PathBuf),
}

/// Relative links use the sender's worktree when supplied, otherwise the app's cwd.
pub fn resolve(value: &str, base: Option<&Path>) -> Option<Target> {
    let cwd = std::env::current_dir().ok();
    let home = directories::BaseDirs::new();
    resolve_from(
        value,
        base.or(cwd.as_deref()),
        home.as_ref().map(|h| h.home_dir()),
    )
}

fn resolve_from(value: &str, base: Option<&Path>, home: Option<&Path>) -> Option<Target> {
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    if crate::notify::agent::is_web_url(value) {
        return Some(Target::Web(value.to_owned()));
    }
    let path = if value
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        let url = url::Url::parse(value).ok()?;
        url.to_file_path().ok()?
    } else {
        // Decode once; unlike URL parsing this preserves literal # and ? in file names.
        let decoded = percent_encoding::percent_decode_str(value)
            .decode_utf8()
            .ok()?;
        let value = strip_location(&decoded);
        if value.chars().any(char::is_control) || value.is_empty() {
            return None;
        }
        if value == "~" {
            home?.to_path_buf()
        } else if let Some(rest) = value.strip_prefix("~/") {
            home?.join(rest)
        } else if Path::new(value).is_absolute() {
            PathBuf::from(value)
        } else {
            // Do not turn custom schemes or fragment-only links into file launches.
            if value.starts_with(['#', '~']) || value.split('/').next()?.contains(':') {
                return None;
            }
            base?.join(value)
        }
    };
    // file:// destinations can carry the same editor-style line suffix as paths.
    let path = PathBuf::from(strip_location(path.to_str()?));
    if !path.is_absolute()
        || path.as_os_str().is_empty()
        || path.to_str()?.chars().any(char::is_control)
    {
        return None;
    }
    Some(Target::Local(path))
}

/// System default applications do not accept editor line/column suffixes.
fn strip_location(mut value: &str) -> &str {
    for _ in 0..2 {
        if let Some((path, number)) = value.rsplit_once(':')
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
        {
            value = path;
        } else {
            break;
        }
    }
    value
}

/// Prepare a shell-free system-default launch. Missing files return an error before launch.
fn local_command(path: &Path) -> io::Result<Command> {
    std::fs::metadata(path)?;
    #[cfg(target_os = "macos")]
    let mut command = Command::new("/usr/bin/open");
    #[cfg(not(target_os = "macos"))]
    let mut command = Command::new("xdg-open");
    #[cfg(target_os = "macos")]
    command.arg("--");
    command.arg(path);
    Ok(command)
}

pub fn open_local(path: &Path) -> io::Result<()> {
    let mut command = local_command(path)?;
    std::thread::Builder::new()
        .name("open-local-link".into())
        .spawn(move || match command.output() {
            Ok(output) if !output.status.success() => {
                log::warn!(
                    "opening local link: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            Err(error) => log::warn!("opening local link: {error}"),
            _ => {}
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_paths_urls_and_source_locations_resolve_without_shell_expansion() {
        for (input, expected) in [
            ("/tmp/mockup.html", "/tmp/mockup.html"),
            ("~/my mockup.html", "/home/karl/my mockup.html"),
            ("file:///tmp/my%20mockup.html", "/tmp/my mockup.html"),
            ("file://localhost/tmp/mockup.html", "/tmp/mockup.html"),
            ("/tmp/my%20mockup.html", "/tmp/my mockup.html"),
            ("/tmp/100%25.html", "/tmp/100%.html"),
            ("/tmp/%2520.html", "/tmp/%20.html"),
            ("src/main.rs:42:3", "/worktree/src/main.rs"),
            ("README.md:12", "/worktree/README.md"),
            ("README", "/worktree/README"),
            ("file:///tmp/main.rs:42", "/tmp/main.rs"),
            ("/tmp/a#b?.html", "/tmp/a#b?.html"),
            ("./mockup.html", "/worktree/./mockup.html"),
            ("../mockup.html", "/worktree/../mockup.html"),
        ] {
            assert_eq!(
                resolve_from(
                    input,
                    Some(Path::new("/worktree")),
                    Some(Path::new("/home/karl"))
                ),
                Some(Target::Local(expected.into())),
                "{input}"
            );
        }
        let https = "https://example.com/a%20b?q=x#L42";
        assert_eq!(resolve(https, None), Some(Target::Web(https.into())));
        for invalid in [
            "javascript:alert(1)",
            "ftp://example.com/a",
            "https://",
            "https://a b",
            "file://remote/tmp/a",
            "#heading",
            "/tmp/a%00b",
            "file:///tmp/a%00b",
        ] {
            assert_eq!(resolve(invalid, None), None, "{invalid}");
        }
    }

    #[test]
    fn local_files_and_folders_use_system_default_and_missing_files_return_errors() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("mockup $(literal) with spaces.html");
        std::fs::write(&file, "<html></html>").unwrap();
        for path in [&file, &temp.path().to_path_buf()] {
            let command = local_command(path).unwrap();
            #[cfg(target_os = "macos")]
            {
                assert_eq!(command.get_program(), "/usr/bin/open");
                assert_eq!(
                    command.get_args().collect::<Vec<_>>(),
                    [std::ffi::OsStr::new("--"), path.as_os_str()]
                );
            }
        }
        assert_eq!(
            open_local(&temp.path().join("missing.html"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }
}
