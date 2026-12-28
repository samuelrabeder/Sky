# ADR 0006: Chat rendering, context management, reasoning and redaction

- Status: Accepted (chapter 07)
- Date: 2026-12-19

## Context

Chapter 07 finishes the chat experience: formatted replies, copy, regenerate and edit, a system prompt, context-window handling, reasoning ("thinking") output, and the secret redaction moved here from chapter 05. Model output, like any content, is untrusted data ([ARCHITECTURE.md](../ARCHITECTURE.md), security model).

## Decision

### Rendering

- Assistant replies are rendered as Markdown with `react-markdown` + `remark-gfm` (tables, strikethrough, task lists). Raw HTML in model output is never rendered (no `rehype-raw`); it shows as text.
- Links are not navigable inside the WebView. A link renders as its text followed by the URL in a muted style; there is no click-through in this chapter (opening links in the system browser with a confirmation is a later, permission-gated feature).
- Images are not loaded; the alt text and URL are shown as text.
- Code blocks show the language label and a **Copy** button. No syntax-highlighting dependency in this chapter.
- User messages are shown as plain text (whitespace preserved), not Markdown.
- Copy uses `navigator.clipboard.writeText`. If it is unavailable or rejected, the UI reports "Copy failed" instead of pretending success.
- Streaming updates are batched to at most one render per animation frame.

### Conversation actions

- **Copy reply** on every assistant message.
- **Regenerate** on the last assistant message: removes it and sends the same history again.
- **Edit last user message**: puts it back into the composer and removes it and the reply after it; sending creates a new turn.
- These actions are disabled while a reply is streaming.

### System prompt

- New setting `systemPrompt: string` in `AppSettings` (default `""`, at most 8000 characters after trimming; longer is `invalidSetting`). Stored in `sky.db` like other settings; no migration needed.
- When non-empty, the UI sends it as the first message with role `system`. It is editable in Settings → General.

### Context window

- Pure frontend logic (`lib/context.ts`) decides which messages to send before each request, because the UI already has the model's `capabilities.contextWindow`.
- Token counts are **estimates**: `ceil(chars / 3)` per message plus 4 tokens overhead. The estimate is deliberately pessimistic and labelled as an estimate in the UI.
- Budget = `contextWindow − reserve`, where `reserve = min(maxOutputTokens ?? 1024, contextWindow / 4)`.
- The system prompt and the newest user message are always kept. Older turns are dropped oldest-first, whole user/assistant pairs at a time, until the estimate fits.
- If the system prompt plus the newest message alone do not fit, nothing is sent and the user is told how far over the estimate is.
- When turns were dropped, a notice above the composer says how many earlier messages were not sent. Nothing is summarised automatically.
- When `contextWindow` is unknown, everything is sent; a provider `contextLength` error is shown with a "Start a new chat" action.
- Ollama: the reported context window is the model's trained maximum. This chapter does not set `num_ctx`; Ollama may still truncate at its own configured context. This limit is documented.

### Reasoning output

- `ChatEvent` gains `{ "type": "reasoning", "content": string }`, a chunk of reasoning text. It can appear before or between `delta` events.
- Sources: Ollama `message.thinking`; OpenAI-compatible `delta.reasoning_content` or `delta.reasoning`; Anthropic `thinking_delta`; Gemini parts with `thought: true`. Each provider maps only what the server actually sends; nothing is parsed out of `<think>` tags in the answer text.
- Ollama: when the model's capabilities report `reasoning == Some(true)`, the request sets `"think": true` so reasoning arrives separately. Titles and summaries send `"think": false`: a thinking model reasons by default and would use up their short token limit (seen with `qwen3:1.7b`, fixed 2026-12-27). Otherwise the field is omitted.
- The UI shows reasoning in a collapsed "Reasoning" section above the reply, expandable, never mixed into the answer. Reasoning is not sent back to the model in later turns.

### Secret redaction (hosted and non-loopback providers)

