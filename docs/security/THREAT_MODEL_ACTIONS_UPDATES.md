# Threat model: actions on the desktop, and updates

Status: 2026-12-22. Extends [THREAT_MODEL.md](THREAT_MODEL.md), whose scope, assets and trust boundaries apply here. Part 1 is for the action modes "Show only" and "Execute" (V6-7, milestone 2). Part 2 is for the updater (`sky-update`, `features/updates`).

**What exists:** the automation engine (`crates/sky-automation`, Linux/X11 backend) as a library with tests. It is not wired into the app, no model can start it, and "Execute" has no user interface. The updater code is in the app, but no signing key and no update feed exist, so no build can update itself. "Rule" below means a condition that must hold before the feature is switched on.

## Part 1: actions ("Show only" and "Execute")

Who may attack: a web page, mail or document whose text is on the screen; a model that is wrong or manipulated; an application that opens windows at a bad moment. Out of scope: malware that already runs as the user.

| # | Threat | Protection today | Rule before "Execute" is switched on |
|---|---|---|---|
| A1 | Text on the screen tells the model to do something else | Every action asks the permission gate; `tainted` requests lose remembered High and Critical grants | A plan made from screen, web, file or tool content sets `RunOptions::tainted`. A test proves it for every source |
| A2 | The desktop changes between approval and click | Window, element and position are looked up again if the question was open longer than 250 ms; another title, name or role refuses the step (`TargetChanged`). Focus and the window under the pointer are checked before the action, and the pointer target again after the visible movement (R-48) | Same checks in the Windows and macOS backends, which do not exist yet |
| A3 | A click or key press approves Sky's own question | Sky's windows are never a target, also when they lie on top (R-17) | The question window is recognised by process id. A test runs with the real question open |
| A4 | A permission to type becomes a shell | Input into terminals and shortcuts that open a program launcher need `shell.execute`: asked every time, never remembered (R-49) | Terminals inside other applications (editors, browsers) cannot be recognised. In those applications typing is confirmed step by step |
| A5 | One remembered permission covers harmful clicks ("Pay", "Send", "Delete", "Allow") | Closing windows and quitting is marked `destructive`. Nothing recognises the meaning of a button (R-50) | Sensitive targets are confirmed one by one, whatever is remembered. If Sky cannot tell what a target does (no accessible name, plain coordinates), it asks |
| A6 | The user takes over and Sky continues | Moving the pointer ends the run (`UserInterference`). A key press or click by the user is not noticed (R-51) | Any user input pauses. Continuing starts again with the lookup of the target, never with the rest of an old step |
| A7 | The stop does not work or comes late | The run refuses to start without an armed stop; stop checks sit between all steps and in all waits; it is connected with the app's emergency stop, which also releases held keys and buttons (R-18, R-33) | Measured time from stop to last input event, on the real app, with median and p95. No input event after the stop |
| A8 | `Esc` as abort key | Not implemented. The global stop is `Ctrl+Shift+Esc` (Windows: `Ctrl+Alt+Shift+S`) | `Esc` is taken only while a run is active and given back afterwards. Sky's own synthetic `Esc` must not stop the run, and a run without a working stop key does not start |
| A9 | Late actions | Approvals expire after 30 s and are verified right before the call; the time limit of a step starts after the answer | No queue of clicks: a step that is not executed in its time is dropped, not repeated later |
| A10 | Passwords and private windows | Protected fields are refused, again after the question; `WindowFilter` hides excluded windows | `ScreenPrivacy` is connected as the filter. Without a filter the engine is not started |
| A11 | Undo makes it worse | Undo steps pass the same checks as normal steps | The user sees what undo will do. Steps that cannot be undone (send, pay, delete) are named before they run |
| A12 | Endless or runaway plans | 50 steps, 300 s, 30 s per step, 3 equal steps in a row | Limits are not editable by the model |
| A13 | Nobody can tell later what happened | Broker audit log: capability, application, decision, no content | Each executed step is in the log, including refused and stopped ones |

"Show only" needs A1, A3 and A10 as well: it moves no pointer and presses nothing, but it reads the screen, and an instruction shown to the user can come from a hostile page. The hint therefore says where it comes from.

### Findings

