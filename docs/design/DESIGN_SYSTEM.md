# Design system

Status: **adopted by the app (Sky v6, V6-1).** `apps/desktop/src/styles.css` imports the tokens; components use token classes only. Primitives live in `apps/desktop/src/ui/` and are verified in the [UI lab](UI_COMPONENTS.md#ui-lab).

## Identity

Sky is a quiet tool that sits in a corner of the screen. The identity follows from that:

- **Ink, not colour.** The primary action is ink on paper (near-black on light, near-white on dark). The one accent, a deep sky blue, is reserved for focus, selection, progress and links, so it keeps its meaning.
- **Hairlines, not cards.** Structure comes from 1 px lines, spacing and type weight. Surfaces are flat. Only floating layers (menus, dialogs, tooltips) and the composer card have a shadow.
- **System type.** The platform UI font; no web font to load or to look foreign next to native windows.
- **No gradients, no glass in the window.** The only gradients are the skeleton shimmer (it stops under reduced motion) and, from V6-3, the blue glass Dot in its own window.
- **Remote is always visible.** Anything that sends data off the machine carries an amber **Cloud** mark. Amber is used for nothing else but warnings.

Design research notes (what was learned from which kind of product, without copying) are in [UX_IMPROVEMENTS.md](../qa/UX_IMPROVEMENTS.md#research-notes). No reference product's assets, colours or layouts are used.

## Tokens

Source: [`src/ui/tokens.css`](../../apps/desktop/src/ui/tokens.css). Tailwind class names in brackets.

| Role | Light | Dark | Use |
|---|---|---|---|
| canvas [`bg-canvas`] | `#ffffff` | `#171717` | window background |
| rail [`bg-rail`] | `#f7f7f7` | `#101010` | docked chat list, slide-over |
| surface [`bg-surface`] | `#ffffff` | `#212121` | composer card, inputs, menus |
| sunken [`bg-sunken`] | `#f1f3f6` | `#2a2c2f` | user message, code wells, chips |
| hover [`bg-hover`] | `rgb(21 37 77 / 5%)` | `rgb(255 255 255 / 5.5%)` | hover and pressed states |
| fg [`text-fg`] | `#19191b` | `#f4f4f5` | body text |
| muted [`text-muted`] | `#69696f` | `#afafb3` | secondary text |
| subtle [`text-subtle`] | `#6b6f78` | `#9a9ca3` | placeholders, hints (still 4.5:1) |
| line [`border-line`] | `#e2e2e5` | `#363638` | decorative separators |
| control [`border-control`] | `#8a8a90` | `#75757b` | outlines of inputs and buttons (3:1) |
| ink / ink-fg | `#111318` / `#ffffff` | `#f5f6f7` / `#121318` | primary button (Send, Stop) |
| accent / accent-fg / accent-soft | `#136cda` / `#fff` / `#edf4fe` | `#75bbff` / `#08243f` / `#172b40` | focus, selection, progress, the Sky dot |
| danger, warn, ok (+ `-soft`) | `#b42318`, `#8a5a00`, `#067647` | `#ff8a80`, `#f2c05c`, `#5fd3a1` | status text and tinted backgrounds |
| scrim | `rgb(18 25 40 / 33%)` | `rgb(0 0 0 / 55%)` | behind modal overlays |

Every text pair is checked for WCAG AA contrast (4.5:1) and every outline for 3:1 by `src/ui/tokens.test.ts` in both themes; the test also asserts that the explicit `.dark` block and the OS-dark media block stay identical. That test already caught a failing value (`subtle`, 4.45:1) while writing this system.

Components use these names only. There are no raw hex values and no `dark:` variants in `src/ui` or `src/screens`, so a theme switch is one class on `<html>`.

## Theme

Same mechanism as the app (`lib/theme.ts`): `<html class="dark">` forces dark, `class="light"` forces light, no class follows the OS (`prefers-color-scheme`). Verified in `e2e/lab/layout.spec.ts` (system follows the OS, a forced theme wins).

## Typography

System font stack (`ui-sans-serif`, SF, Segoe UI Variable, Inter, …). Monospace: `ui-monospace`, SF Mono, Cascadia Mono, Menlo, Consolas.

| Token | Size | Use |
|---|---|---|
| `text-2xs` | 11 px | meta, badges, hints |
| `text-xs` | 12 px | secondary text, buttons (small) |
| `text-sm` | 13 px | body in the compact window |
| `text-base` | 14 px | list titles, dialog title |
| `text-lg` / `text-xl` | 16 / 20 px | surface titles, onboarding |

Weights: 400 body, 500 labels and buttons, 600 titles. Numbers that change (tok/s, percentages, sizes) use `tabular-nums`.

## Spacing and shape

4 px grid (Tailwind spacing). Radii: 6 (chips, kbd), 8 (buttons, fields, menu items), 12 (cards), 22 (user message), 24 (dialogs, `rounded-dialog`), 29 (composer card, `rounded-card`), full (round buttons, dots, switches). Window padding 12 px, rows 8–12 px, section gap 16 px.

## Motion

| Name | Duration | Use |
|---|---|---|
| hover/press | 100 ms | colour only |
| pop | 120 ms ease-out | menu, dialog, new message (opacity + 2 px move) |
| skeleton | 1.4 s | loading placeholder |
| spinner | 0.8 s | operations of unknown length |

Under `prefers-reduced-motion: reduce` every animation is off and transitions are instant (tested). Nothing animates infinitely except the skeleton, the spinner and the streaming cursor, all of which are state indicators.

## Icons

24 px grid, 1.8 px round stroke, `currentColor`, drawn for Sky (`src/ui/icons.tsx`, 40 icons). Decorative by default (`aria-hidden`); an icon given an `aria-label` becomes an image with that name (tested through the Cloud mark in the model selector). Icon-only buttons always have a text label (`IconButton` requires `label`).

## Focus

One ring everywhere: 2 px accent outline, 2 px offset (`:focus-visible` only, so mouse clicks do not show it). It has 3:1 contrast against both canvases. In forced-colors mode the system `Highlight` colour is used.

## State colours are never alone

Error, warning, success and info banners each have an icon and a text; danger buttons say what they do; status dots have a text alternative; meters show the number and a "High"/"Critical" badge. Tested for the hardware meter.

## Rules for new components

1. Use the tokens; add a token (with a contrast test) rather than a hex value.
2. Every interactive element has an accessible name and a visible focus ring.
3. Anything that sends data away is marked Cloud.
4. A control that can fail has a visible failure state and a recovery action.
5. Designs for features whose backend does not exist yet say so in the UI (`PreviewNote`) and in the lab.
