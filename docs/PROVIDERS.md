# Providers

A *provider* is a model backend: a local server such as Ollama or a hosted API. All providers implement one Rust trait in the `sky-providers` crate ([ADR 0002](adr/0002-provider-abstraction.md)); the UI and the shell never depend on a specific backend.

## Status

| Provider | Preset id | Kind | Protocol | Status |
|---|---|---|---|---|
| Ollama | `ollama` | Local | Ollama native | Implemented; mock tests and live test against Ollama 0.40.24 and 0.40.26 (chat, model details, tool call) |
| LM Studio | `lmStudio` | Local | OpenAI-compatible | Implemented; mock tests only (no LM Studio run) |
| llama.cpp server | `llamaCpp` | Local | OpenAI-compatible | Implemented; mock tests and live test against a llama.cpp server (build 5725) with a small text model: model details, chat, token counts, tool call and its result. Images not tested live |
| OpenAI | `openai` | Hosted | OpenAI Responses | Implemented; mock tests, and the protocol live against Ollama's version of it (no API key used) |
| OpenRouter | `openrouter` | Hosted | OpenAI-compatible | Implemented; mock tests only |
| DeepSeek | `deepseek` | Hosted | OpenAI-compatible | Implemented; mock tests only |
| Mistral | `mistral` | Hosted | OpenAI-compatible | Implemented; mock tests only |
| Anthropic Claude | `anthropic` | Hosted | Anthropic Messages | Implemented; mock tests only |
| Google Gemini | `gemini` | Hosted | Gemini `generateContent` | Implemented; mock tests only |
| Custom endpoint | `custom` | Local or hosted (decided from the host) | OpenAI-compatible | Implemented; mock tests only |

"Mock tests" means HTTP-level tests with `wiremock` that replay the documented request and response formats. No hosted API has been called with a real key yet; treat those providers as untested against the real services.

## The trait

```rust
#[async_trait]
pub trait Provider: Send + Sync {
    fn info(&self) -> ProviderInfo;
    async fn status(&self) -> ProviderStatus;          // never fails
    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError>;
    async fn chat(&self, request: ChatRequest) -> Result<ChatStream, ProviderError>;
    fn rate_limits(&self) -> Option<RateLimits>;       // default: None
    fn reports_account(&self) -> bool;                 // default: false
    async fn account(&self) -> Result<Vec<AccountBalance>, ProviderError>; // default: unsupported
}
```

Contract:

- `info()` returns a stable `id`, a display `name`, the `kind` (`local` or `remote`) and the endpoint.
- `status()` is a cheap reachability check with a short timeout. It never returns an error; problems are `Unavailable { reason }`.
- `list_models()` returns what the server reports, sorted by id. No hardcoded model names.
- `chat()` returns a stream. A successful stream yields zero or more `Delta` events followed by **exactly one** `Done`. Any failure, including a stream that ends early, is an `Err` item with a `ProviderError`; nothing follows an error. Dropping the stream cancels the HTTP request.
- Errors map to `ProviderError` with stable codes: `unreachable`, `http`, `modelNotFound`, `invalidResponse`, `upstream`, `timeout`, `interrupted`, `invalidRequest`, `config`, `unknownProvider`, `auth`, `rateLimited` (with optional `retryAfterMs`) and `contextLength`.
- Retries: at most 3 attempts with backoff, only for retryable errors (`unreachable`, `timeout`, `rateLimited`, HTTP 5xx) and only **before the first stream event**. A stream that already produced text is never replayed.

## Token counts, limits and balance

Sky passes on what a service reports and fills in nothing. A missing value stays missing; there are no built-in prices or limits.

| Provider | Token counts of a reply | Rate limits (response headers) | Balance or spending (own request) |
|---|---|---|---|
| Ollama | Prompt, reply, cached; durations | None | None |
| llama.cpp server | Prompt, reply, cached; generation time | None | None |
| LM Studio | Prompt, reply | None | None |
| OpenAI | Prompt, reply, cached, reasoning | Requests and tokens | None for a normal key |
| Anthropic | Prompt (with cached), reply, cached | Requests, tokens, input and output tokens | None for a normal key |
| Gemini | Prompt, reply (with reasoning), cached, reasoning | None documented | None |
| OpenRouter | Prompt, reply, cached, reasoning, cost in credits | Only if the headers are present | `GET /key`: limit, rest, spending today, this week, this month |
| DeepSeek | Prompt, reply, cached, reasoning | None documented | `GET /user/balance`: balance per currency |
| Mistral | Prompt, reply | Whatever `x-ratelimit-*` headers it sends | None |

