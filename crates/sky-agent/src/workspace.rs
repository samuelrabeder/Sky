//! The folder of a task: where Sky may write, and how to take it back
//! (ADR 0023, "Writing and undo").
//!
//! Before the first change of a file its old content is kept in Sky's own
//! data, one folder per task:
//!
//! ```text
//! <undo root>/<task id>/task.json   what was changed
//! <undo root>/<task id>/<number>    the old content of one file
//! ```
//!
//! Only what Sky wrote itself is taken back. A file that someone else changed
//! since is left alone.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sky_permissions::paths::{PathError, PathPolicy};

/// Largest file Sky changes, before and after.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Most files one task may change.
pub const MAX_FILES: usize = 1000;
const RECORD: &str = "task.json";
const VERSION: u32 = 1;

/// Why something about a workspace did not work.
#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    /// The folder may not be used, or a path in it.
    #[error(transparent)]
    Path(#[from] PathError),
    #[error("the task was closed")]
    Closed,
    #[error("the file changed in the meantime")]
    Changed,
    #[error("the file is larger than {MAX_FILE_BYTES} bytes")]
    TooLarge,
    #[error("that is not a file")]
    NotAFile,
    #[error("a task can change at most {MAX_FILES} files")]
    TooManyFiles,
    #[error("there is no such task")]
    UnknownTask,
    #[error("the record of the task is damaged")]
    Damaged,
    #[error("the old content could not be kept: {0}")]
    Backup(#[source] io::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}

type R<T> = Result<T, WorkspaceError>;

/// What Sky changed in one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    /// Relative to the folder, with `/` between the parts.
    pub path: String,
    /// Sky made the file; taking it back deletes it.
    pub created: bool,
}

/// How taking back one file ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UndoOutcome {
    Restored,
    /// Someone else changed the file since; it was left alone.
    Changed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoneFile {
    pub path: String,
    pub outcome: UndoOutcome,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    version: u32,
    folder: PathBuf,
    /// Milliseconds since the epoch.
    started_at: u64,
    /// Number of the next copy.
    next: u32,
    files: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    /// Relative to the folder.
    path: PathBuf,
    /// Number of the copy; `None` when the file did not exist.
    before: Option<u32>,
    /// Hashes of the content Sky wrote. Two while a write is under way: after
    /// a crash either may be on disk.
    written: Vec<String>,
    /// Folders made for the file, outermost first, relative to the folder.
    folders: Vec<PathBuf>,
}

/// A folder the user opened for a task.
pub struct Workspace {
    id: String,
    root: PathBuf,
    home: Option<PathBuf>,
    policy: PathPolicy,
    /// Where the record and the copies are kept.
    dir: PathBuf,
    open: AtomicBool,
    /// Also keeps two writes from running at once.
    record: Mutex<Record>,
}

impl Workspace {
    /// Opens `folder`, which the user picked, for a new task.
    pub fn open(
        undo_root: &Path,
        id: &str,
        folder: &Path,
        home: Option<&Path>,
        protected: &[PathBuf],
        started_at: u64,
    ) -> R<Self> {
        let record = Record {
            version: VERSION,
            folder: folder.to_path_buf(),
            started_at,
            next: 0,
            files: Vec::new(),
        };
        let workspace = Self::from_record(undo_root, id, record, home, protected)?;
        workspace.open.store(true, Ordering::Release);
        Ok(workspace)
    }

    /// An earlier task, only for taking its changes back.
    pub fn load(undo_root: &Path, id: &str, home: Option<&Path>, protected: &[PathBuf]) -> R<Self> {
        let bytes = match fs::read(task_dir(undo_root, id)?.join(RECORD)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(WorkspaceError::UnknownTask)
            }
            Err(e) => return Err(e.into()),
        };
        let record: Record = serde_json::from_slice(&bytes).map_err(|_| WorkspaceError::Damaged)?;
        if record.version != VERSION {
            return Err(WorkspaceError::Damaged);
        }
        Self::from_record(undo_root, id, record, home, protected)
    }

    fn from_record(
        undo_root: &Path,
        id: &str,
        mut record: Record,
        home: Option<&Path>,
        protected: &[PathBuf],
    ) -> R<Self> {
        let dir = task_dir(undo_root, id)?;
        let mut protected = protected.to_vec();
        protected.push(undo_root.to_path_buf());
        let root = PathPolicy::new(&[], home, &protected).resolve_task_folder(&record.folder)?;
        record.folder.clone_from(&root);
        Ok(Self {
            id: id.to_owned(),
            policy: PathPolicy::new(std::slice::from_ref(&root), home, &protected),
            root,
            home: home.map(Path::to_path_buf),
            dir,
            open: AtomicBool::new(false),
            record: Mutex::new(record),
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    pub fn started_at(&self) -> u64 {
        self.record().started_at
    }

    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    /// Ends writing, also for a chat that is still running. A write under way
    /// is finished first; what was written can still be taken back.
    pub fn close(&self) {
        self.open.store(false, Ordering::Release);
        drop(self.record());
    }

    /// The files Sky changed, oldest first.
    pub fn changes(&self) -> Vec<ChangedFile> {
        self.record()
            .files
            .iter()
            .map(|e| ChangedFile {
                path: display(&e.path),
                created: e.before.is_none(),
            })
            .collect()
    }

    fn record(&self) -> MutexGuard<'_, Record> {
        self.record.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Resolves a file to write. Folders above it may be missing.
    pub(crate) fn resolve(&self, path: &Path) -> R<PathBuf> {
        if !self.is_open() {
            return Err(WorkspaceError::Closed);
        }
        Ok(self.policy.resolve_for_create(path)?)
    }

    /// Writes `new` to `path` ([`Workspace::resolve`]d before the user was
    /// asked), if the file still holds `old`.
    pub(crate) fn write(&self, path: &Path, old: Option<&[u8]>, new: &[u8]) -> R<()> {
        let mut record = self.record();
        // Checked again under the lock: everything may have changed while the
        // question was open.
        if self.resolve(path)? != path || read(path)?.as_deref() != old {
            return Err(WorkspaceError::Changed);
        }
        let relative = path
            .strip_prefix(&self.root)
            .map_err(|_| PathError::OutsideRoots)?;
        let earlier = record.clone();
        let folders = missing_folders(&self.root, relative);
        let written = self
            .note(&mut record, relative, old, new, folders.clone())
            .and_then(|()| self.save(&record).map_err(WorkspaceError::Backup))
            .and_then(|()| self.put(path, &folders, old.is_none(), new));
        if let Err(e) = written {
            // A copy that is not used stays until the task is forgotten.
            *record = earlier;
            if self.dir.join(RECORD).exists() {
                let _ = self.save(&record);
            }
            self.remove_folders(&folders);
            return Err(e);
        }
        if let Some(entry) = record.files.iter_mut().find(|f| f.path == relative) {
            entry.written = vec![hash(new)];
        }
        // The file is written; an old record only knows one hash too many.
        let _ = self.save(&record);
        Ok(())
    }

    /// Adds the write to the record and keeps the old content.
    fn note(
        &self,
        record: &mut Record,
        relative: &Path,
        old: Option<&[u8]>,
        new: &[u8],
        folders: Vec<PathBuf>,
    ) -> R<()> {
        self.prepare_dir().map_err(WorkspaceError::Backup)?;
        if let Some(i) = record.files.iter().position(|f| f.path == relative) {
            let entry = &mut record.files[i];
            if let Some(old) = old.map(hash).filter(|h| entry.written.contains(h)) {
                // Sky's own last version: undo goes back to before that.
                entry.written = vec![old, hash(new)];
                return Ok(());
            }
            // Someone else changed the file since. Undo must bring back their
            // version, not the one from before.
            record.files.remove(i);
        }
        if record.files.len() >= MAX_FILES {
            return Err(WorkspaceError::TooManyFiles);
        }
        let before = match old {
            Some(old) => {
                let number = record.next;
                record.next += 1;
                put_file(&self.copy(number), old, None).map_err(WorkspaceError::Backup)?;
                Some(number)
            }
            None => None,
        };
        record.files.push(Entry {
            path: relative.to_path_buf(),
            before,
            written: vec![hash(new)],
            folders,
        });
        Ok(())
    }

    /// Makes the folders and writes the file in one step. A file that has to
    /// be new is never put over one that appeared meanwhile.
    fn put(&self, path: &Path, folders: &[PathBuf], create: bool, new: &[u8]) -> R<()> {
        for folder in folders {
            fs::create_dir(self.root.join(folder))?;
        }
        if create {
            // The new folders are part of the path now.
            if self.policy.resolve_for_write(path)? != path {
                return Err(WorkspaceError::Changed);
            }
            create_file(path, new)?;
        } else {
            let permissions = writable(path)?;
            put_file(path, new, Some(permissions))?;
        }
        Ok(())
    }

    /// Removes folders Sky made, innermost first, as far as they are empty.
    fn remove_folders(&self, folders: &[PathBuf]) {
        for folder in folders.iter().rev() {
            if fs::remove_dir(self.root.join(folder)).is_err() {
                break;
            }
        }
    }

    /// Takes back what Sky changed: one file, given as in [`ChangedFile`], or
    /// all of them. Files that could not be taken back stay in the list.
    pub fn undo(&self, path: Option<&str>) -> Vec<UndoneFile> {
        let mut record = self.record();
        let mut done = Vec::new();
        // The newest first, so that folders are empty when their turn comes.
        for i in (0..record.files.len()).rev() {
            let entry = record.files[i].clone();
            let shown = display(&entry.path);
            if path.is_some_and(|p| p != shown) {
                continue;
            }
            let outcome = match self.take_back(&entry) {
                Ok(()) => UndoOutcome::Restored,
                Err(WorkspaceError::Changed | WorkspaceError::Path(_)) => UndoOutcome::Changed,
                Err(_) => UndoOutcome::Failed,
            };
            if outcome == UndoOutcome::Restored {
                record.files.remove(i);
                if self.save(&record).is_ok() {
                    if let Some(number) = entry.before {
                        let _ = fs::remove_file(self.copy(number));
                    }
                }
            }
            done.push(UndoneFile {
                path: shown,
                outcome,
            });
        }
        done
    }

    fn take_back(&self, entry: &Entry) -> R<()> {
        let path = self.root.join(&entry.path);
        if self.policy.resolve_for_create(&path)? != path {
            return Err(WorkspaceError::Changed);
        }
        let before = match entry.before {
            Some(number) => Some(fs::read(self.copy(number))?),
            None => None,
        };
        let now = read(&path)?;
        if now != before {
            if !now.is_some_and(|now| entry.written.contains(&hash(&now))) {
                return Err(WorkspaceError::Changed);
            }
            match before {
                Some(before) => put_file(&path, &before, Some(writable(&path)?))?,
                None => fs::remove_file(&path)?,
            }
        }
        if entry.before.is_none() {
            self.remove_folders(&entry.folders);
        }
        Ok(())
    }

    fn copy(&self, number: u32) -> PathBuf {
        self.dir.join(number.to_string())
    }

    fn prepare_dir(&self) -> io::Result<()> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&self.dir)
    }

    fn save(&self, record: &Record) -> io::Result<()> {
        put_file(&self.dir.join(RECORD), &serde_json::to_vec(record)?, None)
    }
}

/// The tasks that still have something kept, in no order.
pub fn stored(undo_root: &Path) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(undo_root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| valid_id(name))
        .collect())
}

