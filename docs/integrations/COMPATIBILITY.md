# Version compatibility

## Plugin API

The SDK exports `SDK_API_VERSION` (currently `1.0.0`), a semantic version of everything an integration depends on: the `Integration` trait, `IntegrationContext`, `ToolSpec`, `ToolOutput`, `IntegrationError` and the manifest format.

| Change | Version bump | Effect on existing extensions |
|---|---|---|
| Breaking change to the trait, context or manifest | Major | Refused at install and load with a clear message |
| Additive change (new optional manifest field, new context method, new error kind) | Minor | Keep working |
| Fixes without API change | Patch | Keep working |

A manifest states its requirement in `sdk`, for example `^1.0`. The host accepts it if its own API version satisfies the requirement: `^1.0` runs on 1.0 through 1.x; `^1.2` needs at least 1.2. Requirements without bounds (`*`) are refused so every extension states what it was built for.

`ErrorKind`, `PermissionKind` and `Content` may gain variants in a minor version; match them with a fallback arm.

## Manifest schema

`schemaVersion` is `1`. Unknown fields are rejected, so a manifest written for a newer format fails with a clear message instead of being half understood. The schema version only changes together with an SDK major version.

## Database

The host stores registry, grants and the activity log in its own SQLite file `integrations.db` with migrations tracked in `PRAGMA user_version` (current schema: 1). A file written by a newer Sky is refused, never modified. Shipped migrations are never edited; new ones are appended.

## MCP protocol revisions

`McpIntegration` is an MCP client for the stdio transport. It offers the newest revision it supports in `initialize` and accepts any of these answers:

| Revision | Status |
|---|---|
| `2025-11-25` | Supported; offered first. Verified with two real servers |
| `2025-06-18` | Supported |
| `2025-03-26` | Supported |
| `2024-11-05` | Supported |
| `2026-07-28` | Not supported yet. This revision removes the `initialize` handshake (stateless requests with version and capabilities in `_meta`, `server/discover`). Servers that also support an older revision keep working through the handshake |

Features used: `initialize`, `notifications/initialized`, `tools/list` (with pagination and `notifications/tools/list_changed`), `tools/call`, `ping`, `notifications/cancelled`. Not offered to servers: sampling, roots, elicitation, logging. Not used yet: resources, prompts, tasks, progress notifications, Streamable HTTP.

## Platforms

The crates use only portable Rust and Tokio APIs; the MCP runtime sets `CREATE_NO_WINDOW` on Windows so no console window appears. Tested on Linux x86_64 only. Windows and macOS behaviour (path canonicalisation with `\\?\` prefixes, case-insensitive file systems, Keychain and Credential Manager) is untested.
