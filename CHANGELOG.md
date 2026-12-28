# Changelog

All notable changes to Sky are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Sky has not published a release yet; version numbers will follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html) once releases begin.

## [Unreleased]

### Added

- Settings › Resources shows the memory of speech recognition on a line of its own, and the resource profile decides when it is released: after two minutes in Eco, at the latest after five.
- The Linux packages can record: dictation with push to talk, recognised on your computer after you downloaded the speech model (Settings › Voice). Not yet on Windows and macOS.
- [User guide](docs/USER_GUIDE.md) for projects, the message queue, tools, tool servers and usage limits.
- Files in a task folder ([ADR 0023](docs/adr/0023-folder-tasks-and-commands.md)): after you pick a folder, the model can create and change text files there. You choose what it may do: **Plan** (only read), **Ask** (every change is shown first) or **Accept edits** (changes without a question, with undo). Changes can be undone per file or for the whole task, also after a restart. The old content is kept in Sky's data folder for 30 days. Files that can start programs always ask.
- While the model works with tools, a waiting message can be added to the running reply. The model reads it after the current step.
- Permission questions can show what a write would change in a file, line by line, with characters that hide or reorder text spelled out. Each file is accepted or rejected on its own and never remembered as allowed; there are ten minutes to read. Tab stays inside a permission question.
- Tool servers ([ADR 0014](docs/adr/0014-tools-in-the-chat.md)): Sky can start local servers that speak the Model Context Protocol and offer their tools to the model. Every start asks in a system dialog that shows the exact command, a call asks before it runs unless you allowed that tool for good, and secrets for a server go to the system's credential store. Settings › Tools adds, starts, stops and removes servers, and can fill the form from the JSON that server projects print in their instructions.
- Messages can be queued while a reply runs: they wait above the composer and are sent in order when the reply is complete. After a stop, an error or a change of provider or model they wait for a click. They can be edited or removed, and are kept in memory only.
- Projects: chats can be grouped in the chat list, with instructions that are sent with every message of the group and an optional folder. Chats can be started in a project, moved in and out, and found by the project's name. The folder grants no access: while tools are on, the model is told its path, and Sky still asks before it reads there. Deleting a project keeps its chats. See ADR 0013.
- Sky counts requests and tokens per provider and model (today, week, month) and can stop at a monthly token limit you set per provider. A ring next to the model picker shows how much of the limit is used; its panel and Settings › Usage list the tokens per model, the limits, the rate limits a service named and, on click, the credit of a key. No text is stored with the counts. See `docs/ARCHITECTURE.md`.
- Providers report more of what the services tell them: cached and reasoning tokens, cost (OpenRouter), rate limits from response headers, and credit or balance (OpenRouter, DeepSeek). Model details now also come from LM Studio, llama.cpp and Mistral. Not shown in the app yet. See `docs/PROVIDERS.md`.
- Tools in the chat ([ADR 0014](docs/adr/0014-tools-in-the-chat.md)): a model that supports it can check the time, list folders and read text files in the home folder. Off by default (Settings › Tools), with a switch per chat. Sky asks before it opens a folder or a file, names the provider when the content leaves the computer, and shows every step in the reply.
- Speech model download (Settings › Voice): shows size, sources and licences first, starts only on a click, checks every file against a built-in SHA-256, continues after an interruption, and can check, repair and delete the model. New crate `sky-assets`.
- Every installer and the portable archive contain `THIRD_PARTY_NOTICES.txt` with the licence texts of the packages Sky is built from.
- Memory (chapter 08): Settings → Memory keeps what you ask Sky to remember, in German and English. Off by default. View, search, edit, always include, forget, settle contradictions, export and delete everything including backups. Matching memories are added to chats as untrusted data, and the reply says how many were used. They are sent to cloud providers, including cloud models of a local Ollama, only after a second consent. Temporary chats never use memory. See `docs/MEMORY.md`.
- Sky Dot (V6-3): a small blue glass Dot at the top centre of the active monitor shows what Sky is doing (ready, reading along, thinking, working, writing, paused, error; voice states follow with voice input). It never takes the keyboard focus, stays on top, follows the monitor you work on and opens the chat when clicked. Animations only for active states and never with reduced motion; the chat mirrors the state for screen readers. Own window with a minimal capability (`capabilities/dot.json`).
- German user interface (V6-2): every UI string comes from a typed English/German catalogue; Settings › General › Language offers System (default), English and Deutsch, applied at once and kept across restarts. A unit test fails on hard-coded UI text in the app's components. Messages that come from the Rust side or from providers stay English. Conventions and glossary: `docs/design/I18N.md`.

