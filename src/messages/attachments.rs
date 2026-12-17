//! Publish only complete, flushed files. Never trust a supplied basename, a
//! symlink in the store, or an existing file just because the name matches.
use super::*;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

const LIMIT: u64 = 20 * 1024 * 1024;
fn regular(path: &Path) -> io::Result<fs::File> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = f.metadata()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(io::Error::other("expected a regular file up to 20 MB"));
    }
    Ok(f)
}
fn name(bytes: &[u8], ext: &str) -> io::Result<String> {
    if ext.is_empty() || ext.len() > 16 || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(io::Error::other("invalid attachment extension"));
    }
    Ok(format!(
        "{:x}.{}",
        Sha256::digest(bytes),
        ext.to_ascii_lowercase()
    ))
}
fn read(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    regular(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("attachment exceeds 20 MB"));
    }
    Ok(bytes)
}
impl Store {
    fn folder(&self) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.dir)?;
        let dir = self.dir.canonicalize()?.join("attachments");
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => fs::File::open(&self.dir)?.sync_all()?,
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists && dir.symlink_metadata()?.is_dir() => {
            }
            Err(e) => return Err(e),
        }
        Ok(dir)
    }
    pub(super) fn verify_attachment(&self, path: &Path) -> io::Result<()> {
        let dir = self.folder()?;
        if path.parent() != Some(&dir)
            || path
                .to_str()
                .is_none_or(|s| s.chars().any(char::is_control))
            || path
                != dir.join(name(
                    &read(path)?,
                    path.extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or_default(),
                )?)
        {
            return Err(io::Error::other("invalid stored attachment"));
        }
        Ok(())
    }
    pub fn attach(&self, path: &Path) -> io::Result<PathBuf> {
        self.attach_bytes(
            &read(path)?,
            path.extension().and_then(|e| e.to_str()).unwrap_or("bin"),
        )
    }
    /// For pasted images, pass the encoded bytes and extension without a dot.
    pub fn attach_bytes(&self, bytes: &[u8], ext: &str) -> io::Result<PathBuf> {
        if bytes.len() as u64 > LIMIT {
            return Err(io::Error::other("attachment exceeds 20 MB"));
        }
        let dir = self.folder()?;
        let path = dir.join(name(bytes, ext)?);
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        tmp.write_all(bytes)?;
        tmp.as_file().sync_all()?;
        match tmp.persist_noclobber(&path) {
            Ok(_) => {}
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                self.verify_attachment(&path)?
            }
            Err(e) => return Err(e.error),
        }
        fs::File::open(dir)?.sync_all()?;
        Ok(path)
    }
}
