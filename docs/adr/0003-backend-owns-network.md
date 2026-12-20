# ADR 0003: The Rust backend owns all network access

**Status:** Accepted

## Context
The UI runs in a WebView. Letting it call model servers directly would require broad CSP rules, expose API keys to JavaScript, and make cancellation and error handling inconsistent.

## Decision
The frontend has no network access (`connect-src ipc:` only). All provider requests are made in Rust; results reach the UI through Tauri commands and `Channel` streams.

## Consequences
- API keys never enter the WebView.
- A compromised or buggy UI cannot exfiltrate data over the network.
- Cancellation, timeouts and error mapping live in one place.
- Every new backend capability needs an IPC command.

## Alternatives
- **Fetch from the WebView:** simpler, but weakens the security model and complicates CORS for local servers.
