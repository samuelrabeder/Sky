//! The tools Sky ships with: the current time, the entries of a folder, the
//! text of a file and, in a folder the user opened for a task, writing files
//! ([`write`]).
//!
//! Files are limited to the user's home folder and that folder. Paths are resolved through
//! [`PathPolicy`], so symbolic links cannot lead out of it and credential
//! stores and Sky's own data are refused before the user is even asked. The
//! permission question names the resolved path.
//!
//! Before permission is given, only metadata is looked at. The model learns
//! from the answer whether something exists at a path; whether it is missing
//! or protected is not told apart.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Map, Value};
use sky_permissions::paths::{PathError, PathPolicy};
use sky_permissions::untrusted::{Source, Untrusted};
use sky_permissions::{sanitize_display, Capability, Scope};
use time::OffsetDateTime;

use crate::exec::{FailureKind, Need, Plan, Tool, ToolFailure, ToolOutput, ToolSet};
use crate::schema::MAX_PATH_CHARS;
use crate::tool::{Effect, PermissionHint, ToolError, ToolSpec};
use crate::workspace::Workspace;

pub mod write;

use write::{EditFile, WriteFile};

/// Most lines [`ReadFile`] returns per call.
pub const MAX_LINES: usize = 200;
/// Most bytes of text [`ReadFile`] returns per call.
pub const MAX_TEXT_BYTES: usize = 16 * 1024;
/// How far into a file [`ReadFile`] looks.
pub const MAX_SCAN_BYTES: u64 = 8 * 1024 * 1024;
/// Most entries [`ListFolder`] returns.
pub const MAX_ENTRIES: usize = 200;
/// Most entries [`ListFolder`] looks at.
const MAX_SCANNED_ENTRIES: usize = 20_000;
const MAX_NAME_CHARS: usize = 255;

/// The built-in tools. `home` is the only folder the file tools may read;
/// without it they are left out. `protected` are folders below it that stay
/// closed (Sky's own data).
pub fn tools(home: Option<&Path>, protected: &[PathBuf]) -> Result<ToolSet, ToolError> {
    let mut set = ToolSet::new();
    set.add(Arc::new(CurrentTime))?;
    if let Some(home) = home {
        let files = Arc::new(Files::new(home, protected));
        set.add(Arc::new(ListFolder(files.clone())))?;
        set.add(Arc::new(ReadFile(files)))?;
    }
    Ok(set)
}

/// The tools of a task in a folder (ADR 0023): the ones above, which may also
/// read in that folder, and the ones that write there.
pub fn tools_in_folder(
    home: Option<&Path>,
    protected: &[PathBuf],
    workspace: &Arc<Workspace>,
) -> Result<ToolSet, ToolError> {
    let mut set = ToolSet::new();
    set.add(Arc::new(CurrentTime))?;
    let files = Arc::new(Files::with_folder(home, protected, workspace.root()));
    set.add(Arc::new(ListFolder(files.clone())))?;
    set.add(Arc::new(ReadFile(files)))?;
    set.add(Arc::new(WriteFile(workspace.clone())))?;
    set.add(Arc::new(EditFile(workspace.clone())))?;
    Ok(set)
}

/// The local date and time. Needs no permission.
pub struct CurrentTime;

#[async_trait]
impl Tool for CurrentTime {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "current_time".into(),
            description: "Returns the current local date, weekday, time and UTC offset.".into(),
            parameters: json!({"type": "object", "properties": {}}),
            permission: PermissionHint::read_only(&[]),
        }
    }

    async fn plan(&self, _arguments: Map<String, Value>) -> Result<Plan, ToolFailure> {
        Ok(Plan::new("", Vec::new(), || async {
            let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
            Ok(ToolOutput::note(format_time(now)))
        }))
    }
}

fn format_time(t: OffsetDateTime) -> String {
    let (hours, minutes, _) = t.offset().as_hms();
    let sign = if t.offset().is_negative() { '-' } else { '+' };
    format!(
        "{}, {:04}-{:02}-{:02} {:02}:{:02}:{:02} (UTC{sign}{:02}:{:02})",
        t.weekday(),
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        hours.unsigned_abs(),
        minutes.unsigned_abs(),
    )
}

