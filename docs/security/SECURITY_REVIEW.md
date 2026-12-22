# Security review

Date: 2026-12-19. Branch `security/hardening`, based on the development branch at `38d5e25` (chapter 07 part 1). Reviewer: security review. Method: reading the Rust backend, IPC surface, Tauri configuration, frontend and CI; probing the redaction rules with sample secrets; running the release build under Xvfb (Linux/X11); `cargo audit`, `cargo deny`, `npm audit`.

Priorities: **P0** exploitable now, stop everything; **P1** missing control that blocks planned features or serious exposure; **P2** real weakness with limited preconditions; **P3** hardening and hygiene.

## Summary

| Priority | Found | Fixed in this branch | Open |
|---|---|---|---|
| P0 | 0 | – | – |
| P1 | 1 | 1 | 0 |
| P2 | 5 | 4 | 1 |
| P3 | 8 | 1 | 7 |

No exploitable vulnerability was found in the existing code. The baseline (Rust-owned network, minimal capabilities, strict CSP, keyring-only keys, no redirects, text-only Markdown) is sound.

## Findings

| Id | P | Finding | Evidence | Status |
|---|---|---|---|---|
| R-01 | P1 | **No permission system.** Chapters 9–13 (voice, screen, desktop control, agent) had no broker to ask, no audit, no emergency stop; the `permission_policy` table was reserved but unused. | `sky-store` migration 1; ROADMAP chapter 11 "Open" | **Fixed**: `sky-permissions` broker with once/session/always/ask/deny, revocation, audit, taint, emergency stop; persistence (migration 2), IPC, prompt dialog, Settings page. See [PERMISSIONS.md](PERMISSIONS.md) |
| R-02 | P2 | **`sky.db` and `providers.json` readable by other local accounts.** Created with the default umask (typically `0644`, folder `0755`); `sky.db` holds the system prompt and now the audit log. | `db.rs` `create_dir_all` + `Connection::open`; `providers.rs` `File::create` | **Fixed**: folder `0700`, `sky.db` `0600` (journals inherit), `providers.json` created `0600`. Unit tests; verified `600`/`700` on the running app |
| R-03 | P2 | **Redaction misses common credential formats.** Probe: `Authorization: Basic …`, SendGrid `SG.…`, Slack/Discord webhook URLs, `AccountKey=`/`SharedAccessKey=` connection strings were sent unchanged. | Probe against `redact_into` (removed after use) | **Fixed** for those formats with tests; prose stays untouched. Remaining gaps documented in [PRIVACY.md](PRIVACY.md) |
| R-04 | P2 | **No emergency stop.** Only "Stop all generation" for chats. | `shell.rs` tray menu | **Fixed**: Emergency stop in Settings and tray, aborts chats and downloads, refuses every permission request, invalidates approvals; banner with Resume. Global shortcut added on 2026-12-20 (Linux/X11 tested; Windows/macOS untested); automation wiring open (chapter 12) |
| R-05 | P2 | **No navigation guard.** Nothing stopped the WebView from navigating to a foreign origin, which would then be able to call Sky's IPC. No path to trigger it today (no links rendered), so defence in depth. | `lib.rs` | **Fixed**: core added the same guard in parallel (`shell::navigation_guard`: `tauri://localhost`, `http(s)://tauri.localhost`, and the exact `devUrl` origin in debug builds). On the merge with integration/v1 (2026-12-20) this branch dropped its own `navigation.rs` and uses core's. Known edge: a non-bundled `cargo build --release` loads `devUrl` and shows a blank window; real builds use `npm run tauri build` |
| R-06 | P2 | **Update path review** (PR 8, 2026-12-20). Checked: `sky-update` verifies minisign with `allow_legacy = false`; feeds must be plain https URLs; the updater config sets `requireSignedVersion`, so a feed cannot pair a newer version number with an older signed file; normal checks accept only newer versions, rollback exactly the one version the saved data belongs to; the plugin is registered only in builds with a feed and key, uses rustls (no native-tls/OpenSSL), and the webview has no updater permission (commands only, `feature-updates`); checks are opt-in and send no identifier; release notes are rendered as text; pre-migration DB copies are `600` and snapshots `700`. Not reviewable yet: key custody and the release workflow (no keys or workflow exist). Not reviewed yet: the bundle configuration (NSIS installer hook, WiX), part of INTEGRATION_PLAN step 14a. | `crates/sky-update`, `src/updates.rs`, `src/features/updates` | **Reviewed**; key custody stays an owner step before the first signed release. `tauri-plugin-updater` is on the reviewed-plugin tripwire, and `the_webview_has_no_updater_permission` guards the capability file |
| R-07 | P3 | Provider URLs could point at **link-local / cloud-metadata** addresses (`169.254.169.254`, `fe80::/10`, `metadata.google.internal`). Needs the user's consent, so low impact. | `sky-providers/src/http.rs` `parse_base_url` | **Fixed**: refused with a clear error; test |
| R-08 | P3 | **Remote-provider consent is a boolean from the WebView** (`confirm_remote`). A compromised WebView could add a remote provider without asking. | `providers.rs` `check_remote_consent` | **Fixed** (2026-12-21): after the window's confirmation, Rust asks again in a native OS dialog that names the host ("Send chats to another computer?"); only that answer lets a provider be added or re-pointed at another machine. One dialog at a time; the built-in Ollama entry asks without holding the provider lock. Unit tests; practical test under Xvfb (cancel keeps the old endpoint, "Send to …" saves it). Windows and macOS dialogs not tested |
| R-09 | P3 | **GitHub Actions are referenced by tag, not by commit SHA.** | `.github/workflows/*.yml` | **Fixed** (2026-12-21): every `uses:` is pinned to a full commit SHA with the version as a comment. The SHAs were resolved with `git ls-remote`, and each one matches the newest release of the referenced major tag. `dtolnay/rust-toolchain` is pinned to its `stable` branch head and now gets `toolchain: stable` as an input. Tripwire: `security_checks::workflow_actions_are_pinned_to_commit_shas`. Dependabot proposes updates once a month in the public repository |
| R-10 | P3 | **API keys stay in process memory unzeroised** for the provider's lifetime. | `sky-providers` `Secret` | Open. `zeroize` on drop; low value against same-user malware (out of scope) |
| R-11 | P3 | **CSP allows `style-src 'unsafe-inline'`.** No script impact; enables CSS-based exfiltration only if markup injection existed. | `tauri.conf.json` | Open; needs a check that React `style` props still work without it |
| R-12 | P3 | **`freezePrototype` not enabled.** | `tauri.conf.json` | Open; enable after a compatibility test of the UI |
| R-13 | P3 | **Unmaintained D-Bus crates** (`zvariant`, `zvariant_derive`, `zbus_names`; RUSTSEC-2026-0370/0371/0372). No known vulnerability. | `cargo audit` | Open; tracked; comes in through the keyring/tray stack |
| R-14 | P3 | **A local proxy that forwards to a cloud service is treated as local** and skips redaction. | ADR 0006 (known) | Open, documented; mitigated for future data flows by `network.remote` |
| R-15 | P2 | **Deleted chats survive in Sky's own database copies.** Since chapter 07 part 3 `sky.db` holds the chat history. The pre-migration copy (`sky.db.pre-vN.bak`, one per schema version) and update snapshots (`backups/<id>/sky.db`, newest 3) keep chats the user deleted, and a rollback restores them. Local and owner-only, so no other account can read them, but it breaks the expectation set by "Delete". | `sky-store/src/db.rs` `backup_before_migration`, `sky-update/src/snapshot.rs`, `delete_all_conversations` | **Fixed** (2026-12-20): "Delete all chats" deletes the pre-migration and `*.invalid-*` copies (`sky_store::purge_database_copies`) and scrubs the chats from update snapshots (`sky_update::purge::purge_snapshot_databases`; settings and rollback stay), deletes rollback leftovers `sky.db.before-restore-*`, and reports anything it could not clean; the UI says a rollback will not bring chats back. A pre-migration copy is also removed after the first healthy run of the new version (`Updates::confirm_healthy`). Single-chat delete does not reach the copies; they are gone after the next healthy run or delete-all, or replaced as snapshots rotate |

