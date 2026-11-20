//! Bounded sessions that maintain the Ledger, chained into drains.

pub mod archive;
pub mod drain;
pub mod index;
pub mod lookup;
pub mod mcp;
pub mod report;
pub mod reviews;
pub mod session;
pub mod snapshot;
pub mod usage;

pub const DEFAULT_BATCH: usize = 40;
pub const DEFAULT_MAX_SESSIONS: usize = 20;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    DryRun,
    Live,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interval {
    #[default]
    Daily,
    Weekly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub agent: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub mode: Mode,
    pub enabled: bool,
    pub interval: Interval,
    /// Entries per session.
    pub batch: usize,
    /// Sessions per drain at most.
    pub max_sessions: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            agent: "claude".into(),
            model: "sonnet".into(),
            effort: None,
            mode: Mode::DryRun,
            enabled: false,
            interval: Interval::Daily,
            batch: DEFAULT_BATCH,
            max_sessions: DEFAULT_MAX_SESSIONS,
        }
    }
}

impl Settings {
    pub fn period_ms(&self) -> Option<i64> {
        self.enabled.then_some(match self.interval {
            Interval::Daily => 86_400_000,
            Interval::Weekly => 7 * 86_400_000,
        })
    }
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> anyhow::Result<()> {
    std::fs::create_dir_all(
        path.parent()
            .ok_or_else(|| anyhow::anyhow!("Missing parent"))?,
    )?;
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(temp, path)?;
    Ok(())
}

/// `path` parsed, or the default when it does not exist.
pub(crate) fn read_json<T: serde::de::DeserializeOwned + Default>(
    path: &Path,
) -> anyhow::Result<T> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}

/// The lock file `<root>/<name>`, unlocked; callers choose `lock` or `try_lock`.
pub(crate) fn lock_file(root: &Path, name: &str) -> anyhow::Result<std::fs::File> {
    std::fs::create_dir_all(root)?;
    Ok(std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join(name))?)
}

pub(crate) fn home() -> anyhow::Result<PathBuf> {
    directories::BaseDirs::new()
        .map(|d| d.home_dir().to_owned())
        .ok_or_else(|| anyhow::anyhow!("Home directory is unavailable"))
}

pub fn run_cli(args: &[String]) -> Option<anyhow::Result<()>> {
    (args.first()?.as_str() == "lorekeeper").then(|| {
        let mut settings = crate::whip::Settings::path()
            .map(|p| crate::whip::Settings::load_from(&p).settings.lorekeeper)
            .unwrap_or_default();
        let mut mode = None;
        let mut plan = false;
        let mut resume = false;
        let mut budget = false;
        let mut rest = args[1..].iter();
        while let Some(arg) = rest.next() {
            match arg.as_str() {
                "--dry-run" | "--live" => {
                    anyhow::ensure!(mode.is_none(), "Choose only one of --dry-run and --live");
                    mode = Some(if arg == "--live" {
                        Mode::Live
                    } else {
                        Mode::DryRun
                    });
                }
                "--budget" => {
                    budget = true;
                    settings.batch = rest
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("Missing budget"))?
                        .parse()?
                }
                "--plan" => plan = true,
                "--resume" => resume = true,
                _ => anyhow::bail!(
                    "usage: stronghold lorekeeper [--dry-run|--live] [--budget 1..200] [--plan|--resume]"
                ),
            }
        }
        anyhow::ensure!(!(plan && resume), "Choose only one of --plan and --resume");
        anyhow::ensure!(
            !resume || (mode.is_none() && !budget),
            "--resume continues the drain with its own settings"
        );
        if let Some(mode) = mode {
            settings.mode = mode;
        }
        let paths = session::Paths::from_env()?;
        if resume {
            println!("{}", drain::step(&paths)?);
        } else if plan {
            println!(
                "{}",
                serde_json::to_string_pretty(&drain::plan(&paths, settings.batch)?)?
            );
        } else if let Some(saved) = drain::start(&paths, &settings)? {
            println!(
                "Lorekeeper: {}\nSnapshot: {}",
                saved.handle.as_deref().unwrap_or("starting"),
                saved.snapshot.display()
            );
        } else {
            println!("Lorekeeper: nothing is due");
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_and_codex_settings_round_trip() {
        let legacy =
            serde_json::json!({"model":"sonnet","mode":"live","enabled":true,"interval":"weekly"});
        let settings: Settings = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(settings.agent, "claude");
        let mut saved = serde_json::to_value(&settings).unwrap();
        for added in ["agent", "batch", "max_sessions"] {
            saved.as_object_mut().unwrap().remove(added);
        }
        assert_eq!(saved, legacy);
        assert_eq!((settings.batch, settings.max_sessions), (40, 20));
        for model in ["", "gpt-6-astra", "custom/id:v2"] {
            let codex = Settings {
                agent: "codex".into(),
                model: model.into(),
                effort: Some("ultra".into()),
                ..settings.clone()
            };
            assert_eq!(
                serde_json::from_str::<Settings>(&serde_json::to_string(&codex).unwrap()).unwrap(),
                codex
            );
        }
        assert_eq!(
            serde_json::from_str::<Settings>("{}").unwrap(),
            Settings::default()
        );
    }
}
