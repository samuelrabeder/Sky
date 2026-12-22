# UX improvements

Recommendations ranked by value for effort. Not implemented unless stated. "Needs core" means it touches files the core team owns (`App.tsx`, `components/*`).

## Research notes

Desk review of interaction patterns (no product was run side by side, no assets or layouts copied). What each family teaches Sky:

| Family | Takeaway for Sky |
|---|---|
| Local model runners (Ollama, LM Studio) | Show what is installed and what runs; make download progress and failure visible; do not hide the model name. |
| Chat assistants on the desktop (ChatGPT and similar) | The composer is the product; conversation list is secondary and collapsible; streaming must never steal scroll. |
| Launchers and command palettes (Raycast, Linear) | Keyboard first: one shortcut summons, Esc dismisses, everything reachable without a mouse, quiet hairline UI. |
| Answer engines (Perplexity) | Provenance must be visible; for Sky that is the Cloud mark and the redaction notice. |
| Native macOS and Windows Fluent apps | Follow platform conventions for menus, focus, font and Esc; avoid a custom look for standard controls (hence a native `<select>` and `<dialog>`). |
| Screen-aware assistants (OpenAI Skydive as concept) | A persistent, unmissable "what can it see / what is it doing" indicator with a one-click stop. |

## Adoption

1. **Import `ui/tokens.css`** in `styles.css` (one line, after Tailwind). The app's `ring-accent` classes then pick up the new accent. Needs core. *Value: high, effort: low.* *Done.*
2. **Replace the model picker** with `ModelSelector`: type-to-filter, grouped by provider, Cloud mark; the current native-select-in-title-bar has no search and a known missing focus trap. Needs core.
   *State 2026-12-21: not adopted.* The app replaced the native select with its own `ModelPicker` (provider and model radio groups, Cloud mark, tested in e2e). What `ModelSelector` would still add is type-to-filter for long local model lists; that goes into `ModelPicker` after the RC rather than swapping a tested control during the freeze. `ModelSelector` stays in the lab.
3. **Swap `Composer`, `MessageList` actions and `TitleBar` buttons** for `IconButton`/`Tooltip` (also fixes APP-004 by construction). Needs core.
4. **Adopt `Modal` for the remote-provider consent and the provider switch confirmation**, which makes both blocking, focus-safe and testable the same way as permission prompts.
   *State 2026-12-21: not adopted.* Remote-provider consent is now asked again in a native OS dialog from Rust (R-08), so the WebView confirmation is no longer the security boundary. The settings dialog, history slide-over and permission prompt have their own tested focus handling. `Modal` also has a hard-coded English "Close" label and would need the i18n catalogue first (V6-2). Re-evaluate after the RC.

## Fixes for open defects

APP-001 to APP-005 in [BUG_REPORT.md](BUG_REPORT.md): all fixed in a39b6a2.

## Candidate improvements

| # | Idea | Why | Effort |
|---|---|---|---|
| 1 | Text label next to the cloud icon in the model list ("Cloud"), not only the icon | the icon's accessible name exists, sighted users rely on an amber outline only | S |
| 2 | Keep the draft per conversation | switching or "New chat" currently starts empty | S |
| 3 | Resize-to-content for the compact window (chapter 03 open item) | an empty window is 560 px tall for one line | M, needs shell |
| 4 | Restore window position per monitor and clamp when a monitor disappears | multi-monitor loss would leave Sky off-screen; algorithm is `placePopup`-style clamping to the union of monitor rects | M, needs shell |
| 5 | "Jump to latest" chip when the user scrolls up during streaming | the app stops following (verified) but gives no way back except scrolling | S |
| 6 | Show the effective `num_ctx` next to the model | already a known risk in DEVELOPMENT_STATUS | M, needs backend |
| 7 | Undo for "Delete model" and "Delete conversation" instead of only confirmation | confirmation fatigue; but model files are large, so confirmation stays for models | M |
| 8 | Double-click on the title bar to maximise (currently nothing) | known gap | S, capability change needs an ADR |
| 9 | Streaming cursor: replace the pulse by a static bar under reduced motion | APP-003 | S |
| 10 | Pre-flight "this will send N attachments to <host>" line on the composer for cloud providers | makes the privacy boundary visible at the moment of sending | S |

## Things to leave alone

- No sound, no confetti, no onboarding tour: the first-run card and the four-step flow are enough.
- No telemetry-driven UX tuning (project rule); improvements come from tests and user reports.
