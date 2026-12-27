# Permission system

Crate: `crates/sky-permissions` (no UI, Tauri or database dependency). Persistence: `crates/sky-store/src/permissions.rs` (migration 2). IPC and UI: `apps/desktop/src-tauri/src/permissions.rs` (glue) and `src/features/permissions/` (commands, feature set `feature-permissions`), `apps/desktop/src/components/Permission*.tsx`.

## Concepts

| Term | Meaning |
|---|---|
| **Capability** | What is asked for, e.g. `input.keyboard`. Fixed list, stable ids. |
| **Risk** | `low`, `medium`, `high`, `critical`. Fixed in code per capability; data cannot change it. |
| **Scope** | What it applies to: `*` (policies only), `app:<id>`, `host:<name>`, `path:<absolute path>`, `other:<text>`. Paths cover everything below them by whole components. |
| **Mode** | A stored decision: `allowSession` (memory only), `allowAlways`, `askAlways`, `denyAlways`. |
| **Choice** | An answer to a question: `allowOnce`, `allowSession`, `allowAlways`, `deny`, `denyAlways`. |
| **Tainted** | The request was made while untrusted content (screen, web, file, tool result) was in the task. |

### Capabilities

| Id | Risk | Remembered? |
|---|---|---|
| `clipboard.write`, `memory.read`, `memory.write` | Low | yes |
| `screen.accessibility`, `app.launch`, `file.read`, `clipboard.read` | Medium | yes |
| `screen.capture`, `audio.record`, `input.keyboard`, `input.mouse`, `app.control`, `file.write`, `network.remote` | High | yes, but not used for tainted requests |
| `file.delete`, `shell.execute`, `system.settings` | Critical | **never**: confirmed every time |

## The user's options

| What the user wants | How |
|---|---|
| Allow once | Prompt: **Allow once** |
| Allow for this session | Prompt: **Allow for this session** (kept in memory until Sky quits) |
| Allow permanently | Prompt: **Always allow**, or Settings → Permissions → *Always allow* for a capability |
| Always ask | Default for every capability. For a specific scope: Settings → Permissions → *Always ask* (overrides a wider allow) |
| Deny permanently | Prompt: **Always deny**, or Settings → *Always deny* |
| Revoke at any time | Settings → Permissions: *Revoke* per entry, *Ask* per capability, **Revoke all allowed** (keeps refusals), **Reset all permissions** |
| Stop everything | **Emergency stop** in Settings → Permissions, the tray menu, or the global shortcut (Ctrl+Shift+Esc / ⌘⇧Esc; Ctrl+Alt+Shift+S on Windows or when the first is taken) |

## Decision rules (in order)

1. Malformed request (wildcard scope, relative path, `..`, control characters, > 1024 bytes) → refused (`invalidRequest`), nobody is asked.
2. Emergency stop active → refused (`emergencyStop`).
3. Find stored and session entries for the capability whose scope covers the request. The **narrowest** scope wins; on a tie, **deny > ask > allow**.
4. `denyAlways` → refused. `askAlways` → ask (remembering not offered).
5. `allowSession`/`allowAlways` → allowed, **unless** the capability is Critical (entry ignored) or the request is tainted and the risk is High or Critical → ask.
6. No entry → ask.
7. Asking: at most 8 questions wait at once (more are refused, `tooManyPrompts`); no window → refused (`noPrompter`); 60 s without an answer → refused (`timeout`).
8. Offered answers: all five, except that `allowSession`/`allowAlways` are removed for Critical capabilities, for tainted requests of Medium risk or more, and when an `askAlways` entry applies.

### Approvals

`authorize()` returns an `Authorization`. It cannot be created, cloned or serialised outside the crate. The executor must call `authorization.verify(&broker)` immediately before acting; it fails after the emergency stop, after any revoke or restriction (epoch change), or 30 s after issue.

### Emergency stop

`emergency_stop()`: refuses everything, withdraws waiting questions (their requesters get `emergencyStop`), drops session allows, invalidates issued approvals, and in the app also aborts running chats, downloads, recordings and automation. Permanent entries are kept. Only the user can `resume()` (UI banner, Settings, IPC). The stop does not persist across restarts.

Automation and held input: `AppState::stop` is the kill switch of `sky-automation`. It and the broker stop fire each other, whichever is first, and `resume` resets both. Every trigger lets go of keys and mouse buttons that automation holds, without waiting for the run to react. The panic hook, quitting and restarting for an update trigger it too, because the system keeps such keys pressed after Sky is gone. Automation refuses to start unless the global shortcut below was registered.

Microphone: a click or a held key is the user's own request, so dictation does not ask again, also under *Always ask*. *Always deny* for `audio.record`, the emergency stop and voice input being off refuse it and end a running recording.

