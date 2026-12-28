# Testing

This document says how to run every check, what CI runs, and what can only be checked by hand. Current results are in [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md).

## Prerequisites

Rust (stable), Node.js 22 or newer, and on Linux the system libraries listed in the [README](../README.md#getting-started). The Tauri shell embeds `apps/desktop/dist`, so build the frontend once before running `cargo clippy` or `cargo test`:

```sh
cd apps/desktop
npm ci
npm run build
```

## Automated checks

Run from the repository root unless noted.

| Check | Command | What it covers |
|---|---|---|
| Rust formatting | `cargo fmt --all --check` | `rustfmt` style |
| Rust lints | `cargo clippy --workspace --all-targets -- -D warnings` | Clippy with warnings as errors |
| Rust tests | `cargo test --workspace` | Unit tests (decoders, parsing, presets, retry, provider config, keyring store with an in-memory fake, settings side effects with a fake `Effects`, SQLite migrations and recovery in `sky-store`) and HTTP-level tests with `wiremock` per protocol (`ollama_http`, `ollama_manage`, `openai_compat_http`, `anthropic_http`, `gemini_http`) |
| Frontend type check | `cd apps/desktop && npm run typecheck` | TypeScript |
| Frontend lint | `cd apps/desktop && npm run lint` | ESLint |
| Frontend tests | `cd apps/desktop && npm test` | Vitest: conversation reducer and history, shortcut formatting |
| Frontend build | `cd apps/desktop && npm run build` | Type check plus Vite production build |
| Desktop build | `cd apps/desktop && npx tauri build --no-bundle` | Compiles the whole app; does not create installers |

Unit tests never need a real Ollama server.

## Live Ollama test

An opt-in integration test against a real server. It is skipped (and reports success) when `SKY_OLLAMA_LIVE_MODEL` is not set, so a green `cargo test` does not prove the live path works; set the variable to run it.

```sh
ollama serve &                       # if not already running
ollama pull <a-small-model>
SKY_OLLAMA_LIVE_MODEL=<a-small-model> cargo test -p sky-providers --test ollama_live
```

The same for a llama.cpp server with a model that can call tools:

```sh
llama-server -m model.gguf --port 8099 --jinja
SKY_LLAMA_CPP_LIVE_URL=http://127.0.0.1:8099/v1 cargo test -p sky-providers --test llama_cpp_live
```

`SKY_OLLAMA_URL` points the test at a server other than `http://127.0.0.1:11434`. The tests check status, that the model appears in the list, a streamed chat with at least one delta ending in `Done`, and that an unknown model yields `modelNotFound`.

## What CI runs

[`.github/workflows/ci.yml`](../.github/workflows/ci.yml) runs on pushes to `main` and on pull requests. Linux jobs passed on commit `a39b6a2`. Since about 2026-12-19 19:50 UTC GitHub Actions has been blocked by an account billing issue, so later commits have no CI result and the Windows and macOS jobs have not started. Phase 0 was checked locally only (see [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md)).

- **Lint and unit tests** (Ubuntu 24.04): frontend build, `cargo fmt --check`, `cargo clippy -D warnings`, `npm run typecheck`, `npm run lint`, `npm test`.
- **Dependency audit:** `cargo audit` (RustSec advisory database) and `npm audit --audit-level=high`.
- **Integration tests (real Ollama):** downloads a pinned Ollama release, generates a tiny random-weight GGUF with [`scripts/ci/make_test_model.py`](../scripts/ci/make_test_model.py), registers it with [`scripts/ci/Modelfile`](../scripts/ci/Modelfile) and runs the live provider tests against the real server. The model's output is meaningless by design; the job checks the protocol path (status, model list, streaming, done event, unknown-model error), not answer quality.
- **Build matrix:** `linux-x64`, `windows-x64`, `macos-arm64`, `macos-x64`. Each installs dependencies, builds the frontend and builds the desktop app (`tauri build --no-bundle`); all except `macos-x64` also run `cargo test --workspace`. `macos-x64` is cross-compiled from Apple Silicon and is not run.

CI does not start the app and does not exercise the tray, hotkey or window behaviour.

### Reproducing the integration job locally

```sh
pip install gguf numpy
python scripts/ci/make_test_model.py scripts/ci/model.gguf
(cd scripts/ci && ollama create sky-ci -f Modelfile)
SKY_OLLAMA_LIVE_MODEL=sky-ci:latest cargo test -p sky-providers --test ollama_live
```

## Manual checks

These need a human or a desktop session and are not automated:

| Area | How |
|---|---|
| Window | Start with `npm run tauri dev` (in `apps/desktop`) or the built binary. A 420×560 frameless window appears. |
| Hotkey | `Ctrl+Shift+Space` (`Cmd+Shift+Space` on macOS) shows and focuses the window, and hides it when focused. Not available on Wayland. |
| `Esc` | Hides the window. |
| Streaming chat | With Ollama running and a model installed, send a message: the reply streams, tokens per second appears at the end. |
| Stop | Press Stop while a reply streams: output stops and the turn shows "Stopped". |
| Ollama down | Stop Ollama: the empty state says Ollama is not running; Retry works after starting it. |
| No models | With no models installed: the empty state shows how to pull one. |
| Tray | Click the icon (toggle); menu items **Show / Hide Sky**, **Stop all generation**, **Quit Sky**. Needs a status-notifier host on Linux. |
| Theme | Switch the OS between light and dark; Sky follows. |
| Platforms | Repeat on every platform Sky claims to support. |

### Headless smoke test on Linux

The app can run under Xvfb (for example `xvfb-run`), which was used for the Linux/X11 verification. There is no tray host there, so tray interaction cannot be checked, and there is no Wayland.

## Reporting results

When you report a check, give the command, the platform and the real outcome. If a check was skipped or could not run, say so. Record verified results and untested platforms in DEVELOPMENT_STATUS.md.

## UI lab and end-to-end tests

`npm run lab` (in `apps/desktop`) serves isolated UI surfaces on fixture data; `npm run e2e` runs the Playwright suites against the lab and against the real app with a fake backend (`harness.html`). Details, results and gaps: [qa/TEST_MATRIX.md](qa/TEST_MATRIX.md); design system: [design/DESIGN_SYSTEM.md](design/DESIGN_SYSTEM.md). CI job: `.github/workflows/ui.yml`.
