# Privacy

Sky is designed to keep your data on your machine. This document states what Sky does today and what the planned features must do. It describes the software's design; it is not legal advice.

## Today

- **No telemetry, no analytics, no account, no sign-in.** Sky sends no usage data anywhere.
- **Your prompts and replies** go from Sky's Rust backend to the provider you selected for that chat. By default only Ollama on `http://127.0.0.1:11434` is configured, so nothing leaves your machine. Ollama can also offer models that run in its own cloud (names ending in `:cloud` or `-cloud`); Sky does not list them for a local Ollama and refuses to chat with them. A program on your computer that forwards requests by itself (a gateway or proxy) is outside Sky's view.
- **Hosted providers are opt-in.** OpenAI, Anthropic, Google Gemini, OpenRouter, DeepSeek, Mistral and custom endpoints on another host are used only after you add them in Settings and tick a consent box that names the host. Once added, the chat goes to that company under its terms. The model picker labels hosted services "Cloud" and other non-local servers "Network". At startup Sky only ever selects a local provider by itself; switching a running conversation to a non-local provider asks first.
- **No automatic fallback.** Sky never switches from a local model to a hosted one by itself; a chat goes only to the provider you picked.
- **Secret redaction.** Before a message goes to a provider on another machine, Sky replaces recognisable secrets (private keys, API keys and tokens, bearer tokens, JWTs, passwords in `password:` lines and URLs, payment card numbers) with `[redacted: …]` and tells you how many it removed. The original stays in your local chat. Coverage is partial; do not rely on it for secrets you would not otherwise send. Local providers on `127.0.0.1` get your text unchanged.
- **Images are not redacted.** Attached images go to the provider as they are, including any EXIF metadata (location, camera, time) inside the file. For a non-local provider Sky shows a warning ("images are sent as they are") before sending. Text files you attach are part of the message and are redacted like other text.
- **Audio cannot be redacted.** Sky cannot find secrets inside audio, so audio parts are currently refused from the chat window altogether; voice (chapter 09) will need its own consent rules. Images are also not redacted (above).
- **Tool calls.** Tool-call arguments, and reasoning text that goes back to a service with them, are redacted like text before a request goes to a non-local provider. Tool calls and tool messages from the WebView are refused until the agent pipeline exists.
- **Unencrypted connections** (`http://` to another machine) are marked "Not encrypted" in Settings and the model picker.
- **Reasoning** text that a model produces is shown to you but never sent back to the model.
- **API keys** are stored in the operating system's credential store (Windows Credential Manager, macOS Keychain, Linux Secret Service), never in Sky's config file, local storage or logs. If no credential store is available, Sky refuses to save the key. A key is never sent over plain `http` to another machine.
- **The WebView has no network access.** The Content Security Policy allows only Tauri IPC. See [ADR 0003](adr/0003-backend-owns-network.md).
- **No automatic update checks and no other background network calls.** Sky contacts only the providers you configured: a status check and model list when the window opens, gains focus or you open the picker, and chat requests. The one exception is the speech model: Sky downloads it from `huggingface.co` and `github.com` when you click the download button in Settings → Voice (below). "Detect local servers" in Settings probes a fixed set of ports on `127.0.0.1` only when you press it.

### What is stored locally today

