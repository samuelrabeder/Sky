//! Local Model Context Protocol servers over stdio.
//!
//! Sky acts as an MCP *client*: it starts a server process the user
//! configured or installed, speaks JSON-RPC 2.0 over newline-delimited
//! stdin/stdout, and exposes the server's tools through the host. This is
//! also the runtime for user-installed extensions (`mcpStdio` entry).
//!
//! Trust model: a stdio server is a native program running with the user's
//! rights. Sky cannot sandbox it. Granting `process` for its command is a
//! trust decision the UI must present as such. What Sky does control:
//! - the process starts only after that grant, with a cleared environment
//!   (a short allowlist plus the variables the manifest declares);
//! - every tool counts as at least `Medium` risk whatever the server claims,
//!   so each call goes through the approver;
//! - tool names, descriptions and results are untrusted data, size-limited;
//! - requests from the server (sampling, roots, elicitation) are refused;
//! - the process and, on Unix, what it started are killed on disable and
//!   shutdown; when Sky crashes they only see their input close;
//! - without a configured folder it starts in its own empty, owner-only
//!   folder (not the shared temp folder), removed when the server stops;
//! - the host asks before every start, with the exact command line, folder
//!   and variable names (see `Approver::approve_launch`).

use std::collections::{HashMap, VecDeque};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{json, Value};
use sky_integration_sdk::{
    CancellationToken, ConnectionReport, ConnectionStatus, Content, Entry, ErrorKind, Integration,
    IntegrationContext, IntegrationError, Manifest, ManifestOrigin, PermissionKind,
    PermissionRequest, Risk, ToolOutput, ToolSpec, MANIFEST_SCHEMA_VERSION,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::oneshot;

use crate::host::ExtensionFactory;

/// Protocol revisions this client implements, newest first.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] =
    &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOOLS: usize = 256;
const MAX_TOOL_PAGES: usize = 20;
const MAX_DESCRIPTION_CHARS: usize = 1000;
const STDERR_TAIL_BYTES: usize = 4096;
/// What an error message quotes of the server's error output.
const QUOTED_LINES: usize = 4;
const QUOTED_LINE_CHARS: usize = 160;
/// How long the end of a server waits for the rest of its error output.
const STDERR_GRACE: Duration = Duration::from_millis(300);
const MAX_RESTARTS: usize = 3;
const RESTART_WINDOW: Duration = Duration::from_secs(300);
const STOP_GRACE: Duration = Duration::from_secs(2);

/// Environment variables passed through from Sky's own environment. All
/// others are removed before the server starts.
const PASS_THROUGH_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USERPROFILE",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "TEMP",
    "TMP",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "XDG_RUNTIME_DIR",
    // How programs reach the network here: without them a package runner
    // cannot download a server behind a company proxy.
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "REQUESTS_CA_BUNDLE",
    "CURL_CA_BUNDLE",
];

/// Settings for a local MCP server the user adds by hand. Turned into a
/// regular user manifest, so it gets the same validation, grants and
/// activity log as an installed extension.
#[derive(Debug, Clone)]
pub struct LocalServerConfig {
    pub id: String,
    pub name: String,
    pub description: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
    pub cwd: Option<String>,
    pub timeout_ms: Option<u64>,
}

impl LocalServerConfig {
    pub fn into_manifest(self) -> Manifest {
        Manifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            id: self.id,
            name: self.name,
            version: "0.0.0".into(),
            description: self.description,
            author: None,
            license: None,
            homepage: None,
            sdk: "^1.0".into(),
            entry: Entry::McpStdio {
                command: self.command.clone(),
                args: self.args,
                env: self.env,
                credential_env: Default::default(),
                cwd: self.cwd,
            },
            permissions: vec![PermissionRequest {
                kind: PermissionKind::Process,
                scope: Some(self.command),
                reason: "Start this MCP server on your computer".into(),
                required: true,
            }],
            credentials: vec![],
            timeout_ms: self.timeout_ms,
        }
    }
}