### Fixed

- Tool servers: a double press of Enter on Start no longer confirms the system's question unread. When a server fails, the reason is shown instead of the last line of its output. Package runners such as `npx` now get the proxy and certificate settings of the system.
- OpenAI: chats use the Responses API with storage at the service turned off; the newest models refuse tools on the old one. DeepSeek: a chat with tools no longer fails when the model reasoned before. Rate-limit and key errors inside a running reply are named as such.
- Automatic titles and summaries no longer come back empty from hosted models that reason unasked (OpenAI, Gemini, DeepSeek, OpenRouter, Mistral): they get room for that reasoning.
- Titles and summaries work with thinking models on Ollama: Sky now really turns thinking off for them. Before, the model used up the short limit with its reasoning and returned no text.
- Settings › Resources no longer shows GPU memory for models on Linux computers without a GPU. Ollama reports some even then; it now counts as RAM.
- Anthropic: token counts now include cached input.
- Speech model download on Windows: it failed with "Access is denied" before the first byte was saved, because the unfinished file was opened in a mode in which Windows does not allow it to be emptied.
- Dictation lost the beginning of recordings longer than 60 seconds. Long recordings are now worked out in segments, so everything is kept. The wait for the final text is 30 instead of 8 seconds before Sky gives up.
- Dictation lost what was said while the speech model was still loading. The microphone now opens at once and the model loads in the background.

### Documentation

- `docs/SETUP.md`: test builds, building, first start, updates, removal and troubleshooting. The README's outdated answers on history, downloads and platforms are corrected.

### Security

- A stop pressed right after sending, while Sky still looked up memories or model details, was lost and the request went out. It now takes effect from the first moment (R-56).
- The random mark around untrusted content in a prompt survived the secret redaction for hosted providers only as a fixed text and could be guessed. It is now made of letters the redaction does not touch.
- Models that a local Ollama runs in its own cloud (`:cloud`, `-cloud`, and local names that point to one) are no longer listed or used. Sky treated them as local, so chats left the computer without redaction, without the cloud label and without consent (R-39).
- Integrations (not in the app yet): a file permission can no longer be used to write files that start programs; questions show what a tool will touch and an extension's full command line; approvals do not outlive an extension (R-40 to R-45).

### Changed

- Updates: a download that gets no data for a minute, or that is larger than any installer, is given up with a message. Before, a stuck server blocked updates until Sky was restarted.
- Desktop automation (library only, not yet in the app): the target is looked up again after a permission question and right before a click, and typing into a terminal or a program launcher asks for "run commands" instead of "type".
- Windows: integrations could not read files in shared folders, and sharing Sky's own data folder or a credential folder was not refused. Shared folders are now resolved the same way as the protected ones.
- Linux without a GPU (virtual machines, remote desktops): about half the idle memory, 219 MB instead of 455 MB in the test environment, and less CPU at start. Sky turns WebKitGTK's DMA-BUF renderer off there; `WEBKIT_DISABLE_DMABUF_RENDERER=0` turns it back on.
- Windows: installed RAM, available RAM and the CPU name are detected. Before, every Windows machine was planned as if it had 8 GiB, and low-memory warnings never appeared.
- Saved chats with images open fast: the chat list's `get_conversation` sends thumbnails only and the full images follow per message (`get_message_images`); sending again, regenerating or editing waits for them with a short notice. See ADR 0013.
- Sky v6 look (V6-1): black, white and grey with one blue accent (`#136cda` light, `#75bbff` dark); the app now uses the design tokens in `src/ui/tokens.css` everywhere (no per-component `dark:` colours). In windows at least 761 px wide the chat list is docked as a collapsible side rail; narrower windows keep the slide-over. Messages and the composer share a centred 720 px reading column; the composer is a rounded card with the message on top and its actions below (Tab order: message, Attach, Pause/Stop or Send). Settings open as a centred modal overlay over the chat instead of replacing it. Title bar 56 px with the model as its main label.

