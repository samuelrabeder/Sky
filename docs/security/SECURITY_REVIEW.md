# Security review

Date: 2026-12-19. Branch `security/hardening`, based on the development branch at `38d5e25` (chapter 07 part 1). Reviewer: security review. Method: reading the Rust backend, IPC surface, Tauri configuration, frontend and CI; probing the redaction rules with sample secrets; running the release build under Xvfb (Linux/X11); `cargo audit`, `cargo deny`, `npm audit`.

Priorities: **P0** exploitable now, stop everything; **P1** missing control that blocks planned features or serious exposure; **P2** real weakness with limited preconditions; **P3** hardening and hygiene.

## Summary

| Priority | Found | Fixed in this branch | Open |
|---|---|---|---|
| P0 | 0 | – | – |
| P1 | 1 | 1 | 0 |
| P2 | 5 | 4 | 1 |
| P3 | 8 | 1 | 7 |

No exploitable vulnerability was found in the existing code. The baseline (Rust-owned network, minimal capabilities, strict CSP, keyring-only keys, no redirects, text-only Markdown) is sound.

## Findings

| Id | P | Finding | Evidence | Status |
|---|---|---|---|---|
| R-01 | P1 | **No permission system.** Chapters 9–13 (voice, screen, desktop control, agent) had no broker to ask, no audit, no emergency stop; the `permission_policy` table was reserved but unused. | `sky-store` migration 1; ROADMAP chapter 11 "Open" | **Fixed**: `sky-permissions` broker with once/session/always/ask/deny, revocation, audit, taint, emergency stop; persistence (migration 2), IPC, prompt dialog, Settings page. See [PERMISSIONS.md](PERMISSIONS.md) |
| R-02 | P2 | **`sky.db` and `providers.json` readable by other local accounts.** Created with the default umask (typically `0644`, folder `0755`); `sky.db` holds the system prompt and now the audit log. | `db.rs` `create_dir_all` + `Connection::open`; `providers.rs` `File::create` | **Fixed**: folder `0700`, `sky.db` `0600` (journals inherit), `providers.json` created `0600`. Unit tests; verified `600`/`700` on the running app |
| R-03 | P2 | **Redaction misses common credential formats.** Probe: `Authorization: Basic …`, SendGrid `SG.…`, Slack/Discord webhook URLs, `AccountKey=`/`SharedAccessKey=` connection strings were sent unchanged. | Probe against `redact_into` (removed after use) | **Fixed** for those formats with tests; prose stays untouched. Remaining gaps documented in [PRIVACY.md](PRIVACY.md) |
| R-04 | P2 | **No emergency stop.** Only "Stop all generation" for chats. | `shell.rs` tray menu | **Fixed**: Emergency stop in Settings and tray, aborts chats and downloads, refuses every permission request, invalidates approvals; banner with Resume. Global hotkey still open (chapter 12) |
| R-05 | P2 | **No navigation guard.** Nothing stopped the WebView from navigating to a foreign origin, which would then be able to call Sky's IPC. No path to trigger it today (no links rendered), so defence in depth. | `lib.rs` | **Fixed**: core added the same guard in parallel (`shell::navigation_guard`: `tauri://localhost`, `http(s)://tauri.localhost`, and the exact `devUrl` origin in debug builds). On the merge with integration/v1 (2026-12-20) this branch dropped its own `navigation.rs` and uses core's. Known edge: a non-bundled `cargo build --release` loads `devUrl` and shows a blank window; real builds use `npm run tauri build` |
| R-06 | P2 | **Update path review** (PR 8, 2026-12-20). Checked: `sky-update` verifies minisign with `allow_legacy = false`; feeds must be plain https URLs; the updater config sets `requireSignedVersion`, so a feed cannot pair a newer version number with an older signed file; normal checks accept only newer versions, rollback exactly the one version the saved data belongs to; the plugin is registered only in builds with a feed and key, uses rustls (no native-tls/OpenSSL), and the webview has no updater permission (commands only, `feature-updates`); checks are opt-in and send no identifier; release notes are rendered as text; pre-migration DB copies are `600` and snapshots `700`. Not reviewable yet: key custody and the release workflow (no keys or workflow exist). Not reviewed yet: the bundle configuration (NSIS installer hook, WiX), part of INTEGRATION_PLAN step 14a. | `crates/sky-update`, `src/updates.rs`, `src/features/updates` | **Reviewed**; key custody stays an owner step before the first signed release. `tauri-plugin-updater` is on the reviewed-plugin tripwire, and `the_webview_has_no_updater_permission` guards the capability file |
| R-07 | P3 | Provider URLs could point at **link-local / cloud-metadata** addresses (`169.254.169.254`, `fe80::/10`, `metadata.google.internal`). Needs the user's consent, so low impact. | `sky-providers/src/http.rs` `parse_base_url` | **Fixed**: refused with a clear error; test |
| R-08 | P3 | **Remote-provider consent is a boolean from the WebView** (`confirm_remote`). A compromised WebView could add a remote provider without asking. | `providers.rs` `check_remote_consent` | Open. Recommendation: record consent per host in Rust (`provider_consent` table or `network.remote` + `host:` scope) |
| R-09 | P3 | **GitHub Actions are referenced by tag, not by commit SHA.** | `.github/workflows/ci.yml` | Open. Pin with SHA + comment and let Dependabot update |
| R-10 | P3 | **API keys stay in process memory unzeroised** for the provider's lifetime. | `sky-providers` `Secret` | Open. `zeroize` on drop; low value against same-user malware (out of scope) |
| R-11 | P3 | **CSP allows `style-src 'unsafe-inline'`.** No script impact; enables CSS-based exfiltration only if markup injection existed. | `tauri.conf.json` | Open; needs a check that React `style` props still work without it |
| R-12 | P3 | **`freezePrototype` not enabled.** | `tauri.conf.json` | Open; enable after a compatibility test of the UI |
| R-13 | P3 | **Unmaintained D-Bus crates** (`zvariant`, `zvariant_derive`, `zbus_names`; RUSTSEC-2026-0370/0371/0372). No known vulnerability. | `cargo audit` | Open; tracked; comes in through the keyring/tray stack |
| R-14 | P3 | **A local proxy that forwards to a cloud service is treated as local** and skips redaction. | ADR 0006 (known) | Open, documented; mitigated for future data flows by `network.remote` |
| R-15 | P2 | **Deleted chats survive in Sky's own database copies.** Since chapter 07 part 3 `sky.db` holds the chat history. The pre-migration copy (`sky.db.pre-vN.bak`, one per schema version) and update snapshots (`backups/<id>/sky.db`, newest 3) keep chats the user deleted, and a rollback restores them. Local and owner-only, so no other account can read them, but it breaks the expectation set by "Delete". | `sky-store/src/db.rs` `backup_before_migration`, `sky-update/src/snapshot.rs`, `delete_all_conversations` | **Fixed** (2026-12-20): "Delete all chats" deletes the pre-migration and `*.invalid-*` copies (`sky_store::purge_database_copies`) and scrubs the chats from update snapshots (`sky_update::purge::purge_snapshot_databases`; settings and rollback stay), deletes rollback leftovers `sky.db.before-restore-*`, and reports anything it could not clean; the UI says a rollback will not bring chats back. A pre-migration copy is also removed after the first healthy run of the new version (`Updates::confirm_healthy`). Single-chat delete does not reach the copies; they are gone after the next healthy run or delete-all, or replaced as snapshots rotate |

