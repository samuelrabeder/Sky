# Development Status

Last updated: 2026-12-28. This file records what is verified, not what is hoped. See [ROADMAP.md](ROADMAP.md) for chapter scope and exit criteria.

## State on 2026-12-28

Stage 1 of the current plan (files and projects) is in work. In the app: tools in the chat, projects, the message queue, token counts with a monthly limit and their view. Tool servers (MCP) follow next; writing files and voice in the bundles are open. The sections below are older.

Public CI: all jobs of the previous export passed on Linux, Windows and macOS except one Windows build, whose cause (the speech model download) is fixed; that build passes since.

Checks of the exported source on Linux x64: formatting, `cargo audit`, clippy with Rust 1.100, 1,426 Rust tests (3 ignored), type check, ESLint and the Vitest suite pass. The browser tests ran on the development tree (144 pass).

## Summary (history up to 2026-12-22)

- **Phase 0 (interface sprint) is done as of 2026-12-20** (commit `dc2ad0a` on the core branch): feature-module registration, app event bus, `tracing` logging with panic hook, chat content parts / tool calls / structured output in four protocols, and the `sky-agent` tool interface. Details and real results in the phase 0 section below. ADRs 0010–0012.
- **Current chapter:** 07 (chat & streaming), extended by the user's V2 requirements (2026-12-19) and split into three parts. Part 1 (rendering, actions, system prompt, context estimate, reasoning, secret redaction, HTTP warning), part 2 (highlighting, formulas, save code, context usage, compression, pause, attachments and vision) and part 3 (persistent multiple conversations, branching, titles, search, export, temporary chats; commit `474b583`) are done. Results in the part 3 section below.
- **Last commit:** see `git log` (phase 0 is `dc2ad0a`, on top of `a39b6a2`).
- **CI:** Linux jobs passed on `a39b6a2` (earlier: all 7 jobs green on `440f0cf`). GitHub Actions has been blocked by an account billing issue since 2026-12-19 about 19:50 UTC, so `dc2ad0a` has no CI result and the Windows and macOS jobs have not started. Phase 0 was verified locally only.
- **Chapter 05:** status *Partially done*; redaction and the HTTP warning were completed in chapter 07; real-service tests with keys remain open.


## Test results (2026-12-19, Linux x64, chapter 07 part 1)

| Check | Result | Notes |
|---|---|---|
| `cargo fmt --all --check` | Pass | |
| `cargo clippy --workspace --all-targets -- -D warnings` | Pass | |
| `cargo test --workspace` | 324 pass, 1 ignored | Ignored: release-only timing test for adversarial card input (80–184 ms in release) |
| Live Ollama tests | 2 pass | Real Ollama 0.40.24; the test model has no reasoning capability, so `think` was not exercised live |
| `npm run typecheck`, `npm run lint` | Pass | |
| `npm test` (Vitest) | 342 pass (28 files) | Includes static-markup tests that assert no `<a>`, `<img>`, `<script>`, `href` or `src` reach the DOM |
| `npm audit --audit-level=high`, `cargo audit` | 0 vulnerabilities | 6 unmaintained D-Bus warnings remain |
| Production build | Pass | |
| Practical test ch. 07 part 1, release build, Xvfb/X11 | Pass | Custom provider at `http://192.0.2.2:8090/v1` (LAN address, OpenAI-compatible mock): add form showed the "Not encrypted" warning and consent; picker showed REMOTE with HTTP and Network tags; a message with an `sk-proj-` key, `password: hunter22` and card `4111 1111 1111 1111` arrived at the server as `[redacted: apiKey]`, `[redacted: password]`, `[redacted: cardNumber]` and the UI said "3 values were removed"; reply Markdown rendered heading, bold, table with alignment, numbered list and a Python code block; `<script>` and `<b>` showed as text; the link and image showed as text only; reasoning appeared in a collapsed section; code Copy put the code on the clipboard (pasted back into the composer); Regenerate re-sent the same history; Edit showed the editing bar and replaced the exchange only on send |
| Practical test ch. 06, release build, Xvfb/X11 | Pass (earlier the same day) | Welcome card shows Ollama status and disappears after the first reply (`firstRunCompleted` stored); Dark theme applied and kept after restart; shortcut changed to `Ctrl+Alt+K`: new one toggles, old one is released, kept after restart; autostart on wrote `~/.config/autostart/Sky.desktop` with `--autostarted`, off removed it; Reset restored defaults (default shortcut works again, `firstRunCompleted` kept); Models tab: details and delete of a real Ollama model, a blocked download shows Ollama's error, download against a local mock showed progress, Cancel closed the connection (mock saw the disconnect within 0.4 s), a full mock download completed; built-in Ollama address edited and restored (`providers.json` override written and removed); with `SKY_OLLAMA_URL` the address field is read-only; a garbage `sky.db` was moved to `sky.db.invalid-<ts>` and the warning shown; the upgraded SQLite opened and wrote the existing database |
| Practical test ch. 05 | Pass | Keyring, consent, OpenAI-compatible chat against a local mock |
| Idle resources, Xvfb/X11 | Measured (ch. 04) | 0 % CPU over 20 s; ~330 MB PSS — above the 150 MB target, see [PERFORMANCE.md](PERFORMANCE.md) |
| Real model download from the Ollama library | Not tested | Registry not reachable from the test environment |
| Autostart at a real login, hidden start | Not tested | Only the login entry was checked |
| Hosted APIs (OpenAI, Anthropic, Gemini, OpenRouter, DeepSeek, Mistral) | Not tested against the real services | No API keys; `wiremock` tests only |
| Keyring and autostart on Windows / macOS | Not tested | |
| CI on GitHub for chapter 06 | Pass | All 7 jobs green on `440f0cf` |
| Tray menu interaction | Not tested | No tray host under Xvfb |
| Windows, macOS, Wayland runtime | Not tested | |