### Pre-merge review of PR 19 (integrations) and PR 20 (automation), 2026-12-20

Both crates are libraries; nothing in the app calls them yet (no Tauri commands, no UI). The P1 items must be fixed **before** the engines are wired into the app; they do not block merging the crates. Reviewed on the development branches as of 2026-12-20 21:30 UTC.

| ID | Sev. | Finding | Where | Status |
|---|---|---|---|---|
| R-16 | P1 | **`OpenApp` with a path or arguments is arbitrary code execution but asks only for `app.launch`** (Medium, can be remembered "always"). `OpenApp { program: "sh", args: ["-c", …] }` or a downloaded script path runs anything. | `sky-automation` `policy::permission_id`, `action.rs` | **Fixed** (PR 20, 2026-12-21): a path, arguments, an interpreter or a script asks for `shell.execute`; security review of the branch head, tests and clippy pass |
| R-17 | P1 | **Pointer input can land on Sky's own always-on-top window.** The focus guard checks the focused window, and `Target::Point`/`WindowRelative`/`Element` do not check which window is on top at the point. A click aimed at a covered spot of another app hits Sky, e.g. the permission question's "Always allow": self-approval. Keyboard input to Sky is refused already. | `sky-automation` `engine/resolve.rs` `resolve_target`, `engine/exec.rs` | **Fixed for X11** (PR 20, 2026-12-21): before every pointer action the window under the pointer is hit-tested at both points; X11 is the only backend that sends input today. Follow-ups R-31, R-32 |
| R-18 | P2 | **The automation kill switch and the broker's emergency stop are separate.** | `sky-automation` `cancel.rs`, app adapter (not written) | **Fixed** (2026-12-22): `trigger_emergency_stop` fires the kill switch, the kill switch fires the broker stop (`permissions::install_stop`), only the user's `resume` resets both, and `"hotkey"` is armed only when the shortcut was registered. Tests in `permissions.rs` with the mock desktop |
| R-19 | P2 | **Integration approvals are not verified right before the call.** `BrokerApprover` drops the `Authorization` (`Ok(_)`), so an emergency stop or revoke between the question and the call does not stop it. | `sky-integrations` `approver.rs`, `host.rs` | **Fixed** (PR 19, 2026-12-21): the host keeps the `Authorization` and verifies it right before the tool starts |
| R-20 | P2 | **`integrations.db` is not owner-only** and has no `secure_delete`, unlike `sky.db` (grants and the activity log). | `sky-integrations` `store.rs` `IntegrationStore::open` | **Fixed** (PR 19, 2026-12-21): database files are owner-only (0600) with `secure_delete` on |
| R-21 | P2 | **Starting an MCP stdio server runs a local command.** The grant is checked by command string (`allows_process`); the broker is not asked. | `sky-integrations` `builtin/mcp.rs` `spawn` | **Fixed** (PR 19, 2026-12-21): every enable asks for `shell.execute` and shows the exact command; a crashed server restarts up to 3 times without a new question (accepted: only an approved, re-checked call can trigger it and the command cannot change) |
| R-22 | P3 | MCP servers start in the shared temp folder when no `cwd` is given. | `builtin/mcp.rs` | **Fixed** (PR 19, 2026-12-21): each server runs in its own private folder, removed on stop |
| R-23 | P3 | `tesseract` is taken from `PATH` before the system locations, so a writable directory early in `PATH` decides which program reads screen text. | `sky-automation` `ocr.rs` `detect` | **Fixed** (PR 20, 2026-12-21): Tesseract is looked up in its fixed install locations before `PATH`. Showing the resolved path in Settings comes with the app wiring |
| R-24 | P3 | `cargo deny` failed on PR 20: `BSL-1.0` (`clipboard-win` via `arboard`) and the egui font licences (`OFL-1.1`, `Ubuntu-font-1.0`, `sky-testbed` only, never shipped). | `deny.toml` | **Fixed** in `deny.toml` (BSL-1.0 allowed; font licences as a crate exception for `epaint_default_fonts`); `cargo deny` passes on both PR trees |

