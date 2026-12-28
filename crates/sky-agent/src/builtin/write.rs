//! Creating and changing text files in the folder of a task (ADR 0023).
//!
//! The question shows the difference between what is on disk and exactly the
//! bytes that would be written. [`Workspace::write`] refuses when the file no
//! longer holds what was compared.
//!
//! To show the difference a tool reads the file before anyone was asked. What
//! it learns must not reach the model that way, so a call that fails because
//! of the content asks for permission to read first ([`tell_after_reading`]).

use super::*;
use crate::workspace::{self, WorkspaceError, MAX_FILE_BYTES};
use sky_permissions::FileChange;

const MAX_ROOT_CHARS: usize = 200;

/// Creates a file or replaces all of its text.
pub struct WriteFile(pub(super) Arc<Workspace>);

#[async_trait]
impl Tool for WriteFile {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "write_file".into(),
            description: format!(
                "Creates one text file with this content, or replaces all of its text. Missing \
                 folders are created. Prefer edit_file for small changes. {}",
                place(&self.0)
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": path_property(),
                    "content": {
                        "type": "string",
                        "description": "The complete new text of the file."
                    }
                },
                "required": ["path", "content"]
            }),
            permission: hint(),
        }
    }

    async fn plan(&self, arguments: Map<String, Value>) -> Result<Plan, ToolFailure> {
        let workspace = self.0.clone();
        blocking(move || {
            let path = target(&workspace, &arguments)?;
            let old = workspace::read(&path).map_err(failure)?;
            plan(workspace, path, old, text_argument(&arguments, "content"))
        })
        .await
    }
}

/// Replaces a passage of a file.
pub struct EditFile(pub(super) Arc<Workspace>);

#[async_trait]
impl Tool for EditFile {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "edit_file".into(),
            description: format!(
                "Replaces one passage of a text file. old_text must match the file exactly and \
                 occur only once; read the file first. {}",
                place(&self.0)
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": path_property(),
                    "old_text": {
                        "type": "string",
                        "description": "The passage to replace, with its line breaks and spaces.",
                        "minLength": 1
                    },
                    "new_text": {
                        "type": "string",
                        "description": "What takes its place. Empty removes the passage."
                    },
                    "replace_all": {
                        "type": "boolean",
                        "description": "Replace every occurrence instead of exactly one."
                    }
                },
                "required": ["path", "old_text", "new_text"]
            }),
            permission: hint(),
        }
    }

    async fn plan(&self, arguments: Map<String, Value>) -> Result<Plan, ToolFailure> {
        let workspace = self.0.clone();
        blocking(move || {
            let path = target(&workspace, &arguments)?;
            let Some(old) = workspace::read(&path).map_err(failure)? else {
                return Err(ToolFailure::new(
                    FailureKind::NotFound,
                    "There is no such file. Use write_file to create one.",
                ));
            };
            let Some(text) = as_text(&old) else {
                return Ok(tell_after_reading(&path, no_text()));
            };
            let all = arguments.get("replace_all") == Some(&Value::Bool(true));
            let edited = edit(
                text,
                &text_argument(&arguments, "old_text"),
                &text_argument(&arguments, "new_text"),
                all,
            );
            match edited {
                Ok(new) => plan(workspace, path, Some(old), new),
                Err(e) => Ok(tell_after_reading(&path, e)),
            }
        })
        .await
    }
}

fn hint() -> PermissionHint {
    PermissionHint {
        effect: Effect::Modifies,
        capabilities: vec![
            Capability::FileWrite.id().into(),
            Capability::FileRead.id().into(),
        ],
        leaves_device: false,
    }
}

fn path_property() -> Value {
    json!({
        "type": "string",
        "description": "The file, relative to the task folder, for example src/main.rs.",
        "minLength": 1,
        "maxLength": MAX_PATH_CHARS
    })
}

fn place(workspace: &Workspace) -> String {
    format!(
        "Works only in the task folder {}. The user sees the change and decides.",
        sanitize_display(&workspace.root().display().to_string(), MAX_ROOT_CHARS)
    )
}

