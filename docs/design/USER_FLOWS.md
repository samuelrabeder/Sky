# User flows

Flows marked *app* exist in the running app today (verified in `e2e/app` against a fake backend, Chromium only). Flows marked *design* are specified by the lab surfaces and tested there, but their backend does not exist.

## 1. Summon, ask, dismiss (app)

1. Global shortcut (default `Ctrl+Shift+Space`, `Cmd+Shift+Space` on macOS) shows and focuses Sky; the composer has focus.
2. Type, `Enter` sends (`Shift+Enter` = new line). The reply streams; **Stop** replaces Send.
3. `Esc` hides the window (the same shortcut also hides it).

Failure paths: provider not running (banner with the endpoint, Retry); no model installed (hint, composer disabled); error with a code (not found, rate limit, context too long with "Start a new chat"); stream interrupted (partial text kept, Regenerate).

Known gap: after Stop or "Start a new chat" keyboard focus falls to the page ([APP-001/002](../qa/BUG_REPORT.md)).

## 2. Switch model or provider (app, redesigned in the lab)

Open the selector, type to filter, arrows to move, Enter to pick, Esc to close (focus returns to the trigger). A remote model carries the Cloud mark. Switching to a remote provider with a running conversation asks first and starts a new chat, so a local conversation is never silently sent to a cloud service. There is no automatic fallback from local to cloud.

## 3. Add a remote provider (app, redesigned in the lab)

Name + address (inline validation) → plain-HTTP warning if the host is not local → *Add* opens a consent dialog naming the host → key field (write-only; stored in the system keychain, never shown again).

## 4. Manage models (app, redesigned in the lab)

Library (installed / available, search) → Download (progress, cancel) → Delete asks for confirmation. Capabilities are shown only when the server reported them.

## 5. First run (app, redesigned in the lab)

Welcome → detected provider and models (or "none found", skippable) → shortcut → privacy summary. Skip is always available; focus moves to each new heading.

## 6. Conversations (design, ch. 07 part 3)

Search, pin, rename, export as Markdown, delete from the row menu or by right click / Menu key / Shift+F10.

## 7. Permission request (design, ch. 11)

A blocking dialog states what will happen, the exact target and the risk. **Deny** has focus; Esc and click-away do nothing. "Always allow" is not offered for high-risk actions. **Stop all** in Agent activity is always enabled while anything runs.

## 8. Screen sharing (design, ch. 10)

Nothing is shared until a display is chosen and *Start sharing* is pressed. While sharing, an alert-coloured indicator names the display and offers *Stop sharing*; the choice is locked.

## 9. Voice (design, ch. 09)

Tap or hold Space to talk; without microphone permission the control is disabled and the reason is shown with what to do.

## 10. Updates (design, ch. 19)

Check → available (release notes) → download on click → *Restart to update*. Errors keep the app usable and offer a retry.
