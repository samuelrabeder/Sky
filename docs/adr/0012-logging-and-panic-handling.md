# ADR 0012: Logging and panic handling

- Status: Accepted (phase 0)
- Date: 2026-12-20

## Context

Chapter 02 listed structured logging as open. Logs must help diagnose problems without becoming a second copy of the user's data, and a panic must not leave automation running once the emergency stop exists.

## Decision

- **Library:** `tracing` with `tracing-subscriber`; records of the `log` crate (Tauri, plugins) are included.
- **File:** `sky.log` in the platform app log directory (Linux `~/.local/share/dev.sky.desktop/logs/`, macOS `~/Library/Logs/dev.sky.desktop`, Windows `%LOCALAPPDATA%\dev.sky.desktop\logs`), also written to stderr. At 5 MiB it is renamed to `sky.log.1` (replacing the previous backup), so at most two files exist. If writing fails, the file sink disables itself and the app keeps running.
- **Level:** `SKY_LOG` takes `EnvFilter` directives (`SKY_LOG=debug`). Default: `info`, with `hyper`, `hyper_util`, `reqwest`, `h2`, `keyring`, `secret_service` and `zbus` at `warn`, because their debug records carry connection and keyring metadata. Invalid directives are skipped.
- **Redaction:** every formatted record passes through `redact_text` before it is written to any sink, as a whole record, so a secret split across writes is still found. This is a safety net only. Never log message content, prompts, file contents, URLs with query strings, tool arguments or audio.
- **Panics:** `install_panic_hook()` (first thing in startup) replaces the default output with a redacted log record (location, backtrace if `RUST_BACKTRACE` is set) and then calls the stop hook seam, `set_stop_hook`. `permissions::install_stop` registers the global emergency stop there, which also releases input held by automation. Release builds abort on a panic, so this hook is the only cleanup that runs. Before it is registered a panic is only logged. One hook can be registered; the hook must not panic and must return quickly.
- **Release profile:** `panic = "abort"`. The hook therefore runs before the process ends; unwinding cannot be relied on. The review of this setting for the kill switch belongs to chapter 11.

## Error codes

IPC commands outside the provider area return `AppError`, serialised exactly like `ProviderError` as `{ code, message }`. Codes of `AppError` itself: `invalidRequest`, `invalidSetting`, `settingFailed`, `ioError`. A provider failure inside such a command passes through unchanged with its provider code. The frontend mirrors the codes in `lib/appError.ts`; tests keep both lists in sync. New non-provider codes go into `AppError`, not `ProviderError`.

## Consequences

- Log files are local and user-readable; they hold diagnostics, not content.
- Debug logging of network libraries needs an explicit `SKY_LOG` directive.
- Verified on Linux/X11: a process that aborts from a panic releases the mouse button it holds (`crates/sky-automation/tests/stop_x11.rs`). Not verified: panic behaviour on Windows/macOS.

## Amendments after review

- Rotation renames `sky.log` to `sky.log.old` first, opens a new `sky.log`, and only then replaces `sky.log.1`; a failed step is undone, writing continues in the current file and rotation is retried after 30 s. A write error no longer disables the file sink.
- Each record is cut to 64 KiB after redaction, at a character boundary, with a marker.
- On Unix the log directory is 0700 and log files are 0600.
- The re-entrancy flag is reset by a drop guard, so a panic inside a write does not silence later records.