fn text_argument(arguments: &Map<String, Value>, name: &str) -> String {
    arguments
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn target(workspace: &Workspace, arguments: &Map<String, Value>) -> Result<PathBuf, ToolFailure> {
    let path = expand(
        &path_argument(arguments),
        workspace.home(),
        Some(workspace.root()),
    );
    workspace.resolve(&path).map_err(failure)
}

fn plan(
    workspace: Arc<Workspace>,
    path: PathBuf,
    old: Option<Vec<u8>>,
    new: String,
) -> Result<Plan, ToolFailure> {
    if new.contains('\0') {
        return Err(ToolFailure::new(
            FailureKind::Unsupported,
            "The new text contains a NUL character.",
        ));
    }
    if new.len() as u64 > MAX_FILE_BYTES {
        return Err(failure(WorkspaceError::TooLarge));
    }
    let change = match &old {
        None => FileChange::between(None, &new),
        Some(bytes) => {
            let Some(text) = as_text(bytes) else {
                return Ok(tell_after_reading(&path, no_text()));
            };
            if text == new {
                return Ok(tell_after_reading(
                    &path,
                    ToolFailure::new(
                        FailureKind::Failed,
                        "The file already has exactly this text.",
                    ),
                ));
            }
            workspace::writable(&path).map_err(|e| failure(e.into()))?;
            FileChange::between(Some(text), &new)
        }
    };
    let note = match old {
        None => format!("The file was created with {} lines.", change.added),
        Some(_) => format!(
            "The file was changed: {} lines added, {} removed.",
            change.added, change.removed
        ),
    };
    let needs = vec![Need {
        capability: Capability::FileWrite,
        scope: Scope::Path(path.clone()),
    }];
    let summary = match old {
        None => "Create this file.",
        Some(_) => "Change this file.",
    };
    Ok(Plan::new(path.display().to_string(), needs, move || {
        blocking(move || {
            workspace
                .write(&path, old.as_deref(), new.as_bytes())
                .map_err(failure)?;
            Ok(ToolOutput::note(note))
        })
    })
    .summary(summary)
    .change(change))
}

/// A failure that says something about the content of the file: the model
/// only hears it when it may read the file.
fn tell_after_reading(path: &Path, failure: ToolFailure) -> Plan {
    Plan::new(path.display().to_string(), read_need(path), || async {
        Err(failure)
    })
    .summary("Read the text of this file.")
}

fn as_text(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes)
        .ok()
        .filter(|t| !t.contains('\0'))
}

fn edit(text: &str, old: &str, new: &str, all: bool) -> Result<String, ToolFailure> {
    // Models write `\n`. A file that uses `\r\n` throughout keeps it.
    let windows = text.contains("\r\n") && !text.replace("\r\n", "").contains('\n');
    let fit = |s: &str| {
        let plain = s.replace("\r\n", "\n");
        if windows {
            plain.replace('\n', "\r\n")
        } else {
            plain
        }
    };
    // Mixed line endings are matched as they were given.
    let mixed = !windows && text.contains("\r\n");
    let (old, new) = if mixed {
        (old.to_owned(), new.to_owned())
    } else {
        (fit(old), fit(new))
    };
    let no_match = |m: String| Err(ToolFailure::new(FailureKind::Failed, m));
    match text.matches(old.as_str()).count() {
        0 => no_match("old_text does not occur in the file. Read it again.".into()),
        1 => Ok(text.replacen(&old, &new, 1)),
        _ if all => {
            // Bounded before it is built: a short passage can occur often.
            let count = text.matches(old.as_str()).count();
            if text.len() + count * new.len() > 2 * MAX_FILE_BYTES as usize {
                return Err(failure(WorkspaceError::TooLarge));
            }
            Ok(text.replace(&old, &new))
        }
        n => no_match(format!(
            "old_text occurs {n} times. Include more of the text around it, or set replace_all."
        )),
    }
}

fn no_text() -> ToolFailure {
    ToolFailure::new(FailureKind::Unsupported, "That is not a plain text file.")
}

fn failure(e: WorkspaceError) -> ToolFailure {
    let (kind, message) = match e {
        WorkspaceError::Path(PathError::OutsideRoots) => (
            FailureKind::Outside,
            "Sky can only write inside the task folder.",
        ),
        WorkspaceError::Path(PathError::Sensitive(_)) => {
            (FailureKind::Protected, "Sky does not write there.")
        }
        WorkspaceError::Path(PathError::Io(_)) => {
            (FailureKind::Failed, "The path could not be resolved.")
        }
        WorkspaceError::Path(_) => (FailureKind::Failed, "The path is not valid."),
        WorkspaceError::Closed => (
            FailureKind::Failed,
            "The user closed the task folder. Nothing was written.",
        ),
        WorkspaceError::Changed => (
            FailureKind::Failed,
            "The file changed while the user was being asked. Nothing was written. Read it again.",
        ),
        WorkspaceError::TooLarge => (FailureKind::Unsupported, "The file is too large (1 MiB)."),
        WorkspaceError::NotAFile => (FailureKind::Unsupported, "That is not a file."),
        WorkspaceError::TooManyFiles => (
            FailureKind::Failed,
            "Too many files were changed in this task.",
        ),
        WorkspaceError::Backup(_) => (
            FailureKind::Failed,
            "The old content could not be kept, so nothing was written.",
        ),
        WorkspaceError::Io(_) | WorkspaceError::UnknownTask | WorkspaceError::Damaged => {
            (FailureKind::Failed, "The file could not be written.")
        }
    };
    ToolFailure::new(kind, message)
}