Found sound: automation defaults to `DenyAll`, uses the broker's capability names and re-verifies the grant immediately before acting; keyboard input into Sky's own windows, unguarded input (off by default) and quitting Sky are refused; held keys and buttons are released on stop; programs start without a shell in their own process group; OCR output is size-capped and cancellable. Integrations: tool output is always marked untrusted, third-party tool metadata cannot lower the risk below Medium, tainted calls cannot use remembered approvals (broker), the GitHub base URL passes `check_outbound` and must be https except on loopback, MCP children start with a cleared environment and are killed on drop, credentials come from the keychain per declared slot. `cargo audit`: no vulnerabilities on either tree (7 allowed warnings).

### Security pass, part 1 (2026-12-21): crates merged since the first review

Scope: `sky-voice` (PR 10), `sky-memory` (PR 11), `sky-engine`, `sky-hw`, `sky-resources` on `integration/v1` `e29a864`. None of them is called by the desktop app yet except `sky-resources`; the findings matter once they are wired.

| ID | Sev. | Finding | Where | Status |
|---|---|---|---|---|
| R-25 | P3 | **The eSpeak phonemizer writes the whole text to stdin before reading stdout.** A segment longer than the pipe buffer (about 64 KiB) blocks both processes, and the timeout loop never starts. | `sky-voice/src/tts.rs` `run` | **Fixed** (PR 27, merged 2026-12-21): stdin is written on a helper thread; test with a program that never reads its input |
| R-26 | P3 | **The routing prototype has an opt-in remote fallback** (`Policy::remote_fallback`, off by default, needs a consented provider). The owner rule V6-8 says there is never an automatic cloud fallback. | `sky-engine/src/routing.rs` `fallback` | **Fixed** (PR 30, merged 2026-12-21) |
| R-27 | P3 | Hardware probes read stdout only after the child exited; a tool that prints more than the pipe buffer times out instead of answering. Not a security issue, noted for reliability. | `sky-hw/src/detect.rs` `run_with_timeout` | **Fixed** (PR 30, merged 2026-12-21) |