## Chapter progress

| # | Chapter | Status | Done | Open |
|---|---|---|---|---|
| 01 | Current state & architecture | Partially done | Workspace, `sky-providers`, ADRs 0001–0004, target architecture documented | Planned crates, ADRs for permission broker, untrusted content |
| 02 | Desktop skeleton | Partially done | Tauri 2 + React 19 + Tailwind 4 shell, typed IPC, CSP, minimal capabilities, single instance, feature-module registration, event bus, `tracing` file log with redaction and panic hook (phase 0), Linux CI jobs passed on `a39b6a2` | Crash-safe shutdown (stop hook awaits `sky-permissions`), Windows/macOS CI and runtime verification |
| 03 | Compact window & tray | Partially done | Frameless window, optional always-on-top, configurable hotkey, autostart, `Esc` hide, hide-to-tray, tray menu (Linux/X11 window and hotkey verified) | Resize-to-content, position restore, Wayland portal shortcut, tray menu verification |
| 04 | Ollama & local models | Partially done | Status, model list, streaming chat, cancel, model download/delete/details (ch. 06), capability detection via `/api/show`, redirect rejection, LM Studio and llama.cpp presets; mock and live tests | Hardware-based recommendations (ch. 14) |
| 05 | Cloud providers | Partially done | Capability model, OpenAI-compatible family, Anthropic, Gemini, presets, local-only automatic selection (tested in `providers.test.ts`), retry before first event, auth/rate-limit/context errors, keyring-backed keys, `providers.json`, consent for non-local hosts, local discovery, settings panel, grouped picker with badges | Secret redaction before remote calls (moved to ch. 07); real-service verification with keys; plain-HTTP warning for private-network hosts (keys are refused over plain HTTP, chat text is not); multimodal message content and tool calling (ch. 07/13); token-cost estimate; UI to edit an existing provider |
| 06 | Settings & model management | Done (Linux/X11) | `sky-store` SQLite with migrations and recovery; theme, hotkey, autostart, always-on-top, default chat model, reset; provider edit incl. built-in Ollama; Ollama model manager; first-run welcome; reserved permission/consent tables | Vision/planner roles (ch. 10/13); runtime verification on Windows/macOS (ch. 15) |
| 07 | Chat & streaming | Done (Linux/X11; all 3 parts) | Streaming, stop, tokens/s, picker, light/dark; Markdown without active content, copy, regenerate, edit last, system prompt, context estimate with notice, reasoning, redaction, HTTP warning; part 2: syntax highlighting, formulas, save code as file, context meter, automatic compression, pause, attachments and vision input; part 3: persistent conversations in `sky.db` (migration 3), history panel with full-text search, pin/rename/delete, export Markdown/JSON, branching with version switcher, temporary chats, automatic titles, crash recovery, held send when the provider differs | Windows/macOS/Wayland runtime; in the real app untested: held-send banner, Export JSON, pin and rename; `get_conversation` loads all images at once ([ADR 0013](adr/0013-conversation-persistence.md)) |
| 08 | Local memory | Partially done | `sky-memory` engine, load tests, Settings → Memory, recall in chats ([report](progress/memory-engine.md)) | Document folders in the app, real embedding model, resource reporter |
| 09 | Voice engine | Partially done | `sky-voice` engine (capture, VAD, STT, TTS, endpointing, [report](progress/voice.md)); dictation in the app: microphone, push-to-talk key with conflict check, `voice.*` events, settings (off by default), draft-preserving insertion, auto-send rule (V6-4, [VOICE.md](VOICE.md)) | Real microphone and recognition in the app untested; model download (`sky-assets`); hands-free and wake words (V6-5); spoken replies in the app; Wayland/Windows/macOS |
| 10 | Screen understanding | Open | – | Everything |
| 11 | Permission system | Partially done | `sky-permissions` broker, activity log, emergency stop in Settings, tray and as a hotkey, path and network policy ([review](security/SECURITY_REVIEW.md)) | Permission prompt with a real consumer |
| 12 | Desktop control | Partially done | `sky-automation` library for X11, 13 of 13 end-to-end tests under Xvfb | Not used by the app; R-18; Windows, macOS and Wayland backends |
| 13 | Agent engine | Started | Tool interface, tool loop with broker decisions, three read-only tools in the chat (ADR 0014) | Modes, verification of effects, MCP adapter, a run with a real model |
| 14 | Hardware optimisation | Partially done | `sky-hw`, `sky-resources` with profiles, budgets and idle unloading, wired into Settings | GPU verification, free VRAM, reporters for speech and memory |
| 15 | Cross-platform compatibility | Open | CI matrix defined | Runtime verification on Windows, macOS, Wayland; ARM64 |
| 16 | Security audit | Partially done | Review part 1 with findings R-01 to R-32, `cargo audit`, `cargo deny` and `npm audit` in CI | Part 2 from 23 Dec; open findings in the review |
| 17 | Performance optimisation | Partially done | `sky-bench`; first numbers for memory, launch and first text under Xvfb ([PERFORMANCE.md](PERFORMANCE.md)) | Real hardware, real models, frame rate |
| 18 | Documentation | Partially done | Documentation set written | User guide, per-platform screenshots, keep in sync |
| 19 | Installers & updates | Partially done | Unsigned bundles and install lifecycle in the public CI, update check with signature verification | Failing Windows and macOS jobs, signing keys, certificates |
| 20 | Release readiness | Open | – | Everything |

