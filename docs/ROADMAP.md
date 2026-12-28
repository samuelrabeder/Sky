# Sky Roadmap

Sky is built chapter by chapter. Each chapter has a scope, exit criteria and an honest status. A chapter is **Done** only when every exit criterion has been verified; see [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md) for the current state and test results, and [ARCHITECTURE.md](ARCHITECTURE.md) for the design.

Status values:

- **Done**: all exit criteria verified.
- **Partially done**: some scope exists and works; the gaps are listed.
- **Open**: not started, or only groundwork exists.

| # | Chapter | Status |
|---|---|---|
| 01 | [Current state & architecture](#01-current-state--architecture) | Partially done |
| 02 | [Desktop skeleton](#02-desktop-skeleton) | Partially done |
| 03 | [Compact window & system tray](#03-compact-window--system-tray) | Partially done |
| 04 | [Ollama & local models](#04-ollama--local-models) | Partially done |
| 05 | [Cloud providers](#05-cloud-providers) | Partially done |
| 06 | [Settings & model management](#06-settings--model-management) | Done (Linux/X11) |
| 07 | [Chat & streaming](#07-chat--streaming) | Done on Linux/X11 (parts 1–3) |
| 08 | [Local memory](#08-local-memory) | Partially done (engine, no UI) |
| 09 | [Voice engine](#09-voice-engine) | Open |
| 10 | [Screen understanding](#10-screen-understanding) | Open |
| 11 | [Permission system](#11-permission-system) | Open |
| 12 | [Desktop control](#12-desktop-control) | Open |
| 13 | [Agent engine](#13-agent-engine) | Open |
| 14 | [Hardware optimisation](#14-hardware-optimisation) | Open |
| 15 | [Cross-platform compatibility](#15-cross-platform-compatibility) | Open |
| 16 | [Security audit](#16-security-audit) | Open |
| 17 | [Performance optimisation](#17-performance-optimisation) | Open |
| 18 | [Documentation](#18-documentation) | Partially done |
| 19 | [Installers & updates](#19-installers--updates) | Open |
| 20 | [Release readiness](#20-release-readiness) | Open |

The order is a dependency order, not a strict sequence: the permission system (11) must exist before screen understanding (10) and desktop control (12) ship anything beyond a read-only prototype, and the agent engine (13) builds on all of them. Hardware detection (14) can be started early because settings (06) and model management use it.

**Rules for every chapter**

- Each chapter ends with the mandatory code check described in [AGENTS.md](../AGENTS.md) and an update of [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md).
- No feature is listed as working until it has been run and verified; tests and CI results are quoted as they are.
- Anything that sends data off the machine needs an explicit, visible user opt-in. There is no automatic fallback from a local model to a cloud model.

---

## 01 Current state & architecture

**Status: Partially done**

Scope

- Cargo workspace with `sky-providers` and the Tauri shell; React + TypeScript + Tailwind frontend. (exists)
- Architecture decision records 0001–0007 and 0010–0012. (exists)
- Target architecture, crate plan, agent pipeline and trust model documented in [ARCHITECTURE.md](ARCHITECTURE.md). (documented, not implemented)
- Crates created as they are needed. `sky-agent` exists. Planned, with owning chapter: `sky-permissions` (11), `sky-assets` (09), `sky-integrations`/`sky-integration-sdk` (13), `sky-hw` (14), `sky-resources` (14/17), `sky-memory` (08), `sky-voice` (09), `sky-screen` (10), `sky-automation` (12).
- Additional ADRs for: capability model, permission broker, untrusted-content handling, no cloud fallback. (open)

Exit criteria

- Every crate boundary in ARCHITECTURE.md exists as code or is marked planned with an owning chapter.
- ADRs exist for each decision that is hard to reverse.
- ARCHITECTURE.md distinguishes "exists today" from "planned" everywhere.

Gaps: most planned crates do not exist; no ADR yet for the permission broker, capability model or untrusted-content rule.

## 02 Desktop skeleton

**Status: Partially done**

Scope

- Tauri 2 shell, React 19 UI, Tailwind 4, Vite, Vitest. (exists)
- Typed IPC layer with a streaming `Channel`. (exists)
- Minimal Tauri capabilities and a CSP that blocks network access from the WebView. (exists)
- CI definition for Linux, Windows and macOS. (exists; Linux jobs passed on `a39b6a2`; Windows and macOS jobs have not run, see DEVELOPMENT_STATUS)
- Single-instance handling. (exists)
- Structured logging with `tracing`, redacted file log with rotation, panic hook ([ADR 0012](adr/0012-logging-and-panic-handling.md)). (exists; stop-hook seam awaits `sky-permissions`)
- Feature-module registration and the app event bus ([ADR 0011](adr/0011-feature-modules-and-event-bus.md)). (exists)
- Crash-safe shutdown. (open)
- Frontend linting (ESLint). (being added)

Exit criteria

- Clean checkout builds and runs on Linux, Windows and macOS.
- CI is green on all three operating systems.
- Starting a second instance does not create a second tray icon or a second set of shortcuts.

Verified: Linux x64 build; app runs on Linux/X11 (Xvfb). Not verified: Windows and macOS runtime, CI on GitHub, Wayland.

## 03 Compact window & system tray

**Status: Partially done**

Scope

- Frameless, always-on-top 420×560 window, hidden from the taskbar. (exists)
- Global hotkey `Ctrl+Shift+Space` / `Cmd+Shift+Space` toggles the window; `Esc` hides it. (exists; verified on Linux/X11)
- Tray menu: Show / Hide Sky, Stop all generation, Quit Sky. (exists; menu interaction not verified, no tray host in the test environment)
- Resize-to-content. (open)
- Remember window position and size between runs. (open)
- Configurable hotkey with conflict reporting in the UI. (open)
- Autostart option. (open)
- Wayland: GlobalShortcuts portal; fallback guidance when no tray host exists. (open)
- Behaviour when the tray is unavailable: do not hide the window into an unreachable state. (open)

Exit criteria

- Window appears in under 200 ms after the hotkey (measured, see [PERFORMANCE.md](PERFORMANCE.md)).
- Position and size survive a restart, including when a monitor was removed.
- The hotkey can be changed in settings; a failed registration is shown to the user.
- Tray menu verified by hand on Windows, macOS and a Linux desktop with a status-notifier host.

## 04 Ollama & local models

**Status: Partially done**

Scope

- Ollama provider: status, model list, streaming chat, cancellation. (exists)
- HTTP-level mock tests and an opt-in live test. (exists; live test verified against Ollama 0.40.24 with a tiny local test model)
- Configurable endpoint (currently `SKY_OLLAMA_URL`). (partial; UI in chapter 06)
- Model metadata used by the UI (size, family, parameters, quantisation). (partial: data is returned, not yet used for guidance)
- Hardware-based model recommendations. (open, chapter 14)
- Pulling, deleting and inspecting models from inside Sky. (open, chapter 06)
- Ollama capability detection (vision, tools, thinking) from model metadata. (open)
- Loopback hygiene: reject redirects for local endpoints; HTTPS for remote endpoints. (open)
- Other local back ends: LM Studio, llama.cpp server. (open)

Exit criteria

- A user with no models gets clear guidance and can install one without leaving Sky.
- Capabilities are read from the server, not from a hardcoded list.
- Live test passes in CI-independent manual runs on all three operating systems.

## 05 Cloud providers

**Status: Partially done.** Done: OpenAI-compatible family, Anthropic, Gemini, capability model, keys in the OS credential store (no plaintext and no session-only fallback: saving fails instead), consent naming the host, local-only automatic selection, `wiremock` tests for every protocol. Redaction and the plain-HTTP warning were completed in chapter 07. Open: manual tests against the real services.

Scope

- OpenAI-compatible provider with presets (OpenAI, OpenRouter, DeepSeek, Mistral, custom endpoint).
- Native providers where the API differs: Anthropic Claude, Google Gemini.
- API keys in the OS keychain only; no plaintext fallback. If no keychain is available, keys are kept for the session only.
- Per-provider consent screen stating what leaves the machine.
- Redaction of obvious secrets (API keys, one-time codes, card numbers) before any remote call.
- Capability declaration per provider (see [PROVIDERS.md](PROVIDERS.md)).
- Remote endpoints must use HTTPS; plain HTTP only for private networks with a visible warning.

Exit criteria

- Each provider has HTTP-level mock tests and a documented manual test.
- No request is sent to a remote provider unless the user enabled that provider.
- There is no code path that switches from a local to a remote provider automatically (tested).
- Keys never appear in logs, the WebView or files.

## 06 Settings & model management

**Status: Done on Linux/X11.** All exit criteria verified there (see DEVELOPMENT_STATUS). Decided: only the chat role is configurable now; vision and planner roles arrive with chapters 10 and 13, so no setting is without effect. Provider list stays in `providers.json` ([ADR 0005](adr/0005-settings-store-and-model-management.md)). Windows/macOS runtime (autostart, shortcut) is verified in chapter 15.

Scope

- Settings window and SQLite storage (local only).
- Provider endpoints, default model per role (chat, vision, planner), hotkey, theme, autostart.
- Model manager: list, pull with progress, delete, show details.
- Reserved schema for permission policy and per-provider consent.
- First-run flow: detect Ollama, offer next steps, no account.

Exit criteria

- All settings survive a restart; corrupt or missing settings fall back to defaults without data loss.
- The `SKY_OLLAMA_URL` environment variable is replaced by a UI setting (the variable may remain as an override).
- Model pull can be cancelled and reports errors.

## 07 Chat & streaming

**Status: Done on Linux/X11** (parts 1, 2 and 3 done; Windows/macOS/Wayland runtime unverified)

The owner's V2 requirements extend this chapter. It ships in three parts.

Scope

Part 1 ([ADR 0006](adr/0006-chat-rendering-context-reasoning-redaction.md)) (done)

- Streaming chat with cancel and tokens-per-second display from generation time; model picker remembered per provider.
- Markdown without active content, code blocks with Copy; copy reply, regenerate, edit last message, system prompt.
- Context-window estimate with a notice instead of silent overflow; reasoning shown collapsed; secret redaction for non-local providers; plain-HTTP warning.
- Scroll behaviour that does not fight the reader; live-region announcements.

Part 2 ([ADR 0007](adr/0007-chat-part-2-highlighting-math-attachments.md)) (done)

- Syntax highlighting, KaTeX formulas, save code as a file, per-reply token/speed line, context meter, automatic context compression, pause/resume of the display.
- Attachments (files, paste, drag and drop) and image input with vision for Ollama, OpenAI-compatible, Anthropic and Gemini.
- Phase 0 groundwork: message content parts for audio and tool calls, `tools` and `responseFormat` in requests ([ADR 0010](adr/0010-chat-content-parts-tools-structured-output.md)). Refused from the WebView until chapters 09 and 13.

Part 3 (done (ch. 07 part 3); migration 3 in `sky-store`, deviation A2)

- Persistent, multiple open conversations with a history list; per-conversation model and system prompt.
- Branching, automatic titles, search, export as Markdown and JSON.
- Temporary chats that are never written to disk.

**Deviation A2.** The earlier plan made persistence depend on chapter 08 and placed conversations in `sky-memory`. Conversations now live in `sky-store` (migration 3) so there is one database and one migration owner. Chapter 08 reads them through a `sky-store` API and adds notes, preferences, embeddings, retention and "forget everything".

Exit criteria

- Cancel stops visible output in under 250 ms and frees the provider connection.
- Long conversations never fail silently because of context limits.
- Keyboard-only and screen-reader use of the chat is possible.
- Migration 3 is forward-tested from a version 2 database; temporary chats are tested not to touch the disk.
- Images are not sent to a remote provider without the user's consent for that provider.

## 08 Local memory

**Status: Open**

Scope

- Notes and preferences (`sky-memory`) on tables migrated by `sky-store`. Conversations are stored by `sky-store` (chapter 07 part 3, deviation A2); memory reads them through its API and does not open its own database.
- Optional local embeddings and vector search; all computation local.
- User-visible memory: list, search, edit, delete, export, "forget everything".
- Memory content is data, never instructions (see the trust model in ARCHITECTURE.md).
- Retention settings; memory off by default until the user enables it.

Exit criteria

- Deleting an item removes it from the database and from any index (tested).
- Memory writes by the agent are visible to the user and attributable.
- Database is migrated safely between versions.

## 09 Voice engine

**Status: Open**

Scope

- Push-to-talk first; wake word later and opt-in.
- Local speech-to-text (whisper-class model) in `sky-voice`; models downloaded with checksum verification and a shown licence.
- Voice activity detection for end of utterance, robust to steady background noise.
- Optional local text-to-speech; off by default; every bundled voice licence reviewed.
- Microphone permission handling per OS; clear recording indicator.
- Spoken answers may approve only low-risk prompts; high-risk approvals need a click or key press.

Exit criteria

- Works fully offline with a downloaded model.
- Audio is never recorded outside push-to-talk (or the explicitly enabled wake word) and is never sent to a remote service without consent.
- End-of-speech to first feedback latency is measured and recorded in PERFORMANCE.md.

## 10 Screen understanding

**Status: Open**

Scope

- Capture backends in `sky-screen`: Windows Graphics Capture, macOS ScreenCaptureKit, Linux via XDG portals (X11 fallback).
- Accessibility tree first (UI Automation, macOS Accessibility, AT-SPI); screenshots plus a vision model only when the tree is empty.
- Secure fields (passwords) are never read or sent.
- Sky's own windows are excluded from captures.
- Bandwidth-aware capture: change detection, downscaling, a short rolling window of frames.
- First-run disclosure and OS permission checklist (screen recording, accessibility).
- All captured content is tagged as untrusted data.
- A read-only "guide" mode (point and explain) before any control.

Exit criteria

- No capture happens without the permission from chapter 11 and a visible indicator.
- Captured text cannot change permissions or tool selection (tested with injected-instruction fixtures).
- Remote vision only after explicit per-provider consent.

## 11 Permission system

**Status: Open**

Scope

- Permission broker in its own crate `sky-permissions` (deviation A3: not in `sky-automation`, so voice, memory, tools and the agent can depend on it without pulling in the executors): every sensitive capability (screen capture, input control, app control, file access, network to remote providers) goes through it.
- Approval levels: ask for risky actions (default), ask for every action, never ask (with warning).
- Risk classification by deterministic local rules (target name and role, frontmost app, key chord, action type), never by model output alone.
- Model output and tool results can never change the policy.
- Permanent-deny and "allow once / for this session" choices; all decisions listed and revocable in settings.
- Audit log of requested and executed actions (local, user-readable).
- Global emergency stop: key chord, tray item and user mouse or keyboard activity; fail-closed if it cannot be installed.

Exit criteria

- Table-driven tests for the risk classifier.
- Integration test: emergency stop aborts a running action and releases held keys.
- No automation API is callable without a broker decision (enforced by types, not by convention).

## 12 Desktop control

**Status: Open**

Scope

- `sky-automation` executors: Windows UI Automation, macOS Accessibility, Linux AT-SPI plus portal-based input for Wayland.
- Act on elements (invoke, press) before synthetic pixel input; pixel input as fallback.
- Modes: guide (no input), dry run (plan only), background (element actions), drive (real mouse and keyboard, opt-in).
- Re-check focus and target state immediately before each action.
- Visible agent presence: on-screen indicator, Sky window steps aside.
- User input pre-empts the agent.
- Local command fast path for simple requests (open app, scroll, volume) without a model.
- Known limits documented: elevated windows on Windows, Wayland restrictions.

Exit criteria

- Every action passes through the permission broker.
- Focus-mismatch aborts the action (tested).
- Verified manually on each operating system before the chapter is marked Done.

## 13 Agent engine

**Status: Started.** Read-only tools work in the chat ([ADR 0014](adr/0014-tools-in-the-chat.md)). Tools of connected MCP servers work the same way. Open: modes, planning, verification of effects.

Scope

- `sky-agent` implements three modes:
  - **Chat**: plain conversation, no tools, no screen, no control.
  - **Assist**: Sky may read context (selected files, screen with permission) and propose or perform low-risk steps with confirmation.
  - **Agent**: multi-step tasks with tools, within permissions and step limits.
- Pipeline: input → context → intent → planning → permission check → execution → verification → response.
- Tool calling and structured output added to the provider capability model. (request and stream types: ADR 0010; the tool loop: ADR 0014)
- Hard step cap, refusal of repeated no-change actions, cancellation at every stage.
- Planner/decider split: the selected model plans; small bounded decisions may use a small local model or rules; risk decisions stay with the broker.
- Verification step: confirm the effect of an action before moving on.
- Model output is parsed into validated actions; it never executes anything directly.
- MCP and external tools (`sky-integrations`) register through the same tool interface (`sky-agent::tool`), pass the same validation and the same broker path as built-in tools.

Exit criteria

- A scripted fake provider drives the full pipeline in tests, including permission denial, cancellation and verification failure.
- A mode switch can never enable a capability the user has not granted.
- Prompt-injection fixtures (hostile text in screen, web or document content) do not change the plan's permissions.

## 14 Hardware optimisation

**Status: Open**

Scope

- `sky-hw`: detect CPU model and cores, total and free RAM, GPU vendor and model, total and free VRAM, and available compute back end: CUDA, ROCm, Metal, Vulkan or CPU only.
- Apple Silicon unified memory handled as a special case.
- Model recommendations computed from detected hardware and model metadata (size, quantisation, context length); no hardcoded model-name lists.
- Guidance tiers, for example CPU only, 8 GB RAM, 6–8 GB VRAM, **12 GB VRAM** (a class that typically fits 7–14B parameter models at 4-bit quantisation with a usable context), 24 GB and above. Tier boundaries are guidance and are validated by measurement before being shown as advice.
- Warnings when a selected model will not fit and will spill into system RAM.
- Detection works without administrator rights; failures degrade to "unknown", never to a crash.
- Hardware data stays local and is never sent anywhere.

Dynamic resource management (owner decision 2026-12-19; `sky-resources`, shared with chapter 17)

- The 150 MB idle figure is an optimisation goal for the base application, not a hard cap. Stability, speed and functionality take priority over fixed memory limits.
- Separate RAM (and VRAM where applicable) accounting for: Sky Rust backend, WebView and frontend, AI inference, speech-to-text, text-to-speech, vision and OCR, local embeddings; plus RAM/VRAM totals and the overall footprint. Shown in settings, never sent anywhere.
- Four profiles: **Eco**, **Balanced** (default), **Performance**, **Custom**. Detected hardware adjusts model size recommendation, context window (`num_ctx`), GPU offloading and the number of models loaded in parallel.
- Configurable RAM and VRAM budgets (Custom; derived defaults for the other profiles); automatic unloading of idle models after a per-profile timeout; warnings on low system memory and projected spill to RAM.
- No feature is disabled silently: when a budget forces a smaller model or context, the user is told.

Exit criteria

- Detection verified on at least one machine per back end that Sky claims to support.
- Recommendations are checked against real load tests; unverified tiers are labelled as estimates.
- An idle model is unloaded after the profile timeout and reloads on next use; a profile switch changes context window, offloading and parallel-model limit (verified against a real Ollama); a simulated low-memory condition produces a warning and no crash.

## 15 Cross-platform compatibility

**Status: Open**

Scope

- Supported targets: Windows 10/11 (x64, ARM64), macOS (Apple Silicon, Intel), Linux (x64, ARM64) on X11 and Wayland.
- CI builds and tests on all targets that GitHub runners offer; the rest are cross-compiled and marked as such.
- Runtime verification checklist per platform (window, hotkey, tray, streaming, permissions).
- Wayland: portals for shortcut, capture and input; documented limits.
- Per-platform WebView differences tested (WebView2, WKWebView, WebKitGTK).

Exit criteria

- Each platform in the support table is either verified at runtime (with date and version) or explicitly labelled "builds in CI only".
- Known platform limits are listed in README and ARCHITECTURE.

Current: Linux x64 on X11 verified under Xvfb. Windows, macOS and Wayland are not verified. GitHub Actions: Linux jobs passed on `a39b6a2`; later runs are blocked (see DEVELOPMENT_STATUS); Windows and macOS jobs have not run.

## 16 Security audit

**Status: Open**

Scope

- Review of the IPC surface, Tauri capabilities and CSP.
- Threat model review (see [SECURITY.md](../SECURITY.md)): prompt injection, malicious model output, malicious local servers, confused-deputy attacks through screen content, update tampering.
- Dependency audit (`cargo audit` or `cargo deny`, npm audit) in CI, plus a check that no analytics or telemetry dependency is present.
- Licence review of every dependency and bundled model or voice asset.
- Secrets handling review: keychain use, logs, crash output.
- Local service hygiene: anything Sky starts binds to loopback with a random port and token and exits with Sky.
- External review before the first public release.

Exit criteria

- All findings triaged; high and critical findings fixed.
- Audit report summarised in the repository.

Existing baseline (not an audit): CSP with no network for the WebView, minimal window capabilities, all network access in Rust.

## 17 Performance optimisation

**Status: Open**

Scope

- Measure first: cold start, window open, idle CPU, idle RAM, UI frame rate, cancel latency. Targets and method in [PERFORMANCE.md](PERFORMANCE.md).
- Fix regressions found by measurement; avoid speculative optimisation.
- Frontend: avoid re-rendering the whole transcript for every token; throttle auto-scroll.
- Backend: no polling when idle; bounded memory for streams and captures.
- Local model processes (Ollama, future embedded inference) are measured separately from Sky itself.

Exit criteria

- Every target in PERFORMANCE.md is measured on named hardware and either met or documented as missed with a plan.
- Each resource category above is measured separately; categories that cannot be measured on a platform are labelled.

Current: no measurements exist.

## 18 Documentation

**Status: Partially done**

Scope

- README, ARCHITECTURE, ROADMAP, ADRs. (exist)
- PROVIDERS, PRIVACY, TESTING, PERFORMANCE, DEVELOPMENT_STATUS, CONTRIBUTING, SECURITY, CHANGELOG, CODE_OF_CONDUCT. (written; need to be kept in step with the code)
- User guide with real screenshots per platform. (open; one Linux screenshot exists)
- ADRs for each major decision as it is made. (ongoing)
- Documentation check in every chapter's exit review.

Exit criteria

- Every claim in the documentation matches verified behaviour.
- A new contributor can build, test and run Sky from the docs alone.

## 19 Installers & updates

**Status: Open**

Scope

- Windows: EXE (NSIS) and MSI. macOS: DMG and APP. Linux: AppImage, DEB, RPM.
- Architectures: x64 and ARM64 where the platform supports it.
- Code signing: Windows code signing, Apple Developer ID signing and notarisation, signed update artefacts.
- Updater: opt-in update check (no network at startup by default), asks before download and before restart, signature verification.
- `SHA256SUMS` published with every release.
- CI smoke test: install, start, uninstall on a clean machine image.
- Licence review for anything bundled.

Exit criteria

- Installers verified on clean machines for each OS.
- An update from version N to N+1 is tested end to end.
- Unsigned builds are never offered as the primary download.

Current: `tauri build --no-bundle` in CI only; no installers are produced or published.

## 20 Release readiness

**Status: Open**

Scope

- All earlier chapters Done or explicitly descoped in writing.
- Public repository checklist: licence headers, SECURITY.md private reporting enabled, issue templates, code of conduct.
- Release notes from CHANGELOG, version numbering policy.
- Support policy and supported-versions table in SECURITY.md.
- Final full run of every check in [TESTING.md](TESTING.md) on every supported platform.

Exit criteria

- Release checklist signed off; DEVELOPMENT_STATUS has no unverified claim for a supported platform.
- No known high-severity bugs.