/// Factory for [`crate::IntegrationHost::with_extension_factory`].
pub fn extension_factory() -> ExtensionFactory {
    Arc::new(|manifest| {
        McpIntegration::from_manifest(manifest).map(|m| Arc::new(m) as Arc<dyn Integration>)
    })
}

struct Rpc {
    code: i64,
    message: String,
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, Rpc>>>>>;

/// The programs a server started. `npx` and `uvx` run the real server as a
/// child, which would outlive them.
#[cfg(unix)]
struct ProcessGroup(Option<rustix::process::Pid>);

#[cfg(unix)]
impl ProcessGroup {
    /// `child` must lead its own group.
    fn of(child: &Child) -> Self {
        let pid = child.id().and_then(|id| i32::try_from(id).ok());
        Self(pid.and_then(rustix::process::Pid::from_raw))
    }

    /// Kills what is left of the group, once.
    fn end(&mut self) {
        if let Some(leader) = self.0.take() {
            // Fails when all of them have already ended.
            let _ = rustix::process::kill_process_group(leader, rustix::process::Signal::KILL);
        }
    }
}

#[cfg(unix)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.end();
    }
}

struct Connection {
    #[cfg(unix)]
    group: Mutex<ProcessGroup>,
    child: tokio::sync::Mutex<Child>,
    stdin: Arc<tokio::sync::Mutex<Option<ChildStdin>>>,
    pending: Pending,
    next_id: AtomicU64,
    closed: CancellationToken,
    stderr: Arc<Mutex<VecDeque<u8>>>,
    /// Stored values given to the server; they never appear in a message.
    secrets: Vec<String>,
    /// Server name/version and protocol revision, set once after
    /// initialisation.
    info: std::sync::OnceLock<(String, String)>,
    tasks: Vec<tokio::task::AbortHandle>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

async fn write_message(
    stdin: &tokio::sync::Mutex<Option<ChildStdin>>,
    msg: &Value,
) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(msg)?;
    line.push(b'\n');
    let mut guard = stdin.lock().await;
    let pipe = guard
        .as_mut()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "stdin closed"))?;
    pipe.write_all(&line).await?;
    pipe.flush().await
}

/// Windows starts `npx.cmd` only by its full name, but everyone writes `npx`.
#[cfg(windows)]
fn program(command: &str) -> std::path::PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    script_in_path(command, &path).unwrap_or_else(|| command.into())
}

#[cfg(not(windows))]
fn program(command: &str) -> &str {
    command
}

/// The first `.cmd` or `.bat` file for a bare name, unless a folder before
/// it holds an `.exe`, which the system finds itself.
#[cfg(any(windows, test))]
fn script_in_path(command: &str, path: &std::ffi::OsStr) -> Option<std::path::PathBuf> {
    if command.contains(['/', '\\', '.', ':']) {
        return None;
    }
    for dir in std::env::split_paths(path).filter(|d| d.is_absolute()) {
        if dir.join(format!("{command}.exe")).is_file() {
            return None;
        }
        for extension in ["cmd", "bat"] {
            let file = dir.join(format!("{command}.{extension}"));
            if file.is_file() {
                return Some(file);
            }
        }
    }
    None
}

enum Line {
    Data(Vec<u8>),
    TooLong,
    Eof,
}

async fn read_line(reader: &mut BufReader<ChildStdout>) -> std::io::Result<Line> {
    let mut line = Vec::new();
    let mut too_long = false;
    loop {
        let buf = reader.fill_buf().await?;
        if buf.is_empty() {
            return Ok(if too_long {
                Line::TooLong
            } else if line.is_empty() {
                Line::Eof
            } else {
                Line::Data(line)
            });
        }
        if let Some(i) = buf.iter().position(|b| *b == b'\n') {
            if !too_long {
                line.extend_from_slice(&buf[..i]);
            }
            reader.consume(i + 1);
            return Ok(if too_long {
                Line::TooLong
            } else {
                Line::Data(line)
            });
        }
        let n = buf.len();
        if !too_long {
            line.extend_from_slice(buf);
            if line.len() > MAX_LINE_BYTES {
                too_long = true;
                line = Vec::new();
            }
        }
        reader.consume(n);
    }
}

