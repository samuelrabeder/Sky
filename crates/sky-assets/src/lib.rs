//! Downloads model files that are not part of the app.
//!
//! Every file is pinned: its size and SHA-256 are part of the program, so it
//! does not matter which server delivered it. A file appears under its final
//! name only after it was checked. Interrupted downloads continue where they
//! stopped, also after a restart.
//!
//! Nothing here starts by itself. The app shows what will be downloaded, from
//! where and under which licence ([`Asset::credits`]) and calls
//! [`Downloader::install`] when the user asks for it.

mod catalog;
mod download;

use std::io;
use std::path::{Path, PathBuf};

pub use catalog::SPEECH_MODEL;
pub use download::{Downloader, Phase, Progress};

/// Folder for unfinished downloads inside the target folder.
const PARTIAL_DIR: &str = ".partial";

/// One file of an asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssetFile {
    /// Where it goes, relative to the target folder, with `/`.
    pub path: &'static str,
    pub url: &'static str,
    /// Lower-case hex.
    pub sha256: &'static str,
    pub size: u64,
}

/// Who made a part of an asset and under which licence it may be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Credit {
    pub name: &'static str,
    pub author: &'static str,
    pub licence: &'static str,
    pub licence_url: &'static str,
    /// Where the original comes from and what was changed.
    pub source_url: &'static str,
}

/// A set of files that belong together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asset {
    pub id: &'static str,
    pub files: &'static [AssetFile],
    pub credits: &'static [Credit],
}

impl Asset {
    /// Size of all files in bytes.
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// Whether every file is in `dir` with the right size. Contents are not
    /// read; [`Downloader::install`] checks them and replaces damaged files.
    pub fn is_installed(&self, dir: &Path) -> bool {
        self.files
            .iter()
            .all(|f| file_len(&f.target(dir)) == Some(f.size))
    }

    /// Bytes that do not have to be downloaded again: finished files and the
    /// beginnings of interrupted ones.
    pub fn bytes_present(&self, dir: &Path) -> u64 {
        self.files
            .iter()
            .map(|f| {
                if file_len(&f.target(dir)) == Some(f.size) {
                    f.size
                } else {
                    file_len(&f.partial(dir)).unwrap_or(0).min(f.size)
                }
            })
            .sum()
    }

    /// Deletes the files, unfinished downloads included. Other files in `dir`
    /// stay; folders are removed when nothing is left in them.
    pub fn remove(&self, dir: &Path) -> io::Result<()> {
        for f in self.files {
            for path in [f.target(dir), f.partial(dir)] {
                match std::fs::remove_file(&path) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
                let folder = path.parent().filter(|p| *p != dir);
                if let Some(folder) = folder {
                    // Fails when something else is in there, which is fine.
                    let _ = std::fs::remove_dir(folder);
                }
            }
        }
        Ok(())
    }
}

impl AssetFile {
    fn target(&self, dir: &Path) -> PathBuf {
        self.path.split('/').fold(dir.to_owned(), |p, c| p.join(c))
    }

    /// Named by checksum, so a newer version of a file never continues the
    /// download of an older one.
    fn partial(&self, dir: &Path) -> PathBuf {
        dir.join(PARTIAL_DIR).join(self.sha256)
    }
}

/// Length of a regular file, `None` when there is none.
fn file_len(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    meta.is_file().then_some(meta.len())
}

/// Why an installation stopped. The messages contain no paths.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    #[error("the download server cannot be reached: {0}")]
    Network(String),
    #[error("the download server answered with status {0}")]
    Status(u16),
    #[error("the downloaded file {0} is not the expected one and was deleted")]
    Checksum(&'static str),
    #[error("there is not enough disk space")]
    DiskFull,
    #[error("the file could not be written: {0}")]
    Io(#[source] io::Error),
    #[error("the download address is not allowed")]
    Address,
}

impl From<io::Error> for AssetError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::DiskFull,
            _ => Self::Io(e),
        }
    }
}
