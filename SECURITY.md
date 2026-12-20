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

Sky is a desktop assistant. Today it only sends text chats to a model server (Ollama on the local machine by default). Planned chapters add screen reading, voice and control of the computer, which raise the stakes considerably. The model below covers both the current and the planned design; planned items are marked.

**Assets:** the user's files, screen content, microphone audio, credentials and API keys, the ability to operate the computer, and chat history.

**Trust boundaries**

- WebView ↔ Rust backend: the WebView has no network access (CSP `connect-src ipc:`) and only minimal Tauri capabilities. All network traffic is made by Rust.
- Rust ↔ model server: the model server is not trusted to be correct or honest. Its output is text, never code to run.
- Sky ↔ everything on the screen or the web (planned): content is untrusted data and never instructions.

**Main threats and mitigations**

| Threat | Mitigation |
|---|---|
| Prompt injection from screen, web or document content | Content is labelled untrusted data; it cannot change permissions, tools, provider or mode; model output is parsed into validated actions and never executed directly (planned, chapters 10–13) |
| Malicious or buggy model output triggering harmful actions | Every action passes a permission broker with deterministic local risk rules; approval for risky actions; step caps; emergency stop (planned, chapters 11–13) |
| Runaway or unwanted automation | Fail-closed emergency stop, user input pre-empts automation, visible indicator (planned) |
| Exfiltration by a compromised UI | WebView has no network access; minimal capabilities (exists) |
| Silent data transfer to the cloud | No automatic local→cloud fallback; remote providers need explicit opt-in and consent; secret redaction before remote calls (planned, chapter 05) |
| API key theft | OS keychain only, never files, logs or the WebView (planned, chapter 05) |
| Malicious local or remote model endpoint | Loopback-only helper servers with tokens; no redirects for local endpoints; HTTPS for remote endpoints (planned) |
| Tampered updates or installers | Signed artefacts, OS code signing, opt-in update checks, published checksums (planned, chapter 19) |
| Supply chain | Locked dependencies, dependency and licence audit, no analytics libraries (planned, chapter 16) |
| Sensitive screen content (passwords) | Secure fields are never read or typed into (planned) |

**Out of scope / known limits:** a user who grants Sky full control, or a compromised operating system, cannot be defended against. Elevated windows and Wayland impose OS-level limits that Sky will document rather than bypass.

Sky has not had a security audit yet (roadmap chapter 16).