/// Which files the tools may touch.
pub struct Files {
    policy: PathPolicy,
    home: Option<PathBuf>,
    /// The folder of the task; relative paths start here.
    folder: Option<PathBuf>,
}

impl Files {
    pub fn new(home: &Path, protected: &[PathBuf]) -> Self {
        Self {
            policy: PathPolicy::new(&[home.to_path_buf()], Some(home), protected),
            home: Some(home.to_path_buf()),
            folder: None,
        }
    }

    fn with_folder(home: Option<&Path>, protected: &[PathBuf], folder: &Path) -> Self {
        let roots: Vec<PathBuf> = home.into_iter().chain([folder]).map(Into::into).collect();
        Self {
            policy: PathPolicy::new(&roots, home, protected),
            home: home.map(Path::to_path_buf),
            folder: Some(folder.to_path_buf()),
        }
    }

    /// Resolves a path the model wrote.
    fn resolve(&self, path: &str) -> Result<PathBuf, ToolFailure> {
        self.policy
            .resolve_existing(&expand(path, self.home.as_deref(), self.folder.as_deref()))
            .map_err(|e| self.path_failure(&e))
    }

    fn path_failure(&self, e: &PathError) -> ToolFailure {
        match e {
            PathError::OutsideRoots if self.folder.is_some() => ToolFailure::new(
                FailureKind::Outside,
                "Sky can only read inside the task folder and the user's home folder (~).",
            ),
            _ => path_failure(e),
        }
    }

    /// Checks right before opening that `path`, resolved when the user was
    /// asked, still leads to the same place.
    fn still(&self, path: &Path) -> Result<(), ToolFailure> {
        match self.policy.resolve_existing(path) {
            Ok(now) if now == path => Ok(()),
            Ok(_) => Err(changed()),
            Err(e) => Err(self.path_failure(&e)),
        }
    }
}

/// A path the model wrote: `~`, `~/…`, absolute, or relative to the folder
/// of the task. What is left relative is refused when it is resolved.
fn expand(path: &str, home: Option<&Path>, folder: Option<&Path>) -> PathBuf {
    let path = path.trim();
    if let (Some(rest), Some(home)) = (path.strip_prefix('~'), home) {
        if rest.is_empty() {
            return home.to_path_buf();
        }
        if rest.starts_with(['/', '\\']) {
            return home.join(rest.trim_start_matches(['/', '\\']));
        }
    }
    match folder {
        Some(folder) => folder.join(path),
        None => PathBuf::from(path),
    }
}

fn path_failure(e: &PathError) -> ToolFailure {
    const NOTHING: &str = "There is nothing Sky can read at that path.";
    match e {
        PathError::OutsideRoots => ToolFailure::new(
            FailureKind::Outside,
            "Sky can only read inside the user's home folder (~).",
        ),
        PathError::NotAbsolute => ToolFailure::new(
            FailureKind::Failed,
            "The path must start with ~/ or be absolute.",
        ),
        PathError::Sensitive(_) => ToolFailure::new(FailureKind::Protected, NOTHING),
        PathError::Io(_) => ToolFailure::new(FailureKind::NotFound, NOTHING),
        PathError::Malformed | PathError::BadFileName | PathError::TooWide => {
            ToolFailure::new(FailureKind::Failed, "The path is not valid.")
        }
    }
}

fn changed() -> ToolFailure {
    ToolFailure::new(
        FailureKind::Failed,
        "The path changed while the permission was being asked for.",
    )
}

fn unreadable() -> ToolFailure {
    ToolFailure::new(FailureKind::Failed, "It could not be read.")
}

/// Runs file work off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ToolFailure> + Send + 'static,
) -> Result<T, ToolFailure> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err(unreadable()))
}

