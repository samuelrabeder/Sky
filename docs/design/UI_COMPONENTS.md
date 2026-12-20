# UI components

Everything here is **isolated and presentational**: components take data and callbacks as props and never call the backend. They are verified in a lab with fixture data. None of them is wired into `App.tsx` yet (the core team owns it), so none of them is a shipped feature. Rule 1 of AGENTS.md applies: the table below says which surfaces mirror something the app does today and which are design previews of planned chapters.

## UI lab

`cd apps/desktop && npm run lab` serves `http://127.0.0.1:1430/lab.html`. It is a development tool built from `lab.html` with its own config (`vite.lab.config.ts`); the production build (`vite.config.ts`, input `index.html`) never includes it. Controls: surface, variant, theme (system/light/dark), frame (320×520, 420×560, 900×640, 1280×800) and zoom. The state is in the URL hash (`#/compact?variant=offline&theme=dark&frame=narrow`), which is what the tests use. `npm run lab:build` builds it to `dist-lab/` (git-ignored).

`harness.html` (same server) runs the **real, unmodified app** against a scripted fake backend for QA; see [TEST_MATRIX.md](../qa/TEST_MATRIX.md).

## Primitives (`src/ui`)

| Component | Notes |
|---|---|
| `Button` (primary, secondary, ghost, danger; sm, md) | `loading` keeps the button focusable (`aria-busy`, `aria-disabled`) and blocks clicks |
| `IconButton` | `label` required; used as `aria-label` and `title` |
| `TextField`, `TextArea` | label always present (`hideLabel` keeps it for screen readers), hint, inline error with `role="alert"` and `aria-invalid` |
| `SelectField` | native `<select>` (type-ahead, touch and AT behaviour for free) |
| `Switch` | `role="switch"`, Space/Enter, label and description wired |
| `Dropdown`, `ContextMenuArea` | menu pattern: Arrow keys wrap, Home/End, type-ahead, Esc returns focus, Tab closes; positioned by `placePopup` so it never leaves the window; context menu on right click, Menu key and Shift+F10 |
| `Tooltip` | on hover (400 ms) and keyboard focus, `aria-describedby`, Esc hides; never carries essential information |
| `Modal` | native `<dialog>` (focus handling, inert page, Esc); `blocking` for permission prompts; `data-autofocus` picks the safe default button |
| `Tabs`, `TabPanel` | roving tabindex, automatic activation, vertical or horizontal |
| `Banner` | info/warn/danger/ok with icon; danger is `role="alert"` |
| `Progress`, `Spinner`, `Skeleton`, `Badge`, `Kbd`, `EmptyState` | |

Pure logic with unit tests: `placement.ts` (popup placement and viewport clamping), `menuNav.ts` (wrap-around, disabled items, type-ahead), `contrast.ts` (WCAG ratio).

## Surfaces (`src/screens`)

Status: **Mirrors** = the app has a version of this today (the new component is a redesign, not wired in). **Preview** = backend not built; the UI shows a *Design preview* note and uses fixture data.

| Surface | Status | What it covers |
|---|---|---|
| Compact floating window | Mirrors | status dot, model selector, new chat/settings/hide, log, composer; variants: conversation, empty, thinking, streaming, offline, no model, loading, error, long message, huge code block, remote |
| Expanded chat | Preview (ch. 07 part 3) | conversation list + chat; the list collapses below 640 px *container* width |
| Chat history | Preview (ch. 07 part 3) | search, pinned first, per-row menu and context menu, truncated titles, empty state |
| Model selector | Mirrors | combobox with search, `aria-activedescendant`, grouped by provider, Cloud mark, capability badge |
| Provider settings | Mirrors | status per provider, write-only key field, HTTP warning, consent dialog naming the host, validation |
| Model library | Mirrors | installed/available, search, capability badges only from reported data, delete confirmation |
| Download manager | Preview | progress, pause/resume, queue, failure with retry, clear finished (the app can download and cancel today; pause and queue do not exist) |
| Voice mode | Preview (ch. 09) | level meter, listening states, microphone-denied state |
| Screen sharing | Preview (ch. 10) | explicit display choice, persistent "Sky can see …" indicator with one-click stop, password-field redaction switch |
| Agent activity | Preview (ch. 13) | step list with states, "needs your approval", always-enabled Stop all |
| Permission dialog | Preview (ch. 11) | blocking, risk level, exact target, Deny is the default focus, high risk offers no standing approval |
| Memory management | Preview (ch. 08) | on/off, search, delete one/all with confirmation |
| Keyboard shortcuts | Preview | grouped list; `ShortcutRecorder` requires a modifier |
| Hardware monitor | Preview (ch. 14) | CPU/RAM/VRAM meters with High/Critical labels, Sky's own usage |
| Settings | Mirrors | General/Chat/Privacy tabs, theme radio group, switches, shortcut recorder, reset |
| Onboarding | Mirrors (the app has a one-card welcome) | four steps, focus moves to each heading, Back and Skip always available |
| Update manager | Preview (ch. 19) | idle, available, downloading, ready, error; nothing downloads without a click |

Assistant replies in the lab are rendered by the app's own `components/Markdown.tsx` (safe renderer, ADR 0006), imported read-only. It still uses the old neutral palette classes; it adopts the tokens when the app does.

## Open: resource panel

The project plan asked for a resource panel (profiles Eco/Balanced/Performance/Custom, RAM/VRAM budgets, per-component usage, low-memory warnings) driven by `resources.*` events from a `sky-resources` crate. That crate and its event schema are not on `integration/v1` at the time of writing, so the panel was **not started**; inventing the event shape would be guesswork. The Hardware monitor above is the visual starting point.
