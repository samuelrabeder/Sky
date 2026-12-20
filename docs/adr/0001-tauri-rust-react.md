# ADR 0001: Tauri 2, Rust and React

**Status:** Accepted

## Context
Sky needs a small, always-available desktop window on Windows, macOS and Linux, deep OS integration (tray, global shortcuts, accessibility, screen capture), and low resource use.

## Decision
Rust for the core and OS integration, Tauri 2 as the shell using the system WebView, React + TypeScript + Tailwind CSS for the UI.

## Consequences
- Small binaries and memory footprint; no bundled browser engine.
- Native APIs are reachable from Rust without a separate helper process.
- Rendering differs slightly between WebView2, WKWebView and WebKitGTK; UI must be tested per platform.
- Linux builds depend on WebKitGTK 4.1 system libraries.

## Alternatives
- **Electron:** mature, but large binaries and memory use.
- **Native UI per platform:** best fit per OS, triple UI effort.
- **Rust-native GUI (egui, iced):** single language, weaker text input/IME and accessibility today.