## Known bugs and risks

- Idle memory (~330 MB PSS under Xvfb with software rendering) exceeds the 150 MB target. Needs measurement on real desktops (chapter 17).
- The context estimate is a heuristic; a model can still reject a request (reported, with a "Start a new chat" action). Ollama may truncate silently at its own `num_ctx`, which Sky does not set yet.
- Redaction is partial and only for non-local providers; a local proxy that forwards to a hosted service is not detected.
- Anthropic and Gemini reasoning is mapped but not requested, so it normally does not appear.
- Hosted providers are verified against mocks only. Possible real-world gaps: newer OpenAI models expect `max_completion_tokens` instead of `max_tokens`; error objects inside a running SSE stream (OpenAI-compatible, Gemini) are reported as `upstream` rather than classified as `auth` or `rateLimited`; `insufficient_quota` and unreachable loopback servers are retried although retrying cannot help.
- Ollama's reported `contextWindow` is the model's trained maximum, not the `num_ctx` actually used.
- The model picker has no focus trap; `Tab` can leave the open panel.
- Double-clicking the title bar does nothing (maximise is not permitted by the capability file).
- `devCsp` has not been exercised with `tauri dev`; Vite's inline React-refresh preamble may need `script-src 'unsafe-inline'` in dev only.
- Windows logout/shutdown with the close-to-tray handler is untested.
- While recording a new shortcut, pressing the currently registered one toggles the window instead of being recorded (documented in the UI hint).
- Native radio buttons look inverted in the dark theme under WebKitGTK (cosmetic; seen under Xvfb).
- If a provider is edited from local to remote while a reply is still streaming, the conversation is cleared only when that reply ends.
- Some row buttons (Test, Edit, Remove) and the add-provider form still use `disabled`, which drops keyboard focus while they are busy.
- Components have no rendering tests; UI behaviour is covered by unit tests of the logic and the manual Xvfb test only.

## Technical decisions

