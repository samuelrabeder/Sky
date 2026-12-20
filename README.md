<p align="center">
  <img src="apps/desktop/src-tauri/icons/128x128.png" alt="Sky logo" width="96" height="96">
</p>

# Sky

**A compact, open-source, local-first desktop AI assistant for Windows, macOS and Linux.**

<p align="center">
  <img src="docs/assets/screenshot-linux.png" alt="Sky on Linux (X11, light theme, empty state)" width="420">
</p>

> **Status: early development.** Today Sky can do one thing: text chat with local [Ollama](https://ollama.com) models. Everything else in this README marked *Planned* does not exist yet.

---

## Contents

- [Why Sky](#why-sky)
- [Features](#features)
- [Model providers](#model-providers)
- [Platform support](#platform-support)
- [Hardware requirements](#hardware-requirements)
- [Getting started](#getting-started)
- [Local models (Ollama)](#local-models-ollama)
- [Cloud providers](#cloud-providers)
- [Usage](#usage)
- [Configuration](#configuration)
- [Privacy and security](#privacy-and-security)
- [Architecture](#architecture)
- [Project structure](#project-structure)
- [Development and testing](#development-and-testing)
- [Roadmap](#roadmap)
- [FAQ](#faq)
- [Troubleshooting](#troubleshooting)
- [Contributing](#contributing)
- [License](#license)

---

## Why Sky

A new class of desktop agents is emerging that sits on top of your operating system, listens to text or voice, and can see and operate your computer. OpenAI's Skydive is one example: announced in December 2026, it works through the ChatGPT desktop app, launched on macOS, and lets ChatGPT see the screen and click, type and navigate apps on the user's behalf. Sky aims at the same kind of assistant, with a different set of trade-offs:

| | Sky's approach |
|---|---|
| **Open source** | MIT-licensed. The code is the documentation of what Sky does. |
| **Local-first** | Local models are first-class. With Ollama, Sky works fully offline. |
| **Cross-platform** | One codebase for Windows, macOS and Linux (Tauri 2 + Rust). |
| **Bring your own model** | You choose the provider and model: local servers, or hosted APIs you enable yourself. |
| **No telemetry, no account** | Sky sends nothing anywhere except to the model providers you configure. |

Sky is deliberately small: a floating window you summon with a hotkey, ask something, and dismiss. Capabilities such as voice, screen understanding and computer control will be added step by step, each behind explicit user permission.

> **Disclaimer.** Sky is an independent project. It is not affiliated with, endorsed by or sponsored by OpenAI or any other company. Product names mentioned here are trademarks of their respective owners. Sky contains no code from other projects.

---

## Features

| Feature | Status |
|---|---|
| Compact frameless window (420×560, always on top by default; hidden from the taskbar on Windows) | Done |
| Single instance: launching Sky again brings the running window to the front | Done (verified on Linux/X11) |
| Global hotkey, default `Ctrl+Shift+Space` (`Cmd+Shift+Space` on macOS), changeable in Settings | Done (verified on Linux/X11; not on Wayland, see [Platform support](#platform-support)) |
| Tray / menu bar icon: **Show / Hide Sky**, **Stop all generation**, **Quit Sky** | Implemented; menu interaction not yet verified (no tray host in the test environment) |
| Closing the window hides it to the tray; Sky keeps running | Implemented; not yet verified |
| Streaming chat with Ollama models | Done |
| Streaming chat with OpenAI-compatible servers (verified end to end with a local mock server) | Done |
| Markdown replies (tables, lists, code blocks with Copy); raw HTML, links and remote images are never active | Done (verified on Linux/X11) |
| Syntax highlighting, KaTeX formulas, save code as file, context meter, automatic compression, Pause, image/text attachments with vision input | Done (verified on Linux/X11 with a mock provider; drag and drop, clipboard image paste and real cloud image limits not verified) |
| Copy reply, regenerate, edit last message, custom system prompt | Done (verified on Linux/X11) |
| Context-window estimate: oldest turns are left out with a notice instead of failing silently | Done (unit-tested; estimate only) |
| Reasoning ("thinking") shown separately in a collapsible section | Done (Ollama and OpenAI-compatible servers) |
| Secret redaction before requests to non-local providers; warning for unencrypted connections | Done (verified end to end with a LAN mock; coverage is partial) |
| Model picker in the title bar, grouped into Local and Cloud providers, with Cloud/Network and capability badges (choice is remembered) | Done |
| Stop button for the running reply | Done |
| Tokens-per-second display after each reply | Done |
| Light and dark appearance following the system theme | Implemented; only the light theme has been seen |
| Settings panel: add, detect and remove providers, with consent for non-local hosts | Done (verified on Linux/X11) |
| Editing a provider's name or URL, including the built-in Ollama address | Done (verified on Linux/X11) |
| Settings stored in SQLite: theme (system/light/dark), autostart, always-on-top, default chat model; reset to defaults; a broken database is moved aside and Sky starts with defaults | Done (verified on Linux/X11; autostart on Windows/macOS not verified) |
| Model manager for Ollama: list, details, download with progress and cancel, delete | Done (download verified against a local mock server, delete and details against a real Ollama) |
| First-run welcome: shows whether Ollama runs and offers next steps | Done |
| Local chat history and memory (SQLite) | Planned |
| Hosted API providers with keys stored in the OS credential store | Implemented; tested against mock servers only, no real API calls yet |
| Voice input (local `whisper.cpp`) | Planned |
| Screen understanding (permission-gated capture + vision models) | Planned |
| Mouse, keyboard and application control | Planned |
| Permission management and a full emergency stop for automation | Planned |
| Auto-updates (signed releases) | Planned |

---

## Model providers

| Provider | Type | Status |
|---|---|---|
| Ollama | Local | Done |
| LM Studio | Local | Implemented; mock tests only |
| llama.cpp server | Local | Implemented; mock tests and a GUI run against a local mock server |
| OpenAI | Hosted API | Implemented; mock tests only |
| Anthropic | Hosted API | Implemented; mock tests only |
| Google Gemini | Hosted API | Implemented; mock tests only |
| OpenRouter | Hosted API | Implemented; mock tests only |
| DeepSeek | Hosted API | Implemented; mock tests only |
| Mistral | Hosted API | Implemented; mock tests only |
| Custom OpenAI-compatible server | Local or hosted | Implemented; mock tests only |

All providers implement one Rust `Provider` trait ([ADR 0002](docs/adr/0002-provider-abstraction.md)). The OpenAI-compatible backends share one implementation with per-provider presets; Anthropic and Gemini have their own modules. Each model reports its capabilities (vision, tool calling, context window and so on) from server metadata only; Sky ships no model list. "Mock tests only" means the provider was tested against recorded API formats, not against the real service.

---

## Platform support

Sky only claims what has been verified.

| Platform | Status |
|---|---|
| Linux (X11) | Built and run locally. Window, global hotkey, `Esc` to hide and streaming chat verified (under Xvfb). |
| Linux (Wayland) | Global hotkey not available: Wayland compositors do not allow global key grabs. Use the tray icon. A portal-based shortcut is planned. |
| Windows 10/11 (x64) | CI build is defined; its jobs have not run (GitHub Actions has been blocked by an account billing issue since 2026-12-19). Not tested at runtime. |
| macOS (Apple Silicon and Intel) | CI build is defined; its jobs have not run (GitHub Actions has been blocked by an account billing issue since 2026-12-19). Not tested at runtime. |

The Linux tray icon needs `libayatana-appindicator3` and a desktop environment with a status-notifier host. ARM64 builds for Windows and Linux are a goal but are not built in CI yet.

---

## Hardware requirements

Sky itself is light: it is a small Rust program plus the system WebView. It has not been benchmarked yet, so there are no measured figures (targets are in [docs/PERFORMANCE.md](docs/PERFORMANCE.md)). What you need is determined by the **local model** you run through Ollama, not by Sky.

The following is general guidance, not a measured guarantee. Model size, quantisation and context length all change the numbers.

| Hardware | Roughly suits |
|---|---|
| CPU only, 8 GB RAM | Small models (about 1–3 billion parameters, quantised). Replies are slower than on a GPU. |
| 16 GB RAM, CPU only | Models up to about 7–8 billion parameters, quantised, at modest speed. |
| GPU with 8 GB VRAM | Quantised models of about 7–8 billion parameters. |
| GPU with 12 GB VRAM | Quantised models of about 7–14 billion parameters. |
| Larger GPUs or Apple Silicon with plenty of unified memory | Larger models. |

A model that does not fit in GPU memory spills into system RAM and runs much slower. Sky does not yet detect your hardware or recommend models; that is planned (roadmap chapter 14). Check the model's size in `ollama list` against your free memory.

---

## Getting started

### Prerequisites

- [Rust](https://www.rust-lang.org/tools/install) (stable)
- [Node.js](https://nodejs.org) 22 or newer
- [Ollama](https://ollama.com) running locally with at least one model, for example:
  ```sh
  ollama pull llama3.2
  ```

Platform-specific:

| OS | Requirements |
|---|---|
| Linux (Debian/Ubuntu) | `sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev libdbus-1-dev build-essential pkg-config` |
| macOS | Xcode Command Line Tools (`xcode-select --install`) |
| Windows | Microsoft C++ Build Tools and the WebView2 runtime (preinstalled on Windows 11) |

### Run in development mode

```sh
cd apps/desktop
npm ci
npm run tauri dev
```

### Build a release

```sh
cd apps/desktop
npm run tauri build
```

There are no published installers yet.

---

## Local models (Ollama)

Sky talks to a locally running [Ollama](https://ollama.com) server.

1. Install Ollama from [ollama.com](https://ollama.com) and make sure it is running (on most systems it starts as a background service; otherwise run `ollama serve`).
2. Download a model that fits your hardware, for example a small one to start with:
   ```sh
   ollama pull llama3.2
   ```
3. Check that it is installed: `ollama list`.
4. Start Sky. It lists the installed models in the title bar; pick one and chat.

Sky reads the model list from Ollama, so any model you install appears after the window regains focus or you press **Retry**. You can also download, inspect and delete Ollama models in **Settings → Models**; Ollama fetches the files from its own model library. To use an Ollama server on another machine, change the Ollama address in **Settings → Providers → Edit** (Sky asks you to confirm a non-local host) or set `SKY_OLLAMA_URL`; only do this on a network you trust.

---

## Cloud providers

Hosted APIs (OpenAI, Anthropic, Google Gemini, OpenRouter, DeepSeek, Mistral and custom OpenAI-compatible endpoints) are implemented but have only been tested against mock servers so far. To add one:

1. Click the gear button in the title bar to open **Settings**.
2. Choose **Add provider**, pick the type, and paste your API key.
3. For any provider that is not on your own machine, tick the consent box. It names the host your chats will be sent to.
4. Pick a model from that provider in the model picker. Hosted services are labelled **Cloud**, other non-local servers **Network**; local servers have no badge.

Rules:

- API keys are stored in the operating system's credential store (Windows Credential Manager, macOS Keychain, Linux Secret Service), never in Sky's config file or the UI layer. Without a credential store Sky refuses to save the key.
- A hosted provider is off until you add it. Removing it deletes its stored key.
- **There is no automatic cloud fallback.** If your local model fails, Sky tells you; it never sends your request to a cloud service on its own.

See [docs/PROVIDERS.md](docs/PROVIDERS.md) and [docs/PRIVACY.md](docs/PRIVACY.md).

---

## Usage

### Keyboard shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+Space` / `Cmd+Shift+Space` (default, changeable) | Show and focus Sky, or hide it if it is focused (global) |
| `Enter` | Send message |
| `Shift+Enter` | New line |
| `Esc` | Hide the window |

### Tray / menu bar

| Action | Effect |
|---|---|
| Left-click the icon | Show / hide the window |
| **Show / Hide Sky** | Show / hide the window |
| **Stop all generation** | Stops every running model reply |
| **Quit Sky** | Stops running replies and exits |

On macOS, Sky runs as a menu bar app without a Dock icon.

---

## Configuration

| Setting | How | Default |
|---|---|---|
| Providers and API keys | **Settings** panel; list in `providers.json` in the app config directory, keys in the OS credential store | Ollama at `http://127.0.0.1:11434` |
| Ollama address | **Settings → Providers → Edit**; `SKY_OLLAMA_URL` overrides it while set | `http://127.0.0.1:11434` |
| Theme, global shortcut, autostart, always-on-top, default chat model | **Settings → General**; stored in `sky.db` (SQLite) in the app data directory | System theme, `Ctrl+Shift+Space`, off, on, automatic |
| Selected provider and model | Remembered locally in the app's web storage | First available model |

Example:

```sh
SKY_OLLAMA_URL=http://192.168.1.20:11434 npm run tauri dev
```

If `sky.db` is damaged, Sky renames it to `sky.db.invalid-<timestamp>`, starts with default settings and tells you.

---

## Privacy and security

**Today:**

- **No telemetry, no account.** Sky has no analytics and no sign-in.
- **The UI has no network access.** The WebView's Content Security Policy restricts `connect-src` to Tauri IPC. All HTTP requests are made by the Rust backend ([ADR 0003](docs/adr/0003-backend-owns-network.md)).
- **Minimal Tauri capabilities.** The window only gets `core:default`, window dragging and window hiding. Plugins are driven from Rust, not exposed to JavaScript.
- **Local by default.** With Ollama on `127.0.0.1`, prompts and replies never leave your machine. Hosted providers are used only after you add them and confirm the host.
- **API keys in the OS credential store**, never in files or web storage.
- **Secret redaction** before anything goes to a provider on another machine, and a visible warning for unencrypted `http://` connections.
- **Model output is inert.** Replies are rendered as Markdown without raw HTML, clickable links or image loading; nothing in a reply is executed.

**Scope of "Stop all generation":** today it only stops model output. Sky does not yet control your mouse, keyboard or apps, so there is nothing else to stop.

**Planned:**

- Explicit, per-capability approval for sensitive actions (screen capture, input control, app control, remote API calls).
- A global emergency stop that aborts both generation and automation.

---

## Architecture

```
+---------------------------+
|  React + TypeScript UI    |   WebView, no network access
+-------------+-------------+
              | Tauri IPC (commands + streaming Channel)
+-------------v-------------+
|  Rust core (src-tauri)    |   window, tray, hotkey, chat commands, cancellation
+-------------+-------------+
              | Provider trait
+-------------v-------------+
|  sky-providers (Rust)     |   ProviderRegistry -> Ollama, OpenAI-compatible, Anthropic, Gemini
+-------------+-------------+
              | HTTP, NDJSON / SSE streaming
+-------------v-------------+
|  Model servers / APIs     |   local by default; hosted only when added
+---------------------------+
```

The diagram shows what exists today. The target architecture (agent pipeline, permission broker, planned crates) is described, with each part marked *exists* or *planned*, in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Details, the IPC contract and the security model are in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Design decisions are recorded as ADRs:

- [ADR 0001: Tauri 2, Rust and React](docs/adr/0001-tauri-rust-react.md)
- [ADR 0002: Provider abstraction](docs/adr/0002-provider-abstraction.md)
- [ADR 0003: The Rust backend owns all network access](docs/adr/0003-backend-owns-network.md)

---

## Project structure

```
Sky/
├── Cargo.toml                    Rust workspace
├── crates/
│   ├── sky-store/                SQLite settings store with versioned migrations
│   └── sky-providers/            Provider trait, registry, presets, Ollama, OpenAI-compatible, Anthropic, Gemini
│       ├── src/                  provider, registry, presets, http, retry, ndjson, sse, one module per protocol
│       └── tests/                *_http.rs (wiremock per protocol), ollama_live.rs (real Ollama)
├── apps/
│   └── desktop/
│       ├── src/                  React + TypeScript + Tailwind UI
│       │   ├── components/       TitleBar, ModelPicker, SettingsPanel (General, Providers, Models), Welcome, MessageList, Composer, …
│       │   └── lib/              api, conversation, providers, selection, errors, types, … (+ tests)
│       └── src-tauri/            Tauri 2 shell
│           ├── src/              lib, main, commands, shell (window/tray/hotkey), state, providers (config), secrets (keyring), settings
│           ├── capabilities/     Tauri permissions for the main window
│           └── tauri.conf.json   Window, CSP and bundle configuration
├── docs/
│   ├── ARCHITECTURE.md, ROADMAP.md, PROVIDERS.md, PRIVACY.md
│   ├── TESTING.md, PERFORMANCE.md, DEVELOPMENT_STATUS.md
│   ├── adr/                      Architecture decision records
│   └── assets/                   Screenshots
├── AGENTS.md                     Guide for AI coding agents
├── CONTRIBUTING.md, SECURITY.md, CODE_OF_CONDUCT.md, CHANGELOG.md
└── .github/workflows/ci.yml      CI for Linux, Windows and macOS
```

---

## Development and testing

Run from the repository root unless noted. The frontend must be built once (`cd apps/desktop && npm run build`) before `cargo clippy` or `cargo test`, because the Tauri shell embeds `apps/desktop/dist`.

| Check | Command |
|---|---|
| Formatting | `cargo fmt --all --check` |
| Lints | `cargo clippy --workspace --all-targets -- -D warnings` |
| Rust tests (unit + HTTP mock) | `cargo test --workspace` |
| Frontend type check | `cd apps/desktop && npm run typecheck` |
| Frontend lint (ESLint) | `cd apps/desktop && npm run lint` |
| Frontend tests (Vitest) | `cd apps/desktop && npm test` |

All checks, the live test and the manual checklist are described in [docs/TESTING.md](docs/TESTING.md). Live test against a real Ollama server with an installed model:

```sh
SKY_OLLAMA_LIVE_MODEL=<model> cargo test -p sky-providers --test ollama_live
```

### Continuous integration

[`.github/workflows/ci.yml`](.github/workflows/ci.yml) runs on pushes to `main` and on pull requests:

- **Lint job** (Ubuntu 24.04): `cargo fmt`, `cargo clippy`, TypeScript type check, frontend tests.
- **Build matrix**: `linux-x64` (Ubuntu 22.04), `windows-x64`, `macos-arm64` and `macos-x64` (cross-compiled on Apple Silicon). Each job builds the frontend and the desktop app (`tauri build --no-bundle`); all except `macos-x64` also run `cargo test --workspace`.

---

## Roadmap

Work is organised in 20 chapters. Status is honest: *Done* means every exit criterion is verified.

| # | Chapter | Status |
|---|---|---|
| 01 | Current state & architecture | Partially done |
| 02 | Desktop skeleton | Partially done |
| 03 | Compact window & system tray | Partially done |
| 04 | Ollama & local models | Partially done |
| 05 | Cloud providers | Partially done (hosted APIs tested against mocks only; secret redaction open) |
| 06 | Settings & model management | Done (verified on Linux/X11) |
| 07 | Chat & streaming | In progress (part 1 of 3 done) |
| 08 | Local memory | Partially done (engine library; no UI yet) |
| 09 | Voice engine | Open |
| 10 | Screen understanding | Open |
| 11 | Permission system | Open |
| 12 | Desktop control | Open |
| 13 | Agent engine (Chat / Assist / Agent modes) | Open |
| 14 | Hardware optimisation | Open |
| 15 | Cross-platform compatibility | Open |
| 16 | Security audit | Open |
| 17 | Performance optimisation | Open |
| 18 | Documentation | Partially done |
| 19 | Installers & updates | Open |
| 20 | Release readiness | Open |

Scope and exit criteria: [docs/ROADMAP.md](docs/ROADMAP.md). Verified results and known bugs: [docs/DEVELOPMENT_STATUS.md](docs/DEVELOPMENT_STATUS.md).

---

## FAQ

**Does Sky send my data anywhere?**
Only to the providers you configure. By default that is Ollama on your own machine; hosted APIs are used only after you add them. There is no telemetry and no account. See [docs/PRIVACY.md](docs/PRIVACY.md).

**Does it work offline?**
Yes, with Ollama and a downloaded model.

**Can Sky see my screen, hear me or control my computer?**
Not yet. These are planned, each behind explicit permission and an emergency stop. Today Sky is a text chat.

**Which models can I use?**
Any model your configured providers report: models installed in Ollama, LM Studio or llama.cpp, or the models a hosted API lists for your key. Sky does not ship a model list.

**Is there a cloud mode?**
Yes, opt-in per provider through Settings. Sky never falls back to the cloud automatically.

**Does my chat history persist?**
No. Conversations live in memory and are gone when Sky restarts or you start a new chat. Local history is planned.

**Where can I download it?**
There are no installers or releases yet. Build it from source (see [Getting started](#getting-started)).

**Does it run on Windows, macOS and Wayland?**
The CI definition builds Windows and macOS, but those jobs have not run (GitHub Actions is blocked by an account billing issue; Linux jobs passed on `a39b6a2` before the block) and neither platform has been tested at runtime. On Wayland the global hotkey is not available. See [Platform support](#platform-support).

**Is Sky affiliated with OpenAI?**
No. See the disclaimer above.

---

## Troubleshooting

**"Ollama is not running"**
Start it (`ollama serve`, or launch the Ollama app) and press **Retry**. Check that it answers: `curl http://127.0.0.1:11434/api/version`. If Ollama runs elsewhere, set `SKY_OLLAMA_URL` before starting Sky.

**"No models installed"**
Install one with `ollama pull <model>` (for example `ollama pull llama3.2`) and press **Retry**.

**Replies are very slow or the first reply takes a long time**
The model may be loading into memory on first use, or it may be too large for your GPU and running partly on the CPU. Try a smaller or more heavily quantised model. See [Hardware requirements](#hardware-requirements).

**The hotkey does nothing**
- On **Wayland** global hotkeys are not available; use the tray icon. A portal-based shortcut is planned.
- Another application may already use `Ctrl+Shift+Space` (`Cmd+Shift+Space` on macOS). Sky logs a message to its console output when registration fails. The shortcut cannot be changed yet.
- If the tray icon is missing too, see the next item: without the tray and without a working hotkey there is no way to bring the window back.

**No tray icon on Linux**
The tray needs `libayatana-appindicator3` and a desktop environment with a status-notifier host (some GNOME setups need an AppIndicator extension). Install the library: `sudo apt install libayatana-appindicator3-dev` (build) or `libayatana-appindicator3-1` (run).

**Build fails on Linux: WebKitGTK or other libraries not found**
Install the build dependencies: `sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev libdbus-1-dev build-essential pkg-config`. WebKitGTK **4.1** is required (Ubuntu 22.04 or newer, Debian 12 or newer or equivalent).

**`cargo clippy` or `cargo test` fails because `dist` is missing**
Build the frontend once: `cd apps/desktop && npm ci && npm run build`.

**The window disappeared**
Press the hotkey, or click the tray icon. Closing the window and `Esc` only hide it; use the tray menu **Quit Sky** to exit.

Still stuck? Open an issue with your OS, session type (X11 or Wayland), Sky and Ollama versions, and the console output.

---

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md), [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) and [SECURITY.md](SECURITY.md). AI coding agents: [AGENTS.md](AGENTS.md). The repository is private for now and will open up at release (chapter 20). The ground rules:

- Code, comments and documentation are written in English.
- Rust code is `rustfmt`-formatted and `clippy`-clean (`-D warnings`).
- New behaviour comes with tests; providers get HTTP-level mock tests (see `crates/sky-providers/tests/ollama_http.rs`).
- No copied third-party code. Dependencies must have licenses compatible with MIT.
- A feature is marked *Done* only after it has been verified to work.

---

## License

[MIT](LICENSE) © 2026 Samuel Rabeder
