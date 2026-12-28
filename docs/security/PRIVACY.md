# Privacy architecture

The user-facing privacy statement is [../PRIVACY.md](../PRIVACY.md). This document describes how the code enforces it and what the security branch added.

## Principles

1. **Local first.** The default provider is Ollama on `127.0.0.1`. Nothing leaves the machine unless the user adds a non-local provider and confirms the host.
2. **No telemetry.** No analytics, crash upload, update ping or background call. `security.test.ts` fails if the frontend gains `fetch`, `XMLHttpRequest`, `WebSocket`, `EventSource` or `sendBeacon`; the WebView cannot reach the network anyway (CSP).
3. **Data minimisation.** The audit log stores decisions, not content. Logs never interpolate keys, prompts, messages or bodies (Rust tripwire `log_lines_never_interpolate_secrets_or_content`).
4. **User control.** Every stored item can be viewed and deleted: providers and keys (Settings → Providers), settings (Reset), permissions (Revoke/Reset), audit log (Clear).

## Data inventory

| Data | Location | Protection | Retention / deletion |
|---|---|---|---|
| API keys | OS credential store | Never in files, logs or WebView; refused over plain http to other hosts | Removed with the provider |
| Provider list | `providers.json` (config dir) | Created `0600` on Unix (since this branch); no keys | Edit/remove in Settings |
| Settings incl. system prompt | `sky.db` (data dir) | File `0600`, folder `0700` on Unix (since this branch) | Reset in Settings |
| Permission decisions | `sky.db` `permission_policy` | Owner-only file; risk fixed in code | Revoke / Reset in Settings |
| Audit log | `sky.db` `permission_audit` | No request content; owner-only | 5000 rows, 90 days; Clear in Settings |
| Conversations (history, images, search index) | `sky.db` (chapter 07 part 3, ADR 0013) | Owner-only file; `secure_delete` on; temporary chats never written | Delete a chat or all history; see the copies below |
| Old content of files the model changed in a task folder | `undo/<task>/` in the data dir | Folder `0700`, files `0600` on Unix; not encrypted; written right before a change that the user accepted, or that the level **Accept edits** of the task allows | 30 days after the last change of the task, or on request, which "Delete all chats" also offers; deleting single chats does not remove it |
| Copies of `sky.db` made by Sky | `sky.db.pre-vN.bak` next to the database (one per schema version, before a migration); `backups/<id>/sky.db` (update snapshots, newest 3 kept) | File `0600`, snapshot folder `0700` on Unix | "Delete all chats" deletes the pre-migration copies and removes chats from snapshots (rollback keeps working, without chats); a pre-migration copy is also deleted after the first healthy run of the new version. Deleting a single chat does not reach these copies (R-15) |
| Selected provider/model, theme mirror | WebView `localStorage` | Identifiers only; tripwire test forbids secrets in web storage | Overwritten on change |

On Windows and macOS the per-user application-data folders are private to the user by default; Sky does not change their ACLs.

## Data leaving the device

| Flow | Condition | Safeguards |
|---|---|---|
| Chat to a remote provider | User added it and confirmed the host, in the window and again in a native dialog that names the host (R-08), and selected it after it answered a status check with the saved key (V6-8) | No fallback in either direction: a chat goes only to the provider the user selected (`chat_requests_never_fall_back_to_another_provider`); a remote provider whose key is missing or rejected is not selected and the current one stays; a remembered remote provider is not restored at startup. Redaction of recognisable secrets (see below); "Cloud"/"Network" badges; "Not encrypted" warning for plain http |
| Model download | User pressed Download | Made by Ollama, not by Sky |
| Future: screen/voice to a remote model | Planned | Requires `network.remote` permission plus provider consent; tainted tasks always ask |

### Secret redaction (before remote calls)

Implemented in `apps/desktop/src-tauri/src/redact.rs` (ADR 0006). It also recognises: `Authorization: Basic` credentials, SendGrid keys, Slack and Discord webhook URLs, `AccountKey=` / `SharedAccessKey=` in connection strings. Known gaps: one-time codes, personal data (names, addresses, IBANs), secrets in unknown formats, secrets split across lines.

## Sensitive screen content (planned capture pipeline)

`sky_permissions::screen::ScreenPrivacy` decides per window: Sky's own windows, password managers (1Password, Bitwarden, KeePass/KeePassXC, LastPass, Dashlane, Enpass, Proton Pass, Keeper, NordPass, RoboForm, Seahorse, KWallet, Keychain Access, Passwords, Windows credential UI, polkit and pinentry dialogs), private/incognito browser windows, and titles with sign-in, password, two-factor, payment, banking, recovery-phrase or private-key words are excluded. Users can add their own patterns. The capture pipeline must mask or refuse excluded windows and must treat all captured text as `Untrusted` (taints the task).

## Privacy-friendly logging

- Rust logs go to stderr only (no log files today) and contain metadata: component, error kind, file paths of Sky's own files.
- Never logged: keys, prompts, messages, model output, request summaries, screen text, transcripts.
- The navigation guard logs only the URL scheme of a blocked navigation, not the URL.
- When file logging arrives (planned), it must keep the same rules and be off for content by default.

## Open items

- Encrypting `sky.db` at rest: not done; relies on OS account separation and disk encryption.
- Secure memory wiping of keys in process memory (`zeroize`): not done (R-10).
- Deleting a single chat does not reach update snapshots (up to 3) until they rotate out or the user deletes all chats (R-15, accepted trade-off: scrubbing every snapshot on each delete is costly).
- Memory (chapter 08): stored data and deletion controls are listed in [../PRIVACY.md](../PRIVACY.md) and [../MEMORY.md](../MEMORY.md).