| Data | Where | Notes |
|---|---|---|
| Selected provider and model | The WebView's local storage | Identifiers only |
| Provider list | `providers.json` in the app config directory | Id, type, name, URL; no keys |
| API keys | OS credential store, service `dev.sky.desktop` | Removed when you remove the provider |
| App settings (theme, shortcut, autostart, always-on-top, default chat model, first-run state, system prompt) | `sky.db` (SQLite) in the app data directory, set to owner-only access on Linux and macOS (verified on Linux); theme also mirrored in local storage | No secrets; the system prompt is the only text you wrote; **Reset to defaults** in Settings |
| Projects (name, instructions, folder path) | `sky.db`, next to the chats | The instructions go to the provider with every message of the project's chats; the folder path only while tools are on in that chat. The path gives no access to the folder. Deleting a project removes them and keeps its chats; *Delete all chats* keeps the projects |
| Old content of files the model changed in a task folder | `undo/` in the data folder, owner-only access on Linux and macOS, not encrypted | Kept so that you can undo the change, right before Sky makes it. At the level **Accept edits** changes are made without a question. "Delete all chats" offers to delete these versions too. Deleted 30 days after the last change of the task, or earlier on request. Deleting single chats does not delete it |
| Tool servers you connect (name, command, arguments, folder, names of variables) and the log of their calls | `integrations.db`, owner-only access on Linux and macOS | The values of variables are in the OS credential store. A server also gets the proxy and certificate settings Sky was started with, including a proxy password if the address holds one. The log names server, tool and argument names, never argument values or results, and is kept for at most 90 days. A server is a program of its own: what it does with the data a model passes to it is up to that program. Removing a server deletes its entry and values |
| Permission decisions and their log | `sky.db` | Which capability, for which app, file or server, and the outcome; never the content of a request. Kept for at most 90 days or 5000 entries. Settings → Permissions: revoke, reset, clear log |
| Log file | `sky.log` (and `sky.log.1`) in the platform app log directory, e.g. `~/.local/share/dev.sky.desktop/logs/` on Linux; at most about 5 MiB each | Diagnostics only. Every line is passed through the same redaction as outgoing text; Sky does not log message content, prompts, URLs with query strings, tool arguments or audio. Delete the files at any time. `SKY_LOG=debug` raises the level |
| Autostart entry | Only if you enable it: the OS login-items mechanism (for example `~/.config/autostart/Sky.desktop` on Linux) | Removed when you turn autostart off |
| Conversations | `sky.db` (plain SQLite, not encrypted; owner-only file mode on Linux and macOS), in the app data directory. Images are stored as BLOBs inside the database; a full-text search index (FTS5) is in the same file | Your messages, replies, reasoning text, attachment names, images, titles and which provider and model answered. **Temporary chats are never written.** Delete a chat in the history panel (Delete, with confirmation), or all of them (**Delete all chats**), which also removes Sky's own copies of the database: backups made before a schema migration, databases moved aside because they could not be opened, and the chats inside update snapshots, so restoring an earlier version does not bring them back. Export a chat as Markdown or JSON there. The `secure_delete` pragma is on, so freed pages are zeroed; this is not a forensic guarantee (journal, backups, snapshots, SSD wear levelling). Disk encryption is up to your operating system. Messages sent to a hosted provider go to that company as before. A reply interrupted by a crash is kept and marked as interrupted |
| Memories (only after you turn memory on in Settings → Memory) | `memory/memory.db` and `memory/backups/` in the app data directory (plain SQLite, not encrypted; owner-only on Linux and macOS) | Only what you add yourself. Used with models on this computer; sent to a cloud provider only after you also turn on **Also send memories to cloud services**. View, search, edit, delete and export there. A memory you forget stays in the backups until they rotate; **Delete everything** removes the backups too. "Temporary" memories are never written |
| Token counts and monthly limits | `sky.db` | Per quarter hour, provider and model: number of requests, tokens and reported cost. No text and no link to a chat, but temporary chats are counted too. Kept for 400 days. Deleting chats does not delete them; Settings › Usage has a button for that |

Ollama itself keeps its models and may keep its own logs; that is outside Sky's control. **Downloading a model** in Settings → Models asks your Ollama server to fetch it from Ollama's model library; that network request is made by Ollama, not by Sky, and only when you start it.

**Downloading the speech model** in Settings → Voice is a request Sky makes itself, to `huggingface.co` and `github.com` (and the storage servers they redirect to), only when you click the download button. The servers see your IP address and the file names, as with any download; Sky sends nothing about you or your chats. After that, speech recognition needs no network.

## Planned features and their privacy rules

| Feature | Rule |
|---|---|
| Memory of documents (chapter 08) | Only folders you share are indexed, locally. Not reachable from the app yet. |
| Voice (chapter 09) | Speech recognition runs locally. Recording only while you hold push-to-talk (or an opt-in wake word), with a visible indicator. Audio is not sent to remote services without consent. |
| Screen understanding (chapter 10) | Requires the OS permission and Sky's own permission, shows an indicator, never reads password fields, excludes Sky's own windows. Sent to a remote model only with explicit consent for that provider. |
| Desktop control (chapter 12) | Every action goes through the permission system; local audit log you can read. |
| Hardware detection (chapter 14) | Computed and used locally; never transmitted. |
| Updates (chapter 19) | Opt-in checks. No network call at startup by default. A check is one request for a small file without an identifier; the server sees your IP address and the time. |
| Logs and traces | Local only. Anything containing prompts or screen text is marked sensitive and never uploaded. |

## Your controls

Today: choose which providers Sky talks to, remove a provider together with its stored key, set or revoke per-capability permissions (Settings → Permissions), use the emergency stop (Settings, tray or global shortcut), and quit Sky from the tray. Planned: deletion of all stored data in one step, and an opt-in for every remote service. Details: [security/PRIVACY.md](security/PRIVACY.md).

## Questions

Open an issue or contact the repository owner through GitHub. For security problems see [SECURITY.md](../SECURITY.md).
