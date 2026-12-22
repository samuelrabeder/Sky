# Threat model

Status: 2026-12-19, branch `security/hardening`. Covers the code that exists (chat, providers, settings, permission system) and the planned features that the permission system is built for (screen, voice, desktop control, updates). "Exists" and "Planned" are marked; nothing planned is claimed to work.

The details for actions on the desktop and for updates are in [THREAT_MODEL_ACTIONS_UPDATES.md](THREAT_MODEL_ACTIONS_UPDATES.md) (2026-12-22).

## Scope and assumptions

- Sky runs as the logged-in user on a single-user or multi-user desktop (Windows 10/11, macOS, Linux X11/Wayland).
- The operating system, the user account and the Sky binary are trusted. Malware running as the same user is **out of scope**: it can read Sky's files, the keyring entries it is allowed to read, and inject input. Sky does not try to defend against it.
- The model server (local or remote) is **not trusted** to be correct or honest. Its output is untrusted text.
- Everything Sky reads from outside (screen, web pages, files, clipboard, tool results, memory written by the model) is **untrusted data**.

## Assets

| Asset | Where | Why it matters |
|---|---|---|
| API keys | OS credential store (`dev.sky.desktop`, account `provider:<id>`) | Direct financial and data loss |
| Chat content, system prompt | Memory; system prompt in `sky.db` | Personal data, may contain secrets |
| Permission decisions and audit log | `sky.db` (`permission_policy`, `permission_audit`) | Tampering grants abilities; log reveals apps, paths and hosts used |
| Provider list | `providers.json` | Reveals services used; an attacker-edited endpoint receives prompts |
| Ability to act (keyboard, mouse, apps, files, shell) | Planned (chapter 12) | Full account compromise if abused |
| Screen and microphone | Planned (chapters 9/10) | Highly sensitive personal data |
| Update channel | Distribution branch (`sky-update`), off by default | Code execution for every user if subverted |

## Trust boundaries

```
 user ──(input)──> WebView UI ──(Tauri IPC, allow-listed commands)──> Rust backend
                                                                       │
         untrusted: screen / web / files / clipboard ──(Untrusted<T>)──┤
                                                                       │
                     Permission broker <──(every sensitive action)─────┤
                                                                       │
                     Model servers (local or remote) <──(HTTP, rustls)─┘
```

1. **WebView ↔ Rust.** The WebView has no network access (`connect-src ipc: http://ipc.localhost`), no Tauri plugin APIs except hide/drag, and only Sky's own commands. A navigation guard keeps it on the app origin. Inputs from IPC are validated in Rust.
2. **Rust ↔ model servers.** Redirects are never followed; keys go only over https to other machines; link-local and cloud-metadata addresses are refused; secrets are redacted before text goes to a remote provider.
3. **Untrusted content ↔ actions.** Content cannot grant itself permissions. Requests made while untrusted content is in the task are `tainted` and lose remembered grants for high-risk capabilities.
4. **Sky ↔ other local accounts.** `sky.db` and its folder are owner-only (0600/0700) on Unix; `providers.json` is created 0600.

## Threats (STRIDE-style) and mitigations

| # | Threat | Mitigation | State |
|---|---|---|---|
| T1 | **Prompt injection** from screen, web, files or model output makes Sky act against the user | Permission broker on every action; taint tracking disables remembered grants for High/Critical risk and limits the prompt to once/deny; `Untrusted<T>` has no `Deref`/`Display`; content is framed with an unguessable boundary token; injection signals shown as a warning (heuristic only) | Broker, taint, framing: exists. Consumers (automation, screen): planned |
| T2 | Model output executed as code or markup | Markdown renderer emits no links, images, scripts or raw HTML; CSP forbids inline script and eval; `security.test.ts` fails on `dangerouslySetInnerHTML`, `eval`, `new Function` | Exists |
| T3 | Compromised or buggy WebView calls dangerous commands | Capability file lists only Sky's commands; no shell/fs/http/opener plugins (tripwire test); CSP blocks remote script; navigation guard; permission prompts are answered by the user, and Critical actions are never remembered | Exists |
| T4 | Exfiltration of chat or secrets to an unexpected host | WebView cannot reach the network; Rust contacts only configured providers; consent for every non-local provider; redaction before remote calls; no redirects; metadata addresses refused | Exists (redaction is partial, see review R-04) |
| T5 | API key disclosure | OS keyring only, never files/logs/WebView; keys refused over plain http to other machines; `Secret` type scrubs keys from errors and `Debug`; log-hygiene tripwire test | Exists |
| T6 | Tampered `sky.db` pre-approves actions | Risk is fixed in code, not in data; stored allows for Critical capabilities and session entries are ignored with a warning; invalid scopes rejected; file is owner-only | Exists |
| T7 | Runaway automation, permission prompt flooding | Emergency stop (UI, tray) refuses everything, withdraws questions, invalidates issued approvals; max 8 waiting questions; questions time out (60 s) as refusals; approvals expire after 30 s | Exists, including a global shortcut (2026-12-20; tested on Linux/X11 only) |
| T8 | Time-of-check/time-of-use between approval and action | `Authorization` is unforgeable outside the crate and must be `verify()`ed right before acting; revoke and stop bump an epoch that invalidates it | Exists (consumers must call `verify`) |
| T9 | Path traversal / symlink escape / credential theft through file actions | `PathPolicy` canonicalises (follows symlinks) before the root check, refuses `..`-escapes, device paths, reserved names, credential stores, browser profiles, system secrets and Sky's own data | Exists; consumer planned |
| T10 | Sensitive screen content captured or sent | `ScreenPrivacy` excludes Sky's windows, password managers, private browsing, sign-in/payment/banking titles; screen content counts as untrusted and taints the task; remote vision needs `network.remote` | Rules exist; capture pipeline planned |
| T11 | Microphone recording without the user knowing | Only a click or a held key starts a recording; *Always deny*, the emergency stop and voice being off refuse it; two-minute limit; the Dot shows an open microphone from Rust, not from the webview | Exists for dictation (R-28, R-34 to R-36); wake word planned |
| T12 | Malicious update | Distribution branch: minisign signature verification (`allow_legacy = false`), https-only feeds, signed version in the trusted comment, updates off by default; Tauri updater not configured on this branch (tripwire: updater requires `pubkey` and https endpoints) | Partially reviewed (R-11) |
| T13 | Supply-chain compromise of dependencies | `cargo audit`, `npm audit` and `cargo deny` (licences, bans, sources) in CI; `Cargo.lock` and `package-lock.json` committed | Exists; GitHub Actions pinned to commit SHAs (R-09) |
| T14 | Local privacy leak to other accounts or backups | Owner-only `sky.db`/`providers.json`; audit log never stores request summaries; bounded to 5000 rows / 90 days; user can clear it | Exists |
| T15 | Spoofed permission prompts (text that looks like something else) | Prompt text is sanitised (control, bidi, zero-width and tag characters removed, length capped) and rendered as text; Deny has focus; Escape denies | Exists |

## Residual risks

- Redaction is pattern-based; unknown secret formats, one-time codes and personal data pass through (R-04).
- Taint is per task and conservative only if consumers set it. A consumer that forgets to mark taint loses protection T1 (review gate for chapter 12/13).
- Window-title rules for screen privacy are a best effort; a sensitive window with a neutral title is captured.
- The WebView itself is trusted to show prompts faithfully. A WebView compromise could answer a prompt; CSP and the absence of active content make that unlikely but not impossible.
- Windows, macOS and Wayland behaviour of all of the above is untested.