/// `text` without user names and passwords in addresses. A package runner
/// names the proxy it could not reach, and messages are stored.
fn without_logins(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || "/?#\"'<>`".contains(c))
            .unwrap_or(tail.len());
        let host = tail[..end].rfind('@').map_or(0, |at| at + 1);
        out.push_str(&tail[host..end]);
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Text of the server for a message: no logins, no control characters, then
/// cut. In this order, because half a password is no longer found.
fn clean(text: &str, max: usize) -> String {
    let text = without_logins(text);
    let mut out: String = text
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .take(max)
        .collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

/// The lines of an error output that say what went wrong: the first ones that
/// speak of an error, otherwise the last ones. `npm` ends with the path of a
/// log file, and stack traces follow the reason.
fn telling_lines(output: &str) -> String {
    let lines: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains("A complete log of this run"))
        .collect();
    let errors: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.to_ascii_lowercase().contains("error"))
        .take(QUOTED_LINES)
        .collect();
    let chosen = if errors.is_empty() {
        &lines[lines.len().saturating_sub(QUOTED_LINES)..]
    } else {
        &errors[..]
    };
    let short: Vec<String> = chosen.iter().map(|l| clean(l, QUOTED_LINE_CHARS)).collect();
    short.join(" · ")
}

impl Connection {
    fn stderr_tail(&self) -> String {
        let bytes: Vec<u8> = self
            .stderr
            .lock()
            .map(|b| b.iter().copied().collect())
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        // A full buffer starts in the middle of a line, perhaps of a secret.
        let text = match text.split_once('\n') {
            Some((_, whole_lines)) if bytes.len() >= STDERR_TAIL_BYTES => whole_lines,
            _ => &text,
        };
        self.without_secrets(text.trim())
    }

    /// Before anything is cut: a part of a secret would not be recognised.
    fn without_secrets(&self, text: &str) -> String {
        self.secrets
            .iter()
            .fold(text.to_owned(), |t, s| t.replace(s, "[redacted]"))
    }

    fn gone(&self) -> IntegrationError {
        let tail = self.stderr_tail();
        let tail = telling_lines(&tail);
        IntegrationError::not_connected(if tail.is_empty() {
            "the MCP server stopped".to_string()
        } else {
            format!("the MCP server stopped: {tail}")
        })
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), IntegrationError> {
        write_message(
            &self.stdin,
            &json!({"jsonrpc": "2.0", "method": method, "params": params}),
        )
        .await
        .map_err(|_| self.gone())
    }

    async fn request(
        self: &Arc<Self>,
        method: &str,
        params: Value,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Value, IntegrationError> {
        if self.closed.is_cancelled() {
            return Err(self.gone());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().expect("pending lock").insert(id, tx);
        let mut guard = RequestGuard {
            conn: self.clone(),
            id,
            done: false,
        };
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if write_message(&self.stdin, &msg).await.is_err() {
            guard.done = true;
            self.pending.lock().expect("pending lock").remove(&id);
            return Err(self.gone());
        }
        let result = tokio::select! {
            r = rx => {
                guard.done = true;
                match r {
                    Ok(Ok(v)) => Ok(v),
                    Ok(Err(e)) => Err(map_rpc(Rpc {
                        message: self.without_secrets(&e.message),
                        ..e
                    })),
                    Err(_) => Err(self.gone()),
                }
            }
            _ = tokio::time::sleep(timeout) => Err(IntegrationError::timeout(timeout)),
            _ = cancel.cancelled() => Err(IntegrationError::cancelled()),
        };
        drop(guard);
        result
    }
}

/// Removes a pending request and tells the server it was cancelled when the
/// caller stops waiting (timeout, cancel, or the task being aborted).
struct RequestGuard {
    conn: Arc<Connection>,
    id: u64,
    done: bool,
}

impl Drop for RequestGuard {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        self.conn
            .pending
            .lock()
            .map(|mut p| p.remove(&self.id))
            .ok();
        if self.conn.closed.is_cancelled() {
            return;
        }
        let conn = self.conn.clone();
        let id = self.id;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = conn
                    .notify(
                        "notifications/cancelled",
                        json!({"requestId": id, "reason": "cancelled by Sky"}),
                    )
                    .await;
            });
        }
    }
}