- Tauri 2 + Rust + React ([ADR 0001](adr/0001-tauri-rust-react.md)).
- Single `Provider` trait ([ADR 0002](adr/0002-provider-abstraction.md)).
- The Rust backend owns all network access ([ADR 0003](adr/0003-backend-owns-network.md)).
- Ollama is accessed through its native REST API to get model metadata.
- Cancellation through `Abortable` handles keyed by a client-chosen request id.
- Capabilities from server metadata only, presets per protocol, keys in the OS credential store with no plaintext fallback, explicit consent for non-local hosts ([ADR 0004](adr/0004-provider-capabilities-and-config.md)).
- Settings in SQLite (`sky-store`), providers stay in `providers.json`; a broken database is moved aside, never deleted; a newer database is read-only ([ADR 0005](adr/0005-settings-store-and-model-management.md)).
- Linux keyring backend: synchronous Secret Service over `libdbus` (the async backend can deadlock when called from the main thread).
- Decided in the architecture document, ADRs to follow: permission broker and fail-closed emergency stop; untrusted-content model (content is data; model output is separate from execution); accessibility tree before pixels; single-process Rust with sidecars only where unavoidable.

## Test results (2026-12-19, Linux x64, chapter 07 part 2)

| Check | Result | Notes |
|---|---|---|
| `cargo fmt --all --check` | Pass | |
| `cargo clippy --workspace --all-targets -- -D warnings` | Pass | rustc 1.97.0, MSRV 1.85 |
| `cargo test --workspace` | 371 pass, 1 ignored | |
| Live Ollama tests | 2 pass | Model `sky-ci` |
| `npm run typecheck`, `npm run lint` | Pass | |
| `npm test` (Vitest) | 515 pass (35 files) | |
| `npm audit`, `cargo audit` | 0 vulnerabilities | cargo audit: 6 allowed warnings (unmaintained D-Bus-related crates) |
| Release build (`tauri build --no-bundle`) | Pass | Sizes in [PERFORMANCE.md](PERFORMANCE.md) |
| Practical test ch. 07 part 2, release build, Xvfb/X11 | Pass | LAN mock OpenAI-compatible provider over HTTP. KaTeX inline, display and array rendered with bundled fonts under the real CSP; "$5 and $10" and "$HOME" stayed text; syntax highlighting worked; Save was disabled while streaming and the native save dialog wrote the file with a trailing newline; Pause froze the display and Resume continued; Stop ended the stream; a PNG attached via the file picker showed a thumbnail plus "may not accept images" and "images are sent as they are" warnings, and the request carried an `image_url` data URL |
| Not verified | – | Drag and drop (no xdotool DnD), URL-drop navigation block in a running app, clipboard image paste, screen readers, Windows/macOS/Wayland, real cloud provider image limits |


## Phase 0 results (2026-12-20, Linux x64, commit `dc2ad0a`)

Scope: feature-module registration split ([ADR 0011](adr/0011-feature-modules-and-event-bus.md)), event bus with `pull.started`/`pull.finished`, `AppError`, logging and panic hook ([ADR 0012](adr/0012-logging-and-panic-handling.md)), `ChatMessage` content parts, tools and structured output in four protocol mappers ([ADR 0010](adr/0010-chat-content-parts-tools-structured-output.md)), `sky-agent` tool registry with a JSON-schema subset.

| Check | Result | Notes |
|---|---|---|
| `cargo fmt --all --check` | Pass | |
| `cargo clippy --workspace --all-targets -- -D warnings` | Pass | Clean |
| `cargo test --workspace` | 480 pass, 1 ignored (after review fixes; 465 before) | sky-desktop 151; sky-providers unit 138; HTTP suites anthropic 17 / gemini 18 / ollama 29 / ollama_manage 16 / openai_compat 27 / tool_calls 22; `ollama_live` 2 (without a live server); sky-agent 11 + 14; sky-store 35. Ignored: the release-only timing test |
| `npm run typecheck`, `npm run lint` | Pass | tsc and ESLint clean |
| `npm test` (Vitest) | 533 pass (38 files) | |
| Release build and start | Pass | 8 s under Xvfb; `sky.log` was written; no warnings |
| GitHub Actions | Not run | Account billing block since 2026-12-19 about 19:50 UTC. Linux jobs on `a39b6a2` passed before the block; Windows and macOS jobs never started |
| Live provider calls (tools, structured output, audio) | Not tested | `wiremock` only; see the unverified list in [ADR 0010](adr/0010-chat-content-parts-tools-structured-output.md) |
| Stop hook with a real `StopSignal` | Not testable yet | `sky-permissions` is not integrated |
| Windows, macOS, Wayland, tray | Not tested | |


## Chapter 07 part 3 and integration results (2026-12-20, Linux x64, commit `474b583`)

