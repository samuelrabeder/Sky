# Bug report

Priorities: **P0** data loss/security, **P1** feature unusable, **P2** noticeable defect with workaround, **P3** cosmetic or edge case.

## Open defects in the current app (found by running the real UI)

Full reproduction steps, expected/actual, suspected cause with file and line, and suggested fix: [FINDINGS_APP.md](FINDINGS_APP.md). Each has a Playwright test marked `test.fail()`; remove the mark when fixing, so the test guards the fix. The files are owned by the core team; they were **not** changed here.

| ID | Prio | Title | Fix in one line |
|---|---|---|---|
| APP-001 | P2 | **Fixed (a39b6a2)** · Stop drops keyboard focus to the page when the composer is empty | focus the textarea when `busy` ends, or use `aria-disabled` instead of `disabled` on Send (`Composer.tsx:126-131`) |
| APP-002 | P2 | **Fixed (a39b6a2)** · "Start a new chat" after a context-length error drops focus | bump `focusNonce` in `newChat` (`App.tsx:602-608`) |
| APP-003 | P3 | **Fixed (a39b6a2)** · Streaming cursor keeps pulsing with reduced motion | `motion-safe:animate-pulse` (`MessageList.tsx:187`) |
| APP-004 | P3 | **Fixed (a39b6a2)** · Provider status dot becomes an oval in a tight title bar | add `shrink-0` (`TitleBar.tsx:61`) |
| APP-005 | P3 | **Fixed (a39b6a2)** · Outer borders of Markdown tables are clipped | `p-px` on the scroll wrapper (`Markdown.tsx:103-108`) |

Also noted for the core team, not reproduced as bugs: the model picker still has no focus trap (already listed in `DEVELOPMENT_STATUS.md`), and the existing control outlines (`border-black/10`) are below the 3:1 non-text contrast guideline.

## Defects found and fixed while building the new components

These never shipped; they are listed because the tests that found them stay as regression guards.

| ID | Prio | Found by | Defect | Fix |
|---|---|---|---|---|
| UI-001 | P2 | `tokens.test.ts` | `subtle` text colour had 4.45:1 on white (AA needs 4.5:1) | `#6f7889` → `#667082` |
| UI-002 | P2 | `keyboard.spec.ts` (Cloud mark not found by role) | `icon()` always set `aria-hidden`, so an `aria-label` on an icon was ignored and the Cloud mark was invisible to assistive technology | a labelled icon becomes `role="img"` without `aria-hidden` |
| UI-003 | P2 | screenshot + `keyboard.spec.ts` | the permission dialog opened with focus on "Always allow this" (native `showModal` focuses the first control), the weakest default for a security prompt | `Modal` focuses `[data-autofocus]`; Deny carries it; tested |
| UI-004 | P3 | `surfaces.spec.ts` (axe `aria-prohibited-attr`) | voice transcript was a `<p aria-label>` | `role="log"` region |
| UI-005 | P3 | `keyboard.spec.ts` | each history row had two tab stops (the context-menu region and the button inside it) | `ContextMenuArea focusable={false}`: the key press bubbles from the button |
| UI-006 | P3 | `layout.spec.ts` | the expanded chat used a viewport media query, so inside a narrow frame (or any embedded pane) the conversation list never collapsed | container queries (`@min-[640px]`) |
| UI-007 | P3 | `vite.lab.config.ts` lint | deprecated `rollupOptions` under Vite 8 | `rolldownOptions` |

## Test-suite limitations that look like bugs but are not

- axe does not report an element that the frame clips (`overflow: hidden`), so the "axe really catches contrast" sanity test inserts its pale element into the visible area rather than at the end of the frame.
- The lab frame is not the window: a modal dialog is placed by the browser's top layer, so in the lab it can extend past the frame. `layout.spec.ts` tests dialogs against real viewport sizes instead.
- CSS `zoom` does not change `vw` units, so it is not a faithful stand-in for browser zoom; dialog tests shrink the viewport (what browser zoom does) instead. Content tests use CSS `zoom` on the frame.
