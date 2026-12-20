# App QA findings (real UI, Chromium)

Scope: the real, unmodified `apps/desktop/src/App.tsx` and `src/components/*`, rendered in Chromium (Playwright 1.63)
against a scripted fake backend (`apps/desktop/src/lab/harness/backend.ts`, entry `apps/desktop/harness.html`). The fake
backend implements the IPC commands of `src-tauri/src/commands.rs` and delivers chat events through the real `Channel`
class (`{ index, message }` via `runCallback`), the way the Rust side does.

Run: `cd apps/desktop && npx playwright test e2e/app` (screenshots: `SKY_QA_SCREENSHOTS=1 npx playwright test e2e/app/screenshots.spec.ts`).

Not covered: the Tauri WebViews (WebView2, WKWebView, WebKitGTK), the real Rust backend, native window behaviour (hide,
always-on-top, global shortcut, tray), screen readers (only axe-core rules and ARIA roles were checked), real clipboard
integration of the WebViews, IME input, and hidden-window streaming (no `requestAnimationFrame` in a hidden window).

Every finding below was confirmed by reading the code and by observing it in the browser; each has a Playwright test that is
marked `test.fail()` until it is fixed (remove the mark when fixing, so the test guards the fix).

## APP-001 — Stop drops keyboard focus to the page

- **Priority:** P2
- **Test:** `e2e/app/keyboard.spec.ts` › "after Stop the keyboard focus stays in the composer area"
- **Steps to reproduce:** send a message; while the reply streams, Tab from the (empty) composer to **Stop** and press
  Enter (clicking Stop with the mouse behaves the same).
- **Expected:** focus stays in the composer area (on the composer or the Send button), so the user can type the next
  message or keep navigating from there.
- **Actual:** `document.activeElement` is `<body>`. Typing goes nowhere; the next Tab starts at the top of the window.
  If the composer already contains text, focus survives (the test "after Stop with text in the composer…" passes), which
  narrows down the cause.
- **Suspected cause:** `src/components/Composer.tsx:126-131`. Stop and Send are the same `RoundButton` at the same
  position, so React keeps the focused `<button>` and only relabels it; with an empty composer it becomes
  `disabled={!canSend}`, and a disabled button loses focus.
- **Suggested fix:** when `busy` changes from true to false and the button had focus, move focus to the textarea (e.g. an
  effect on `busy` in `Composer`), or keep the Send button focusable with `aria-disabled` instead of `disabled`.

## APP-002 — "Start a new chat" (context-length error) drops keyboard focus to the page

- **Priority:** P2
- **Test:** `e2e/app/keyboard.spec.ts` › "after Start a new chat the keyboard focus is not lost"
- **Steps to reproduce:** get a `contextLength` error on a reply; focus **Start a new chat** and press Enter.
- **Expected:** focus moves to the composer (the obvious next step is to type the message again).
- **Actual:** the conversation is cleared and `document.activeElement` is `<body>`.
- **Suspected cause:** the button lives in the message list (`src/components/MessageList.tsx:196-201`), which unmounts;
  `newChat` in `src/App.tsx:602-608` does not move focus (unlike `regenerate`, which bumps `focusNonce`).
- **Suggested fix:** in `newChat`, `setFocusNonce((n) => n + 1)` so the composer takes focus (the title-bar "New chat"
  button would then also hand focus to the composer, which is consistent).

## APP-003 — Streaming cursor keeps pulsing with "reduce motion"

- **Priority:** P3
- **Test:** `e2e/app/layout.spec.ts` › "reduced motion: the streaming cursor does not keep pulsing"
- **Steps to reproduce:** emulate `prefers-reduced-motion: reduce`; send a message and watch the reply while it streams.
- **Expected:** no repeating animation, like the message entry animation, which the app turns off under reduced motion.
- **Actual:** the cursor after the streamed text has `animation-name: pulse` (infinite, 2 s).
- **Suspected cause:** `src/components/MessageList.tsx:187` uses `animate-pulse` unconditionally; `src/styles.css:70-74`
  only disables `.animate-in`.
- **Suggested fix:** use `motion-safe:animate-pulse` (Tailwind variant) on the cursor.

## APP-004 — Provider status dot is squeezed into an oval in a tight title bar

- **Priority:** P3
- **Test:** `e2e/app/layout.spec.ts` › "the status dot stays round at 320px wide…" and "…at 420px wide and 200% zoom"
- **Steps to reproduce:** open the app at 320 px width, or at 420 px with 200% zoom.
- **Expected:** an 8×8 (CSS px) round dot.
- **Actual:** 7.06×8 px at 320 px wide; at 200% zoom 6.1×16 viewport px (a thin oval).
- **Suspected cause:** `src/components/TitleBar.tsx:61`: the dot is a flex item with `size-2` but no `shrink-0`, so it
  shrinks with the truncating model picker.
- **Suggested fix:** add `shrink-0` to the dot's class list.

## APP-005 — Outer borders of Markdown tables are clipped

