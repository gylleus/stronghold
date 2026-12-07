//! Reading and writing `board.json`.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Board, Card, Lane};

/// File the board is saved to, in the data dir.
pub const BOARD_FILE: &str = "board.json";
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    next_id: u64,
    lanes: Vec<Lane>,
    labels: std::collections::BTreeSet<String>,
    cards: Vec<Card>,
}

/// Only the version, so a newer file is named as such rather than as broken.
#[derive(Deserialize)]
struct SavedVersion {
    version: u32,
}

impl Board {
    /// `<data dir>/board.json`.
    pub fn default_path() -> PathBuf {
        crate::claude::hook::data_dir().join(BOARD_FILE)
    }

    /// The saved board, or a new one when there is no file. An unreadable file is an error,
    /// never an empty board: saving over it would lose the cards.
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let unreadable = |e: serde_json::Error| format!("{}: {e}", path.display());
        let SavedVersion { version } = serde_json::from_slice(&bytes).map_err(unreadable)?;
        if version != VERSION {
            return Err(format!(
                "{} was saved by another Stronghold version (format {version}, this one reads {VERSION})",
                path.display()
            ));
        }
        let saved: Saved = serde_json::from_slice(&bytes).map_err(unreadable)?;
        if let Some(card) = saved
            .cards
            .iter()
            .find(|c| !saved.lanes.iter().any(|l| l.id == c.lane))
        {
            return Err(format!(
                "{}: card {} is in lane {:?}, which the board doesn't have",
                path.display(),
                card.id,
                card.lane
            ));
        }
        Ok(Self {
            next_id: saved.next_id,
            lanes: saved.lanes,
            labels: saved.labels,
            cards: saved.cards,
        })
    }

    /// Writes the board (0600) through a temporary file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(&Saved {
            version: VERSION,
            next_id: self.next_id,
            lanes: self.lanes.clone(),
            labels: self.labels.clone(),
            cards: self.cards.clone(),
        })
        .map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(&json)?;
            file.sync_all()?;
        }
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        fs::rename(&tmp, path)
    }
}
