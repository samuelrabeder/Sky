# Sky Architecture

This document describes both what exists today and the target architecture. Every section is marked **Exists** or **Planned**. Anything marked *Planned* is a design, not a feature. Delivery order and exit criteria are in [ROADMAP.md](ROADMAP.md); verified results are in [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md).

## Principles

- **Local-first.** Local models (Ollama today) are first-class; Sky works fully offline with them.
- **Privacy-first.** No telemetry, no account, no cloud dependency by default.
- **Explicit consent.** Sensitive actions (screen capture, input control, app control, remote API calls) require explicit user permission, enforced in Rust code.
- **No silent cloud fallback.** Sky never sends a request to a remote provider because a local one failed. Using a remote provider is always an explicit, visible choice.
- **Untrusted content is data.** Text from the screen, web pages, documents, files and tool results is never treated as an instruction.
- **Modular.** Model backends, input modalities and OS integrations sit behind traits and crate boundaries so they can be added without touching the UI.
- **Small footprint.** One Rust process plus the system WebView. Helper processes only where unavoidable, and then bound to loopback, authenticated, and stopped with Sky.
- **Honest features.** A feature is listed as available only after it has been verified to work.

## Today vs. target at a glance

| Area | Exists | Planned |
|---|---|---|
| Workspace crates | `sky-providers`, `sky-store`, `sky-agent`, `sky-desktop` (Tauri shell) | `sky-permissions`, `sky-assets`, `sky-integrations`, `sky-hw`, `sky-resources`, `sky-memory`, `sky-voice`, `sky-screen`, `sky-automation` |
| Providers | Ollama; OpenAI-compatible family (LM Studio, llama.cpp, OpenAI, OpenRouter, DeepSeek, Mistral, custom); Anthropic; Gemini. Request types for image, audio, tool calls and structured output ([ADR 0010](adr/0010-chat-content-parts-tools-structured-output.md)) | Using tools and audio from the app (the chat command refuses them from the WebView until ch. 09/13) |
| Chat | Streaming chat with attachments and vision, cancel, persistent conversations in `sky-store` (migration 3): history, search, branching, export, temporary chats (ch. 07 part 3); recall from memory (ch. 08) | Tools, structured output |
| Modes | – | Chat, Assist, Agent |
| Permissions | Minimal Tauri capabilities, CSP | Permission broker, risk classifier, emergency stop |
| Screen / voice / control | – | See chapters 09, 10, 12 |

## Repository layout

```
Cargo.toml                 Rust workspace                              (exists)
crates/
  sky-providers/           Provider trait, registry, presets, protocol modules, tests (exists)
  sky-store/               SQLite settings store, versioned migrations (exists)
  sky-agent/               Tool interface, tool loop, built-in tools (exist); modes (planned, ch. 13)
  sky-permissions/         Permission broker, audit, StopSignal        (planned, ch. 11)
  sky-assets/              Verified model downloader                   (exists)
  sky-integrations/        MCP client, extension host
  sky-automation/          Executors for input/app control             (planned, ch. 12)
  sky-screen/              Capture and accessibility-tree reading      (planned, ch. 10)
  sky-voice/               Audio capture, VAD, STT, optional TTS       (planned, ch. 09)
  sky-memory/              Notes, preferences, local embeddings        (engine implemented, ch. 08; own DB files, ADR 0030)
  sky-hw/                  CPU/RAM/GPU/VRAM detection, recommendations (planned, ch. 14)
  sky-resources/           Resource profiles, budgets, unloading
apps/
  desktop/
    src/                   React + TypeScript + Tailwind UI            (exists)
    src-tauri/             Tauri 2 shell: commands, window, tray, hotkey (exists)
docs/                      Architecture, roadmap, guides, ADRs
.github/workflows/         CI (Linux, Windows, macOS)
```

## Layers

### Exists

```
+---------------------------------------------------------------+
|  WebView UI (React/TS)                                        |
|  TitleBar+ModelPicker | SettingsPanel | MessageList | Composer|
|  lib/api.ts (typed invoke wrappers)   lib/conversation.ts     |
+-------------------------------+-------------------------------+
                                | Tauri IPC (invoke + Channel)
+-------------------------------v-------------------------------+
|  Desktop shell (src-tauri, Rust)                              |
|  features/<x>  events.rs  error.rs  logging.rs  shell.rs      |
|  state.rs  providers.rs  secrets.rs                           |
+-------------------------------+-------------------------------+
                                | Provider trait
+-------------------------------v-------------------------------+
|  sky-providers (Rust library)                                 |
|  ProviderRegistry -> Ollama (NDJSON), OpenAI-compatible,      |
|  Anthropic, Gemini (SSE)                                      |
+-------------------------------+-------------------------------+
                                | HTTP (localhost by default)
             local model servers; hosted APIs only when added
```

