# Integrations and extensions

Sky reaches other software through **integrations**. Every integration, whether compiled into Sky or installed by the user, runs behind one host that enforces permissions, time limits, credential handling and an activity log.

| Document | Content |
|---|---|
| [PLUGIN_API.md](PLUGIN_API.md) | The `Integration` trait, context, tools, errors, host guarantees |
| [MANIFEST.md](MANIFEST.md) | The extension manifest (`sky-extension.json`) field by field |
| [PERMISSIONS.md](PERMISSIONS.md) | Permission kinds, grants, revocation, approval, trust model |
| [COMPATIBILITY.md](COMPATIBILITY.md) | Plugin API versioning, manifest schema, MCP protocol revisions |
| [DEVELOPING.md](DEVELOPING.md) | Writing, testing and installing an integration, with examples |
| [CATALOG.md](CATALOG.md) | Assessment of candidate integrations and the recommended approach for each |

## Status

| Part | Status |
|---|---|
| SDK crate `sky-integration-sdk` (trait, manifest, permissions, versioning, test helpers) | Done, unit-tested |
| Host crate `sky-integrations` (lifecycle, grants, revocation, approver, credentials, timeouts, concurrency, output limits, redaction, activity log in SQLite) | Done, unit- and integration-tested |
| In the app: local MCP servers, their tools in the chat (backend; settings page open) | Done, tested on Linux with two public servers |
| Local files (`sky.filesystem`) with folder grants | Done, tested (Linux) |
| GitHub, read-only (`sky.github`) | Done, tested against a mock and against the real API |
| Local MCP servers over stdio (client) and user-installed MCP extensions | Done, tested against a mock server and two real MCP servers |
| Tauri IPC commands and settings UI for integrations | Planned; no UI exists yet |
| Sky as an MCP server, MCP over Streamable HTTP, REST/WebSocket integrations, workflows, skills | Planned, see [CATALOG.md](CATALOG.md) |

"Done" means the behaviour was run and verified on Linux. Windows and macOS were not tested.

## Architecture in one picture

```
 caller (agent, UI)                      user (settings UI)
        |  call_tool(id, tool, args)            |  grant / revoke / enable / set credential
        v                                       v
+------------------------------------------------------------------+
| IntegrationHost (sky-integrations)                               |
|  1 enabled?  2 tool exists, args object  3 permission kinds      |
|  4 Approver (sky-permissions broker)     5 concurrency slot      |
|  6 own task + timeout + cancel token     7 scrub secrets, limit  |
|    output, mark untrusted, write activity log                    |
|  SQLite integrations.db: registry, grants, audit_log             |
|  OS credential store: integration/<id>/<slot>                    |
+------------------------------------------------------------------+
        |                     |                         |
  sky.filesystem         sky.github             McpIntegration (child process,
  (PathPolicy from       (GET only,             JSON-RPC over stdio)
   sky-permissions)       api.github.com)
```

Integrations never receive capabilities directly: grants, secrets, cancellation and the activity log reach them only through the `IntegrationContext` of each call.
