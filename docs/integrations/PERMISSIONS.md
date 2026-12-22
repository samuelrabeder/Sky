# Permission model

## Principles

1. An extension **requests** permissions in its manifest. Only the **user** grants them, in the settings UI. Model output, tool results, file contents and the extension itself can never grant, widen or keep a permission.
2. A grant always has a concrete **scope**. There are no wildcards.
3. Grants are checked **at use**, from the live grant table. A revocation takes effect immediately.
4. A tool call additionally needs an **approval** when its risk is above `Low`. Approval is decided by the central permission broker (`sky-permissions`), which also owns the emergency stop.

## Kinds and scopes

| Kind | Scope of a grant | Checked by | Typical use |
|---|---|---|---|
| `fs.read` | Canonical folder path | Integration via `PathPolicy` (symlinks resolved before the root check) | Read files in a shared folder |
| `fs.write` | Canonical folder path | Same | Create or replace files |
| `network` | Exact host name | `ctx.require_host` before each request | `api.github.com` |
| `process` | Exact command | MCP runtime before spawning, plus a per-start approval (`approve_launch`) | Start a local MCP server |
| `credential` | Declared slot | `ctx.secret` | Use a saved token |

### Folder grants

When a folder is shared, the host:

- requires an absolute, existing directory and canonicalises it (`..` and symbolic links are resolved once, at grant time);
- refuses a drive or file-system root, the home folder and any folder that contains it, and system folders (`/etc`, `/proc`, `/sys`, `/dev`, `/boot`; `C:\Windows`, `C:\ProgramData`);
- refuses folders that the shared path policy of `sky-permissions` marks as sensitive (SSH and GPG keys, cloud and registry credentials, keyrings, browser and mail profiles) and Sky's own data folders.

At each access the path is resolved again (symlinks followed) and must lie inside a granted root. Files that usually hold secrets (`.env`, private keys, key stores, password databases) stay unreadable even inside a shared folder and are hidden from listings and searches. "Share for writing" grants both `fs.read` and `fs.write`.

Residual risk: a file can be swapped for a symbolic link between the check and the open (TOCTOU). New files are created with `create_new`, which never follows an existing link; replacing goes through a temporary sibling file and an atomic rename.

## Lifecycle of a grant

| Action | Effect |
|---|---|
| Grant | Stored in `integrations.db` (`grants`), optionally with an expiry. Only scopes the manifest requested are accepted |
| Expiry | An expired grant is ignored at the next check |
| Revoke one grant | Deleted; running calls of the integration are cancelled; if a required permission is now missing, the integration is disabled and shows why |
| Revoke all | All grants deleted, running calls cancelled, integration disabled |
| Remove credential | Secret deleted from the OS store, its `credential` grant removed, running calls cancelled |
| Update with changed entry or permissions | All grants revoked |
| Uninstall | Grants and credentials removed |

Every action is written to the activity log.

## Approval and risk

| Risk | Meaning | Default handling |
|---|---|---|
| `Low` | Reads inside scopes already granted | Runs without a prompt (the grant is the consent) |
| `Medium` | Unknown effects (any third-party MCP tool) | Approver: broker prompt |
| `High` | Changes data (for example `write_text_file`) | Approver: broker prompt |

- Third-party extensions are always at least `Medium`, whatever their tool metadata (`readOnlyHint` etc.) claims.
- The question shows the tool's arguments: short values first, long ones with their start, end and length. They are shown only, never logged.
- Starting an extension's program is refused without a question when the command line, folder and variable names cannot be shown exactly (more than 1000 characters, line breaks or invisible characters).
- Removing an extension, or updating it with another program or other permissions, drops the approvals remembered for its tools.
- `fs.write` never reaches places whose files are run automatically: `.git`, `.vscode` and `.idea` folders, shell start files, autostart entries, services and `~/.local/bin`. See `sky-permissions::paths`.
- `BrokerApprover` maps a call to the broker capability `app.control` with scope `integration:<id>/<tool>`. A broker without a prompt UI refuses instead of waiting. The host keeps the broker's `Authorization` and verifies it again immediately before the tool starts (`ApprovalDecision::ApproveChecked`), so an emergency stop or a revoked permission between the question and the call still stops the call. A request marked `tainted` (untrusted content in the model context) cannot use a remembered "always" approval. The emergency stop refuses every call, including low-risk ones.
- `LowRiskOnly` approves `Low` and refuses everything else; it is the safe default where no prompt UI exists.

## Credentials

- Stored in the OS credential store (Keychain, Credential Manager, Secret Service) under the account `integration/<id>/<slot>`. No plaintext fallback.
- Never written to SQLite, logs, IPC responses or tool results. `Secret` does not implement `Serialize`, and its `Debug`/`Display` print `***`.
- Every secret handed to an integration during a call is replaced with `[redacted]` in that call's result, error message and activity-log entry.

## Activity log

`integrations.db`, table `audit_log`, newest first through `IntegrationHost::audit_log`. Events: `installed`, `uninstalled`, `enabled`, `disabled`, `granted`, `revoked`, `credentialSet`, `credentialRemoved`, `connectionCheck`, `toolCall`, `denied`. A tool-call entry holds the tool, outcome, duration, the **names** of the arguments and the targets the integration noted. It never holds argument values, results or secrets. Retention: 90 days and at most 50 000 entries (configurable), applied when the host starts.

## Trust model for local MCP servers

A stdio MCP server is a native program running with the user's rights. Sky cannot sandbox it: granting `process` for its command is a trust decision, and the UI must say so. What Sky enforces: the process starts only after that grant **and** after the user approved this exact start: the host asks the approver (`Approver::approve_launch`) on every enable, with the command line, the working folder and the names (never values) of the environment variables. `BrokerApprover` maps this to the broker capability `shell.execute` (scope: the command line), which the broker never remembers, so it asks again on each start (also after a restart of Sky). Crash restarts within one enabled session do not ask again. The default approver refuses. Changing command, arguments, folder or environment in an update revokes all grants and disables the extension. The process starts with a cleared environment in its own private folder (mode 0700, not the shared temp folder); every tool call is approved; server requests for sampling, roots and elicitation are refused; tool names, descriptions and results are size-limited untrusted data; the process is stopped on disable and on exit.