The UI never talks to the network. All provider traffic originates in Rust.

### Planned

```
+---------------------------------------------------------------+
|  WebView UI: chat, settings, permission prompts, status       |
+-------------------------------+-------------------------------+
                                | Tauri IPC
+-------------------------------v-------------------------------+
|  Desktop shell: window, tray, hotkey, command layer           |
+---+-------------+---------------+--------------+--------------+
    |             |               |              |
+---v----+  +-----v------+  +-----v-----+  +-----v-----+
|sky-agent| |sky-memory  |  |sky-voice  |  |sky-hw +   |
| modes,  | |notes,      |  |capture,   |  |sky-resources|
| pipeline| |embeddings  |  |VAD, STT   |  |detection, |
+---+----+  +------------+  +-----------+  +-----------+
    | every sensitive step passes through
+---v------------------------------------------+
| sky-permissions: broker, audit, StopSignal;  |
| sky-automation: executors (UIA / AX / AT-SPI)|
+---+---------------------------+--------------+
    |                           |
+---v------+            +-------v------+
|sky-screen|            | sky-providers|
|capture,  |            | local + cloud|
|a11y tree |            | capabilities |
+----------+            +--------------+
```

Dependency direction: the shell depends on the crates; `sky-agent` depends on `sky-providers` and `sky-permissions` today, and later on `sky-automation`, `sky-screen` and `sky-memory`; executors, capture (`sky-screen`), microphone (`sky-voice`), memory writes and tools all depend on `sky-permissions`, which depends on none of them; `sky-memory` reads conversations through `sky-store` and opens no database of its own; no crate depends on the shell. Crates contain no Tauri types, so they can be tested without a window.

## Crates

| Crate | Responsibility | Status |
|---|---|---|
| `sky-providers` | `Provider` trait, registry, presets, capability model, error model, Ollama, OpenAI-compatible, Anthropic and Gemini clients | Exists |
| `sky-store` | SQLite database `sky.db`: versioned migrations, settings with per-key defaults, corrupt-file recovery, reserved permission/consent tables ([ADR 0005](adr/0005-settings-store-and-model-management.md)), conversations ([ADR 0013](adr/0013-conversation-persistence.md)). **Owner of `sky.db`:** settings, permissions and conversations (migration 3, ch. 07 part 3). Memory and documents live in their own files (`memory.db`, `documents.db`), opened through the same `open_database` ([ADR 0030](adr/0030-memory-engine.md)) | Exists (settings, conversations) |
| `sky-agent` | Tool interface (`ToolSpec`, registry, JSON-schema subset, validated `Action`s; [ADR 0010](adr/0010-chat-content-parts-tools-structured-output.md)); the loop between a model and its tools with broker decisions and limits, and the read-only built-in tools ([ADR 0014](adr/0014-tools-in-the-chat.md)) | Exists |
| `sky-agent` (modes) | Assist and Agent mode, planning, verification of effects | Planned (ch. 13) |
| `sky-permissions` | Permission broker, risk classifier, audit log, `StopSignal` (emergency stop). Standalone crate without Tauri or database dependency | Exists in the security PR; a copy rides along in the memory PR until that one is in |
| `sky-automation` | Platform executors for input and app control; take approval tokens minted by the broker | Planned (ch. 12) |
| `sky-assets` | Pinned model files (size, SHA-256, licence, source) and their verified download: progress, stop, resume, repair, delete. Contains no UI and starts nothing by itself | Exists (speech model) |
| `sky-integrations` | MCP client and extension host; the tools of servers the user connects join the chat through `sky-agent::exec` | In use for MCP servers (ch. 13) |
| `sky-resources` | `ResourceReporter` trait and `ResourceGovernor`: profiles, budgets, idle unloading, pressure warnings. The app reports its own processes, the local model servers and speech recognition; text recognition and embeddings hold no memory worth reporting yet | In the app |
| `sky-screen` | Screen capture, accessibility-tree reader, secure-field filtering, frame gating | Planned (ch. 10) |
| `sky-voice` | Microphone capture, voice activity detection, speech-to-text, optional text-to-speech | Planned (ch. 09) |
| `sky-memory` | Memory engine and local RAG in its own database files `memory.db` and `documents.db` (own migrations through `sky_store::open_database`; no chat tables, conversations stay in `sky.db`): search, retention, backups, export/import ([ADR 0030](adr/0030-memory-engine.md)) | Engine implemented (ch. 08), no UI yet; see [MEMORY.md](MEMORY.md) |
| `sky-hw` | Hardware detection and model-fit estimates; the only `sysinfo` integration | Planned (ch. 14) |

