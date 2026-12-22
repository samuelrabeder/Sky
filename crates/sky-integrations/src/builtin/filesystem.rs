//! Local file system access inside folders the user shared.
//!
//! The user shares folders with `fs.read` (and optionally `fs.write`)
//! grants. Every path is resolved with the shared path policy of
//! `sky-permissions`: symbolic links are followed before the root check,
//! `..` cannot escape, and credential stores, browser profiles and Sky's own
//! data stay unreadable even inside a shared folder.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use sky_integration_sdk::permission::home_dir;
use sky_integration_sdk::{
    CancellationToken, ConnectionReport, ConnectionStatus, Entry, FsAccess, Integration,
    IntegrationContext, IntegrationError, Manifest, PermissionKind, PermissionRequest, Risk,
    ToolOutput, ToolSpec, MANIFEST_SCHEMA_VERSION,
};
use sky_permissions::paths::{PathError, PathPolicy};

use super::parse_args;

pub const ID: &str = "sky.filesystem";

const DEFAULT_READ_BYTES: u64 = 64 * 1024;
const MAX_READ_BYTES: u64 = 1024 * 1024;
const MAX_WRITE_BYTES: usize = 1024 * 1024;
const DEFAULT_LIST: usize = 200;
const MAX_LIST: usize = 1000;
const DEFAULT_RESULTS: usize = 100;
const MAX_RESULTS: usize = 500;
const MAX_DEPTH: usize = 20;
const MAX_VISITED: usize = 20_000;

pub struct FilesystemIntegration {
    manifest: Manifest,
    protected: Vec<PathBuf>,
}

impl FilesystemIntegration {
    /// `protected` are Sky's own config and data folders; they stay
    /// unreadable even if a shared folder contains them.
    pub fn new(protected: Vec<PathBuf>) -> Self {
        Self {
            manifest: Manifest {
                schema_version: MANIFEST_SCHEMA_VERSION,
                id: ID.into(),
                name: "Local files".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                description: "Lists, searches and reads files in folders you share. Writing needs a separate write grant per folder.".into(),
                author: Some("Sky".into()),
                license: Some("MIT".into()),
                homepage: None,
                sdk: "^1.0".into(),
                entry: Entry::Builtin,
                permissions: vec![
                    PermissionRequest {
                        kind: PermissionKind::FsRead,
                        scope: None,
                        reason: "Read files in the folders you choose".into(),
                        required: true,
                    },
                    PermissionRequest {
                        kind: PermissionKind::FsWrite,
                        scope: None,
                        reason: "Create or replace text files in folders you allow for writing".into(),
                        required: false,
                    },
                ],
                credentials: vec![],
                timeout_ms: Some(30_000),
            },
            protected,
        }
    }

    fn policy(&self, ctx: &IntegrationContext, access: FsAccess) -> PathPolicy {
        PathPolicy::new(
            &ctx.permissions().folders(access),
            home_dir().as_deref(),
            &self.protected,
        )
    }
}

fn path_error(e: PathError, raw: &str) -> IntegrationError {
    match e {
        PathError::OutsideRoots => {
            IntegrationError::permission_denied(format!("`{raw}` is outside the shared folders"))
        }
        PathError::Sensitive(why) => {
            IntegrationError::permission_denied(format!("`{raw}` is protected ({why})"))
        }
        PathError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
            IntegrationError::not_found(format!("`{raw}` does not exist"))
        }
        PathError::Io(io) => IntegrationError::unavailable(format!("cannot access `{raw}`: {io}")),
        other => IntegrationError::invalid_input(format!("`{raw}`: {other}")),
    }
}

fn io_error(e: std::io::Error, path: &Path) -> IntegrationError {
    let shown = path.display();
    match e.kind() {
        std::io::ErrorKind::NotFound => {
            IntegrationError::not_found(format!("`{shown}` does not exist"))
        }
        std::io::ErrorKind::PermissionDenied => {
            IntegrationError::permission_denied(format!("the system denied access to `{shown}`"))
        }
        std::io::ErrorKind::AlreadyExists => IntegrationError::invalid_input(format!(
            "`{shown}` already exists; set overwrite to replace it"
        )),
        _ => IntegrationError::unavailable(format!("cannot access `{shown}`: {e}")),
    }
}