- Merged into `integration/v1` before part 3: PR #2 (planning, `sky-resources`), PR #9 (security, `sky-permissions`), PR #8 (distribution, `sky-update`). Gates after each merge: after #9 714 Rust tests, 573 Vitest, `cargo audit` 0 vulnerabilities; after #8 779 Rust tests / 1 ignored, 579 Vitest, audit 0 vulnerabilities (6 allowed warnings).
- After merging `integration/v1` into part 3: `cargo test` 830 passed, 0 failed, 1 ignored; `cargo clippy -D warnings` clean; `cargo fmt` clean; `tsc` clean; ESLint clean; Vitest 684 tests in 51 files passed; release build (`tauri build --no-bundle`) OK.
- Practical test (release build, Xvfb, Ollama with the generated test model `sky-ci`, LAN mock provider): migration of an existing database to schema 3 with backup `sky.db.pre-v1.bak`; send and stream; new chat; history panel; full-text search and opening a result; regenerate and edit create versions with a working version switcher; restart keeps chats and the selected version; switching to a remote provider in a chat asks first and starts a new chat; reopening a local chat switches back to its provider; export Markdown writes the shown branch; delete with confirmation removes the chat and its search entries (checked in the database). Bug found and fixed: duplicate React key (see the changelog).
- Not tested: the `HeldBanner` path in the real app (unit tests only), Export JSON in the real app, pin/rename in the real app, Windows/macOS/Wayland, tray.

### Follow-up merges and R-15 (2026-12-20)

- Merged into integration/v1: PR #7 (UI design system, UI lab, Playwright QA; app e2e tests updated to the integrated app, APP-001…005 `test.fail` marks removed), PR #12 (R-06 review, Settings tabs fit 420 px) and PR #14 (R-15 snapshot purge).
- R-15 core part: **Delete all chats** in the history panel; `delete_all_conversations` also deletes `sky.db.pre-v<N>.bak` and `sky.db.invalid-*` and scrubs the chats from update snapshots, reporting copies it could not clean.
- Gates: cargo test 836 passed, 0 failed, 1 ignored; clippy `-D warnings` and fmt clean; cargo audit 0 vulnerabilities (6 allowed warnings); tsc and ESLint clean; Vitest 768 passed; Playwright (Chromium, UI lab + app harness) 242 passed, 4 skipped (opt-in screenshot refresh); release build OK.
- Practical test (release build, Xvfb): Delete all chats with 5 saved chats, a pre-migration backup, a moved-aside database and a copied snapshot under `backups/`: the panel reported "Deleted 5 chats and cleaned 3 backup copies."; the live database and the snapshot hold 0 conversations and keep schema version 3; the two copies are gone.

### PR #11 merge and project pause (2026-12-20)

- Merged PR #11 (memory engine, `sky-memory`, ADR 0030) into the core branch. Conflicts resolved: `sky-permissions` taken from integration/v1 (the memory branch carried an older copy); `sky-store` keeps conversations and gains the generic `open_database` opener from the memory branch; the in-memory fallback warning keeps the settings/history wording for `sky.db` and uses the generic wording for other stores; ADR 0030's decision (own `memory.db` and `documents.db` instead of `sky.db` migration 4) is accepted. One clippy fix in `sky-memory` (`is_multiple_of`).
- Gates after the merge: cargo test 940 passed, 0 failed, 2 ignored; clippy `-D warnings` and fmt clean; cargo audit 0 vulnerabilities (7 allowed warnings). The frontend is unchanged by this merge (no app files touched); Vitest, Playwright and the release build were not re-run for it. Not wired into the app yet: memory commands, UI, real embedding model.
- CI: not run (GitHub Actions blocked by account billing since 2026-12-19).

### V6-1: Sky v6 look and V4 layout (2026-12-20)

Scope (MASTER_PLAN §0 V6-1): visual layer only, every chapter 07 behaviour kept; no CSP, capability or Rust change.

- Tokens (`src/ui/tokens.css`) switched to the V6 palette; new tokens `rail`, `hover`, `scrim`, `shadow-card`, radii `dialog` (24) and `card` (29). `tokens.test.ts` checks WCAG AA for every text pair in both themes (72 checks, all pass; accent on accent-soft is the tightest at 4.53:1).
- The app imports the tokens; 283 hard-coded palette classes with `dark:` pairs were mapped to tokens by a one-off codemod, the rest by hand. No `dark:` variants remain in `App.tsx` or `components/`.
- Layout: docked chat rail at ≥ 761 px (`hooks/useMediaQuery.ts`, `HistoryPanel docked`: no focus trap, no scrim, Esc only closes an open row action), slide-over below; centred 720 px column; composer card; Settings as a modal overlay (chat and title bar inert behind it, focus returns to the composer).
- Deviations from the reference: title bar 56 px instead of 66 px (the default window is 560 px high); settings sections stay horizontal tabs; the blue Dot is not in the main window (V6-3 puts it in its own window).