fn map_rpc(e: Rpc) -> IntegrationError {
    let msg = clean(&e.message, 300);
    match e.code {
        -32602 => {
            IntegrationError::invalid_input(format!("the MCP server rejected the arguments: {msg}"))
        }
        -32601 => {
            IntegrationError::not_found(format!("the MCP server does not support this: {msg}"))
        }
        _ => IntegrationError::protocol(format!("MCP error {}: {msg}", e.code)),
    }
}

async fn reader_loop(
    stdout: ChildStdout,
    pending: Pending,
    stdin: Arc<tokio::sync::Mutex<Option<ChildStdin>>>,
    tools_dirty: Arc<AtomicBool>,
    closed: CancellationToken,
    stderr_read: CancellationToken,
) {
    let mut reader = BufReader::new(stdout);
    loop {
        let line = match read_line(&mut reader).await {
            Ok(Line::Data(l)) => l,
            Ok(Line::TooLong) => continue,
            Ok(Line::Eof) | Err(_) => break,
        };
        // Servers sometimes print logs to stdout; non-JSON lines are skipped.
        let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let method = msg.get("method").and_then(Value::as_str);
        let id = msg
            .get("id")
            .filter(|v| v.is_u64() || v.is_string())
            .cloned();
        match (method, id) {
            (None, Some(id)) => {
                let Some(id) = id.as_u64() else { continue };
                let reply = if let Some(result) = msg.get("result") {
                    Ok(result.clone())
                } else {
                    let err = msg.get("error").cloned().unwrap_or(Value::Null);
                    Err(Rpc {
                        code: err["code"].as_i64().unwrap_or(-32603),
                        message: err["message"]
                            .as_str()
                            .unwrap_or("unknown error")
                            .to_owned(),
                    })
                };
                if let Some(tx) = pending.lock().expect("pending lock").remove(&id) {
                    let _ = tx.send(reply);
                }
            }
            (Some(method), Some(id)) => {
                // Requests from the server. Only ping is answered; sampling,
                // roots and elicitation are not offered to servers.
                let reply = if method == "ping" {
                    json!({"jsonrpc": "2.0", "id": id, "result": {}})
                } else {
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported by Sky"}})
                };
                let _ = write_message(&stdin, &reply).await;
            }
            (Some("notifications/tools/list_changed"), None) => {
                tools_dirty.store(true, Ordering::Relaxed)
            }
            _ => {}
        }
    }
    // The reason is in the error output, which may arrive a moment later. A
    // child that is still running can keep it open, so this does not last.
    let _ = tokio::time::timeout(STDERR_GRACE, stderr_read.cancelled()).await;
    closed.cancel();
    let waiting: Vec<_> = pending.lock().expect("pending lock").drain().collect();
    drop(waiting);
}

pub struct McpIntegration {
    manifest: Manifest,
    conn: tokio::sync::Mutex<Option<Arc<Connection>>>,
    tools: RwLock<Vec<ToolSpec>>,
    tools_dirty: Arc<AtomicBool>,
    restarts: Mutex<Vec<Instant>>,
    /// The private working folder of the running server, when none is configured.
    work_dir: Mutex<Option<PrivateDir>>,
}

/// An empty folder only the current user can enter, removed on drop. Created
/// with a name that did not exist before, so another account cannot plant a
/// folder or link with that name in the shared temp folder.
struct PrivateDir(std::path::PathBuf);