### Found and fixed during this work (not in shipped code)

- Merge with integration/v1 (2026-12-20): the tripwires flagged two new items in core's code, both reviewed and accepted. `tauri-plugin-dialog` is driven from Rust only (`files.rs`, native save dialog for code blocks; the webview has no dialog permission; writes are atomic and size-limited). The panic hook logs the panic message, and `logging.rs` redacts every record as a whole before writing. The frontend may now import `@tauri-apps/api/event` for listening only; a test refuses `emit`. The capability check now reads the feature manifests and allows only four reviewed core permissions (window hide and drag, event listen and unlisten).

- First navigation-guard version blocked a non-bundled release start (see R-05).
- Emergency-stop state was not shared between the banner and the Settings page; resuming from the banner left Settings showing "Resume". Fixed with a shared store and a test.
- Windows path handling in `sky-permissions::paths` (found by the first Windows CI run, 2026-12-19): `std::fs::canonicalize` returns `\\?\C:\…` on Windows, which the input check refuses, so resolved paths could not be passed back in; a name such as `CON` or `notes.txt.` was looked up before its name was checked, so on Windows it could resolve to a device or to another existing file. Fixed: `paths::canonicalize` drops the verbatim prefix only for plain drive paths, file names are checked before the existence check, and trailing dots and spaces are refused on every platform. Unit tests cover the prefix rules; the tests used Unix-only paths such as `/a` and now use a drive on Windows. Not yet run on Windows itself (CI blocked by billing; Wine does not start in this container); the Windows target builds and passes clippy.

