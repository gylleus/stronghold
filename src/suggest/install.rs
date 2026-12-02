//! The local models and the `llama-server` that runs them, in `<data dir>/reply-models/`.
//!
//! Any `.gguf` file in that folder can be chosen; the ones in [`CATALOG`] can also be
//! downloaded. Nothing is downloaded unless the user asks for it.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};

use crate::voice::models::DownloadStatus;

/// A file to download, pinned by size and checksum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asset {
    /// Its name in [`dir`].
    pub file: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// The first entry is the default. To offer another model, add its GGUF here.
pub const CATALOG: &[Asset] = &[Asset {
    file: "Qwen3-4B-Instruct-2507-Q4_K_M.gguf",
    url: "https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF/resolve/a06e946bb6b655725eafa393f4a9745d460374c9/Qwen3-4B-Instruct-2507-Q4_K_M.gguf",
    bytes: 2_497_281_120,
    sha256: "3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597",
}];

/// llama.cpp's own macOS build of its v1.1.0 release.
const RUNTIME: Asset = Asset {
    file: "llama-b12774.tar.gz",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b12774/llama-b12774-bin-macos-arm64.tar.gz",
    bytes: 16_889_601,
    sha256: "70311c4751ed3221e63f47769327dd088d7400f76dcfb81c66ec843db165814d",
};
/// The folder [`RUNTIME`] unpacks into.
const RUNTIME_DIR: &str = "llama-b12774";

pub fn dir() -> PathBuf {
    crate::claude::hook::data_dir().join("reply-models")
}

pub fn server_binary(dir: &Path) -> Option<PathBuf> {
    Some(dir.join(RUNTIME_DIR).join("llama-server")).filter(|p| p.is_file())
}

/// The file of `model` in `dir`. A name with a path in it is refused.
pub fn model_file(dir: &Path, model: &str) -> Option<PathBuf> {
    let plain = Path::new(model).file_name()? == model;
    Some(dir.join(model)).filter(|p| plain && p.is_file())
}

pub fn installed(dir: &Path, model: &str) -> bool {
    server_binary(dir).is_some() && model_file(dir, model).is_some()
}

/// The models to choose from: the catalog, then other GGUF files put in `dir`.
pub fn models(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|f| f.ends_with(".gguf") && !CATALOG.iter().any(|a| a.file == f))
        .collect();
    found.sort();
    CATALOG
        .iter()
        .map(|a| a.file.to_owned())
        .chain(found)
        .collect()
}

/// Bytes a download for `model` fetches: the server and a catalog model, where missing.
pub fn to_download(dir: &Path, model: &str) -> u64 {
    let here = model_file(dir, model).is_some();
    let model = match catalog(model) {
        _ if here => 0,
        Some(asset) => asset.bytes,
        // Neither here nor to be had: the server alone would not help.
        None => return 0,
    };
    let server = server_binary(dir).map_or(RUNTIME.bytes, |_| 0);
    server + model
}

pub fn catalog(model: &str) -> Option<&'static Asset> {
    CATALOG.iter().find(|a| a.file == model)
}

/// A download running on its own thread.
pub struct Install {
    status: Arc<Mutex<DownloadStatus>>,
}

impl Install {
    /// Downloads what is missing: the server, then `model` when it is from the catalog.
    pub fn start(model: Option<&'static Asset>, repaint: Box<dyn Fn() + Send + Sync>) -> Self {
        let status = Arc::new(Mutex::new(DownloadStatus::Downloading {
            done: 0,
            total: None,
        }));
        let shared = status.clone();
        let set = move |s| {
            *shared.lock().unwrap_or_else(PoisonError::into_inner) = s;
            repaint();
        };
        std::thread::Builder::new()
            .name("reply-model-download".into())
            .spawn(move || match install(&dir(), model, &set) {
                Ok(()) => set(DownloadStatus::Done),
                Err(e) => {
                    log::warn!("reply model download: {e:#}");
                    set(DownloadStatus::Failed(format!("{e:#}")));
                }
            })
            .expect("spawn the download thread");
        Self { status }
    }

    pub fn status(&self) -> DownloadStatus {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn is_running(&self) -> bool {
        matches!(
            self.status(),
            DownloadStatus::Downloading { .. } | DownloadStatus::Extracting
        )
    }
}

fn install(dir: &Path, model: Option<&Asset>, set: &dyn Fn(DownloadStatus)) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    if server_binary(dir).is_none() {
        let archive = fetch(dir, &RUNTIME, set)?;
        unpack(dir, &archive)?;
        std::fs::remove_file(&archive)?;
    }
    if let Some(model) = model.filter(|m| model_file(dir, m.file).is_none()) {
        fetch(dir, model, set)?;
    }
    Ok(())
}