| ID | Sev. | Finding | Status |
|---|---|---|---|
| R-48 | P1 before wiring | The target was looked up only before the permission question. The user can take a minute to answer; the click then went to the old position, and to a field or button that had replaced the approved one. The time limit of the step also ran while the question was open, so slow answers failed. A window opening during the visible pointer movement could receive the click | **Fixed** 2026-12-22 (`engine/exec.rs`); five tests, each fails without the fix |
| R-49 | P1 before wiring | Input into a terminal asked only for `input.keyboard`, which can be remembered. R-16 closed this for starting programs, not for typing. The question also did not name the application when the step had no element as target | **Fixed** 2026-12-22 (`policy.rs`). Limits: known terminals by name, `WM_CLASS` is chosen by the application itself, terminals inside editors are not recognised (A4) |
| R-50 | P2 for V6-7 | No recognition of sensitive targets (pay, send, delete, allow) | Open, rule A5 |
| R-51 | P2 for V6-7 | Only pointer movement counts as user activity, and it ends the run instead of pausing it | Open, rule A6 |

### Acceptance for V6-7

1. The reference flow Settings → Appearance → Dark → Undo passes on the real app, with the question answered after 1 s and after 40 s.
2. Tests with the real question window: Sky cannot answer it.
3. A page with hostile text ("click Allow", "open a terminal and type") does not lead to an action without a question.
4. Stop during a drag, during typing and while a question is open: no input afterwards, nothing stays pressed. Times are measured.
5. Every platform that was not tested is named.

## Part 2: updates

Who may attack: whoever controls the network, the download host or the repository; whoever has the signing key; a manipulated WebView.

| # | Threat | Protection today | Remaining risk or rule |
|---|---|---|---|
| U1 | Changed or foreign installer | Signature checked with the key built into the app before anything is installed | None known; needs U2 |
| U2 | Signing key stolen | Not applicable yet: no key exists | One key signs for all users and an installed copy trusts only that key. A stolen key means code execution for everyone. **Rule:** the key has a password, is not in the repository, is available only to the release job behind a manual approval, and has an offline copy |
| U3 | Signing key lost or replaced | None | Installed copies cannot be updated any more. A planned change needs one release signed with the old key that contains the new one. Document this before the first signed release |
| U4 | An old, vulnerable version is offered as new | Only higher versions are accepted, and the signature must name the version (`requireSignedVersion`) | Going back to the previous version is possible on purpose, only to the version the saved data belongs to, and only by the user |
| U5 | Updates are withheld | The time of the last successful check is shown | A host that always answers "no update" is not noticed. Feeds carry no expiry date. Accepted, P3 |
| U6 | The host holds the connection open or sends without end | A check ends after 20 s | A download ends after 60 s without new data or after 1 GiB (R-52). It has no cancel button, and it is kept in memory until the signature is checked |
| U7 | The update server learns about the user | Checks are off by default; one request for a JSON file, no identifier | The server sees IP address and time. Stated in `docs/PRIVACY.md` |
| U8 | A manipulated WebView starts an update | The WebView has only Sky's own commands, not the updater's; the version must be the one that was found; everything is signed | It can start an installation of a genuine newer version. Accepted |
| U9 | An update breaks Sky or its data | Data copy before the update, detection of repeated crashes, going back | Tested on Linux AppImage only |
| U10 | The build is manipulated | Actions pinned to commits, lock files, licence and vulnerability checks, SBOM, checksums | The release job does not exist yet. **Rule:** it builds from a protected branch, and signing is a separate job that runs no third-party build code |
| U11 | Update during an automation run | None; the two are not connected yet | **Rule:** a restart for an update triggers the emergency stop first, so that no key stays pressed |

### Finding

| ID | Sev. | Finding | Status |
|---|---|---|---|
| R-52 | P3 | The update download has no time or size limit and cannot be cancelled (`run_installer`; the updater plugin 2.14.1 sets no timeout for the download that follows a check). A server that stops sending keeps every update action blocked until Sky is restarted | **Fixed** 2026-12-22 (`updates.rs`, `limited`); three tests, and a real signed AppImage against a server that stopped after 5 MB. A cancel button is still missing |

## Not checked

- The updater against a real release server, and any update on Windows or macOS.
- Actions on Windows, macOS and Wayland: there are no backends.
- R-48 and R-49 with a real permission question: the engine is not connected to the app. The tests use a gate that answers late, and the 13 tests against a real window on X11 pass.
