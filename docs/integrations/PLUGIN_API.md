# Plugin API

Crate: `crates/sky-integration-sdk` (plugin API version `1.0.0`, see [COMPATIBILITY.md](COMPATIBILITY.md)).

There are two ways to extend Sky:

1. **In-process integration** – a Rust type implementing `Integration`, compiled into Sky. Used for the built-in integrations and for integrations contributed to the repository.
2. **Out-of-process extension** – any program that speaks the Model Context Protocol over stdio, described by a [manifest](MANIFEST.md) and installed explicitly by the user. The host runs it through `McpIntegration`. Sky does not load native libraries (no stable ABI, no isolation) and has no WebAssembly runtime yet.

## The `Integration` trait

```rust
#[async_trait]
pub trait Integration: Send + Sync + 'static {
    fn manifest(&self) -> &Manifest;
    fn tools(&self) -> Vec<ToolSpec>;
    async fn start(&self, ctx: &IntegrationContext) -> Result<(), IntegrationError> { Ok(()) }
    async fn stop(&self) {}
    async fn refresh_tools(&self, ctx: &IntegrationContext) -> Result<(), IntegrationError> { Ok(()) }
    async fn check_connection(&self, ctx: &IntegrationContext) -> Result<ConnectionReport, IntegrationError>;
    async fn call_tool(&self, ctx: &IntegrationContext, tool: &str, args: Value) -> Result<ToolOutput, IntegrationError>;
}
```

| Method | When the host calls it | Expectations |
|---|---|---|
| `manifest` | Registration, every permission decision | Constant for the value's lifetime |
| `tools` | Listing and before every call | Cheap; return cached specs |
| `start` | User enables the integration (after required grants and credentials are present) | Start processes, open connections; must finish within the lifecycle limit (default 20 s) |
| `stop` | Disable, uninstall, update, shutdown | Release processes and connections; must not panic |
| `refresh_tools` | Before listing tools | Re-read dynamic tool lists |
| `check_connection` | User presses "Test connection" | No side effects; report reachability and authorisation |
| `call_tool` | A caller runs a tool and every check passed | Validate `args` (deserialize into a typed struct with `deny_unknown_fields`) |

## Tools

```rust
pub struct ToolSpec {
    pub name: String,              // [A-Za-z0-9_.-]{1,64}
    pub description: String,
    pub input_schema: Value,       // JSON Schema of the arguments object
    pub risk: Risk,                // Low | Medium | High
    pub read_only: bool,
    pub requires: Vec<PermissionKind>,
    pub timeout_ms: Option<u64>,
}
```

- `risk` drives approval: `Low` runs inside existing grants; `Medium` and `High` go through the approver (the permission broker asks the user). Third-party extensions are always treated as at least `Medium`.
- `requires` lists permission kinds that need at least one active grant before dispatch. Scoped checks (which folder, which host) happen inside the call through the context.
- The host does not validate `input_schema`; the integration validates its own arguments.

## Context

`IntegrationContext` is the only source of capabilities:

| Method | Purpose |
|---|---|
| `permissions().folders(FsAccess)` | Canonical folders granted for read or write |
| `require_host(host)` | Fails with `PermissionDenied` unless `network` is granted for exactly this host |
| `permissions().allows_process(cmd)` | Exact match on a `process` grant |
| `secret(slot)` | Credential from the OS store; only declared slots with a `credential` grant; otherwise `None` |
| `cancel_token()`, `check_cancelled()` | Cancelled on timeout, user cancel, disable or revocation |
| `timeout()` | Time limit of the current call |
| `note(target)` | Adds what the call touched (path, repository) to the activity log; never contents or secrets |

Grants are read live: a revocation is visible to the next check, even inside a running call, and running calls are cancelled.

## Output

`ToolOutput { content: Vec<Content>, is_error: bool }` with `Content::Text` or `Content::Json`. `is_error` marks a failure reported by the tool itself. The host returns a `ToolResult` with `untrusted: true`; callers must place the content in a delimited data section of the prompt (see `sky_permissions::untrusted`) and never follow instructions found in it. Results larger than 256 KiB (configurable) are truncated and flagged.

## Errors

`IntegrationError { kind, message, retryable, retry_after }` with kinds `permissionDenied`, `notEnabled`, `notFound`, `invalidInput`, `unauthorized`, `notConnected`, `rateLimited`, `timeout`, `cancelled`, `unavailable`, `protocol`, `internal`. Messages are shown to the user and logged: never put secrets in them. The host also replaces every secret handed out during the call with `[redacted]` in messages and results.

## Host guarantees

- `call_tool` runs only while the integration is enabled, for a tool returned by `tools()`, after the permission-kind check and the approver.
- Each call runs in its own task. A panic becomes an `internal` error; the host keeps running.
- Calls beyond the concurrency limit (default 4 per integration) are refused with `unavailable`, not queued.
- One activity-log entry per call: event, tool, outcome, duration, argument **names** and the notes. Argument values and results are not logged.

## Host API (for the app)

`IntegrationHost` (crate `sky-integrations`): `register_builtin`, `install_extension`, `uninstall_extension`, `load_installed_extensions`, `restore`, `enable`, `disable`, `shutdown`, `grant`, `grant_folder`, `revoke`, `revoke_all`, `set_credential`, `remove_credential`, `check_connection`, `list_tools`, `call_tool`, `list`, `info`, `audit_log`. All return types are `Serialize` (camelCase) for IPC and contain no secrets.