fn path_argument(arguments: &Map<String, Value>) -> String {
    arguments
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn read_need(path: &Path) -> Vec<Need> {
    vec![Need {
        capability: Capability::FileRead,
        scope: Scope::Path(path.to_path_buf()),
    }]
}

/// Lists a folder below the home folder.
pub struct ListFolder(Arc<Files>);

#[async_trait]
impl Tool for ListFolder {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "list_folder".into(),
            description: format!(
                "Lists the names of the files and folders directly inside one folder on the \
                 user's computer (at most {MAX_ENTRIES}). Folder names end with a slash. \
                 The user is asked for permission."
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "The folder, for example ~/Documents. ~ is the home folder.",
                        "minLength": 1,
                        "maxLength": MAX_PATH_CHARS
                    }
                },
                "required": ["path"]
            }),
            permission: PermissionHint::read_only(&[Capability::FileRead.id()]),
        }
    }

    async fn plan(&self, arguments: Map<String, Value>) -> Result<Plan, ToolFailure> {
        let files = self.0.clone();
        let asked = path_argument(&arguments);
        let path = blocking(move || {
            let path = files.resolve(&asked)?;
            if fs::metadata(&path).map_err(|_| unreadable())?.is_dir() {
                Ok(path)
            } else {
                Err(ToolFailure::new(
                    FailureKind::Unsupported,
                    "That is not a folder. Use read_file for files.",
                ))
            }
        })
        .await?;
        let files = self.0.clone();
        Ok(
            Plan::new(path.display().to_string(), read_need(&path), move || {
                blocking(move || list(&files, &path))
            })
            .summary("List the names of the files in this folder."),
        )
    }
}

fn list(files: &Files, path: &Path) -> Result<ToolOutput, ToolFailure> {
    files.still(path)?;
    let mut entries = Vec::new();
    let mut protected = 0usize;
    let mut complete = true;
    for (i, entry) in fs::read_dir(path).map_err(|_| unreadable())?.enumerate() {
        if i >= MAX_SCANNED_ENTRIES {
            complete = false;
            break;
        }
        let Ok(entry) = entry else { continue };
        if files.policy.sensitive(&entry.path()).is_some() {
            protected += 1;
            continue;
        }
        let folder = entry.file_type().is_ok_and(|t| t.is_dir());
        let name = sanitize_display(&entry.file_name().to_string_lossy(), MAX_NAME_CHARS);
        entries.push((!folder, name.to_lowercase(), name));
    }
    // Folders first, then by name.
    entries.sort_unstable();
    let folders = entries.iter().filter(|(file, ..)| !file).count();
    let mut note = format!(
        "{folders} folders, {} other entries.",
        entries.len() - folders
    );
    if !complete {
        note.push_str(" The folder holds more than Sky looked at.");
    }
    if entries.len() > MAX_ENTRIES {
        note.push_str(&format!(" Only the first {MAX_ENTRIES} are listed."));
    }
    if protected > 0 {
        note.push_str(&format!(" {protected} protected entries are left out."));
    }
    let names: Vec<String> = entries
        .into_iter()
        .take(MAX_ENTRIES)
        .map(|(file, _, name)| if file { name } else { format!("{name}/") })
        .collect();
    Ok(ToolOutput {
        note: Some(note),
        content: (!names.is_empty()).then(|| Untrusted::new(Source::File, names.join("\n"))),
    })
}

/// Reads part of a text file below the home folder.
pub struct ReadFile(Arc<Files>);