## Reviewed and found sound

| Area | What was checked |
|---|---|
| Tauri permissions | Capability file grants only Sky's commands plus `window:hide`/`start-dragging`; no remote URLs; one capability file; no shell/fs/http/opener/updater plugin; no devtools feature. Pinned by tests |
| CSP | `default-src 'self'`, `connect-src ipc: http://ipc.localhost`, `object-src`/`base-uri`/`form-action`/`frame-ancestors` none, no `unsafe-eval`. Pinned by `security.test.ts` |
| IPC validation | Request ids, model names, scopes, settings patches, provider URLs and keys are validated in Rust with length limits; permission choices must be among the offered ones |
| Secrets | Keyring only, read-back after write, refused over plain http to other machines, never serialised to the UI, scrubbed from errors |
| HTTP | rustls only, no `danger_*` options, redirects never followed, one client builder (tripwire tests), connect and response timeouts, capped error bodies |
| Rendering | Markdown produces no links, images, scripts or raw HTML (existing tests); permission prompts render text only |
| Logging | No log line interpolates keys, prompts, messages or bodies (tripwire) |
| Local discovery | Probes fixed loopback ports only, on demand |

## Dependency audit (2026-12-19)

| Check | Result |
|---|---|
| `cargo audit` (554 crates) | 0 vulnerabilities; 6 unmaintained warnings (R-13) |
| `cargo deny check licenses bans sources` | ok. Allowed: MIT, MIT-0, Apache-2.0 (+LLVM exception), BSD-3-Clause, ISC, Zlib, 0BSD, CC0-1.0, Unicode-3.0, MPL-2.0, CDLA-Permissive-2.0. Only crates.io |
| `npm audit` | 0 vulnerabilities |
| npm runtime licences (`package-lock.json`, non-dev) | MIT 104, ISC 1, Apache-2.0 OR MIT 1 |
| New dependencies of this branch | None outside the workspace (`sky-permissions` uses serde, thiserror, tokio, url) |

`cargo deny` now runs in the CI `audit` job.

## Automated defensive tests added

| Suite | Count | Covers |
|---|---|---|
| `sky-permissions` | 63 | Broker rules, tampered store, taint, critical, timeout, flood limit, stop, expiry, audit without content, sanitised prompts; path traversal, symlink escape, credential paths, reserved names; host classification incl. encoded IPs and IPv4-mapped IPv6; framing cannot be closed by content; injection signals; screen exclusions |
| `sky-store` | +5 | Policy persistence, unknown rows, bounded audit, restart through the broker, owner-only database |
| `sky-desktop` | +18 | IPC mapping, overview, stop, no-window refusal, navigation guard, redaction additions, owner-only `providers.json`, tripwires (`security_checks.rs`) |
| `sky-providers` | +1 | Metadata/link-local URLs refused |
| Vitest | +28 | `security.test.ts` (source and config tripwires), permission logic, prompt dialog, stop state |

## Recommended next steps

1. Wire the emergency stop to a global hotkey and to the automation engine's input loop (chapter 12).
2. Make every consumer (automation, screen, voice, memory) use `authorize` + `verify`, `PathPolicy`, `check_outbound`, `ScreenPrivacy` and taint; review each integration against [PERMISSIONS.md](PERMISSIONS.md).
3. Move remote-provider consent into Rust (R-08).
4. Before the first signed release: key custody and the release workflow (rest of R-06).
5. Pin GitHub Actions to SHAs (R-09).