impl PrivateDir {
    fn create(label: &str) -> std::io::Result<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let label: String = label
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            .take(40)
            .collect();
        let mut last = None;
        for _ in 0..16 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or_default();
            let path = std::env::temp_dir().join(format!(
                "sky-mcp-{label}-{}-{nanos:x}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            #[cfg(unix)]
            let builder = {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = std::fs::DirBuilder::new();
                builder.mode(0o700);
                builder
            };
            #[cfg(not(unix))]
            let builder = std::fs::DirBuilder::new();
            // `create` (not `create_all`) fails if the name already exists.
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| std::io::Error::other("no free folder name")))
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl McpIntegration {
    pub fn from_manifest(manifest: Manifest) -> Result<Self, String> {
        manifest
            .validate(ManifestOrigin::User)
            .map_err(|e| e.to_string())?;
        if !matches!(manifest.entry, Entry::McpStdio { .. }) {
            return Err("not an MCP stdio manifest".into());
        }
        Ok(Self {
            manifest,
            conn: tokio::sync::Mutex::new(None),
            tools: RwLock::new(Vec::new()),
            tools_dirty: Arc::new(AtomicBool::new(false)),
            restarts: Mutex::new(Vec::new()),
            work_dir: Mutex::new(None),
        })
    }

    async fn spawn(&self, ctx: &IntegrationContext) -> Result<Arc<Connection>, IntegrationError> {
        let Entry::McpStdio {
            command,
            args,
            env,
            credential_env,
            cwd,
        } = &self.manifest.entry
        else {
            return Err(IntegrationError::internal("not an MCP stdio manifest"));
        };
        if !ctx.permissions().allows_process(command) {
            return Err(IntegrationError::permission_denied(format!(
                "starting `{command}` is not granted"
            )));
        }
        let work_dir = match cwd {
            Some(dir) => std::path::PathBuf::from(dir),
            None => {
                let private = PrivateDir::create(&self.manifest.id).map_err(|e| {
                    IntegrationError::unavailable(format!(
                        "cannot create a private working folder: {e}"
                    ))
                })?;
                let path = private.path().to_path_buf();
                // Replacing the old folder removes it (a restart gets a new one).
                *self.work_dir.lock().expect("work dir lock") = Some(private);
                path
            }
        };
        let mut cmd = Command::new(program(command));
        cmd.args(args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .current_dir(work_dir);
        for key in PASS_THROUGH_ENV {
            if let Some(v) = std::env::var_os(key) {
                cmd.env(key, v);
            }
        }
        cmd.envs(env);
        let mut secrets = Vec::new();
        for (var, slot) in credential_env {
            match ctx.secret(slot)? {
                Some(secret) => {
                    // Shorter ones would match ordinary words.
                    if secret.expose().len() >= 4 {
                        secrets.push(secret.expose().to_owned());
                    }
                    cmd.env(var, secret.expose());
                }
                None if self
                    .manifest
                    .credentials
                    .iter()
                    .any(|c| &c.slot == slot && c.required) =>
                {
                    return Err(IntegrationError::unauthorized(format!(
                        "credential `{slot}` is not set"
                    )));
                }
                None => {}
            }
        }
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd.spawn().map_err(|e| {
            IntegrationError::not_connected(format!("cannot start `{command}`: {e}"))
        })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| IntegrationError::internal("no stdout"))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| IntegrationError::internal("no stderr"))?;
        let stdin = Arc::new(tokio::sync::Mutex::new(child.stdin.take()));
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let closed = CancellationToken::new();
        let tail = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_TAIL_BYTES)));

        let stderr_read = CancellationToken::new();
        let reader = tokio::spawn(reader_loop(
            stdout,
            pending.clone(),
            stdin.clone(),
            self.tools_dirty.clone(),
            closed.clone(),
            stderr_read.clone(),
        ));
        let tail_w = tail.clone();
        let stderr_task = tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            while let Ok(n) = stderr.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                if let Ok(mut t) = tail_w.lock() {
                    t.extend(&buf[..n]);
                    while t.len() > STDERR_TAIL_BYTES {
                        t.pop_front();
                    }
                }
            }
            stderr_read.cancel();
        });

        let conn = Arc::new(Connection {
            #[cfg(unix)]
            group: Mutex::new(ProcessGroup::of(&child)),
            child: tokio::sync::Mutex::new(child),
            stdin,
            pending,
            next_id: AtomicU64::new(1),
            closed,
            stderr: tail,
            secrets,
            info: std::sync::OnceLock::new(),
            tasks: vec![reader.abort_handle(), stderr_task.abort_handle()],
        });
        let init_params = json!({
            "protocolVersion": SUPPORTED_PROTOCOL_VERSIONS[0],
            "capabilities": {},
            "clientInfo": {"name": "sky", "version": env!("CARGO_PKG_VERSION")}
        });
        let result = async {
            let init = conn
                .request("initialize", init_params, ctx.timeout(), ctx.cancel_token())
                .await?;
            let version = init["protocolVersion"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            if !SUPPORTED_PROTOCOL_VERSIONS.contains(&version.as_str()) {
                return Err(IntegrationError::protocol(format!(
                    "the server speaks MCP protocol `{}`, Sky supports {}",
                    clean(&version, 40),
                    SUPPORTED_PROTOCOL_VERSIONS.join(", ")
                )));
            }
            let server = format!(
                "{} {}",
                clean(init["serverInfo"]["name"].as_str().unwrap_or("unknown"), 80),
                clean(init["serverInfo"]["version"].as_str().unwrap_or(""), 40)
            );
            let _ = conn.info.set((server.trim().to_owned(), version));
            conn.notify("notifications/initialized", json!({})).await
        }
        .await;
        match result {
            Ok(()) => Ok(conn),
            Err(e) if e.kind == ErrorKind::Cancelled => {
                // The user stopped it, or Sky quits: no time for goodbyes.
                end(&conn, Duration::ZERO).await;
                Err(e)
            }
            Err(e) => {
                shutdown(&conn).await;
                Err(e)
            }
        }
    }

    async fn list_tools(
        &self,
        conn: &Arc<Connection>,
        ctx: &IntegrationContext,
    ) -> Result<(), IntegrationError> {
        let mut specs = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_TOOL_PAGES {
            let params = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            let page = conn
                .request("tools/list", params, ctx.timeout(), ctx.cancel_token())
                .await?;
            for t in page["tools"].as_array().into_iter().flatten() {
                if specs.len() >= MAX_TOOLS {
                    break;
                }
                if let Some(spec) = tool_spec(t) {
                    specs.push(spec);
                }
            }
            cursor = page["nextCursor"].as_str().map(str::to_owned);
            if cursor.is_none() || specs.len() >= MAX_TOOLS {
                break;
            }
        }
        self.tools_dirty.store(false, Ordering::Relaxed);
        *self.tools.write().expect("tools lock") = specs;
        Ok(())
    }

    /// Returns a live connection, restarting a crashed server at most
    /// [`MAX_RESTARTS`] times per [`RESTART_WINDOW`].
    async fn connection(
        &self,
        ctx: &IntegrationContext,
    ) -> Result<Arc<Connection>, IntegrationError> {
        let mut slot = self.conn.lock().await;
        if let Some(c) = slot.as_ref() {
            if !c.closed.is_cancelled() {
                return Ok(c.clone());
            }
        }
        let had_connection = slot.is_some();
        if had_connection {
            let mut restarts = self.restarts.lock().expect("restarts lock");
            let now = Instant::now();
            restarts.retain(|t| now.duration_since(*t) < RESTART_WINDOW);
            if restarts.len() >= MAX_RESTARTS {
                let detail = slot.as_ref().map(|c| c.gone().message).unwrap_or_default();
                return Err(IntegrationError::unavailable(format!(
                    "{detail}; it crashed {MAX_RESTARTS} times in 5 minutes, disable and enable it to retry"
                ))
                .with_retryable(false));
            }
            restarts.push(now);
        }
        if let Some(old) = slot.take() {
            shutdown(&old).await;
        }
        let conn = self.spawn(ctx).await?;
        self.list_tools(&conn, ctx).await?;
        *slot = Some(conn.clone());
        Ok(conn)
    }
}