- **Priority:** P3
- **Test:** `e2e/app/layout.spec.ts` › "a Markdown table shows all four outer borders…"
- **Steps to reproduce:** get a reply with a GFM table (see `docs/assets/qa/app-chat-streamed-*.png`).
- **Expected:** a complete grid.
- **Actual:** the top, left and bottom outer borders are missing or much fainter than the inner lines; the right border
  shows only because the wrapper is wider than the table.
- **Suspected cause:** `src/components/Markdown.tsx:103-108`: with `border-collapse`, half of each outer border lies
  outside the `<table>` box, and the `overflow-x-auto` wrapper (which also clips vertically) cuts that half off.
- **Suggested fix:** give the wrapper `p-px`, or use `border-separate border-spacing-0` with borders on the cells.

## Notes (not app bugs)

- `@axe-core/playwright@4.14.1` brings its own `playwright-core@1.66.1` next to `@playwright/test@1.63.0`; its `Page`
  type does not match, so `e2e/app/a11y.spec.ts` casts once. Aligning the versions would remove the cast and a duplicate
  dependency.
- The `rollupOptions` deprecation in `vite.lab.config.ts` reported by the QA run was fixed (`rolldownOptions`), and `e2e`, `playwright.config.ts` and `vite.lab.config.ts` are now part of `tsconfig.json` so ESLint can parse them.

## Verified OK

All in Chromium against the fake backend, at 420×560 unless noted.

- Streaming: deltas render as Markdown (headings, bold, inline code, lists), `aria-busy` on the log while streaming,
  Stop replaces Send, tok/s from usage, "Response complete." status; the `chat` request carries the selected model and only
  `{ role, content }` messages; the system prompt is sent first.
- Stop: `cancel_chat` is called once with the running request id; the turn shows "Stopped" (also before the first
  token, with Copy disabled); the partial answer is not sent back, the question is merged into the next one.
- Errors: `modelNotFound` text on the turn and a provider re-check; `contextLength` offers "Start a new chat", which
  clears the conversation; `rateLimited` with `retryAfterMs` adds "Retry in 3 s."; an error mid-stream keeps the partial
  text, shows the error, and Regenerate resends the same question.
- Regenerate replaces the last reply, sends identical history with a new request id, and focuses the composer. Edit puts
  the last message into the composer, Esc cancels it and restores the draft (without hiding the window), sending replaces
  the message and the reply after it.
- Remote provider: "Cloud" badge on the picker trigger, in the picker list and on each reply; accessible name ends with
  "remote provider"; placeholder "Message Sky… (sent to OpenAI)"; redaction notice "2 values were removed before sending
  (API key, password)". Switching to a remote provider with a conversation asks first (focus on Cancel, Esc cancels only
  the confirmation) and starts a new chat whose request contains only the new message.
- Markdown safety: `<script>`, `<img onerror>`, raw `<a>`, `<iframe>`, `javascript:` links, image syntax and autolinks
  render as text; no `a`, `img`, `script` or `iframe` element is created, no request to the URLs is made, no dialog opens.
- Very long content: a 5,000-line code block with a 400-character line scrolls inside its own block; the conversation and
  the page do not scroll sideways; the composer stays on screen and usable; "Copy ts code" copies exactly the 5,000 lines.
  A 3,000-character message without spaces wraps. A message that cannot fit the context window is refused with a notice and
  stays in the composer. Copy reply copies the Markdown source and resets after 1.5 s.
- Auto-scroll follows a streaming reply and stops following when the user scrolls up.
- Keyboard: Enter sends, Shift+Enter inserts a line break, blank text sends nothing, Esc hides the window
  (`plugin:window|hide`); tab order is title bar → Edit → Copy → Regenerate → composer → Send; every control in that order
  shows a focus ring. Settings opens with Enter (heading focused), tabs work with arrows/End, Esc closes it without hiding
  and returns focus to the composer. The model picker opens with Enter, focuses the checked radio, arrow keys change the
  model, Enter closes and returns focus to the trigger, Esc closes without hiding. Picker, Settings, New chat and Edit are
  disabled while a reply streams.
- States: Ollama not running (endpoint, reason, Retry recovers), no models (`ollama pull` hint, composer disabled), no
  provider ("Open Settings" opens the Providers tab), provider lost mid-chat (banner with reason and Retry, recovers),
  offline flip where every listing fails and then recovers (also mid-chat), settings that fail to load, startup warnings,
  shortcut not registered, first-run welcome dismissed for good after the first reply.
- Layout at 320×400, 360×480, 420×560, 600×500 and 900×700 and at 200% CSS zoom: no sideways scrolling; composer, Send/Stop,
  title-bar buttons, the picker panel and the settings tabs stay fully inside the window, including with a 20-line draft.
- Themes: "system" follows the emulated light/dark colour scheme; "light" wins over a dark OS and switching to "Dark" in
  Settings applies at once. Reduced motion turns off the message entry animation.
- axe-core (WCAG 2.0/2.1 A and AA, 2.2 AA rules): no violations in light or dark for the chat with a Markdown reply and an
  error, the unavailable-provider empty state, all three Settings sections, and the open model picker with a remote
  provider.