- `Usage.promptTokens` always includes cached tokens, and `completionTokens` always includes reasoning tokens. `costMicros` is millionths of the service's own unit.
- The app stores these counts per provider and model and lets the user set a monthly token limit per provider: [ARCHITECTURE.md](ARCHITECTURE.md), "Usage". The limit is Sky's own; the service does not know it, and use outside Sky is not counted.
- `rate_limits()` returns the newest response that carried limits, refused ones (429) included. It costs no request and is kept in memory only.
- `account()` is one request with the configured key. It runs only when something asks for it.
- The limits of consumer subscriptions (chat plans of the hosted services) are not part of these APIs. Sky cannot show them.

## Capability model

Each `ModelInfo` carries `ModelCapabilities` ([ADR 0004](adr/0004-provider-capabilities-and-config.md)):

| Field | Meaning |
|---|---|
| `streaming` | Always `true` for the implemented providers |
| `vision`, `audioInput`, `toolCalling`, `structuredOutput`, `reasoning` | `true`, `false` or `null` (unknown) |
| `contextWindow`, `maxOutputTokens` | Token limits, or `null` when the server does not report them |

Rules:

- Values come only from server metadata (Ollama `/api/show` capabilities and context length, Anthropic and Gemini model listings, OpenAI-compatible fields when present). Nothing is derived from model names, and there are no hardcoded model lists.
- Unknown stays unknown: the UI shows no badge rather than a guess.
- Ollama's `contextWindow` is the model's trained maximum, not the `num_ctx` the server will actually use.
- Hosted providers are opt-in per provider with an explicit consent step that names the host. There is **no automatic fallback** from a local to a hosted provider and no provider switch without a user action.

## Provider configuration and API keys

- Providers are configured in **Settings** (gear button). "Detect local servers" probes the default URLs of the local presets on loopback only.
- The list is stored in `providers.json` in the app config directory (versioned, written atomically). It holds id, preset, display name and base URL, **never** a key. A file from a newer Sky version is left untouched and further writes are blocked; a corrupt file is renamed to `providers.json.invalid-<timestamp>` and reported.
- API keys are stored in the OS credential store via the `keyring` crate: Windows Credential Manager, macOS Keychain, Linux Secret Service (GNOME Keyring, KWallet). Service `dev.sky.desktop`, account `provider:<id>`. If no credential store is available, adding a keyed provider fails with a clear error; there is no plaintext fallback.
- A key is never sent over plain `http` to a non-loopback host. Adding or changing a provider whose URL is not loopback requires `confirmRemote`, which the UI sets only after the user ticks the consent box.
- The built-in Ollama entry can still be pointed elsewhere with the `SKY_OLLAMA_URL` environment variable.

## OpenAI-compatible providers

- Module: `crates/sky-providers/src/openai_compat.rs`, shared by LM Studio, llama.cpp server, OpenAI (except for the chat itself), OpenRouter, DeepSeek, Mistral and custom endpoints.
- One implementation with a `Dialect` per preset for the places where services differ (next table).
- `GET {base}/models` for the model list, `POST {base}/chat/completions` with `stream: true` and `stream_options.include_usage` (sent again without it if the server rejects that field with HTTP 400); server-sent events, ending at `[DONE]`. Context length is read from a `context_length` field when the server lists one (for example OpenRouter).
- `Authorization: Bearer <key>` only when a key is configured.
- 401/403 → `auth`, 429 → `rateLimited` (honours `Retry-After`), context-length errors → `contextLength`.
- An error object inside a running stream with code 400, 401, 403, 413 or 429 is classified like an HTTP error; others are `upstream`.

| Dialect | Difference |
|---|---|
| OpenAI | Chats over the Responses API, see below |
| OpenRouter | Cost of each reply; key data |
| DeepSeek | With tools, the reasoning text of earlier replies goes back in `reasoning_content`, because the service refuses the request otherwise. If Sky does not have it, that request turns reasoning off. Balance |
| Mistral | Model flags from `capabilities`; models that cannot chat are left out |
| LM Studio | Model details from `GET /api/v1/models` of the same server; embedding models are left out; an older server without it still works |
| llama.cpp | Context length in use, size and quantisation from the model list; image, audio and tool support from `GET /props` |

