# Integration catalog

Assessment of the integrations requested for Sky. "Mechanism" describes the vendor's public interface as documented by the vendor at the time of writing; details (scopes, rate limits, product features) change and must be re-checked when an integration is implemented. Nothing here except the three reference integrations is implemented.

## How to read the recommendations

- **Built-in**: a Rust `Integration` in `sky-integrations`, for high-value targets where Sky should control the exact requests (read-only first).
- **MCP extension**: the user installs an existing or dedicated MCP server; Sky runs it through the MCP runtime. Lowest effort, but the server runs with the user's rights.
- **Companion**: the target can only be reached from inside it (an editor or browser extension) that talks to Sky over a local channel. Needs a local listener in Sky, which does not exist yet and needs its own security design (authentication of the local peer, ADR).

## Overview

| Target | Mechanism | Auth | Recommendation | Risk | Priority |
|---|---|---|---|---|---|
| Local file system | OS file APIs | Folder grants | **Built-in, done** (`sky.filesystem`) | Medium (reads), High (writes) | Done |
| GitHub | REST API v3 (+ GraphQL) | Fine-grained personal access token; OAuth device flow later | **Built-in read-only, done** (`sky.github`) | Low (read) | Done |
| Local MCP server | MCP over stdio | Per server | **Done** (`McpIntegration`) | Medium (unknown tools) | Done |
| Ollama | Local REST API | None | Already a model provider in `sky-providers`; no separate integration | – | – |
| LM Studio | OpenAI-compatible local API | None | Already a model provider; no separate integration | – | – |
| Obsidian | A vault is a folder of Markdown files | Folder grant | Use `sky.filesystem` on the vault folder; later a small built-in for link and tag parsing | Medium | High |
| Home Assistant | REST API and WebSocket API on the local instance | Long-lived access token | Built-in: read states first; service calls (switching devices) only with High risk and per-call approval | High for actions | High |
| n8n | Webhook trigger nodes; public REST API | Webhook secret; API key | Built-in "trigger workflow" (POST to a user-registered webhook URL, High risk) and read-only workflow listing | High | Medium |
| Docker | Engine API over a Unix socket or Windows named pipe | Socket access | Built-in read-only (list containers, images, logs). Engine access is effectively administrator access, so no write operations without a dedicated ADR | High | Medium |
| VS Code | Extension API (only from inside VS Code) | – | Companion VS Code extension. Recent VS Code versions can also consume MCP servers, which helps only once Sky offers an MCP server | Medium | Medium |
| JetBrains IDEs | Plugin SDK; recent versions document a built-in MCP server (verify per version) | IDE-local | First try the IDE's MCP server as an MCP extension; companion plugin otherwise | Medium | Medium |
| Chrome / Edge / Firefox | WebExtensions with native messaging (the browser starts a registered host program, length-prefixed JSON over stdio) | Extension ID allowlist in the host manifest | Companion extension + native-messaging host. Browser content is untrusted data and goes through the existing untrusted-content handling. Desktop automation of the browser is the job of the desktop-control chapters | High | Medium |
| Microsoft 365 | Microsoft Graph REST API | OAuth 2.0 through a Microsoft Entra app registration; delegated scopes | Built-in read-only (mail, calendar, files) after OAuth support exists. Requires a registered public client and PKCE | High (personal data) | Low |
| Google Workspace | Gmail, Calendar, Drive REST APIs | OAuth 2.0; sensitive and restricted scopes require Google app verification | Built-in read-only after OAuth support; verification effort is significant for a desktop app | High | Low |
| Notion | REST API | Internal integration token (user shares pages with the integration) or public OAuth | Built-in read-only (search, read pages) with an internal token | Medium | Medium |
| Slack | Web API; Socket Mode over WebSocket | Bot or user token from a Slack app | Built-in read-only (channels, history, search) with a user-created app token; sending messages later as High risk | High | Low |
| Discord | REST API and Gateway WebSocket | Bot token | Built-in read-only for servers where the user added their own bot; user-account automation is not allowed by Discord and will not be built | High | Low |

## Shared infrastructure still needed

| Need | For | Notes |
|---|---|---|
| Tauri IPC commands and settings UI | All | List, enable/disable, share folder (native folder picker), grant/revoke, credential form, connection test, activity log, install extension from file with a permission review |
| OAuth 2.0 with PKCE and a loopback redirect | Microsoft 365, Google, Notion (public), Slack, GitHub device flow | Tokens in the OS credential store; refresh handling in the host |
| WebSocket client support in the SDK | Home Assistant, Slack Socket Mode, Discord | Long-lived connections owned by `start`/`stop`, reconnect with backoff |
| Local listener with peer authentication | Companions (editors, browsers), Sky as an MCP server | ADR required: loopback only, per-client secret, origin checks |
| MCP over Streamable HTTP; MCP revision 2026-07-28 | Remote and newer MCP servers | Network grant per host; stateless request format |
| Sky as an MCP server | Editors and other agents using Sky's tools | Exposes only tools the user marks as shareable |
| Workflows and skills | Users chaining tools | A workflow is a stored sequence of tool calls, each still going through grants and approval; skills are prompt + tool bundles. Design belongs with the agent engine (chapter 13) |
| Per-integration egress check on resolved IPs | All HTTP integrations | `sky_permissions::network::classify_ip` on the connected address to stop DNS rebinding |