| Check | Result |
|---|---|
| `tsc --noEmit`, ESLint (`src`, `e2e`) | clean |
| Vitest | 772 passed |
| Playwright (app + lab + smoke, Chromium) | 243 passed, 6 skipped (opt-in screenshot and live suites) |
| Screenshots (light/dark, 420×560 and 1280×800) | refreshed in `docs/assets/qa/` (`app-wide-*` new) |
| Frontend build (`vite build`) | OK |
| Release build `sky-desktop` (`cargo build --release`) | OK (3 min 26 s) |
| Rust tests, clippy, audit | not re-run: no Rust file changed since the PR #10 merge run (1038 passed) |
| WebKitGTK practical test | not run for this step (Chromium only); planned with V6-3 |

### PR #18 merge (2026-12-21)

PR #18 (public export flow, split secret fixtures, per-thread task pool, `sky-bench latency`) merged into `integration/v1` on top of V6-1 without conflicts. Checks: `cargo fmt --check` clean; `cargo +1.100 clippy -p sky-desktop -p sky-providers -p sky-bench --all-targets -D warnings` clean; `cargo test` for those crates all passed (sky-desktop 202 passed, 1 ignored); `split_secrets.py --check` over all tracked `.rs` files lists nothing; `cargo audit`: 0 vulnerabilities, 7 allowed warnings. CI: not run (Actions billing block).

### V6-2: German and English (2026-12-21)

- Setting `language` (`system` | `en` | `de`) in `sky-store` and the TypeScript types; mirrored to `localStorage` so the first paint is in the chosen language. `system` takes the first supported language of the WebView's preferred languages, else English.
- `src/i18n/`: catalogue per area (chat, history, title bar, permission prompt, settings, providers, models, resources, permissions, updates), about 1,700 lines of strings; German is typed against English, so a missing key does not compile. Library helpers that build UI text take the catalogue as a parameter.
- `src/i18n/literals.test.ts`: no hard-coded UI text in `App.tsx` and `components/*.tsx`; German and English have the same keys and no empty strings.
- English wording is unchanged (every existing Vitest and Playwright test passes without edits to their expected text).

| Check | Result |
|---|---|
| `tsc --noEmit`, ESLint | clean |
| Vitest | 821 passed |
| Playwright (Chromium) | full run 243 passed, 6 skipped; then the new `e2e/app/i18n.spec.ts` 4 passed: German at 320×400, 420×560 and 1100×720 without sideways overflow, every Settings tab in German, switching in Settings applies at once and is mirrored |
| `cargo test -p sky-store -p sky-desktop` | 90 + 202 passed (1 ignored) |
| clippy (Rust 1.100), fmt, `cargo audit` | clean; 0 vulnerabilities, 7 allowed warnings |
| `tauri build --no-bundle` | OK |
| Practical test, real WebKitGTK window under Xvfb with Ollama (`sky-ci` model) | Passed: V6 layout at 420×560 and 1100×720 (docked rail), switch to Deutsch in Settings, German welcome, chat send and reply, saved chat appears in the rail, German kept after restart. Screenshots `docs/assets/qa/app-webkit-de-*.png`. Not verified: automatic German from the OS locale, because this container has no German C locale (WebKitGTK fell back to English). |

### V6-3: Sky Dot window (2026-12-21)

- Feature module `dot` (`src-tauri/src/features/dot/`): a second window `dot` (56×56 logical px, the 40 px Dot plus ring room) created at startup from `dot.html`: transparent, undecorated, always on top, out of taskbar and pager, `focusable(false)`, visible on all workspaces. Placed top-centre of the work area of the monitor under the pointer (primary monitor as fallback), 13 px below its top; placed again whenever the chat window is shown. Fixed size through equal min/max size: with `resizable(false)` GTK sized it by the web view's natural size (200×200), found in the practical test.
- Typed state machine: `DotState` in Rust and `DOT_STATES`/`dotState()` in `src/lib/dot.ts` (idle, armed, listening, typing, thinking, working, writing, speaking, paused, error). The chat window derives the state from the shown chat (summarising = working; streaming without text = thinking, with text = writing; paused; a new failure shows `error` for 4 s; a draft counts as typing only while the chat window has the focus) and sends it with `dot_set_state`; Rust stores it and emits `sky://dot` to the Dot window only. `armed`, `listening` and `speaking` are wired but unused until voice input (V6-4) and speech output exist.
- Dot frontend: `src/dot/` (own small bundle, Vite multi-page input). Still states (idle, armed, typing, paused, error) have no animation; all motion sits inside `prefers-reduced-motion: no-preference`. The speaking wave is a CSS loop for now; binding it to the audio level needs the speech output (Engines).
- Accessibility: the Dot is a button named "Sky: <state>. Click to open the chat." (German too); the chat window mirrors the state in a `role="status"` line (typing left out so drafts are not echoed).
- Security: `capabilities/dot.json` grants the `dot` window only `dot_state`, `dot_activate` and event listen/unlisten; not `dot_set_state` (only the chat window decides the state). The event listen permission is global in Tauri 2, so the Dot could also listen to `sky://event` (which carries no chat content); accepted and documented. Same CSP and navigation guard as the chat window. When the chat window closes for good (no tray), the Dot is closed too so Sky can exit.