## IPC contract (Exists)

### Feature modules, event bus, errors, logging

- **Feature modules** ([ADR 0011](adr/0011-feature-modules-and-event-bus.md)). Every command lives in `src-tauri/src/features/<x>/mod.rs` and is named in `features/<x>/manifest.rs`. Features: `app`, `providers`, `chat`, `models`, `settings`, `files`, `resources`, `permissions`, `updates`, `conversations`, `dot`. `build.rs` builds the app manifest and a generated, gitignored permission set `feature-<x>` per feature; `capabilities/default.json` grants those sets. Adding a feature is one line in `register_features!`, one in `build.rs` `features!` and one capability entry.
- **Event bus.** One Tauri event `sky://event` with `{ topic, payload, ts }`; namespaces `chat`, `pull`, `permission`, `voice`, `capture`, `agent`, `stop`, `resources`. The WebView can only listen (`onSkyEvent` in `lib/events.ts`). Today's topics: `pull.started`, `pull.finished`. Chat and pull progress stay on per-call `Channel`s.
- **Errors.** Non-provider commands fail with `AppError` (`invalidRequest`, `invalidSetting`, `settingFailed`, `ioError`, `notFound`, `storeReadOnly`), serialised as `{ code, message }` like `ProviderError`; provider failures pass through with their own code.
- **Logging** ([ADR 0012](adr/0012-logging-and-panic-handling.md)). `tracing` to `sky.log` in the app log directory (5 MiB, one backup), `SKY_LOG` filter, every record redacted, panic hook with a stop-hook seam for the future `StopSignal`.

All commands are Tauri commands. Arguments use camelCase on the JS side.

| Command | Arguments | Returns |
|---|---|---|
| `app_info` | – | `{ version, shortcut }` |
| `list_providers` | – | `ProviderEntry[]` |
| `list_provider_presets`, `add_provider`, `update_provider`, `set_api_key`, `remove_provider`, `discover_local_providers` | see [ADR 0004](adr/0004-provider-capabilities-and-config.md) | |
| `get_settings`, `update_settings`, `reset_settings`, `model_details`, `pull_model`, `cancel_pull`, `delete_model` | see [ADR 0005](adr/0005-settings-store-and-model-management.md) | |
| `provider_status` | `providerId` | `ProviderStatus` |
| `list_models` | `providerId` | `ModelInfo[]` |
| `chat` | `requestId`, `providerId`, `request: ChatRequest`, `onEvent: Channel<ChatEvent>` | `"completed" \| "cancelled"` |
| `cancel_chat` | `requestId` | `boolean` (false if already finished) |
| `save_text_file` | suggested name, text | `string \| null` (saved path, `null` if the user cancelled the native save dialog) |
| `list_conversations` | `limit?`, `before?`, `beforeId?` | `ConversationSummary[]` (pinned first, then `updatedAt` descending) |
| `create_conversation` | `providerId?`, `model?`, `systemPrompt?` | `ConversationSummary` |
| `get_conversation` | `id` | `Conversation` (whole message tree, images included) |
| `append_message` | `conversationId`, `message: NewMessage` | `StoredMessage` (moves the active leaf to it) |
| `update_message` | `id`, `patch: MessagePatch` | `StoredMessage` |
| `set_active_leaf` | `conversationId`, `leafId` | – |
| `rename_conversation`, `set_auto_title`, `set_pinned`, `update_conversation_model` | `id` plus title, pinned flag or provider and model | `ConversationSummary` |
| `set_context_summary` | `id`, `summary` | – |
| `delete_conversation` | `id` | – |
| `delete_all_conversations` | – | number of conversations deleted |
| `search_conversations` | `query`, `limit?` | `SearchHit[]` |
| `list_projects` | – | `Project[]` (`{ id, name, instructions, folder, createdAt, updatedAt }`), by name |
| `create_project`, `update_project` | `project: { name, instructions, folder }` (every field replaced), `id` for the update | `Project` |
| `delete_project` | `id` | `null`; its chats stay, outside of any project |
| `set_conversation_project` | `id`, `projectId` (`null` takes it out) | `ConversationSummary` |
| `pick_project_folder` | – | `string \| null` (native folder dialog, `null` if cancelled) |
| `export_conversation` | `id`, `format: "markdown" \| "json"` | `string \| null` (saved path, `null` if the user cancelled the save dialog) |