/// Closes stdin, waits briefly for the process to exit, then kills it.
async fn shutdown(conn: &Connection) {
    end(conn, STOP_GRACE).await;
}

async fn end(conn: &Connection, grace: Duration) {
    conn.stdin.lock().await.take();
    let mut child = conn.child.lock().await;
    if tokio::time::timeout(grace, child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
    #[cfg(unix)]
    conn.group.lock().expect("group lock").end();
    for t in &conn.tasks {
        t.abort();
    }
    conn.closed.cancel();
}

fn tool_spec(t: &Value) -> Option<ToolSpec> {
    let name = t["name"].as_str()?;
    sky_integration_sdk::validate_tool_name(name).ok()?;
    let schema = match &t["inputSchema"] {
        Value::Object(o) if o.get("type").and_then(Value::as_str) == Some("object") => {
            Value::Object(o.clone())
        }
        _ => json!({"type": "object"}),
    };
    Some(ToolSpec {
        name: name.to_owned(),
        description: clean(
            t["description"].as_str().unwrap_or_default(),
            MAX_DESCRIPTION_CHARS,
        ),
        input_schema: schema,
        // Annotations such as readOnlyHint come from the server and are not
        // trusted; every tool needs approval.
        risk: Risk::Medium,
        read_only: false,
        requires: vec![PermissionKind::Process],
        timeout_ms: None,
    })
}

fn map_content(item: &Value) -> Content {
    let kind = item["type"].as_str().unwrap_or_default();
    match kind {
        "text" => Content::Text {
            text: item["text"].as_str().unwrap_or_default().to_owned(),
        },
        "image" | "audio" => Content::Text {
            text: format!(
                "[{kind} omitted: {}, {} bytes base64]",
                clean(item["mimeType"].as_str().unwrap_or("unknown type"), 80),
                item["data"].as_str().map(str::len).unwrap_or(0)
            ),
        },
        "resource" => {
            let r = &item["resource"];
            let uri = clean(r["uri"].as_str().unwrap_or("?"), 300);
            match r["text"].as_str() {
                Some(text) => Content::Text {
                    text: format!("[resource {uri}]\n{text}"),
                },
                None => Content::Text {
                    text: format!("[binary resource omitted: {uri}]"),
                },
            }
        }
        "resource_link" => Content::Text {
            text: format!(
                "[resource link: {} {}]",
                clean(item["uri"].as_str().unwrap_or("?"), 300),
                clean(item["name"].as_str().unwrap_or(""), 100)
            ),
        },
        other => Content::Text {
            text: format!("[unsupported content type `{}` omitted]", clean(other, 40)),
        },
    }
}

#[async_trait]
impl Integration for McpIntegration {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn tools(&self) -> Vec<ToolSpec> {
        self.tools.read().expect("tools lock").clone()
    }

    async fn start(&self, ctx: &IntegrationContext) -> Result<(), IntegrationError> {
        self.restarts.lock().expect("restarts lock").clear();
        let mut slot = self.conn.lock().await;
        if let Some(old) = slot.take() {
            shutdown(&old).await;
        }
        let conn = self.spawn(ctx).await?;
        if let Err(e) = self.list_tools(&conn, ctx).await {
            shutdown(&conn).await;
            return Err(e);
        }
        if let Some((server, protocol)) = conn.info.get() {
            ctx.note(format!(
                "{server} (MCP {protocol}), {} tools",
                self.tools().len()
            ));
        }
        *slot = Some(conn);
        Ok(())
    }

    async fn stop(&self) {
        if let Some(conn) = self.conn.lock().await.take() {
            shutdown(&conn).await;
        }
        self.work_dir.lock().expect("work dir lock").take();
        self.tools.write().expect("tools lock").clear();
    }

    async fn refresh_tools(&self, ctx: &IntegrationContext) -> Result<(), IntegrationError> {
        let conn = self.connection(ctx).await?;
        if self.tools_dirty.load(Ordering::Relaxed) {
            self.list_tools(&conn, ctx).await?;
        }
        Ok(())
    }

    async fn check_connection(
        &self,
        ctx: &IntegrationContext,
    ) -> Result<ConnectionReport, IntegrationError> {
        let conn = {
            let slot = self.conn.lock().await;
            slot.clone()
        };
        let Some(conn) = conn.filter(|c| !c.closed.is_cancelled()) else {
            return Ok(ConnectionReport::new(
                ConnectionStatus::Unreachable,
                "the MCP server is not running",
            ));
        };
        conn.request(
            "ping",
            json!({}),
            ctx.timeout().min(Duration::from_secs(10)),
            ctx.cancel_token(),
        )
        .await?;
        let (server, protocol) = conn.info.get().cloned().unwrap_or_default();
        let mut report = ConnectionReport::new(
            ConnectionStatus::Connected,
            format!("{server}, MCP {protocol}, {} tools", self.tools().len()),
        );
        report.remote_version = Some(protocol);
        Ok(report)
    }

    async fn call_tool(
        &self,
        ctx: &IntegrationContext,
        tool: &str,
        args: Value,
    ) -> Result<ToolOutput, IntegrationError> {
        let conn = self.connection(ctx).await?;
        ctx.note(format!("{}: {tool}", self.manifest.name));
        let result = conn
            .request(
                "tools/call",
                json!({"name": tool, "arguments": args}),
                ctx.timeout(),
                ctx.cancel_token(),
            )
            .await
            .map_err(|e| {
                if e.kind == ErrorKind::NotConnected {
                    e.with_retryable(true)
                } else {
                    e
                }
            })?;
        let mut content: Vec<Content> = result["content"]
            .as_array()
            .into_iter()
            .flatten()
            .map(map_content)
            .collect();
        if let Some(structured) = result.get("structuredContent").filter(|v| v.is_object()) {
            content.push(Content::Json {
                value: structured.clone(),
            });
        }
        Ok(ToolOutput {
            content,
            is_error: result["isError"].as_bool().unwrap_or(false),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_lose_their_login_before_a_line_is_cut() {
        for (text, shown) in [
            (
                "via http://me:pw@proxy:3128/x failed",
                "via http://proxy:3128/x failed",
            ),
            (
                "socks5://me:p@w@h \"https://t@h\"",
                "socks5://h \"https://h\"",
            ),
            ("https://h/a@b and x://", "https://h/a@b and x://"),
        ] {
            assert_eq!(without_logins(text), shown);
        }
        let password = "s3cret".repeat(20);
        let line = format!("error {} http://me:{password}@proxy:1", "x".repeat(100));
        assert!(!telling_lines(&line).contains("s3cret"));
    }

    #[test]
    fn the_reason_is_quoted_and_not_the_path_of_a_log_file() {
        let npm = "npm error code E404\nnpm error 404 Not Found - GET https://r/x\nnpm error 404\n\nnpm error 404 'x' is not in this registry.\nnpm error 404 more\nnpm error A complete log of this run can be found in: /home/u/.npm/_logs/1.log\n";
        let told = telling_lines(npm);
        assert!(told.starts_with("npm error code E404 · npm error 404 Not Found"));
        assert!(told.ends_with("is not in this registry."), "{told}");
        assert_eq!(
            telling_lines(
                "Error: Cannot find module 'x'\n    at a.js:1\n    at b.js:2\n\nNode.js v22"
            ),
            "Error: Cannot find module 'x'"
        );
        assert_eq!(telling_lines("1\n2\n3\n4\n5\n"), "2 · 3 · 4 · 5");
        assert_eq!(telling_lines(""), "");
        assert!(
            telling_lines(&format!("error {}", "x".repeat(5000)))
                .chars()
                .count()
                < 170
        );
    }

    #[test]
    fn a_bare_name_finds_the_script_of_a_package_runner() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([first.path(), second.path()]).unwrap();
        let script = second.path().join("npx.cmd");
        assert_eq!(script_in_path("npx", &path), None);
        std::fs::write(&script, "").unwrap();
        assert_eq!(script_in_path("npx", &path), Some(script));
        assert_eq!(script_in_path("npx.cmd", &path), None);
        assert_eq!(script_in_path("C:\\tools\\npx", &path), None);
        std::fs::write(first.path().join("npx.exe"), "").unwrap();
        assert_eq!(script_in_path("npx", &path), None);
    }
}