| Check | Result |
|---|---|
| `tsc --noEmit`, ESLint | clean |
| Vitest | 837 passed (new: `lib/dot.test.ts`, `dot/Dot.test.ts` render and CSS checks, Dot capability test in `security.test.ts`, Dot component in the literals lint) |
| Playwright (Chromium) | full run 250 passed, 6 skipped (new `e2e/app/dot.spec.ts`: state sequence idle → typing → thinking → writing → idle, status line incl. paused, error for a few seconds then idle; repeated 3× stable). The first run caught a writing → thinking flicker at the end of a reply, fixed |
| `cargo test -p sky-desktop` | 206 passed, 1 ignored (state names, store, placement incl. two monitors, negative origins, HiDPI; Dot capability content) |
| clippy (Rust 1.100) `-D warnings`, `cargo fmt --check` | clean |
| `tauri build --no-bundle` | OK |
| Practical test, WebKitGTK under Xvfb with Openbox and two RandR monitors (800 px each), Ollama | Passed: Dot at 372,5 on the left and 1172,5 on the right monitor (expected values), follows the pointer's monitor when the chat is shown, 56×56, `WM_HINTS` input = False; a focused xterm stayed the active window while the Dot changed state, was hovered and while a reply streamed; a click on the Dot showed and activated the chat; Dot state followed the chat (reading along / thinking / ready, seen in its tooltip); draft + editor focus → ready. Idle CPU over 20 s: both WebKit processes 0.0 % and 0.1 %, main process 0.3 %. Screenshot `docs/assets/qa/dot-webkit-reading-along-vs-editor-focus.png` |
| Not verified | Transparency on a compositing desktop (Xvfb has no compositor: corners look black on the black root window); GNOME/KDE focus rules; Wayland (no global positioning there); Windows and macOS; the no-tray exit path (on Xvfb the tray icon is created even without a tray host, so closing hides). Observed, cause not confirmed: under Openbox the global shortcut once needed a second press to hide the chat right after showing it (1 of 8 presses); not checked whether this predates V6-3 |

### Core list item 5: lazy images and delete all (2026-12-21)

- `get_conversation` returns images without their bytes when a thumbnail stands in for them; `get_message_images` loads one message's images (ADR 0013). The chat window loads the shown branch's image bytes right after opening; send, regenerate and edit wait for them with a notice, and load errors are shown and retried.
- "Delete all chats" already existed in the chat list (two-step confirmation); it now has an end-to-end test.
- Harness: an in-memory conversation store for the fake backend (`src/lab/harness/store.ts`, opt-in per scenario), mirroring the outline/image split.