fn modified_ms(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

fn kind_of(ft: fs::FileType) -> &'static str {
    if ft.is_symlink() {
        "symlink"
    } else if ft.is_dir() {
        "directory"
    } else if ft.is_file() {
        "file"
    } else {
        "other"
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, IntegrationError> + Send + 'static,
) -> Result<T, IntegrationError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| IntegrationError::internal("file task failed"))?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PathArgs {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ListArgs {
    path: String,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ReadArgs {
    path: String,
    offset: Option<u64>,
    max_bytes: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SearchArgs {
    path: String,
    query: String,
    max_results: Option<usize>,
    max_depth: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WriteArgs {
    path: String,
    content: String,
    #[serde(default)]
    overwrite: bool,
}

fn schema(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required, "additionalProperties": false})
}

fn read_tool(name: &str, description: &str, input_schema: Value) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema,
        risk: Risk::Low,
        read_only: true,
        requires: vec![PermissionKind::FsRead],
        timeout_ms: None,
    }
}

/// Case-insensitive match: `*` and `?` wildcards if present, otherwise a
/// substring test.
fn name_matches(name: &str, query: &str) -> bool {
    let name = name.to_lowercase();
    let query = query.to_lowercase();
    if !query.contains(['*', '?']) {
        return name.contains(&query);
    }
    let (n, p): (Vec<char>, Vec<char>) = (name.chars().collect(), query.chars().collect());
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while i < n.len() {
        if j < p.len() && (p[j] == '?' || p[j] == n[i]) {
            i += 1;
            j += 1;
        } else if j < p.len() && p[j] == '*' {
            star = Some(j);
            mark = i;
            j += 1;
        } else if let Some(s) = star {
            j = s + 1;
            mark += 1;
            i = mark;
        } else {
            return false;
        }
    }
    p[j..].iter().all(|c| *c == '*')
}