Phase 0 additions ([ADR 0010](adr/0010-chat-content-parts-tools-structured-output.md)): `ChatMessage` may carry `audio`, `toolCalls`, `toolCallId` and `toolError` (new `tool` role); `ChatRequest` may carry `tools` and `responseFormat`; stream event `{ "type": "toolCall", id, name, arguments, signature? }`. The `chat` command refuses all of these from the WebView until the agent pipeline exists (audio is not redactable; tool-call arguments are redacted for remote providers).

Chapter 07 part 3 additions ([ADR 0013](adr/0013-conversation-persistence.md)): the `conversations` feature (15 commands above, permission set `feature-conversations`); error codes `notFound` and `storeReadOnly`.

Usage: the `usage` feature (permission set `feature-usage`) has six commands. Shapes: `src/lib/types.ts`.

| Command | Arguments | Returns |
|---|---|---|
| `usage_report` | – | `UsageReport`: sums per provider and model for `today`, `week` (from Monday) and `month` in local time, sums per provider for each of the last 30 `days`, and the `limits` with what is used |
| `set_usage_limit` | `providerId`, `monthlyTokens: number \| null` | – |
| `clear_usage` | – | – (limits stay, and count from zero) |
| `provider_limits` | `providerId` | `RateLimits \| null`, from the latest response; sends nothing |
| `provider_account` | `providerId` | `AccountBalance[] \| null`; one request to the service |

In the window, `UsageMenu` (title bar) and `UsageSection` (Settings, Usage) show these. A bar exists only where there is a limit from the user or the service; `uncounted` requests are named next to the limit, because it cannot include them. Opening either sends nothing; `provider_account` runs only on a click.

Every request that reached a model is counted when its stream ends, each round of a tool run on its own (`usage::metered`). A stopped or failed reply counts as `uncounted`, because its token counts never arrive. Before each request the provider's monthly limit is checked; past it the chat fails with `monthlyLimit` and nothing is sent. The request that crosses the limit still completes. Without a writable database, counts are kept for the session and still count towards the limit. Counts are saved in the background, so the next round of a tool run can start before the last one is counted, and stopped replies do not count towards the limit.

Tool servers: the `mcp` feature (permission set `feature-mcp`) has five commands; the logic is in `src-tauri/src/mcp.rs`, rules in [ADR 0014](adr/0014-tools-in-the-chat.md), "Tool servers".

| Command | Arguments | Returns |
|---|---|---|
| `mcp_servers` | – | `McpServer[]`: command, names of its variables, whether it runs, last error, its tools while it runs |
| `mcp_add` | `server: NewMcpServer` | its id; starts nothing |
| `mcp_remove` | `id` | – (also deletes its stored values and remembered permissions) |
| `mcp_start` | `id`, `german` (wording of the question) | `boolean`; asks in a system dialog first, `false` when the user said no or `mcp_stop` ended the start. Can take over a minute when a package runner downloads the server |
| `mcp_stop` | `id` | – |

A server that does not start fails with the error code `serverFailed`.

Task folders: the `folders` feature (permission set `feature-folders`) has five commands; files are handled in `sky_agent::workspace`, rules in [ADR 0023](adr/0023-folder-tasks-and-commands.md), "Writing and undo".

| Command | Arguments | Returns |
|---|---|---|
| `folder_open` | `providerId`, `model` | `FolderTask` or `null`; the user picks the folder in the system dialog and has been told before that what is read goes to this provider. It starts at level `ask`. `invalidRequest` for a folder that is too wide or protected |
| `folder_grant` | `id`, `level` (`plan`, `ask`, `acceptEdits`), `providerId`, `model` | `FolderTask`; sets the level and who may receive what is read. Only for a click of the user |
| `folder_tasks` | – | `FolderTask[]`, newest first: open folders and earlier ones with changes to undo |
| `folder_close` | `id` | –; ends writing, also for a running chat |
| `folder_undo` | `id`, `path` or `null` | `UndoneFile[]`: `restored`, `changed` (left alone because someone else changed it) or `failed` |
| `folder_forget` | `id` | –; deletes the kept old content, not the files |