| Check | Result |
|---|---|
| `cargo test -p sky-store -p sky-desktop` | 92 + 206 passed (1 ignored); new store tests for the outline and `message_images` |
| clippy (Rust 1.100), fmt | clean; no dependency change (last `cargo audit`: 0 vulnerabilities) |
| tsc, ESLint, Vitest | clean; 841 passed (new `lib/lazyImages.test.ts`) |
| Playwright | full run 253 passed, 6 skipped; new `e2e/app/stored.spec.ts` (reopened image chat resends the image bytes; load error then retry; delete all with cancel and confirm), 3× repeated stable |
| Measurement (release, 10 user messages × 4 images × 4.2 MB) | open: full read 869 ms / 225 MB JSON → outline 38 ms / 0.9 MB; one message's images 47 ms / 22.5 MB |
| Practical test, WebKitGTK under Xvfb with Ollama | Passed: the seeded image chat opened from the chat list with thumbnails in under a second; sending a new message passed the image check and got a reply (older turns were trimmed by the context plan as expected for the 512-token test model). WebView RSS after the bytes were fetched: about 400 MB (the shown branch's images stay in memory, see ADR 0013) |

### Evening merges and ui-qa leftovers (2026-12-21)

- Merged into integration/v1: PR 25 (V6-4 push-to-talk, engines) with a fix for the settings tabs (seven tabs no longer scroll out of reach; e2e test at 420×560), PRs 26, 32 and 36 (unsigned bundles, packaging scripts, SBOM, install lifecycle in the public CI), PR 38 (package-manager file validation), PR 40 (Windows signature fixtures byte-exact), PR 33 (V6-9 launch to visible Dot), PR 31, PR 39 (export scrub of branch names) and PR 16. The workspace test step in `ci.yml` now runs with `--no-fail-fast`. Every job in the new workflows has the public-repository guard (AGENTS.md rule 13).
- ui-qa leftovers: the APP-001…005 notes in ACCESSIBILITY.md and TEST_MATRIX.md were stale (fixed in a39b6a2) and are corrected. The indeterminate model-download bar kept pulsing under reduced motion; it now uses `motion-safe:`, and `src/motion.test.ts` fails on any ungated looping animation in the app (checked: it fails without the fix). tsc and ESLint clean, Vitest 902 passed, Playwright states + layout specs 26 passed. `ModelSelector` and `Modal` are not adopted before the RC; reasons in docs/qa/UX_IMPROVEMENTS.md.
- Checks: fmt clean; clippy 1.100 workspace `-D warnings` clean (two cargo manifest warnings about unused workspace dependencies `sky-agent` and `sky-memory`, not errors); `cargo test -p sky-update -p sky-desktop` 275 passed; release script tests 68 OK (7 skipped: tools missing here); `bash -n` on the new shell scripts OK. Not runnable here: the Windows and macOS lifecycle scripts and the bundle jobs (public CI only); `lifecycle-windows.ps1` was not syntax-checked (no PowerShell).

### PR 19 and PR 20 merge (2026-12-21)

- Merged into integration/v1 after the security review: PR 19 (integration host, SDK, reference integrations) and PR 20 (desktop automation engine and testbed). Both are libraries: no Tauri commands and no UI yet, so the app does not expose them. R-16, R-17 (X11), R-19 to R-23 are marked fixed in SECURITY_REVIEW.md; R-18 was closed on 2026-12-22.
- Checks on the merged state: fmt clean; clippy 1.100 workspace `-D warnings` clean (cargo manifest warnings about unused dependencies, not errors); `cargo test --workspace` 1256 passed, 0 failed, 2 ignored; `cargo audit` no vulnerabilities, 7 "unmaintained" warnings (`ttf-parser`, `zbus_names`, `zvariant`, `zvariant_derive`); tsc and ESLint clean; Vitest 902 passed; Playwright 271 passed, 6 skipped. Not run on the merged state: the automation E2E on X11 (`SKY_AUTOMATION_E2E=1`; engines reported 13/13 on the branch), `cargo deny`, a release build and a practical test.

### Tools in the chat (2026-12-22)


Run of the built app (Linux x64, Xvfb, openbox, `tauri build --no-bundle`) against a scripted stand-in for Ollama that answers with tool calls:

| Step | Result |
|---|---|
| Time | answered without a question |
| `~/.ssh/id_ed25519` | refused before any question; the model learns only that nothing can be read there |
| List a folder, *Allow once* | names reach the model inside the untrusted frame; the Dot shows the paused ring during the question |
| Read a file afterwards | the question warns about outside content and offers no remembering |
| Escape in the question | step "Not allowed", nothing read, focus back in the composer |
| *Allow once* | file text reaches the model inside the frame |

Found and fixed on the way: for hosted providers the secret redaction replaced the random mark of the untrusted frame with a fixed text, so content could have closed the frame. The mark is now made of letters only and called `boundary`; a test sends a framed text through the redaction.

Not run: a real model that calls tools, Windows, macOS, Wayland.

## Untested platforms and features

Windows runtime, macOS runtime, Linux Wayland, tray menu interaction, ARM64 runtime, keyring and autostart on Windows/macOS, autostart at a real login, real model downloads, real hosted APIs, LM Studio, installers (unsigned bundles are built only by the public CI; not installed or run here).

## Next steps

Core task pool (MASTER_PLAN §0), in order:

1. App wiring for integrations and automation (libraries only so far). The kill switch is already in the app (`AppState::stop`, R-18): give it to the engine.
2. After the RC: type-to-filter in `ModelPicker`; re-evaluate `Modal` once it uses the i18n catalogue.
3. RC freeze on 24 Dec, 12:00 UTC (`integration/v1`, Linux X11).
4. Follow-ups from V6-3: speaking wave bound to the audio level (with speech output), voice states from V6-4 (security R-28: while capture runs, `listening`/`armed` come from the Rust capture pipeline and the chat window cannot override them), optional setting to hide the Dot, practical test on a compositing desktop.