- Applied in the Rust `chat` command, after validation and before the request is handed to a provider whose `kind` is `remote`. Local loopback providers receive the text unchanged.
- Redacted, with the replacement `[redacted: <kind>]`:
  - private key blocks (`-----BEGIN … PRIVATE KEY-----` … `-----END … PRIVATE KEY-----`)
  - well-known API key and token formats with a fixed prefix (for example `sk-…`, `sk-ant-…`, `AKIA…`, `ghp_…`/`github_pat_…`, `xox[bpas]-…`, `AIza…`, `glpat-…`), matched with a minimum length
  - payment card numbers: 13–19 digits (spaces or dashes allowed) that pass the Luhn check
  - lines of the form `password: …` / `passwort: …` / `api_key = …` (the value only)
- Not attempted: arbitrary one-time codes (a bare 6-digit number is indistinguishable from ordinary numbers), names, addresses. Redaction reduces risk; it is not a substitute for consent.
- `ChatEvent` gains `{ "type": "redacted", "count": number, "kinds": string[] }`, sent once before any other event when at least one value was redacted. The UI shows "N values were removed before sending (kinds)". The original text stays in the local conversation.
- The patterns live in one Rust module with unit tests for every kind, including false-positive checks (normal prose, version numbers, timestamps, non-Luhn digit runs).

### IPC changes

| Change | Shape |
|---|---|
| `ChatEvent` | adds `reasoning { content }` and `redacted { count, kinds }` |
| `AppSettings` / `SettingsPatch` | adds `systemPrompt: string` |

No new commands.

## Amendments after review (chapter 07 part 1)

- Redaction kinds: `privateKey`, `apiKey`, `password`, `cardNumber`, `bearerToken`, `jwt`, `urlPassword`. Added: `Bearer` tokens, JWTs, passwords in URLs (`scheme://user:PASSWORD@host`), more key names (`secret`, `token`, `client_secret`, `access_token`, `refresh_token`, `pwd`, `passwd`), `export NAME=value` for secret-like names, and the prefixes `gsk_`, `npm_`, `pplx-`, `whsec_`, `hf_`, `ASIA`, Stripe keys.
- Unquoted `password:`/`api_key=` values are a single token and only redacted when they look like a secret (at least 8 characters, or containing a digit or symbol). Type names, placeholders and references (`str`, `Optional[...]`, `$VAR`, `process.env…`) are left alone, so pasted code is not mangled.
- Card numbers: separators `-`, `.`, one or two spaces or tabs; numbers starting with 0, 1, 7, 8 or 978/979 are not treated as cards (avoids timestamps and ISBNs, misses UATP cards).
- Redaction runs on a blocking thread and is linear in input size (4 MiB worst case under 0.2 s in release).
- Redaction applies to providers classified `remote`. A loopback endpoint that forwards to a hosted service (a local proxy or tunnel) is classified local and is **not** redacted; Sky cannot detect this.
- Coverage is partial by nature. Redaction reduces risk; it is not a guarantee.
- `ProviderEntry.insecureTransport` marks `http://` endpoints on non-loopback hosts; the UI warns in Settings, the add/edit forms and the model picker.
- Reasoning: only Ollama (`think`) and OpenAI-compatible servers (`reasoning_content`/`reasoning`) produce reasoning in practice. Anthropic and Gemini mappings exist but no thinking configuration is sent, so those servers normally send none.
- Token estimate weighs characters: ASCII 1/3 token, other characters 1.5, emoji 2, plus 4 per message.
- Editing the last message leaves the conversation unchanged until the edited text is sent; Cancel or Esc restores the draft.
- Cancelled partial replies are not sent back to the model.

## Consequences

- Two new frontend dependencies (`react-markdown`, `remark-gfm`), both MIT.
- Replies look right for code and lists; links cannot be used to navigate the app away or exfiltrate data through image loads.
- Context handling is an estimate; a model can still reject a request, which is then reported, never silently dropped.
