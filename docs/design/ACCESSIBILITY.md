# Accessibility

Target: WCAG 2.2 AA for everything in `src/ui` and `src/screens`, and for the app's existing screens as far as they are tested.

## What is checked automatically

| Check | Where | Result (2026-12-19, Chromium on Linux) |
|---|---|---|
| Text contrast ≥ 4.5:1 and outline contrast ≥ 3:1 for every token pair, both themes | `src/ui/tokens.test.ts` (Vitest) | pass |
| axe-core (WCAG 2.0/2.1 A and AA, 2.2 AA) on every lab surface × variant × light/dark | `e2e/lab/surfaces.spec.ts` (92 combinations) | pass |
| axe-core on the **real app**: chat with Markdown and error, unavailable provider, the three Settings sections, the open model picker, light and dark | `e2e/app/a11y.spec.ts` | pass |
| The axe check itself catches a nameless button and low contrast (guards against a silently broken scan) | `e2e/lab/keyboard.spec.ts` | pass |
| Keyboard operation (see below) | `e2e/lab/keyboard.spec.ts`, `e2e/app/keyboard.spec.ts` | pass, except APP-001/002 |
| Reduced motion, forced colours, zoom, small windows | `e2e/lab/layout.spec.ts`, `e2e/app/layout.spec.ts` | pass, except APP-003/004 |

axe finds roughly a third of accessibility problems. A pass is not a claim of conformance.

## Not tested

- **Screen readers** (NVDA, JAWS, Narrator, VoiceOver, Orca): no run. Roles, names and live regions are checked by structure only.
- **WebView2, WKWebView, WebKitGTK**: the tests run in Chromium. Native `<dialog>` focus behaviour in particular differs per engine.
- **Windows High Contrast / macOS Increase Contrast** on real systems: only Chromium's `forced-colors` emulation was checked (focus outline stays visible).
- **IME composition** in the real composer: the code ignores Enter during composition (as the app does); no automated IME test.
- **Touch targets**: controls are 28–32 px; the 44 px mobile guideline is not applied (desktop app).

## Patterns and guarantees

**Keyboard.** Every control is reachable with Tab in reading order; no positive `tabindex`. Menus, tabs, combobox and radio groups follow the WAI-ARIA authoring patterns (arrow keys, Home/End, Esc, type-ahead). Esc closes the innermost layer only (menu, tooltip, dialog, then the window). A menu or dialog returns focus to what opened it.

**Focus.** One visible ring (2 px accent, 2 px offset) on every focusable element; a test walks the Tab order of Settings and checks an outline or shadow on each stop.

**Dialogs.** Native `<dialog>` with `showModal()`: the page behind is inert. Chromium lets Tab leave a modal dialog to the browser UI rather than wrapping inside it; focus never lands on the inert page (tested). Permission prompts are `blocking`: Esc and clicking the backdrop do nothing, and focus starts on **Deny**.

**Names.** Icon-only buttons require a label; inputs always have a label (hidden visually when the design needs it); status dots and Cloud marks have text alternatives; the conversation is a `role="log"` that is `aria-live="off"` while streaming and announces "Response complete." afterwards.

**Not colour alone.** Banners and badges carry icon + text; meters show numbers and High/Critical.

**Motion.** All animation stops under `prefers-reduced-motion` (tested for the lab; the app's streaming cursor still pulses, APP-003).

**Zoom and reflow.** No horizontal scrolling at 320 px wide and at 200 % zoom in the app and the lab surfaces tested; dialogs fit a 420×560 window at 200 %.

## Known accessibility defects

See [BUG_REPORT.md](../qa/BUG_REPORT.md): APP-001 and APP-002 (focus lost to `<body>`), APP-003 (cursor ignores reduced motion), APP-004 (status dot squeezed at 200 % zoom). Control outlines in the *current* app use `border-black/10`, which is below the 3:1 non-text contrast guideline; the new `control` token fixes this once adopted.
