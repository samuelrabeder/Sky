# ADR 0020: Integration host and extension model

- Status: Accepted (integrations branch; number to be reconciled at integration)
- Date: 2026-12-19

## Context

Sky needs to reach other software: local files, web APIs, local tools and Model Context Protocol (MCP) servers, and later editors, browsers and home automation. Each integration needs its own permissions, enable/disable, version information, a connection check, error handling, time limits, secure credentials, revocation and a transparent activity log. Third parties must be able to extend Sky without Sky installing anything on its own. The permission broker, path policy and network checks are owned by `sky-permissions`.

## Decision

1. **Two crates.** `sky-integration-sdk` is the plugin API (trait, manifest, permission kinds, errors, context, test helpers; no host logic, few dependencies). `sky-integrations` is the host runtime and the built-in integrations.
2. **One host, one path.** `IntegrationHost` is the only way to call a tool. Order of checks: enabled → tool exists and arguments are an object → each required permission kind has an active grant → approver → concurrency slot → own task with timeout and cancellation → secret scrubbing, size limit, `untrusted: true`, one activity-log entry.
3. **Capabilities only through the context.** Integrations get grants, credentials, cancellation and logging through `IntegrationContext` per call. Grants are read live, so revocation is effective immediately; revocation also cancels running calls and disables the integration if a required permission is gone.
4. **Manifest-declared, user-granted, scoped permissions.** Kinds `fs.read`, `fs.write`, `network`, `process`, `credential`; every grant has an exact scope that the manifest requested (folders: chosen by the user). Folder grants are canonicalised and checked against the shared `sky-permissions` path policy; file access re-resolves every path with `PathPolicy`.
5. **Approval through the broker.** Calls above `Low` risk go through an `Approver`. `BrokerApprover` maps them to the broker capability `app.control` with scope `integration:<id>/<tool>` until the broker has a dedicated integration capability. Third-party tools are at least `Medium`, whatever they declare.
6. **Extensions are MCP servers.** Out-of-process extensions are stdio MCP servers described by a manifest. No dynamic native libraries (no stable ABI, no isolation) and no WebAssembly runtime for now. Installation is explicit only; a new or changed extension starts disabled and without grants.
7. **Own database.** Registry, grants and activity log live in `integrations.db` with their own migrations, so the integrations schema cannot collide with other crates' migrations. Secrets are only in the OS credential store.
8. **Read-only first.** The GitHub integration has a single GET request method; write tools for any remote service need a separate decision.

## Consequences

- Positive: one place enforces limits and logging; integrations are small and testable without a host; extensions in any language; revocation is immediate.
- Negative: stdio MCP servers run with the user's rights and cannot be sandboxed by Sky; the UI must present the `process` grant as a trust decision. Per-call approval for third-party tools adds prompts until the broker learns per-tool "always" decisions (it already supports them through its policy store).
- The host does not validate arguments against the JSON Schema (no schema validator dependency); integrations validate typed arguments.
- Open: IPC/UI, OAuth, WebSocket support, Sky as an MCP server, MCP revision 2026-07-28 (see `docs/integrations/CATALOG.md`).