fn list_directory(policy: &PathPolicy, raw: &str, limit: usize) -> Result<Value, IntegrationError> {
    let dir = policy
        .resolve_existing(Path::new(raw))
        .map_err(|e| path_error(e, raw))?;
    let mut entries = Vec::new();
    let mut hidden = 0usize;
    for item in fs::read_dir(&dir).map_err(|e| io_error(e, &dir))? {
        let item = item.map_err(|e| io_error(e, &dir))?;
        let path = item.path();
        if policy.sensitive(&path).is_some() {
            hidden += 1;
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        entries.push(json!({
            "name": item.file_name().to_string_lossy(),
            "type": kind_of(meta.file_type()),
            "size": meta.is_file().then_some(meta.len()),
            "modifiedMs": modified_ms(&meta),
        }));
    }
    entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let total = entries.len();
    entries.truncate(limit);
    Ok(json!({
        "path": dir.to_string_lossy(),
        "entries": entries,
        "total": total,
        "truncated": total > limit,
        "hiddenProtected": hidden,
    }))
}

fn stat(policy: &PathPolicy, raw: &str) -> Result<Value, IntegrationError> {
    let path = policy
        .resolve_existing(Path::new(raw))
        .map_err(|e| path_error(e, raw))?;
    let meta = fs::metadata(&path).map_err(|e| io_error(e, &path))?;
    Ok(json!({
        "path": path.to_string_lossy(),
        "type": kind_of(meta.file_type()),
        "size": meta.len(),
        "modifiedMs": modified_ms(&meta),
        "readOnly": meta.permissions().readonly(),
    }))
}

fn read_text(
    policy: &PathPolicy,
    raw: &str,
    offset: u64,
    max: u64,
) -> Result<Value, IntegrationError> {
    let path = policy
        .resolve_existing(Path::new(raw))
        .map_err(|e| path_error(e, raw))?;
    // Asked before opening: opening a named pipe waits for a writer forever.
    let meta = fs::metadata(&path).map_err(|e| io_error(e, &path))?;
    if !meta.is_file() {
        return Err(IntegrationError::invalid_input(format!(
            "`{raw}` is not a file"
        )));
    }
    let mut file = fs::File::open(&path).map_err(|e| io_error(e, &path))?;
    let size = meta.len();
    if offset > size {
        return Err(IntegrationError::invalid_input(format!(
            "offset {offset} is beyond the end ({size} bytes)"
        )));
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| io_error(e, &path))?;
    let mut buf = Vec::with_capacity(max.min(size - offset) as usize);
    file.take(max)
        .read_to_end(&mut buf)
        .map_err(|e| io_error(e, &path))?;
    if buf.contains(&0) {
        return Err(IntegrationError::invalid_input(format!(
            "`{raw}` looks like a binary file"
        )));
    }
    let text = match std::str::from_utf8(&buf) {
        Ok(t) => t.to_owned(),
        // A multi-byte character cut at the end of the window: drop it.
        Err(e) if e.error_len().is_none() => {
            let valid = e.valid_up_to();
            buf.truncate(valid);
            String::from_utf8(buf).map_err(|_| IntegrationError::internal("utf-8"))?
        }
        Err(_) => {
            return Err(IntegrationError::invalid_input(format!(
                "`{raw}` is not UTF-8 text"
            )))
        }
    };
    let read = text.len() as u64;
    Ok(json!({
        "path": path.to_string_lossy(),
        "size": size,
        "offset": offset,
        "bytesRead": read,
        "eof": offset + read >= size,
        "text": text,
    }))
}

fn search(
    policy: &PathPolicy,
    raw: &str,
    query: &str,
    max_results: usize,
    max_depth: usize,
    cancel: &CancellationToken,
) -> Result<Value, IntegrationError> {
    let root = policy
        .resolve_existing(Path::new(raw))
        .map_err(|e| path_error(e, raw))?;
    let mut results = Vec::new();
    let mut stack = vec![(root.clone(), 0usize)];
    let mut visited = 0usize;
    let mut truncated = false;
    'walk: while let Some((dir, depth)) = stack.pop() {
        if cancel.is_cancelled() {
            return Err(IntegrationError::cancelled());
        }
        let Ok(items) = fs::read_dir(&dir) else {
            continue;
        };
        for item in items.flatten() {
            visited += 1;
            if visited > MAX_VISITED {
                truncated = true;
                break 'walk;
            }
            let path = item.path();
            if policy.sensitive(&path).is_some() {
                continue;
            }
            let Ok(ft) = item.file_type() else { continue };
            let name = item.file_name().to_string_lossy().into_owned();
            if name_matches(&name, query) {
                results.push(json!({"path": path.to_string_lossy(), "type": kind_of(ft)}));
                if results.len() >= max_results {
                    truncated = true;
                    break 'walk;
                }
            }
            // Symbolic links are listed but never followed.
            if ft.is_dir() && depth < max_depth {
                stack.push((path, depth + 1));
            }
        }
    }
    Ok(json!({
        "root": root.to_string_lossy(),
        "query": query,
        "results": results,
        "truncated": truncated,
    }))
}

fn write_text(
    policy: &PathPolicy,
    raw: &str,
    content: &str,
    overwrite: bool,
) -> Result<Value, IntegrationError> {
    if content.len() > MAX_WRITE_BYTES {
        return Err(IntegrationError::invalid_input(
            "content is larger than 1 MiB",
        ));
    }
    let target = policy
        .resolve_for_write(Path::new(raw))
        .map_err(|e| path_error(e, raw))?;
    let exists = target.exists();
    if exists && !target.is_file() {
        return Err(IntegrationError::invalid_input(format!(
            "`{raw}` is not a file"
        )));
    }
    if !overwrite || !exists {
        // `create_new` refuses to follow or replace anything that appeared
        // since the check.
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|e| io_error(e, &target))?;
        f.write_all(content.as_bytes())
            .map_err(|e| io_error(e, &target))?;
        f.sync_all().map_err(|e| io_error(e, &target))?;
    } else {
        // Replace atomically: write a sibling temp file, then rename.
        let parent = target
            .parent()
            .ok_or_else(|| IntegrationError::invalid_input("no parent folder"))?;
        let name = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp = parent.join(format!(".{name}.sky-tmp-{}-{nanos}", std::process::id()));
        let result = (|| {
            let permissions = fs::metadata(&target)?.permissions();
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)?;
            // Before the content is written: a private file must not become
            // readable for others by being replaced.
            #[cfg(unix)]
            f.set_permissions(permissions)?;
            #[cfg(not(unix))]
            drop(permissions);
            f.write_all(content.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, &target)
        })();
        if let Err(e) = result {
            let _ = fs::remove_file(&tmp);
            return Err(io_error(e, &target));
        }
    }
    Ok(json!({
        "path": target.to_string_lossy(),
        "bytesWritten": content.len(),
        "replaced": exists,
    }))
}

