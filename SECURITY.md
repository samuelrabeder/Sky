# Security Policy

## Supported versions

No version of Sky has been released yet. There are no supported versions; the `main` branch is under active development and may change at any time. This table will be filled in when the first release is published.

| Version | Supported |
|---|---|
| none released | – |

## Reporting a vulnerability

Once the repository is public, please report vulnerabilities **privately** using GitHub's private vulnerability reporting (Security tab → "Report a vulnerability", i.e. a GitHub security advisory). Do not open a public issue for a security problem.

Until the repository is public, report to the repository owner through GitHub.

Please include: affected component and version or commit, operating system, steps to reproduce, impact, and any suggested fix. Do not include real personal data.

What to expect: an acknowledgement, an assessment, and a fix and advisory for confirmed issues. No response times are promised yet; this will be refined before the first release.

## Threat model summary

The full threat model, permission system, privacy architecture and the latest review are in [docs/security/](docs/security/): [THREAT_MODEL.md](docs/security/THREAT_MODEL.md), [PERMISSIONS.md](docs/security/PERMISSIONS.md), [PRIVACY.md](docs/security/PRIVACY.md), [SECURITY_REVIEW.md](docs/security/SECURITY_REVIEW.md).

Sky is a desktop assistant. Today it sends chats to a model server (Ollama on the local machine by default, or a provider the user added), keeps a local chat history, and has a permission broker with an emergency stop. Screen reading, voice and control of the computer are being added and raise the stakes considerably. The model below covers both the current and the planned design; planned items are marked.

**Assets:** the user's files, screen content, microphone audio, credentials and API keys, the ability to operate the computer, and chat history.

**Trust boundaries**

- WebView ↔ Rust backend: the WebView has no network access (CSP `connect-src ipc:`) and only minimal Tauri capabilities. All network traffic is made by Rust.
- Rust ↔ model server: the model server is not trusted to be correct or honest. Its output is text, never code to run.
- Sky ↔ everything on the screen or the web (planned): content is untrusted data and never instructions.

**Main threats and mitigations**

| Threat | Mitigation |
|---|---|
| Prompt injection from screen, web or document content | Content is labelled untrusted data; it cannot change permissions, tools, provider or mode; model output is parsed into validated actions and never executed directly (planned, chapters 10–13) |
| Malicious or buggy model output triggering harmful actions | Every action passes a permission broker with deterministic local risk rules; approval for risky actions; critical actions confirmed every time (broker exists; step caps with the automation engine, chapters 12–13) |
| Runaway or unwanted automation | Emergency stop in Settings, tray and a global shortcut refuses every permission request and aborts running work (exists); user input pre-empts automation and a visible indicator (planned, with the automation engine) |
| Exfiltration by a compromised UI | WebView has no network access; minimal capabilities (exists) |
| Silent data transfer to the cloud | No automatic fallback between providers; remote providers need explicit opt-in, host confirmation and an accepted key before they are selected; secret redaction before remote calls (exists) |
| API key theft | OS keychain only, never files, logs or the WebView (exists) |
| Malicious local or remote model endpoint | Loopback-only helper servers with tokens; no redirects for local endpoints; HTTPS for remote endpoints (planned) |
| Tampered updates or installers | Update files verified with minisign, opt-in update checks, published checksums (exist in code; no signed release yet); OS code signing and notarisation (planned, chapter 19) |
| Supply chain | Locked dependencies, `cargo audit`, `cargo deny` (licences, sources) and `npm audit` in CI, no analytics libraries (exists); external audit (planned, chapter 16) |
| Sensitive screen content (passwords) | Secure fields are never read or typed into (planned) |

**Out of scope / known limits:** a user who grants Sky full control, or a compromised operating system, cannot be defended against. Elevated windows and Wayland impose OS-level limits that Sky will document rather than bypass.

Sky has not had a security audit yet (roadmap chapter 16).