- Sky sends no reasoning effort; each service uses its default.

### Short replies and reasoning

Output limits of hosted services include reasoning. Titles (24 tokens) and summaries (600) are sent with `think: false`; OpenAI, Gemini, DeepSeek, OpenRouter and Mistral then get 2048 tokens more than asked, because no "do not reason" setting is accepted by all of their models. The number is Sky's own estimate, not tested against the real services. Local servers get the limit unchanged.

### OpenAI: Responses API

The `openai` preset chats over `POST /responses` (`crates/sky-providers/src/responses.rs`), because the newest models refuse tools together with reasoning on `/chat/completions`. Models, key and limits work as above.

- `store: false` always: the service would otherwise keep every reply for 30 days. Each request therefore carries the whole conversation.
- Reasoning done before a tool call comes back encrypted, travels as `ToolCall.signature` and is sent back in front of that call. Sky cannot read it.
- Tool definitions are sent with `strict: false`; the service would rewrite the schemas otherwise.
- Readable reasoning summaries are requested only when reasoning is asked for.
- Tested with `wiremock` (events from OpenAI's published SDK types) and live against Ollama 0.40.26, which offers the same protocol: a tool call and its result. **Not tested against OpenAI itself.** Encrypted reasoning did not occur in the live run.

## Anthropic

- Module: `crates/sky-providers/src/anthropic.rs`. Messages API, header `anthropic-version: 2023-06-01`, key in `x-api-key`.
- `GET /models` (paginated) for the list; `POST /messages` with `stream: true`; system messages are moved into the top-level `system` field. The API requires `max_tokens`; Sky sends the request value or 4096. Context and output limits come from `max_input_tokens` and `max_tokens` in the model listing.
- Reasoning, when asked for, uses `thinking: {type: adaptive, display: summarized}` and a default `max_tokens` of 16000. It is not sent together with a temperature. A model counts as a reasoning model only if the listing reports the adaptive type.

## Google Gemini

- Module: `crates/sky-providers/src/gemini.rs`. Key sent in the `x-goog-api-key` header, never in the URL.
- `GET /models` (paginated, only models that support `generateContent`); `POST /models/{model}:streamGenerateContent?alt=sse`. Input and output token limits come from the model listing. Reasoning summaries are requested only when reasoning is asked for.

## Ollama

- Module: `crates/sky-providers/src/ollama.rs`. Uses Ollama's native REST API, not the OpenAI-compatible one, so model metadata is available.
- Default endpoint `http://127.0.0.1:11434`; override in Settings or with the `SKY_OLLAMA_URL` environment variable. The URL must be `http` or `https`.
- **Models that run in Ollama's cloud are refused.** A local Ollama forwards a chat to its own cloud when the model's tag is `cloud` or ends in `-cloud`, or when `/api/show` reports `remote_model` or `remote_host` for it (a local name can point to such a model). Sky calls this provider local, so it would neither redact nor ask. Those models are missing from the model list, cannot be downloaded in Settings, and a chat with them fails with `invalidRequest` before any message is sent. An Ollama on another host counts as remote and keeps them, with consent and redaction. The provider kind *Local* of the OpenAI-compatible client applies the tag rule only, because that API does not say where a model runs.
- Endpoints used:

| Purpose | Request |
|---|---|
| Status and version | `GET /api/version` (2 s timeout) |
| Model list | `GET /api/tags` (10 s timeout); maps name, size, family, parameter size, quantisation level |
| Where a model runs | `POST /api/show` before each chat; 404 means the server has no remote models, any other failure stops the chat |
| Chat | `POST /api/chat` with `stream: true`; newline-delimited JSON; optional `options.temperature` |

- Connect timeout 3 s. A chat stream has no overall timeout, because generation can take long on CPU; cancel by dropping the stream.
- Mapping: a 404 on chat becomes `modelNotFound`; other HTTP failures become `http` with the server's message; a record with an `error` field becomes `upstream`; a stream that ends without a final `done` record is an `invalidResponse` error.
- `Done.usage` carries `prompt_eval_count`, `prompt_eval_cached_count`, `eval_count` and `total_duration` (converted to milliseconds). Note that `total_duration` includes model load and prompt processing time.
- `POST /api/show` per model (at most 4 in parallel) supplies capabilities and the context length.
- Redirects are not followed. Chat stream timeouts: 300 s until the first record (model load), then 60 s between records.
- Tool calls come back complete in `message.tool_calls`; request `format` is `json` or a schema; no audio input.
- Not implemented yet: thinking output requests and context-size options (`num_ctx`, `keep_alive`; planned with resource management).

Install and use: see [README → Local models](../README.md#local-models-ollama).

## Image input (chapter 07 part 2)

| Provider | Mapping | Limits |
|---|---|---|
| Ollama | `images: [base64]` on the message (bare base64, no data URL) | Sky limits: 4 images, 10 MiB each, 48 MiB request |
| OpenAI-compatible | content parts with `image_url` `data:` URLs; an empty text part is omitted | as above |
| Anthropic | `image` blocks with a base64 source | 5 MiB base64 per image (assumption) |
| Gemini | `inlineData` parts | 20,000,000-byte body; GIF refused (assumption) |

The Anthropic and Gemini limits are not verified against the live APIs. Images are not redacted. Models with `vision: false` get a placeholder instead of history images. System messages are merged with a blank line for OpenAI-compatible and Ollama. See [ADR 0007](adr/0007-chat-part-2-highlighting-math-attachments.md).

## Tools, structured output and audio (phase 0)

Request and stream types exist ([ADR 0010](adr/0010-chat-content-parts-tools-structured-output.md)); each provider maps only documented shapes and otherwise fails before sending. The `chat` command refuses `tools`, `responseFormat`, audio and tool messages from the WebView until the agent pipeline (chapter 13) and voice (chapter 09) exist, so none of this is reachable from the UI yet. Tool calls were also run against a real Ollama and a real llama.cpp server; everything else is verified against `wiremock` only.

| Provider | Tool calls | Structured output | Audio input |
|---|---|---|---|
| Ollama | Yes (`tools`; calls arrive complete) | `format`: `json` or JSON schema | No |
| OpenAI-compatible | Yes (streamed `delta.tool_calls`; invalid argument JSON kept as a raw string) | `json_object`, `json_schema` | `input_audio`: wav, mp3 |
| Anthropic | Yes | JSON schema only, through `output_config.format` | No |
| Gemini | Yes (`parametersJsonSchema`) | `responseMimeType` + `responseJsonSchema` | `inlineData`: wav, mp3, mpeg, ogg, flac |

Unverified: the OpenAI audio formats and the streamed tool-call shape (from documentation knowledge), Gemini `functionResponse` keys, and Anthropic `output_config` with `anthropic-version: 2023-06-01`. Whether a given model accepts any of these still comes from its reported capabilities.

## How to add a provider

1. Create `crates/sky-providers/src/<name>.rs` implementing `Provider`. Keep HTTP details private to the module; share parsing helpers (for example `ndjson.rs`) where useful.
2. Choose a stable lowercase `id` and set `ProviderKind` correctly. Remote providers must require HTTPS (plain HTTP only for private networks, with a warning) and must read their API key from the keychain, never from a file or the WebView.
3. Honour the stream contract: zero or more `Delta`, exactly one `Done`, errors as `Err` items, cancellation by drop.
4. Map all failures to `ProviderError`; never panic on server output.
5. Report model metadata truthfully; do not add hardcoded model lists. Once the capability model exists, report capabilities from server metadata.
6. Add HTTP-level tests with `wiremock` in `crates/sky-providers/tests/` (success, streaming, truncated stream, missing model, server error, empty model). Add an opt-in live test gated by an environment variable if the service can run locally (`ollama_live.rs`, `llama_cpp_live.rs`).
7. Export the module in `lib.rs`, add a preset in `presets.rs` and wire it into `build_provider`.
8. If the shared types change, update `apps/desktop/src/lib/types.ts` and the IPC section of [ARCHITECTURE.md](ARCHITECTURE.md).
9. Update this file, the README provider table, [PRIVACY.md](PRIVACY.md) (what leaves the machine) and the [CHANGELOG](../CHANGELOG.md). Mark the provider *Done* only after a real run.