#[async_trait]
impl Tool for ReadFile {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "read_file".into(),
            description: format!(
                "Reads up to {MAX_LINES} lines of one text file on the user's computer. Call it \
                 again with a higher first_line for the rest. The user is asked for permission."
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "The file, for example ~/Documents/notes.txt. ~ is the home folder.",
                        "minLength": 1,
                        "maxLength": MAX_PATH_CHARS
                    },
                    "first_line": {
                        "type": "integer",
                        "description": "The first line to return, starting at 1 (the default).",
                        "minimum": 1,
                        "maximum": 100_000_000
                    }
                },
                "required": ["path"]
            }),
            permission: PermissionHint::read_only(&[Capability::FileRead.id()]),
        }
    }

    async fn plan(&self, arguments: Map<String, Value>) -> Result<Plan, ToolFailure> {
        let files = self.0.clone();
        let asked = path_argument(&arguments);
        // The schema bounds the number; a float without a fraction counts
        // as an integer there.
        let first_line = arguments
            .get("first_line")
            .and_then(Value::as_f64)
            .map_or(1, |n| n as usize);
        let path = blocking(move || {
            let path = files.resolve(&asked)?;
            let kind = fs::metadata(&path).map_err(|_| unreadable())?;
            if kind.is_file() {
                Ok(path)
            } else {
                Err(ToolFailure::new(
                    FailureKind::Unsupported,
                    "That is not a file. Use list_folder for folders.",
                ))
            }
        })
        .await?;
        let files = self.0.clone();
        Ok(
            Plan::new(path.display().to_string(), read_need(&path), move || {
                blocking(move || read(&files, &path, first_line))
            })
            .summary("Read the text of this file."),
        )
    }
}

fn read(files: &Files, path: &Path, first_line: usize) -> Result<ToolOutput, ToolFailure> {
    files.still(path)?;
    let file = File::open(path).map_err(|_| unreadable())?;
    // The path may have been swapped between the check and opening it.
    files.still(path)?;
    let opened = file.metadata().map_err(|_| unreadable())?;
    if !opened.is_file() || !same_file(&opened, path) {
        return Err(changed());
    }
    let mut bytes = Vec::new();
    file.take(MAX_SCAN_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|_| unreadable())?;
    let whole = opened.len() <= MAX_SCAN_BYTES;
    if bytes.contains(&0) {
        return Err(ToolFailure::new(
            FailureKind::Unsupported,
            "That is not a plain text file.",
        ));
    }
    excerpt(&String::from_utf8_lossy(&bytes), first_line, whole)
}

#[cfg(unix)]
fn same_file(opened: &fs::Metadata, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path).is_ok_and(|m| m.dev() == opened.dev() && m.ino() == opened.ino())
}

/// Without a portable file identity the second path check has to do.
#[cfg(not(unix))]
fn same_file(_opened: &fs::Metadata, _path: &Path) -> bool {
    true
}

/// The lines from `first_line` on, within the limits. `whole` says whether
/// `text` is the complete file.
fn excerpt(text: &str, first_line: usize, whole: bool) -> Result<ToolOutput, ToolFailure> {
    let total = text.lines().count();
    let known = if whole {
        format!("{total}")
    } else {
        format!("more than {total}")
    };
    if total == 0 {
        return Ok(ToolOutput::note("The file is empty."));
    }
    if first_line > total {
        return Err(ToolFailure::new(
            FailureKind::Unsupported,
            if whole {
                format!("The file has only {total} lines.")
            } else {
                format!("Sky can read only the first {total} lines of this file.")
            },
        ));
    }
    let mut out = String::new();
    let mut last = first_line - 1;
    let mut cut = false;
    for line in text.lines().skip(first_line - 1).take(MAX_LINES) {
        if !out.is_empty() && out.len() + line.len() + 1 > MAX_TEXT_BYTES {
            break;
        }
        if last >= first_line {
            out.push('\n');
        }
        let end = (0..=line.len().min(MAX_TEXT_BYTES))
            .rev()
            .find(|i| line.is_char_boundary(*i))
            .unwrap_or(0);
        cut |= end < line.len();
        out.push_str(&line[..end]);
        last += 1;
    }
    let mut note = format!("Lines {first_line} to {last} of {known}.");
    if cut {
        note.push_str(" A very long line was shortened.");
    }
    if last < total {
        note.push_str(&format!(
            " The next part starts at first_line {}.",
            last + 1
        ));
    } else if !whole {
        note.push_str(" The rest of the file is too far in to be read.");
    }
    Ok(ToolOutput {
        note: Some(note),
        content: Some(Untrusted::new(Source::File, out)),
    })
}

#[cfg(test)]
mod tests;