Found sound:
- Memory: `memory.db` and `documents.db` are opened through `sky_store` (folder `700`, files `600`) with `secure_delete` and a WAL truncate after deletes, and backups are verified `VACUUM INTO` copies inside that folder. "Forget everything" can delete the backups too. Memory text is framed as untrusted (`untrusted::frame(Source::Memory, …)`) before it reaches a prompt. Automatic capture is opt-in and never stores data recognised as sensitive. PDF text extraction runs in a separate helper process with a timeout and capped output.
- Voice: no audio is written to disk and there is no network code. The eSpeak voice name is validated, and text reaches eSpeak on stdin, not as an argument. The one `unsafe impl Send` (Speex echo state) is justified.
- Engine: no network or process code.

Same trade-off as R-15: a single deleted memory stays in the memory backups until they rotate or the user chooses "Forget everything" with backups.

### Review of the Sky Dot window (V6-3, 2026-12-21)

Scope: `capabilities/dot.json`, `src/features/dot/`, `src/dot/`, `dot.html` and the close path in `shell.rs` on `integration/v1` `6f9fcdc`.

| ID | Sev. | Finding | Where | Status |
|---|---|---|---|---|
| R-28 | P2 (for V6-4) | **The Dot's "listening" state is set by the chat webview, not by the microphone code.** `dot_set_state` accepts any state from the main window, so once voice input lands, a webview bug could show "idle" while the microphone is open. As a privacy indicator the Dot must not depend on the webview. | `features/dot` `dot_set_state`, `lib/dot.ts` | Open (V6-4, engines + core). Rust's capture pipeline sets `armed` and `listening` itself, and while capture runs, `dot_set_state` from the webview cannot replace them. Add a test for that |
| R-29 | P3 | **Any window allowed to listen receives events sent to another window.** Tauri 2.13 delivers `emit_to` events to every JS listener registered with target `Any`, which is the default of `listen()` (`event/listener.rs` `match_any_or_filter`). The Dot can therefore receive `sky://event` envelopes and the main window's `tauri://drag-drop` paths; `emit_to` does not isolate them. | `capabilities/dot.json` (`core:event:allow-listen`) | Accepted residual risk (TD15). Today the Dot loads no untrusted content, has no `emit` permission, runs under the same strict CSP and navigation guard, and its code listens only to `sky://dot`. Keep bus payloads free of secrets and full paths (rule in `events.rs`), keep per-request data on `Channel`s, and repeat this review before an overlay that shows untrusted content gets listen permission |
| R-30 | P3 | **Update snapshot files were group/world-readable.** `backups/<id>/sky.db` (chat history) and `manifest.json` were written with the default umask (`0644`, folder `0755`). Only the `backups` folder was `0700`, so they were protected only while that folder kept its mode. Found by the end-to-end update test, 2026-12-21. | Real AppImage 0.1.0 to 0.1.1 update under Xvfb; `stat` on the snapshot | **Fixed**: `snapshot::create` sets `0600` on every file and `0700` on the snapshot folder before it is published; the unit test asserts both. Re-run of the end-to-end test: all snapshot files `600`, folders `700`, the restored `sky.db` and `sky.db.before-restore-*` `600` |
| R-31 | P3 | **The pointer hit test (R-17) is skipped when a backend has input but no window list.** `exec.rs` runs it only if `backend.windows.is_some()`, so it fails open. Related: an `app.launch` bare name can be resolved through a `.desktop` file or a `PATH` entry that an earlier step wrote (that needs a file-write grant first). | Review of PR 20 (`f694457`), 2026-12-21 | **Fixed** for the hit test (2026-12-22): no window list, no pointer input. The `app.launch` note stays open for the wiring |
| R-32 | P3 | **X11 window order fallback is not stacking order.** Without `_NET_CLIENT_LIST_STACKING`, `x11.rs` uses `_NET_CLIENT_LIST`, which is in mapping order, so the hit test can pick the wrong window. | Review of PR 20, `platform/linux/x11.rs` `client_windows` | **Fixed** (2026-12-22): without the stacking list the server's own order (`query_tree`) is used |
| R-33 | P2 | **Input held by automation stayed pressed after a crash, a quit or a late stop.** Release builds abort on a panic, so no destructor runs, and the X server keeps XTEST buttons and keys down after the process is gone: the user's next mouse move drags. A stop also reached a blocked run only when the backend call returned. | `sky-automation` `engine/mod.rs`, `platform/linux/x11.rs`; reproduced on a real X server | **Fixed** (2026-12-22): the kill switch runs stop actions (at most 0.5 s) that release held input; the panic hook, quit and restart trigger it. X11 tests `tests/stop_x11.rs` (crash by abort, stop from another thread, 40 stops at random moments), run with `SKY_AUTOMATION_E2E=1`. `SIGKILL` cannot be handled |
| R-34 | P2 | **Dictation ignored the emergency stop and a denied microphone.** *Always deny* for `audio.record` was stored and shown but not checked, the stop did not end a recording, and a cancel or switching voice off while the models were loading was forgotten: the microphone opened afterwards. | `voice.rs`, `sky-voice` `dictation.rs` | **Fixed** (2026-12-22): `Permit` is checked before loading and again right before the microphone opens; stop, denial and switching off cancel a running recording |
| R-35 | P3 | **A recognizer error hid an open microphone.** Every voice error cleared the Dot's `listening` state, but an error of the recognizer does not end the recording. | `voice.rs` `microphone_after` | **Fixed** (2026-12-22): only state events change the Dot and the microphone button in the window |
| R-36 | P3 | **A push-to-talk recording had no maximum length.** If the system loses the key release, the microphone stayed open (visible in the Dot). | `sky-voice` `dictation.rs` | **Fixed** (2026-12-22): every recording ends after two minutes |
| R-37 | P3 | **Raw engine errors reached the chat window** and could contain device names and paths. | `voice.rs` event sink | **Fixed** (2026-12-22): fixed texts in the UI, details in the redacted log |
| R-38 | P3 | **The per-machine MSI could install into the user's profile.** The per-user uninstaller left its install folder in `HKCU`, and Tauri's MSI template looks there first, so an elevated install put program files where any program of that user can replace them. | Public CI run 2026-12-22, `lifecycle-windows.ps1`; Tauri `main.wxs`, `installer.nsi` | Uninstall hook removes the value (PR of 2026-12-22, to be confirmed by the next public run). Open: an MSI installed next to a present per-user version still follows it; needs an own WiX template |
| R-39 | P1 | **Ollama cloud models counted as local.** Ollama forwards a chat to its cloud when the model's tag is `cloud` or ends in `-cloud`, or when a model on disk carries `remote_host`/`remote_model`. Sky decides by provider only, so for a local Ollama such a chat left the computer without secret redaction, without the cloud label and consent, and a dictation could be sent automatically. | Found by the engines work, 2026-12-22; confirmed in Ollama's source (`internal/modelref`, `server/routes.go`, `api/types.go`). Reproduced with Ollama 0.40.24 and a model whose `remote_host` was a local stand-in: the server forwarded the message. Not tried against Ollama's real cloud | **Fixed**: a local provider drops these models from the list, refuses to download them and refuses the chat before a message is sent; `/api/show` is asked before each chat and an unclear answer stops it. Same setup afterwards, also in the app window: the local model chats, the other is refused and the stand-in received nothing. Remaining: the OpenAI-compatible client sees the tag only, not a local alias; a local gateway that forwards by itself cannot be detected |
| R-40 | P2 | **A file permission could be turned into running programs.** `write_text_file` could write `.git/hooks`, editor tasks, shell start files or autostart entries inside a shared folder. | Security pass part 2 (`sky-integrations`, not wired into the app yet), 2026-12-22 | **Fixed**: `PathPolicy::resolve_for_write` refuses these places (also through links); reading stays allowed. Tested |
| R-41 | P2 | **The question before a tool call did not say what it touches.** It named the tool, not the path or any other argument, so nobody could judge a file write. | Security pass part 2 (`sky-integrations`, not wired into the app yet), 2026-12-22 | **Fixed**: the question shows the arguments, short ones first, long ones with start, end and length, quotes escaped. They are not logged. Tested through the real broker |
| R-42 | P2 | **The command line of an extension's program could be cut off.** Questions were limited to 240 characters, a manifest allows 64 arguments of 1024: what follows a long harmless start was not visible to the person approving it. | Security pass part 2 (`sky-integrations`, not wired into the app yet), 2026-12-22 | **Fixed**: limit 1000 characters, and a start that cannot be shown exactly (too long, line breaks, invisible characters) is refused without asking. Tested |
| R-43 | P3 | **Remembered approvals outlived an extension.** After removal, or after an update that changed its program or permissions, another extension with the same id inherited every "always allow". | Security pass part 2 (`sky-integrations`, not wired into the app yet), 2026-12-22 | **Fixed**: both cases drop the remembered approvals; remembered refusals stay. Tested |
| R-44 | P3 | **Replacing a file widened its access rights** (a `0600` file came back as `0644`), and reading a named pipe blocked a worker thread for good. | Security pass part 2 (`sky-integrations`, not wired into the app yet), 2026-12-22 | **Fixed**, both tested on Linux |
| R-45 | P3 | **Browser profiles installed as Snap or Flatpak**, shell histories and the GitHub CLI's and rclone's credentials were readable inside a shared folder. | Security pass part 2 (`sky-integrations`, not wired into the app yet), 2026-12-22 | **Fixed**: added to the protected places |
| R-46 | P2 | **Rules for wiring the integration host into the app.** The emergency stop refuses new calls but does not end extension programs that already run, and a crashed MCP server is started again (at most 3 times in 5 minutes) without a new question, also through `list_tools`. | Security pass part 2 (`sky-integrations`, not wired into the app yet), 2026-12-22 | **Open, required before the host is wired in**: the stop must call `IntegrationHost::shutdown`, and a restart must check the stop |
| R-47 | P2 | **The microphone could stay open after a cancel.** The engine reports with a delay. A late "idle" of one recording was applied to the next one; a cancel (Escape, emergency stop) then saw nothing to end and never closed the microphone. | Found by the core work on PR 53: a test failed in 5 of 12 runs under CPU load; here 3 of 8 | **Fixed**: every recording has a number and events of an earlier one are dropped, a cancel always stops the engine, and the UI is told the state by one reporter. Under the same load 0 of 60 runs fail |