### Added

- Phase 0 (interface sprint): feature modules (`src-tauri/src/features/<x>/`) with generated per-feature permission sets ([ADR 0011](docs/adr/0011-feature-modules-and-event-bus.md)); app event bus `sky://event` (`{ topic, payload, ts }`, `onSkyEvent`, listen-only for the WebView) with `pull.started` and `pull.finished`; `AppError` for non-provider commands.
- Structured logging with `tracing`: redacted `sky.log` in the platform log directory (5 MiB, one backup), `SKY_LOG` filter, panic hook with a stop-hook seam ([ADR 0012](docs/adr/0012-logging-and-panic-handling.md)).
- Chat content parts: audio, tool calls, `tool` role, `tools` and `responseFormat` in requests, `toolCall` stream event, mapped for Ollama, OpenAI-compatible, Anthropic and Gemini ([ADR 0010](docs/adr/0010-chat-content-parts-tools-structured-output.md)). The chat window still refuses them; `wiremock` tests only.
- `sky-agent` crate with the tool interface (`ToolSpec`, `ToolRegistry`, JSON-schema subset, validated `Action`s); it never executes tools.
- Dependencies for logging: `tracing`, `tracing-subscriber`.
- Documentation: ADRs 0010–0012; planned crate list with owning chapters (AGENTS, ARCHITECTURE); ROADMAP updated for the V2 chapter 07 scope, deviations A2 (conversations in `sky-store`) and A3 (`sky-permissions`), MCP in chapter 13 and dynamic resource management (profiles Eco, Balanced, Performance, Custom; the 150 MB idle figure is an optimisation goal, not a hard cap).
- Chapter 07 part 2: syntax highlighting, KaTeX formulas (`$$…$$`, `\(…\)`, `\[…\]`), save code as file, context usage meter, automatic context compression (`autoCompress`), pause/resume of the display, image and text-file attachments (picker, paste, drag and drop) with vision input for Ollama, OpenAI-compatible, Anthropic and Gemini. Images are not redacted; a warning is shown for non-local providers. See ADR 0007. Dependencies: highlight.js (BSD-3-Clause), KaTeX (MIT; fonts SIL OFL 1.1), `tauri-plugin-dialog`.
- Navigation allow-list and drag-and-drop guard in the shell; error code `ioError`.
- Cargo workspace with the `sky-providers` crate and the `sky-desktop` Tauri 2 shell.
- `Provider` trait, `ProviderRegistry` and an Ollama provider (status, model list, streaming chat, cancellation) with HTTP mock tests and an opt-in live test.
- Compact frameless, always-on-top chat window (420×560); hidden from the taskbar on Windows only.
- Global hotkey `Ctrl+Shift+Space` (`Cmd+Shift+Space` on macOS) to show/hide; `Esc` hides the window; closing the window hides it to the tray.
- Tray / menu bar icon with **Show / Hide Sky**, **Stop all generation** and **Quit Sky**.
- React 19 + TypeScript + Tailwind 4 UI: title bar with model picker, streaming message list with tokens-per-second display, composer with stop button, empty and error states, light and dark appearance following the system.
- `SKY_OLLAMA_URL` environment variable to select the Ollama endpoint.
- Content Security Policy that blocks network access from the WebView; minimal Tauri capabilities.
- Vitest tests for the conversation reducer, shortcut formatting, cancel retry, scroll and reload guards.
- CI workflow: lint (fmt, clippy, typecheck, ESLint), unit tests, dependency audit, integration tests against a real Ollama with a generated test model, and builds for Linux, Windows and macOS (arm64 + x64).
- Single-instance handling: a second launch focuses the running window.
- Stream timeouts (first chunk, idle), bounded response reads, redirect refusal, loopback proxy bypass, credential-free endpoint URLs.
- IPC input validation (request id, message count and size, temperature) and a cap on concurrent chats.
- Command allow-list (app manifest) and a minimal capability file; stricter CSP.
- UI: unavailable banner with retry, accurate tokens/s from eval duration, scroll that does not fight the reader, screen-reader status announcements, readable dark-mode selects, reload and context-menu guards in production builds.
- Providers: LM Studio, llama.cpp server, OpenAI, OpenRouter, DeepSeek, Mistral and custom endpoints (shared OpenAI-compatible module), Anthropic Messages API and Google Gemini, all with streaming, usage reporting and `wiremock` tests.
- Per-model capability model (vision, audio, tool calling, structured output, reasoning, context window, output limit) from server metadata only; unknown values stay unknown.
- Error codes `auth`, `rateLimited` (with retry-after), `contextLength`, `timeout`, `interrupted`, `invalidRequest`; limited retries before the first stream event only.
- Settings panel: add, detect (local loopback only) and remove providers; explicit consent for non-local hosts; API keys in the OS credential store; `providers.json` with versioning, atomic writes and corrupt-file quarantine.
- Model picker grouped into local and cloud providers, with Cloud/Network and capability badges; startup selection is local-only, and switching a conversation to a non-local provider asks first.
- Settings stored in SQLite (`sky-store` crate, versioned migrations, corrupt-file recovery, read-only handling of newer databases): theme (system/light/dark), configurable global shortcut with rollback, autostart, always-on-top, default chat model, reset to defaults.
- Settings panel with General, Providers and Models tabs; editing of provider name and URL, including the built-in Ollama address (`SKY_OLLAMA_URL` still overrides).
- Ollama model manager: details, download with progress and cancel, delete with confirmation.
- First-run welcome card.
- Chat: Markdown rendering (GFM tables, lists, code blocks with Copy) without raw HTML, clickable links or remote images; copy reply; regenerate; edit last message; custom system prompt; context-window estimate that drops the oldest turns with a notice; reasoning shown in a collapsible section.
- Secret redaction before requests to non-local providers, with a notice of what was removed; warning for unencrypted `http://` connections to other machines.
- Documentation: ADR 0006 (chat rendering, context, reasoning, redaction), ADR 0005 (settings store and model management), ADR 0004 (capabilities and provider configuration), README, ARCHITECTURE, ROADMAP (20 chapters), PROVIDERS, PRIVACY, TESTING, PERFORMANCE, DEVELOPMENT_STATUS, three ADRs, CONTRIBUTING, SECURITY, CODE_OF_CONDUCT, AGENTS guide.
- Chapter 07 part 3 ([ADR 0013](docs/adr/0013-conversation-persistence.md)): persistent conversations in `sky.db` (migration 3); history panel with full-text search; pin, rename, delete; export as Markdown and JSON; branching through edit and regenerate with a version switcher; temporary chats that are never written; automatic titles; crash recovery that marks interrupted replies; a message is held instead of being sent when the chat's provider differs from the selected one.

### Fixed

- The emergency stop, quitting, an update restart and a crash now let go of keys and mouse buttons that desktop automation holds; before, the system kept them pressed (seen on Linux/X11). The stop also ends a voice recording.
- Voice input obeys *Always deny* for the microphone, a cancel or switching it off while the models load prevents the recording, a recording by key also ends after two minutes, and an error no longer hides an open microphone from the Dot.
- Deleting all chats now also removes Sky's own database copies (pre-migration backups, databases moved aside, chats inside update snapshots), so a rollback does not bring them back (R-15). The history panel has a **Delete all chats** control.

- Duplicate React keys of the message list and the composer left stale message lists in the DOM (found in the chapter 07 part 3 practical test).

### Known limitations

- Chat only; no memory, voice, screen understanding or computer control.
- Hosted providers are tested against mocks only, not the real services.
- GitHub Actions has not run since 2026-12-19 (account billing block); phase 0 was verified locally only.
- Verified on Linux/X11 (Xvfb) only. Tray menu interaction, Wayland, Windows and macOS runtime are not verified.
- No installers or updates.
