# Test matrix

Three levels, kept apart on purpose: **implemented** (code exists), **compiled/built** (it builds), **run** (executed, with the result). A cell says *not tested* when nothing was executed. Results are from 2026-12-19 on the machine named in each row; nothing here is inferred from another platform.

## Automated suites

| Suite | Command (in `apps/desktop`) | What it covers | Result |
|---|---|---|---|
| Vitest unit | `npm test` | app logic (conversation, settings, shortcut, markdown, …) plus `src/ui`: token contrast and theme parity, popup placement, menu navigation | 422 pass (31 files) at the last full run |
| Type check, lint | `npm run typecheck`, `npm run lint` | strict TS, ESLint incl. `e2e/` and lab | pass |
| Production build | `npm run build` | `index.html` entry only (lab excluded) | pass |
| Lab build | `npm run lab:build` | `lab.html` | pass |
| Playwright, UI lab | `npm run e2e` (`e2e/lab`, `e2e/smoke`) | every surface × variant × theme (92) for render errors, overflow and axe; keyboard and interaction behaviour (31); window sizes, zoom, content stress, themes, reduced motion, forced colours, device scale factor 1/1.5/2/3 (16 test bodies, 59 runs) | pass |
| Playwright, real app | `npm run e2e` (`e2e/app`) | the unmodified `App.tsx` against a scripted fake IPC backend: streaming, Stop, error codes, abort mid-stream, regenerate/edit, Markdown safety, redaction, long content, offline flip, keyboard, layout, axe | pass; the former `test.fail()` guards for APP-001…005 are regular tests since the fixes in a39b6a2 |
| Screenshots of the real app | `SKY_QA_SCREENSHOTS=1 npx playwright test e2e/app/screenshots.spec.ts` | rewrites `docs/assets/qa/*.png` | skipped by default (it overwrites tracked files) |

Last full Playwright run: 246 tests, 242 passed (including the 5 expected failures), 4 skipped (the screenshot opt-in), ~1.8 min. CI job `UI quality` (`.github/workflows/ui.yml`) runs the same command; **it has not run on GitHub yet**.

There is no pixel-diff regression suite: screenshot baselines depend on the platform's font rendering, and none were committed. Regressions are caught by assertions on behaviour, geometry and computed style instead.

## Areas of the brief

| Area | Level reached | Evidence / gap |
|---|---|---|
| Buttons | run (lab and app, Chromium) | the interactive controls of the lab surfaces are driven in `keyboard.spec.ts` (not every single button; no generic click-everything test exists); the app's buttons in `e2e/app/chat.spec.ts` and `keyboard.spec.ts` |
| Navigation | run | tabs, menus, selector, onboarding steps, settings open/close |
| Keyboard | run | Enter/Shift+Enter/Esc, arrows, Home/End, type-ahead, Shift+F10, focus return, tab order |
| Window sizes | run | lab frames 320/420/900/1280 wide; app windows 320×400 … 900×700 |
| Window positions, multi-monitor | **not tested** | belongs to the Rust shell; chapter 03 "position restore" is open; see UX idea 4 |
| DPI scaling | run (Chromium emulation) | device scale factor 1, 1.5, 2, 3 and 125–200 % zoom; real OS scaling not tested |
| Long messages, large code blocks, Markdown | run | 3,000–5,000-character lines, 200- and 5,000-line code blocks, tables, unsafe HTML/links/images as text |
| Images and attachments | **not tested** | chapter 07 part 2 is not built; no attach control exists in the lab either |
| Streaming abort, provider switch, network loss, offline | run against the fake backend | Stop, error mid-stream, provider vanishes mid-chat, every call failing then recovering; real network failures and real providers not tested |
| Missing permissions | design only | permission/microphone/screen states exist as lab variants; no OS permission API is involved |
| Accessibility | partly run | see [ACCESSIBILITY.md](../design/ACCESSIBILITY.md); no screen reader |

## Platform matrix

| Platform | Implemented | Built | UI run (this work) |
|---|---|---|---|
| Linux x64, X11 (Chromium via Playwright) | yes | yes (Vite) | **yes**, all suites above |
| Linux x64, X11, real Tauri window (WebKitGTK) | yes | covered by core CI | not by this work (core team ran the app under Xvfb) |
| Linux Wayland | yes | yes | not tested |
| Windows 10/11 (WebView2) | yes | core CI builds the shell | not tested |
| macOS Intel / Apple Silicon (WKWebView) | yes | core CI builds the shell | not tested |
| ARM64 (any OS) | yes | macOS arm64 builds in core CI | not tested |

The lab and the fake-backend tests need only Chromium and are platform independent *in principle*; they were executed on Linux x64 only. WebKit-specific behaviour (`<dialog>` focus, `color-mix`, container queries on older WKWebView) is unverified and is the main risk of adopting the new components; Playwright's WebKit build could be added to the CI job as a cheap proxy for WKWebView/WebKitGTK.

## How to reproduce

```sh
cd apps/desktop
npm ci
npx playwright install chromium        # or set SKY_CHROMIUM to a Chromium binary
npm test && npm run lint && npm run typecheck && npm run build
npm run e2e                            # starts the lab server itself (port 1430)
npm run lab                            # browse the surfaces by hand
```