#[async_trait]
impl Integration for FilesystemIntegration {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn tools(&self) -> Vec<ToolSpec> {
        let path = json!({"type": "string", "description": "Absolute path inside a shared folder"});
        vec![
            read_tool(
                "list_shared_folders",
                "List the folders the user shared and whether each is writable.",
                schema(json!({}), &[]),
            ),
            read_tool(
                "list_directory",
                "List a folder's entries (name, type, size, modification time).",
                schema(json!({"path": path, "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIST}}), &["path"]),
            ),
            read_tool(
                "stat",
                "Show type, size and modification time of a file or folder.",
                schema(json!({"path": path}), &["path"]),
            ),
            read_tool(
                "read_text_file",
                "Read a UTF-8 text file, optionally a window of it (default 64 KiB, at most 1 MiB).",
                schema(json!({
                    "path": path,
                    "offset": {"type": "integer", "minimum": 0},
                    "maxBytes": {"type": "integer", "minimum": 1, "maximum": MAX_READ_BYTES}
                }), &["path"]),
            ),
            read_tool(
                "search_files",
                "Find files and folders by name below a folder. `query` is a case-insensitive substring or a pattern with * and ?. Symbolic links are not followed.",
                schema(json!({
                    "path": path,
                    "query": {"type": "string", "minLength": 1, "maxLength": 200},
                    "maxResults": {"type": "integer", "minimum": 1, "maximum": MAX_RESULTS},
                    "maxDepth": {"type": "integer", "minimum": 0, "maximum": MAX_DEPTH}
                }), &["path", "query"]),
            ),
            ToolSpec {
                name: "write_text_file".into(),
                description: "Create a UTF-8 text file (at most 1 MiB) in a folder shared for writing. Replacing an existing file needs overwrite=true and is atomic.".into(),
                input_schema: schema(json!({
                    "path": path,
                    "content": {"type": "string"},
                    "overwrite": {"type": "boolean", "default": false}
                }), &["path", "content"]),
                risk: Risk::High,
                read_only: false,
                requires: vec![PermissionKind::FsWrite],
                timeout_ms: None,
            },
        ]
    }

    async fn check_connection(
        &self,
        ctx: &IntegrationContext,
    ) -> Result<ConnectionReport, IntegrationError> {
        let folders = ctx.permissions().folders(FsAccess::Read);
        let missing: Vec<String> = folders
            .iter()
            .filter(|f| fs::read_dir(f).is_err())
            .map(|f| f.display().to_string())
            .collect();
        Ok(if folders.is_empty() {
            ConnectionReport::new(ConnectionStatus::NeedsAuth, "no folder is shared")
        } else if missing.is_empty() {
            ConnectionReport::new(
                ConnectionStatus::Connected,
                format!("{} shared folder(s) readable", folders.len()),
            )
        } else {
            ConnectionReport::new(
                ConnectionStatus::Degraded,
                format!("not readable: {}", missing.join(", ")),
            )
        })
    }

    async fn call_tool(
        &self,
        ctx: &IntegrationContext,
        tool: &str,
        args: Value,
    ) -> Result<ToolOutput, IntegrationError> {
        let read = self.policy(ctx, FsAccess::Read);
        let value = match tool {
            "list_shared_folders" => {
                let _: serde_json::Map<String, Value> = parse_args(args)?;
                let writable = ctx.permissions().folders(FsAccess::Write);
                let folders: Vec<Value> = ctx
                    .permissions()
                    .folders(FsAccess::Read)
                    .into_iter()
                    .map(
                        |f| json!({"path": f.to_string_lossy(), "writable": writable.contains(&f)}),
                    )
                    .collect();
                json!({ "folders": folders })
            }
            "list_directory" => {
                let a: ListArgs = parse_args(args)?;
                ctx.note(&a.path);
                let limit = a.limit.unwrap_or(DEFAULT_LIST).clamp(1, MAX_LIST);
                blocking(move || list_directory(&read, &a.path, limit)).await?
            }
            "stat" => {
                let a: PathArgs = parse_args(args)?;
                ctx.note(&a.path);
                blocking(move || stat(&read, &a.path)).await?
            }
            "read_text_file" => {
                let a: ReadArgs = parse_args(args)?;
                ctx.note(&a.path);
                let max = a
                    .max_bytes
                    .unwrap_or(DEFAULT_READ_BYTES)
                    .clamp(1, MAX_READ_BYTES);
                blocking(move || read_text(&read, &a.path, a.offset.unwrap_or(0), max)).await?
            }
            "search_files" => {
                let a: SearchArgs = parse_args(args)?;
                if a.query.is_empty() || a.query.chars().count() > 200 {
                    return Err(IntegrationError::invalid_input(
                        "query must be 1-200 characters",
                    ));
                }
                ctx.note(format!("{} ({})", a.path, a.query));
                let max_results = a
                    .max_results
                    .unwrap_or(DEFAULT_RESULTS)
                    .clamp(1, MAX_RESULTS);
                let max_depth = a.max_depth.unwrap_or(8).min(MAX_DEPTH);
                let cancel = ctx.cancel_token().clone();
                blocking(move || search(&read, &a.path, &a.query, max_results, max_depth, &cancel))
                    .await?
            }
            "write_text_file" => {
                let a: WriteArgs = parse_args(args)?;
                ctx.note(&a.path);
                let write = self.policy(ctx, FsAccess::Write);
                blocking(move || write_text(&write, &a.path, &a.content, a.overwrite)).await?
            }
            other => {
                return Err(IntegrationError::not_found(format!(
                    "unknown tool `{other}`"
                )))
            }
        };
        Ok(ToolOutput::json(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_integration_sdk::testing::{test_context, StaticPermissions};

    struct Fixture {
        _dir: tempfile::TempDir,
        shared: PathBuf,
        outside: PathBuf,
        fs: FilesystemIntegration,
    }

    fn fixture() -> Fixture {
        use sky_permissions::paths::canonicalize;
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared");
        let outside = dir.path().join("outside");
        fs::create_dir_all(shared.join("sub/deeper")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(shared.join("notes.md"), "# Hello\nworld").unwrap();
        fs::write(shared.join("sub/report.TXT"), "q3").unwrap();
        fs::write(shared.join("sub/deeper/report-old.txt"), "q2").unwrap();
        fs::write(shared.join(".env"), "SECRET=1").unwrap();
        fs::write(shared.join("bin.dat"), [0u8, 1, 2]).unwrap();
        fs::write(outside.join("secret.txt"), "nope").unwrap();
        Fixture {
            shared: canonicalize(&shared).unwrap(),
            outside: canonicalize(&outside).unwrap(),
            _dir: dir,
            fs: FilesystemIntegration::new(vec![]),
        }
    }

    fn ctx(f: &Fixture, write: bool) -> IntegrationContext {
        test_context(
            ID,
            StaticPermissions {
                read_folders: vec![f.shared.clone()],
                write_folders: if write {
                    vec![f.shared.clone()]
                } else {
                    vec![]
                },
                ..Default::default()
            },
            [],
        )
    }

    async fn call(
        f: &Fixture,
        write: bool,
        tool: &str,
        args: Value,
    ) -> Result<Value, IntegrationError> {
        let out = f.fs.call_tool(&ctx(f, write), tool, args).await?;
        match out.content.into_iter().next() {
            Some(sky_integration_sdk::Content::Json { value }) => Ok(value),
            other => panic!("unexpected {other:?}"),
        }
    }

    fn p(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn manifest_is_valid() {
        let f = FilesystemIntegration::new(vec![]);
        f.manifest()
            .validate(sky_integration_sdk::ManifestOrigin::Builtin)
            .unwrap();
        for t in f.tools() {
            sky_integration_sdk::validate_tool_name(&t.name).unwrap();
        }
    }

    #[tokio::test]
    async fn lists_and_hides_protected_entries() {
        let f = fixture();
        let v = call(&f, false, "list_directory", json!({"path": p(&f.shared)}))
            .await
            .unwrap();
        let names: Vec<&str> = v["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["bin.dat", "notes.md", "sub"]);
        assert_eq!(v["hiddenProtected"], 1);
    }

    #[tokio::test]
    async fn reads_text_with_window() {
        let f = fixture();
        let path = p(&f.shared.join("notes.md"));
        let v = call(&f, false, "read_text_file", json!({"path": path}))
            .await
            .unwrap();
        assert_eq!(v["text"], "# Hello\nworld");
        assert_eq!(v["eof"], true);
        let v = call(
            &f,
            false,
            "read_text_file",
            json!({"path": path, "offset": 2, "maxBytes": 5}),
        )
        .await
        .unwrap();
        assert_eq!(v["text"], "Hello");
        assert_eq!(v["eof"], false);
    }

    #[tokio::test]
    async fn cut_multibyte_character_is_dropped() {
        let f = fixture();
        let path = f.shared.join("umlaut.txt");
        fs::write(&path, "aä").unwrap();
        let v = call(
            &f,
            false,
            "read_text_file",
            json!({"path": p(&path), "maxBytes": 2}),
        )
        .await
        .unwrap();
        assert_eq!(v["text"], "a");
    }

    #[tokio::test]
    async fn refuses_outside_traversal_sensitive_and_binary() {
        let f = fixture();
        let outside = p(&f.outside.join("secret.txt"));
        let e = call(&f, false, "read_text_file", json!({"path": outside}))
            .await
            .unwrap_err();
        assert_eq!(e.kind, sky_integration_sdk::ErrorKind::PermissionDenied);

        let traversal = format!("{}/../outside/secret.txt", p(&f.shared));
        let e = call(&f, false, "read_text_file", json!({"path": traversal}))
            .await
            .unwrap_err();
        assert_eq!(e.kind, sky_integration_sdk::ErrorKind::PermissionDenied);

        let e = call(
            &f,
            false,
            "read_text_file",
            json!({"path": p(&f.shared.join(".env"))}),
        )
        .await
        .unwrap_err();
        assert_eq!(e.kind, sky_integration_sdk::ErrorKind::PermissionDenied);

        let e = call(
            &f,
            false,
            "read_text_file",
            json!({"path": p(&f.shared.join("bin.dat"))}),
        )
        .await
        .unwrap_err();
        assert!(e.message.contains("binary"));

        let e = call(&f, false, "read_text_file", json!({"path": "relative.txt"}))
            .await
            .unwrap_err();
        assert_eq!(e.kind, sky_integration_sdk::ErrorKind::InvalidInput);

        let e = call(
            &f,
            false,
            "read_text_file",
            json!({"path": p(&f.shared), "extra": 1}),
        )
        .await
        .unwrap_err();
        assert_eq!(e.kind, sky_integration_sdk::ErrorKind::InvalidInput);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlink_out_of_the_share_is_refused() {
        let f = fixture();
        let link = f.shared.join("escape");
        std::os::unix::fs::symlink(&f.outside, &link).unwrap();
        let e = call(
            &f,
            false,
            "read_text_file",
            json!({"path": p(&link.join("secret.txt"))}),
        )
        .await
        .unwrap_err();
        assert_eq!(e.kind, sky_integration_sdk::ErrorKind::PermissionDenied);
        // Search lists the link but does not descend into it.
        let v = call(
            &f,
            false,
            "search_files",
            json!({"path": p(&f.shared), "query": "secret"}),
        )
        .await
        .unwrap();
        assert!(v["results"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn search_by_substring_and_glob() {
        let f = fixture();
        let v = call(
            &f,
            false,
            "search_files",
            json!({"path": p(&f.shared), "query": "report"}),
        )
        .await
        .unwrap();
        assert_eq!(v["results"].as_array().unwrap().len(), 2);
        let v = call(
            &f,
            false,
            "search_files",
            json!({"path": p(&f.shared), "query": "*.txt"}),
        )
        .await
        .unwrap();
        assert_eq!(
            v["results"].as_array().unwrap().len(),
            2,
            "case-insensitive"
        );
        let v = call(
            &f,
            false,
            "search_files",
            json!({"path": p(&f.shared), "query": "report", "maxDepth": 1}),
        )
        .await
        .unwrap();
        assert_eq!(v["results"].as_array().unwrap().len(), 1);
        let v = call(
            &f,
            false,
            "search_files",
            json!({"path": p(&f.shared), "query": "env"}),
        )
        .await
        .unwrap();
        assert!(
            v["results"].as_array().unwrap().is_empty(),
            "protected names are skipped"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn replacing_a_private_file_keeps_it_private() {
        use std::os::unix::fs::PermissionsExt;
        let f = fixture();
        let target = f.shared.join("private.txt");
        fs::write(&target, "old").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        call(
            &f,
            true,
            "write_text_file",
            json!({"path": p(&target), "content": "new", "overwrite": true}),
        )
        .await
        .unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_named_pipe_is_refused_without_waiting() {
        let f = fixture();
        let pipe = f.shared.join("pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(made.success());
        let refused = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            call(&f, false, "read_text_file", json!({"path": p(&pipe)})),
        )
        .await
        .expect("must not wait for a writer");
        assert!(refused.unwrap_err().message.contains("not a file"));
    }

    #[test]
    fn glob_matching() {
        assert!(name_matches("Report.TXT", "*.txt"));
        assert!(name_matches("a.rs", "?.rs"));
        assert!(!name_matches("ab.rs", "?.rs"));
        assert!(name_matches("main.rs", "ain"));
        assert!(name_matches("x", "*"));
        assert!(!name_matches("abc", "a*d"));
    }

    #[tokio::test]
    async fn writes_need_write_grant_and_respect_overwrite() {
        let f = fixture();
        let target = p(&f.shared.join("new.txt"));
        let e = call(
            &f,
            false,
            "write_text_file",
            json!({"path": target, "content": "x"}),
        )
        .await
        .unwrap_err();
        assert_eq!(e.kind, sky_integration_sdk::ErrorKind::PermissionDenied);

        let v = call(
            &f,
            true,
            "write_text_file",
            json!({"path": target, "content": "one"}),
        )
        .await
        .unwrap();
        assert_eq!(v["replaced"], false);
        let e = call(
            &f,
            true,
            "write_text_file",
            json!({"path": target, "content": "two"}),
        )
        .await
        .unwrap_err();
        assert!(e.message.contains("already exists"));
        let v = call(
            &f,
            true,
            "write_text_file",
            json!({"path": target, "content": "two", "overwrite": true}),
        )
        .await
        .unwrap();
        assert_eq!(v["replaced"], true);
        assert_eq!(fs::read_to_string(&target).unwrap(), "two");
        let leftovers = fs::read_dir(&f.shared)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("sky-tmp"))
            .count();
        assert_eq!(leftovers, 0);

        let e = call(
            &f,
            true,
            "write_text_file",
            json!({"path": p(&f.outside.join("x.txt")), "content": "x"}),
        )
        .await
        .unwrap_err();
        assert_eq!(e.kind, sky_integration_sdk::ErrorKind::PermissionDenied);
        let e = call(
            &f,
            true,
            "write_text_file",
            json!({"path": p(&f.shared.join(".env")), "content": "x", "overwrite": true}),
        )
        .await
        .unwrap_err();
        assert_eq!(e.kind, sky_integration_sdk::ErrorKind::PermissionDenied);
    }

    #[tokio::test]
    async fn connection_report() {
        let f = fixture();
        let r = f.fs.check_connection(&ctx(&f, false)).await.unwrap();
        assert_eq!(r.status, ConnectionStatus::Connected);
        let empty = test_context(ID, StaticPermissions::default(), []);
        assert_eq!(
            f.fs.check_connection(&empty).await.unwrap().status,
            ConnectionStatus::NeedsAuth
        );
    }
}