Found sound:
- The capability grants exactly `dot_state`, `dot_activate` and event listen/unlisten. `dot_set_state` is main-window only. `security.test.ts` pins both capability files and refuses a third one.
- The window is `focusable(false)`, so it cannot take keyboard input from the app in front. A click only brings the chat forward (`show_main_window`): no approval, permission or send path, so it is no route for the self-approval risk of R-17.
- State input is checked at both ends: a Rust enum (unknown names fail to deserialise) and `isDotState` in the webview.
- `dot.html` loads only the bundled module (no inline script), so the app-wide CSP applies unchanged. Navigation goes through the global `sky-navigation-guard` plugin, which also covers windows built in code.
- Close path: with a tray, closing the chat hides it and the Dot stays (intended). Without a tray, closing aborts all work and closes the Dot, so Sky exits with its last window. A CloseRequested for the Dot itself is ignored by the handler, and the window has no decorations to close it from.
- The Dot shares the app origin and reads the language from `localStorage`. Web storage holds only UI choices (`security.test.ts` refuses secrets there).

### Found and fixed during this work (not in shipped code)

- Merge with integration/v1 (2026-12-20): the tripwires flagged two new items in core's code, both reviewed and accepted. `tauri-plugin-dialog` is driven from Rust only (`files.rs`, native save dialog for code blocks; the webview has no dialog permission; writes are atomic and size-limited). The panic hook logs the panic message, and `logging.rs` redacts every record as a whole before writing. The frontend may now import `@tauri-apps/api/event` for listening only; a test refuses `emit`. The capability check now reads the feature manifests and allows only four reviewed core permissions (window hide and drag, event listen and unlisten).