/// Downloads `asset` into `dir`, resuming an earlier try, and moves it into place once its size
/// and checksum match.
fn fetch(dir: &Path, asset: &Asset, set: &dyn Fn(DownloadStatus)) -> Result<PathBuf> {
    let part = dir.join(format!("{}.part", asset.file));
    let size = || std::fs::metadata(&part).map_or(0, |m| m.len());
    if size() < asset.bytes {
        let mut curl = Command::new("curl")
            .args(["--fail", "--location", "--silent", "--show-error"])
            .args(["--retry", "5", "--continue-at", "-", "--output"])
            .arg(&part)
            .arg(asset.url)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("run curl")?;
        let exit = loop {
            if let Some(exit) = curl.try_wait()? {
                break exit;
            }
            set(DownloadStatus::Downloading {
                done: size(),
                total: Some(asset.bytes),
            });
            std::thread::sleep(Duration::from_millis(500));
        };
        if !exit.success() {
            let mut err = String::new();
            if let Some(mut stderr) = curl.stderr.take() {
                let _ = stderr.read_to_string(&mut err);
            }
            anyhow::bail!("download failed: {}", err.trim());
        }
    }
    set(DownloadStatus::Extracting);
    if let Err(e) = verify(&part, asset) {
        // A bad file can't be resumed into a good one.
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    let dest = dir.join(asset.file);
    std::fs::rename(&part, &dest)?;
    Ok(dest)
}

fn verify(path: &Path, asset: &Asset) -> Result<()> {
    let mut file = std::fs::File::open(path)?;
    let bytes = file.metadata()?.len();
    ensure!(
        bytes == asset.bytes,
        "{} is {bytes} bytes, expected {}",
        asset.file,
        asset.bytes
    );
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    ensure!(
        actual == asset.sha256,
        "{} has checksum {actual}, expected {}",
        asset.file,
        asset.sha256
    );
    Ok(())
}

fn unpack(dir: &Path, archive: &Path) -> Result<()> {
    let staging = dir.join(".unpacking");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let out = Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(&staging)
        .output()
        .context("run tar")?;
    ensure!(
        out.status.success(),
        "unpacking failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let dest = dir.join(RUNTIME_DIR);
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(staging.join(RUNTIME_DIR), &dest).context("unexpected archive layout")?;
    let _ = std::fs::remove_dir_all(&staging);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_gguf_in_the_folder_can_be_chosen_and_paths_cannot() {
        let tmp = tempfile::tempdir().unwrap();
        let default = CATALOG[0].file;
        assert_eq!(models(tmp.path()), [default]);
        for f in ["other.gguf", "notes.txt", default] {
            std::fs::write(tmp.path().join(f), b"x").unwrap();
        }
        assert_eq!(models(tmp.path()), [default, "other.gguf"]);
        assert!(model_file(tmp.path(), "other.gguf").is_some());
        assert!(model_file(tmp.path(), "missing.gguf").is_none());
        for outside in ["../other.gguf", "/etc/hosts", "", "."] {
            assert!(model_file(tmp.path(), outside).is_none(), "{outside:?}");
        }
        assert!(!installed(tmp.path(), "other.gguf"), "no server yet");
        assert_eq!(to_download(tmp.path(), "other.gguf"), RUNTIME.bytes);
        assert_eq!(to_download(tmp.path(), "missing.gguf"), 0);
        std::fs::remove_file(tmp.path().join(default)).unwrap();
        assert_eq!(
            to_download(tmp.path(), default),
            RUNTIME.bytes + CATALOG[0].bytes
        );
        let server = tmp.path().join(RUNTIME_DIR);
        std::fs::create_dir_all(&server).unwrap();
        std::fs::write(server.join("llama-server"), b"x").unwrap();
        assert!(installed(tmp.path(), "other.gguf"));
        assert_eq!(to_download(tmp.path(), "other.gguf"), 0);
    }

    #[test]
    fn a_wrong_size_or_checksum_is_refused_and_not_kept_for_resuming() {
        let tmp = tempfile::tempdir().unwrap();
        let asset = Asset {
            file: "m.gguf",
            url: "http://127.0.0.1:9/unused",
            bytes: 3,
            // sha256 of "abc".
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        let part = tmp.path().join("m.gguf.part");
        for bad in ["abd", "abcd"] {
            std::fs::write(&part, bad).unwrap();
            assert!(fetch(tmp.path(), &asset, &|_| ()).is_err(), "{bad}");
            assert!(!part.exists());
        }
        std::fs::write(&part, "abc").unwrap();
        let dest = fetch(tmp.path(), &asset, &|_| ()).unwrap();
        assert_eq!(std::fs::read(dest).unwrap(), b"abc");
    }

    #[test]
    fn the_catalog_is_pinned() {
        for a in CATALOG.iter().chain([&RUNTIME]) {
            assert!(a.url.starts_with("https://"), "{}", a.file);
            assert!(!a.url.contains("/resolve/main/"), "{}", a.file);
            assert_eq!(a.sha256.len(), 64, "{}", a.file);
        }
    }
}