/// Deletes everything kept for a task. It cannot be taken back afterwards.
pub fn forget(undo_root: &Path, id: &str) -> R<()> {
    match fs::remove_dir_all(task_dir(undo_root, id)?) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Deletes what is kept for tasks that changed nothing for `age`. Returns
/// how many could not be deleted.
pub fn forget_older(undo_root: &Path, age: Duration) -> io::Result<usize> {
    let mut left = 0;
    for id in stored(undo_root)? {
        // Every write renews the folder's time.
        let old = fs::metadata(undo_root.join(&id))
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e > age));
        if old && forget(undo_root, &id).is_err() {
            left += 1;
        }
    }
    Ok(left)
}

fn valid_id(id: &str) -> bool {
    (1..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

fn task_dir(undo_root: &Path, id: &str) -> R<PathBuf> {
    if valid_id(id) {
        Ok(undo_root.join(id))
    } else {
        Err(WorkspaceError::UnknownTask)
    }
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn display(path: &Path) -> String {
    let parts: Vec<_> = path.iter().map(|p| p.to_string_lossy()).collect();
    parts.join("/")
}

/// The folders above `relative` that do not exist, outermost first.
fn missing_folders(root: &Path, relative: &Path) -> Vec<PathBuf> {
    let mut missing: Vec<PathBuf> = relative
        .ancestors()
        .skip(1)
        .filter(|f| !f.as_os_str().is_empty())
        .take_while(|f| !root.join(f).exists())
        .map(Path::to_path_buf)
        .collect();
    missing.reverse();
    missing
}

/// The content of a file, or `None` when there is none.
pub(crate) fn read(path: &Path) -> R<Option<Vec<u8>>> {
    // Looked at first: opening a pipe would wait for its other end.
    match fs::metadata(path) {
        Ok(m) if !m.is_file() => return Err(WorkspaceError::NotAFile),
        Ok(m) if m.len() > MAX_FILE_BYTES => return Err(WorkspaceError::TooLarge),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(WorkspaceError::TooLarge);
    }
    Ok(Some(bytes))
}

/// The permissions of a file the user may write. Replacing a file needs only
/// the folder, so without this a write-protected file would be changed.
pub(crate) fn writable(path: &Path) -> io::Result<fs::Permissions> {
    OpenOptions::new()
        .append(true)
        .open(path)?
        .metadata()
        .map(|m| m.permissions())
}

/// Writes a file completely or not at all, over an existing one.
fn put_file(path: &Path, bytes: &[u8], permissions: Option<fs::Permissions>) -> io::Result<()> {
    let mut file = tempfile::Builder::new()
        .prefix(".sky-")
        .tempfile_in(folder_of(path)?)?;
    file.write_all(bytes)?;
    if let Some(permissions) = permissions {
        file.as_file().set_permissions(permissions)?;
    }
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

/// Writes a new file with the usual permissions; fails when it exists.
fn create_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".sky-");
    #[cfg(unix)]
    // The process mask takes away what the user does not want.
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    let mut file = builder.tempfile_in(folder_of(path)?)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)?;
    Ok(())
}

fn folder_of(path: &Path) -> io::Result<&Path> {
    path.parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
}

#[cfg(test)]
mod tests;