- First navigation-guard version blocked a non-bundled release start (see R-05).
- Emergency-stop state was not shared between the banner and the Settings page; resuming from the banner left Settings showing "Resume". Fixed with a shared store and a test.
- Windows path handling in `sky-permissions::paths` (found by the first Windows CI run, 2026-12-19): `std::fs::canonicalize` returns `\\?\C:\…` on Windows, which the input check refuses, so resolved paths could not be passed back in; a name such as `CON` or `notes.txt.` was looked up before its name was checked, so on Windows it could resolve to a device or to another existing file. Fixed: `paths::canonicalize` drops the verbatim prefix only for plain drive paths, file names are checked before the existence check, and trailing dots and spaces are refused on every platform. Unit tests cover the prefix rules; the tests used Unix-only paths such as `/a` and now use a drive on Windows. Not yet run on Windows itself (CI blocked by billing; Wine does not start in this container); the Windows target builds and passes clippy.

## Reviewed and found sound

| Area | What was checked |
|---|---|
| Tauri permissions | Capability file grants only Sky's commands plus `window:hide`/`start-dragging`; no remote URLs; one capability file; no shell/fs/http/opener/updater plugin; no devtools feature. Pinned by tests |
| CSP | `default-src 'self'`, `connect-src ipc: http://ipc.localhost`, `object-src`/`base-uri`/`form-action`/`frame-ancestors` none, no `unsafe-eval`. Pinned by `security.test.ts` |
| IPC validation | Request ids, model names, scopes, settings patches, provider URLs and keys are validated in Rust with length limits; permission choices must be among the offered ones |
| Secrets | Keyring only, read-back after write, refused over plain http to other machines, never serialised to the UI, scrubbed from errors |
| HTTP | rustls only, no `danger_*` options, redirects never followed, one client builder (tripwire tests), connect and response timeouts, capped error bodies |
| Rendering | Markdown produces no links, images, scripts or raw HTML (existing tests); permission prompts render text only |
| Logging | No log line interpolates keys, prompts, messages or bodies (tripwire) |
| Local discovery | Probes fixed loopback ports only, on demand |
| Network at startup | 2026-12-21, release build, Linux/X11, fresh home, `strace -f -e connect,sendto` for 30 s including the WebKit processes: the only IP connections were to `127.0.0.1:11434` (the local Ollama status check); no DNS lookups, no other hosts. Windows and macOS not measured |