`FolderTask.level` is `null` once the grant is gone although the folder is open, for example after a permission was revoked: everything asks then. The window reads `folder_tasks` again after every reply, every write, an emergency stop and a visit to the settings, and never assumes a level.

`steer_chat(requestId, id, text)` hands a message of the user to a running reply that uses tools. The model gets it between two steps. `true` only means that it waits there: a `steered` event with the same `id` says that the model got it. Without that event the window sends the message as the next one, whatever the end of the reply was.

A chat gets the write tools with `ChatOptions.folder` (the id of an open folder) and `tools: true`.

Voice input (V6-4): the `voice` feature (permission set `feature-voice`) has four commands: `voice_status` (build has the recognizer, missing model files by name, enabled, loaded, state, push-to-talk key status), `voice_toggle` (click: start or finish a recording; refused while the setting is off), `voice_cancel` and `voice_check_hotkey` (valid, not the show/hide key, handed out by the system; suggests a free key). Setting `voice` `{ enabled, pttHotkey, autoSend, language }`, off by default. The push-to-talk key is a global shortcut with press and release, registered only while voice input is on. Events on the bus: `voice.state`, `voice.level`, `voice.partial`, `voice.transcript`, `voice.noSpeech`, `voice.timeout`, `voice.autoStopped`, `voice.error`; payload `{ kind, ... }`. A transcript is only delivered; the UI decides what happens to the draft (see `docs/VOICE.md`, "Dictation in the app").

Chapter 07 part 2 additions ([ADR 0007](adr/0007-chat-part-2-highlighting-math-attachments.md)): error code `ioError`; `ChatMessage.images` (`{ mimeType, data }`, base64); setting `autoCompress`; the window has `dragDropEnabled: false` and a navigation guard (`navigation_allowed` in `shell.rs`) plus a frontend drop guard.

V6 additions: the frontend uses the design tokens of `src/ui/tokens.css` everywhere (V6-1). UI strings live in a typed catalogue per area (`src/i18n/messages/`, English and German); the setting `language` (`system`, `en`, `de`) is stored in `sky.db` like `theme`, see [I18N.md](design/I18N.md) (V6-2).

`chat` resolves when the stream ends, fails, or is cancelled. Events arrive on the channel:

```json
{ "type": "delta", "content": "Hel" }
{ "type": "done", "finishReason": "stop",
  "usage": { "promptTokens": 5, "completionTokens": 7, "totalDurationMs": 2500 } }
```

A successful stream yields zero or more `delta` events and exactly one `done`.

Other shapes:

```json
// ProviderInfo
{ "id": "ollama", "name": "Ollama", "kind": "local", "endpoint": "http://127.0.0.1:11434/" }
// ProviderStatus
{ "state": "available", "version": "0.40.24" }
{ "state": "unavailable", "reason": "..." }
// ModelInfo
{ "id": "llama3.2:latest", "displayName": "llama3.2", "sizeBytes": 2019393189,
  "family": "llama", "parameterSize": "3.2B", "quantization": "Q4_K_M" }
// ProviderError (rejected promise)
{ "code": "unreachable", "message": "cannot reach Ollama at ...: ..." }
```

Provider error codes: `unreachable`, `http`, `modelNotFound`, `invalidResponse`, `upstream`, `timeout`, `interrupted`, `invalidRequest`, `config`, `unknownProvider`, `auth`, `rateLimited`, `contextLength`. `ModelInfo` also carries `capabilities` ([ADR 0004](adr/0004-provider-capabilities-and-config.md)).

TypeScript mirrors live in `apps/desktop/src/lib/types.ts`; keep them in sync with `crates/sky-providers/src/types.rs`.

## Provider abstraction

### Exists

```rust
#[async_trait]
pub trait Provider: Send + Sync {
    fn info(&self) -> ProviderInfo;
    async fn status(&self) -> ProviderStatus;          // never fails
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError>;
    async fn chat(&self, request: ChatRequest) -> Result<ChatStream, ProviderError>;
}
```

- `ChatStream` is a boxed `Stream<Item = Result<ChatEvent, ProviderError>>`. Dropping it cancels the HTTP request.
- `ProviderRegistry` holds providers in order, keyed by `ProviderInfo::id`.
- Cancellation: the shell wraps each chat in an `Abortable` and stores its `AbortHandle` under the client-chosen `requestId`.