Global shortcut: at startup, after the show/hide shortcut, Sky registers the first candidate of `permissions::STOP_HOTKEYS` that differs from the show/hide shortcut and that the system accepts (Linux/macOS: `CommandOrControl+Shift+Escape`, then `CommandOrControl+Alt+Shift+S`; Windows: `Ctrl+Alt+Shift+S`, because Ctrl+Shift+Esc opens the Task Manager). It works while Sky is hidden and brings the window forward. The overview reports it as `stopHotkey` (null when none could be registered, e.g. on Wayland; a startup warning says so). The show/hide shortcut cannot be set to the stop shortcut. The automation engine should arm its kill switch with the `"hotkey"` source only when `stopHotkey` is set.

### Failure handling

- Stored permissions unreadable → the broker starts empty and asks every time; the problem is shown as a startup warning.
- A permanent choice that cannot be saved → applied for the session, error shown; a `denyAlways` that cannot be saved is still enforced for the run (fail closed).
- Unknown rows (newer Sky, edited database) → skipped with a warning, never applied.

## Audit log

Every decision is recorded: time, capability, scope, source, tainted, allowed, reason. **Never the request summary** (it may hold user content). Stored in `permission_audit`, at most 5000 rows and 90 days; *Recent decisions* in Settings shows it, *Clear* deletes it.

The first consumer is the chat: `sky_agent::run` asks for every tool call ([ADR 0014](../adr/0014-tools-in-the-chat.md)).

## API for consumers (automation, voice, screen, memory)

```rust
use sky_permissions::{Capability, Request, Scope, untrusted::{Taint, Untrusted, Source}};

let taint = Taint::new();                            // one per task
let page = Untrusted::new(Source::Web, html_text);   // anything read from outside
let prompt_part = page.framed(&taint);               // marks the task tainted

let auth = state.permissions.authorize(
    Request::new(Capability::InputKeyboard, Scope::App("org.gnome.TextEditor".into()))
        .source("automation")
        .tainted(taint.is_tainted())
        .summary("Type the meeting notes into Text Editor"),
).await?;                                            // Err(Denial { reason })
// … plan the exact action …
auth.verify(&state.permissions)?;                    // right before acting
perform_action();
```

Rules for consumers:

- Request the **narrowest** scope (one app, one file, one host). The wildcard is refused in requests.
- File paths go through `paths::PathPolicy::resolve_existing` / `resolve_for_write` **before** the request, so the scope is the canonical path.
- Outbound URLs go through `network::check_outbound`.
- Before capturing, check every window with `screen::ScreenPrivacy::check`; excluded windows are masked or the capture is refused.
- Mark taint whenever untrusted content enters the task; never clear it within the task.
- When what is read leaves this computer, name the receiver with `.recipient(Some("Name (host)"))`. Remembered allows are then ignored and none is offered; refusals still apply.
- Dropping the future of `authorize` withdraws the question and records *Withdrawn*.
- Write a summary that says exactly what will happen, in plain language.

## IPC

| Command | Purpose |
|---|---|
| `watch_permission_prompts(onEvent)` | Channel for `{type:"prompt", prompt}`, `{type:"withdrawn", id}` (the question is over without an answer) and `{type:"stopped", stopped}`; resends waiting questions |
| `permission_overview` | Capabilities with risk, entries, waiting questions, stop state |
| `resolve_permission_prompt(promptId, choice)` | Answer a question; refused if the choice was not offered |
| `set_permission(capability, scope, mode)` | Settings; `allow*` refused for Critical |
| `revoke_permission(capability, scope)`, `revoke_all_permissions`, `reset_permissions` | Revocation |
| `permission_audit(limit)`, `clear_permission_audit` | Audit log (max 500 per call) |
| `emergency_stop`, `resume_permissions` | Stop and resume |

Questions reach the window over a `Channel`, so the capability file needs no event permission.

## Verification

- `cargo test -p sky-permissions` (63 tests: every rule above, including tampered stores, timeouts, prompt limits, emergency stop, expiry, audit without summaries, sanitised prompt text).
- `cargo test -p sky-store permissions` (persistence across restart, bounded audit, unknown rows), `cargo test -p sky-desktop permissions`.
- Vitest: `lib/permissions.test.ts`, `components/permissions.test.ts`, `lib/stopState.test.ts`.
- Practical test of the microphone rules (release build without the recognizer, Linux/X11 under Xvfb, 2026-12-22): the push-to-talk key was refused with *Always deny* stored and after the stop shortcut, each with its own message in the window; Resume cleared the banner. No real microphone was available.
- Practical test of the stop shortcut (release build, Linux/X11 under Xvfb, 2026-12-20): Ctrl+Shift+Esc via `xdotool` switched the stop on and showed the banner; with the window unmapped it came back; Settings → Permissions names the shortcut. Not tested: Windows, macOS, Wayland.
- Practical test (release build, Linux/X11 under Xvfb, 2026-12-19): Settings → Permissions shows all 17 capabilities; *Always deny* for the microphone was stored in `sky.db` and shown again after a restart; Emergency stop showed the banner (delivered through the channel); Resume from the banner updated the Settings page.
- **Not verified live:** a real question round trip in the window. No component asks for permission yet on this branch; the dialog is covered by component and broker tests. This becomes testable when the automation engine requests its first capability.