## Dependency audit (2026-12-19)

| Check | Result |
|---|---|
| `cargo audit` (554 crates) | 0 vulnerabilities; 6 unmaintained warnings (R-13) |
| `cargo deny check licenses bans sources` | ok. Allowed: MIT, MIT-0, Apache-2.0 (+LLVM exception), BSD-3-Clause, ISC, Zlib, 0BSD, CC0-1.0, Unicode-3.0, MPL-2.0, CDLA-Permissive-2.0. Only crates.io |
| `npm audit` | 0 vulnerabilities |
| npm runtime licences (`package-lock.json`, non-dev) | MIT 104, ISC 1, Apache-2.0 OR MIT 1 |
| New dependencies of this branch | None outside the workspace (`sky-permissions` uses serde, thiserror, tokio, url) |

`cargo deny` now runs in the CI `audit` job.

## Automated defensive tests added

| Suite | Count | Covers |
|---|---|---|
| `sky-permissions` | 63 | Broker rules, tampered store, taint, critical, timeout, flood limit, stop, expiry, audit without content, sanitised prompts; path traversal, symlink escape, credential paths, reserved names; host classification incl. encoded IPs and IPv4-mapped IPv6; framing cannot be closed by content; injection signals; screen exclusions |
| `sky-store` | +5 | Policy persistence, unknown rows, bounded audit, restart through the broker, owner-only database |
| `sky-desktop` | +18 | IPC mapping, overview, stop, no-window refusal, navigation guard, redaction additions, owner-only `providers.json`, tripwires (`security_checks.rs`) |
| `sky-providers` | +1 | Metadata/link-local URLs refused |
| Vitest | +28 | `security.test.ts` (source and config tripwires), permission logic, prompt dialog, stop state |