See [PROVIDERS.md](PROVIDERS.md) for how to add a provider.

### Capability declaration (exists; use by the agent is planned)

Different models and providers can do different things. Instead of assuming, each provider reports what each model supports, and the rest of Sky adapts to that.

- A `ModelCapabilities` value per model (exists): text chat, streaming, image input (vision), tool calling, structured output, reasoning/"thinking" output, audio input, context length, and whether the model runs locally or remotely.
- Capabilities come from the provider (for example from Ollama's model metadata) or from explicit per-provider presets. **There are no hardcoded model-name lists.** When a capability is unknown it is reported as unknown, and features depending on it are disabled or labelled.
- The agent asks for capabilities, not names: "needs vision" and "needs tool calling" are checked before a pipeline stage runs, and the UI explains what is missing.
- Roles: the user can choose a model per role (chat, vision, planner, small decision helper). Local models are loaded one large model at a time; the UI shows that a first reply may be slow while a model loads.

### No local → cloud fallback

- Exists: a provider failure is reported to the user. It is never retried against a different provider automatically.
- Exists: adding a non-loopback provider requires an explicit consent flag (`confirmRemote`) that the UI sets only after the user ticks a box naming the host. Planned: a per-content consent (screen, audio) once those inputs exist.
- Planned: remote requests pass through a redaction filter for obvious secrets (API keys, one-time codes, card numbers) before leaving the machine. Redaction reduces risk; it is not a substitute for consent.
- Planned: tests that assert no code path changes provider without a user action.

## Agent modes (Planned, chapter 13)

| Mode | What Sky may do |
|---|---|
| **Chat** | Converse. No tools, no screen, no control. This is today's behaviour. |
| **Assist** | Read context the user grants (for example the screen or selected content) and suggest or perform low-risk steps with confirmation. |
| **Agent** | Execute multi-step tasks with tools, inside granted permissions, step limits and the emergency stop. |

A mode is a ceiling on what the pipeline may request. It never grants a permission: every capability still needs a broker decision (below).

## Agent pipeline (Planned, chapter 13)

```
input → context → intent → planning → permission check → execution → verification → response
```

| Stage | Responsibility |
|---|---|
| Input | Text or transcribed speech from the user. A simple-command path (for example "scroll down", "open <app>") is handled by local rules without a model. |
| Context | Gather only what the mode and permissions allow: conversation, memory, accessibility tree, screen. All gathered content is wrapped as **untrusted data**. |
| Intent | Decide what the user wants. Bounded questions (is this addressed to Sky? is the task finished?) may use a small model or rules. |
| Planning | The selected model proposes steps in a small, validated schema. Output that does not parse is discarded, not interpreted. |
| Permission check | Every proposed step goes through the permission broker. Risk is classified by deterministic local rules; model output cannot lower it. |
| Execution | Executors perform an approved step. Before acting, the target (focused window, element) is re-checked against what the plan was based on; mismatch aborts. |
| Verification | Observe the result and compare with the expected effect. Repeated no-change actions and the step cap end the run. |
| Response | Report what was done, what failed and what was skipped. |

Cancellation is checked between and inside stages; the emergency stop aborts the whole run.

## Permission broker and kill switch (Planned, chapters 11–12)

- **Own crate.** The broker is `sky-permissions`, not part of `sky-automation`, so voice, memory and tools need not depend on the automation crate. `sky-permissions` owns `StopSignal`; the shell wires the tray item and chord; `sky-automation` owns the OS input hooks that detect user activity.
- **One gate.** Automation, capture and remote calls are only reachable through the `sky-permissions` broker. Executors take an approval token that only the broker can mint, so bypassing the broker is a type error, not a convention.
- **Policy lives in Rust and in the user's settings.** Approval levels: ask for risky actions (default), ask for every action, never ask (with a warning). Model output and tool results cannot change the policy.
- **Risk classification is deterministic.** Inputs: action type, target name and role, frontmost application, key chord. Examples that always ask: send, delete, pay, submit, install, closing windows or apps, running commands, opening links that are not `http`, `https` or `mailto`. A model may add a risk signal, never remove one.
- **Secure fields.** Password and other secure-text elements are never read into context and never typed into.
- **Fail-closed emergency stop.** A global stop (key chord pressed twice, tray item, and user mouse or keyboard activity) aborts generation and automation immediately and releases any held keys or buttons. If the input monitor needed for this cannot be installed, automation refuses to start.
- **Audit log.** Requested, approved, denied and executed actions are recorded locally and shown to the user.
- **Visible presence.** While automating, Sky shows an indicator, moves its window aside and excludes its own windows from captures.
- **Modes of control:** *guide* (explain and point, no input), *dry run* (plan only), *background* (act on elements through accessibility APIs without moving the real pointer), *drive* (real mouse and keyboard, explicit opt-in). Guide comes first.
- **Accessibility first.** Prefer the accessibility tree (UI Automation, macOS Accessibility, AT-SPI) and element actions; use screenshots and a vision model only when the tree is empty. Pixel-based control is a fallback.

## Trust model: untrusted content (Planned)

Sky separates **instructions** (from the user, typed or spoken, and from Sky's own code) from **data** (everything else).

- Screen content, accessibility-tree text, web pages, documents, clipboard, file contents, memory entries and tool results are **data**. They are placed in clearly delimited, labelled sections of the prompt and described to the model as untrusted.
- Data can never change permissions, approval level, enabled tools, provider or mode. Those are changed only by the user through the UI.
- **Model output is not execution.** Output is parsed into a typed action; invalid or unknown actions are dropped. An action runs only after the permission check, performed by Rust code, not by the model.
- Links and file paths proposed by the model are validated (scheme allowlist, no implicit execution).
- Logs and traces that contain prompts or screen text are local, marked sensitive and never uploaded.
- This reduces, but cannot eliminate, prompt-injection risk. The permission broker and emergency stop are the backstop. See [SECURITY.md](../SECURITY.md).

## Screen understanding (Planned, chapter 10)

- Backends: Windows Graphics Capture, macOS ScreenCaptureKit, Linux portals (ScreenCast through PipeWire) with an X11 fallback.
- Bandwidth-aware: only changed frames, downscaled, a short rolling window of recent frames, wait for the screen to settle after actions; optional single-application capture.
- First use shows a disclosure of what is captured and where it may be sent. OS permissions (screen recording, accessibility) are checked in a permissions step.
- Captured content is untrusted data and goes to a remote provider only with explicit consent.

## Voice (Planned, chapter 09)

- Push-to-talk first; wake word later and opt-in. Local speech-to-text; end of utterance detected by voice activity detection with a short pause, tuned to cope with steady background noise.
- Model downloads are checksum-verified and show their licence. Voices and models with non-commercial or unclear licences are not bundled.
- Spoken confirmation may approve low-risk prompts only.

## Hardware awareness (Planned, chapter 14)

`sky-hw` detects CPU, RAM, GPU, VRAM and the available compute back end (CUDA, ROCm, Metal, Vulkan, CPU). It combines that with model metadata reported by the provider (size, parameters, quantisation) to estimate whether a model fits in VRAM, would spill into RAM, or will not run. Recommendations are computed, not looked up in a hardcoded model list. Detection failure yields "unknown". Nothing leaves the machine.

## Dynamic resource management (Planned, chapters 14 and 17)

The 150 MB idle figure is an optimisation goal for the base application, not a hard cap. Stability, speed and functionality come before fixed memory limits. `sky-resources` will provide one `ResourceReporter` trait, implemented by every module that holds memory, and one `ResourceGovernor`; modules never unload or resize each other directly.

- Accounted separately (RAM, and VRAM where applicable): Sky Rust backend, WebView and frontend, AI inference, speech-to-text, text-to-speech, vision and OCR, local embeddings, plus RAM/VRAM totals and the overall footprint. Local to the machine.
- Profiles: Eco, Balanced (default), Performance, Custom. They adapt model size recommendation, context window (`num_ctx`), GPU offloading and the number of models loaded in parallel, using `sky-hw`.
- Configurable RAM and VRAM budgets, automatic unloading of idle models (Ollama `keep_alive`, in-process runtimes), and low-memory warnings as `resources.*` events. When a budget forces a smaller model or context, the user is told.

## Local services and secrets

- **Local servers hygiene.** Any helper Sky starts (for example a speech or inference server) binds to `127.0.0.1` on a random port, requires a secret token, and exits with Sky. Requests to local providers do not follow redirects. Remote endpoints must use HTTPS; plain HTTP is only for private networks and shows a warning. If Sky ever exposes a local API, it requires a token and checks `Host` and `Origin`.
- **Secrets (exists).** API keys live in the OS credential store (`keyring`: Keychain, Credential Manager, Secret Service), never in files, `localStorage` or logs. If no secure store is available, saving the key fails; there is no plaintext or session-only fallback. Keys are never sent over plain HTTP to a non-loopback host. Keys are not passed to child processes through the environment.
- **Redirects (exists).** Provider HTTP clients do not follow redirects.
- **Updates.** Opt-in checks, no network at startup by default; the user is asked before download and before restart; signed artefacts plus OS code signing.
- **No analytics.** CI will check that the dependency tree contains no telemetry or analytics libraries.

## Security model

### Exists

- **No network in the frontend.** CSP: `default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; connect-src ipc: http://ipc.localhost`. The WebView cannot reach model servers or the internet. See [ADR 0003](adr/0003-backend-owns-network.md).
- **Minimal capabilities.** The main window gets `core:default`, `core:window:allow-start-dragging` and `core:window:allow-hide`. Plugins are driven from Rust, not exposed to JS.

### Planned

The permission broker, the emergency stop for automation, redaction and the audit log described above. None of these exist yet; today the only action Sky can take is sending a text chat to a provider the user configured. Keychain storage and the remote-host consent exist (chapter 05).

## Shell behaviour (Exists)

- Frameless, always-on-top, 420×560 window (min 340×380). Hidden from the taskbar on Windows only; on Linux it stays listed because a tray host may be missing, and macOS hides the Dock icon through the Accessory activation policy.
- Single instance (`tauri-plugin-single-instance`): a second launch focuses the running window. If the tray icon cannot be created, closing the window quits Sky instead of hiding it.
- A configurable global shortcut (default `CommandOrControl+Shift+Space`) toggles the window (shows and focuses, or hides if focused). It is re-registered when changed in Settings, with rollback on failure.
- Optional always-on-top (default on) and autostart (`tauri-plugin-autostart`, driven from Rust only; an autostarted Sky starts hidden when a tray exists).
- `Esc` hides the window. Closing the window hides it; Sky keeps running in the tray.
- Tray menu: **Show / Hide Sky**, **Stop all generation**, **Quit Sky**. Left-click on the tray icon toggles the window.
- macOS: activation policy `Accessory` (no Dock icon, menu bar only).
- Sky Dot (V6-3): second window `dot` (56×56, transparent, undecorated, always on top, not focusable, out of taskbar and pager) at the top centre of the monitor under the pointer, moved there whenever the chat window is shown. The chat window sends its state (`dot_set_state`); the Dot reads it (`dot_state`), follows `sky://dot` events sent to its window only, and brings the chat forward on click (`dot_activate`). Its capability `capabilities/dot.json` holds nothing else. Closing the chat for good (no tray) closes the Dot too.

Not yet implemented: resize-to-content, remembering position and size.

## Configuration (Exists)

| Setting | Source | Default |
|---|---|---|
| Providers | `providers.json` in the app config directory (no secrets), edited through the Settings panel | built-in Ollama entry |
| API keys | OS credential store, service `dev.sky.desktop`, account `provider:<id>` | – |
| Ollama endpoint override | `SKY_OLLAMA_URL` environment variable | `http://127.0.0.1:11434` |
| Selected provider / model | `localStorage` keys `sky.provider`, `sky.model.<providerId>` | first available model |
| Theme, hotkey, autostart, always-on-top, default chat model, first-run state | `sky.db` (SQLite) in the app data directory, edited in Settings | system theme, `CommandOrControl+Shift+Space`, off, on, none, not completed |
| Theme mirror (avoids a flash at startup) | `localStorage` key `sky.theme` | – |

## Known platform limits

- **Wayland:** global key grabs are not permitted; the shortcut fails to register (logged, non-fatal). Use the tray icon. A portal-based shortcut is planned.
- **Linux tray** requires `libayatana-appindicator3` and a desktop environment with a status-notifier host. Without one, the window is only reachable through the hotkey.
- **Windows elevated windows:** input to administrator windows is blocked for non-elevated processes; Sky will document this and will not auto-elevate.
- **macOS and Windows** are built in CI but have not yet been tested interactively.

## Design decisions

Recorded decisions are in [docs/adr](adr/). Decisions made in this document that will get their own ADR when implemented: capability model, permission broker, untrusted-content handling, no local-to-cloud fallback.