### Voice, last part of the review (2026-12-22)

Read: `sky-voice` `session.rs` and `io.rs`, `VoiceSection.tsx`. Push-to-talk analyses audio only while the key is held, a recording ends after two minutes even if the key release is lost, a missing transcript gives up after eight seconds, transcripts are shown as text, and the settings page cannot start a recording.

| ID | Sev. | Finding | Where | Status |
|---|---|---|---|---|
| R-53 | P2 for V6-5 | In hands-free mode `Input::Stop` ends the current turn, but the session keeps listening (`wants_audio` stays true), so an emergency stop would not close the microphone. Not reachable today: the app uses push-to-talk only | `session.rs` `on_stop` | Open. Before hands-free or a wake word is offered, the emergency stop must also set `mic_off` and close the device |

## Recommended next steps

0. Findings R-48 to R-52 and the rules for "Execute" are in [THREAT_MODEL_ACTIONS_UPDATES.md](THREAT_MODEL_ACTIONS_UPDATES.md).
1. Wire the emergency stop to the automation engine's input loop (chapter 12). The global shortcut exists since 2026-12-20.
2. Make every consumer (automation, screen, voice, memory) use `authorize` + `verify`, `PathPolicy`, `check_outbound`, `ScreenPrivacy` and taint; review each integration against [PERMISSIONS.md](PERMISSIONS.md).
3. Move remote-provider consent into Rust (R-08).
4. Before the first signed release: key custody and the release workflow (rest of R-06).
5. Keep the pinned GitHub Actions current: review Dependabot's monthly pull request (R-09).
